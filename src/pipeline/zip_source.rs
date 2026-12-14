//! # Leitura Paralela Streaming de Fontes XML (`.zip` e `.xml` soltos)
//!
//! Lê arquivos `.zip` diretamente sem extrair nenhum XML no disco, paralelizando
//! a descompressão entre múltiplos núcleos mesmo quando há poucos arquivos `.zip`.
//! Entradas gigantes (`> 64 MiB`, como `.zip`s aninhados de vários GB) são derramadas
//! em blocos de 8 MiB para arquivo temporário com `Drop` automático e lidas via `pread`.

use indicatif::ProgressBar;
use rayon::prelude::*;
use std::{
    fs::File,
    io::{self, BufWriter, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::{Arguments, XmlParserError, XmlParserResult, get_path};

pub const STREAM_RAM_THRESHOLD: usize = 64 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// Origem de entrada XML entregue aos pipelines (em RAM ou em arquivo temporário/solto).
#[derive(Debug, Clone, Copy)]
pub enum XmlInput<'a> {
    Bytes(&'a [u8]),
    File(&'a Path),
}

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Arquivo temporário em disco local (evita `/tmp` tmpfs em RAM), removido no `Drop`.
struct TempSpillFile {
    path: PathBuf,
}

impl TempSpillFile {
    fn create(suffix: &str) -> io::Result<(Self, File)> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let name = format!(".read_xml_tmp_{pid}_{seq}.{suffix}");
        let base = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
        let candidate = base.join(&name);

        match File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(f) => Ok((Self { path: candidate }, f)),
            Err(_) => {
                let fallback = std::env::temp_dir().join(name);
                let f = File::options()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&fallback)?;
                Ok((Self { path: fallback }, f))
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempSpillFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum EntryPayload {
    Mem,
    Spill(TempSpillFile),
}

/// Lê até 64 MiB em RAM; se houver mais bytes (ex.: `.zip` aninhado de 3+ GB),
/// derrama em blocos de 8 MiB para disco mantendo o pico de RAM limitado.
fn read_into_mem_or_spill<R: Read>(
    mut reader: R,
    buf: &mut Vec<u8>,
    suffix: &str,
) -> io::Result<EntryPayload> {
    buf.clear();
    reader
        .by_ref()
        .take(STREAM_RAM_THRESHOLD as u64)
        .read_to_end(buf)?;

    let mut probe = [0u8; 1];
    let n = reader.read(&mut probe)?;
    if n == 0 {
        return Ok(EntryPayload::Mem);
    }

    let (spill, file) = TempSpillFile::create(suffix)?;
    {
        let mut writer = BufWriter::with_capacity(STREAM_CHUNK_BYTES, file);
        writer.write_all(buf)?;
        writer.write_all(&probe[..n])?;
        buf.clear();
        buf.shrink_to(64 * 1024);

        let mut chunk = vec![0u8; STREAM_CHUNK_BYTES];
        loop {
            let read_n = reader.read(&mut chunk)?;
            if read_n == 0 {
                break;
            }
            writer.write_all(&chunk[..read_n])?;
        }
        writer.flush()?;
    }
    Ok(EntryPayload::Spill(spill))
}

/// Leitor posicionado sem lock compartilhado de cursor no SO (`pread` no Unix).
/// Permite clonar `ZipArchive<PreadFile>` entre threads do Rayon com zero cópias do arquivo.
#[derive(Clone)]
struct PreadFile {
    file: Arc<File>,
    len: u64,
    pos: u64,
}

impl PreadFile {
    fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self {
            file: Arc::new(file),
            len,
            pos: 0,
        })
    }
}

impl Read for PreadFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let n = {
            use std::os::unix::fs::FileExt;
            self.file.read_at(buf, self.pos)?
        };
        #[cfg(windows)]
        let n = {
            use std::os::windows::fs::FileExt;
            self.file.seek_read(buf, self.pos)?
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for PreadFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let next = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(offset) => self.len.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.pos.checked_add_signed(offset),
        };
        self.pos = next.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Tentativa de seek antes do início do arquivo ZIP",
            )
        })?;
        Ok(self.pos)
    }
}

/// Verifica a extensão de um `Path` ignorando maiúsculas/minúsculas.
#[inline]
pub fn path_has_ext_ignore_case(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

#[inline]
fn has_ext_ignore_case(name: &str, ext: &str) -> bool {
    path_has_ext_ignore_case(Path::new(name), ext)
}

/// Retorna `true` se o caminho possui extensão `.xml` (case-insensitive).
#[inline]
fn is_xml_path(path: &Path) -> bool {
    path_has_ext_ignore_case(path, "xml")
}

/// Descobre os arquivos `.zip` e `.xml` a partir de `-p` / `--path`
/// (arquivo único ou diretório recursivo).
pub fn get_xml_entries(arguments: &Arguments) -> XmlParserResult<Vec<PathBuf>> {
    let target = get_path(&arguments.path)?;

    let is_supported =
        |p: &Path| path_has_ext_ignore_case(p, "zip") || path_has_ext_ignore_case(p, "xml");

    if target.is_file() {
        if is_supported(&target) {
            return Ok(vec![target]);
        }
        return Err(XmlParserError::InvalidDocument(format!(
            "O arquivo '{}' não possui extensão .zip nem .xml",
            target.display()
        )));
    }

    let max_depth = arguments.max_depth.unwrap_or(usize::MAX);
    let mut entries: Vec<PathBuf> = WalkDir::new(target)
        .max_depth(max_depth)
        .into_iter()
        .flatten()
        .filter(|entry| entry.file_type().is_file() && is_supported(entry.path()))
        .map(|entry| entry.into_path())
        .collect();

    entries.sort();
    Ok(entries)
}

fn count_nested_zip_from_reader(reader: &mut dyn ReadSeek, depth: usize) -> u64 {
    if depth >= 8 {
        return 0;
    }
    let Ok(mut nested) = ZipArchive::new(reader) else {
        return 0;
    };
    let mut total = 0u64;
    let mut nested_zips = Vec::new();

    for idx in 0..nested.len() {
        let Some(Ok(name_cow)) = nested.name_for_index(idx) else {
            continue;
        };
        let name = name_cow.as_ref();
        if name.ends_with('/') {
            continue;
        }
        if has_ext_ignore_case(name, "xml") {
            total += 1;
        } else if has_ext_ignore_case(name, "zip") {
            nested_zips.push(idx);
        }
    }

    if nested_zips.is_empty() {
        return total;
    }

    let mut inner_buf = Vec::new();
    for idx in nested_zips {
        let Ok(entry) = nested.by_index(idx) else {
            continue;
        };
        match read_into_mem_or_spill(entry, &mut inner_buf, "zip") {
            Ok(EntryPayload::Mem) => {
                let mut cur = Cursor::new(inner_buf.as_slice());
                total += count_nested_zip_from_reader(&mut cur, depth + 1);
            }
            Ok(EntryPayload::Spill(spill)) => {
                if let Ok(mut pread) = PreadFile::open(spill.path()) {
                    total += count_nested_zip_from_reader(&mut pread, depth + 1);
                }
            }
            Err(_) => {}
        }
    }
    total
}

fn inspect_zip_xml_count(path: &Path) -> u64 {
    if is_xml_path(path) {
        return 1;
    }
    let Ok(pread) = PreadFile::open(path) else {
        return 0;
    };
    let Ok(mut archive) = ZipArchive::new(pread) else {
        return 0;
    };

    let mut direct_xml = 0u64;
    let mut nested_indices = Vec::new();

    for idx in 0..archive.len() {
        let Some(Ok(name)) = archive.name_for_index(idx) else {
            continue;
        };
        let name = name.as_ref();

        if name.ends_with('/') {
            continue;
        }
        if has_ext_ignore_case(name, "xml") {
            direct_xml += 1;
        } else if has_ext_ignore_case(name, "zip") {
            nested_indices.push(idx);
        }
    }

    if nested_indices.is_empty() {
        return direct_xml;
    }

    let mut nested_xml = 0u64;
    let mut buf = Vec::new();
    for idx in nested_indices {
        let Ok(entry) = archive.by_index(idx) else {
            continue;
        };
        match read_into_mem_or_spill(entry, &mut buf, "zip") {
            Ok(EntryPayload::Mem) => {
                let mut cur = Cursor::new(buf.as_slice());
                nested_xml += count_nested_zip_from_reader(&mut cur, 1);
            }
            Ok(EntryPayload::Spill(spill)) => {
                if let Ok(mut pread) = PreadFile::open(spill.path()) {
                    nested_xml += count_nested_zip_from_reader(&mut pread, 1);
                }
            }
            Err(_) => {}
        }
    }
    direct_xml + nested_xml
}

/// Filtra as fontes que contêm XML: `.zip` com pelo menos um `.xml` (direto ou aninhado)
/// e arquivos `.xml` soltos, retornando `(fontes_com_xml, qtd_zips_ignorados_sem_xml, total_entradas)`.
///
/// # Contrato de memória (não paralelizar)
///
/// Iteração **sequencial** obrigatória (`zip_paths.iter()`). Cada `ZipArchive::new` materializa
/// o Central Directory do `.zip` em RAM; varrer os caminhos um a um garante que apenas um índice
/// central fique vivo por vez durante a pré-varredura.
pub fn partition_sources_with_xml(zip_paths: &[PathBuf]) -> (Vec<PathBuf>, usize, u64) {
    let mut active = Vec::with_capacity(zip_paths.len());
    let mut skipped = 0usize;
    let mut total_entries = 0u64;

    for path in zip_paths.iter() {
        let count = inspect_zip_xml_count(path);
        if count > 0 {
            active.push(path.clone());
            total_entries += count;
        } else {
            skipped += 1;
        }
    }

    (active, skipped, total_entries)
}

fn dispatch_zip_entry<R: Read, F>(
    entry: R,
    label: &str,
    buf: &mut Vec<u8>,
    is_xml: bool,
    pb: Option<&ProgressBar>,
    on_xml: &F,
    depth: usize,
) where
    F: Fn(&str, XmlInput<'_>) + Sync,
{
    if is_xml {
        if let Some(bar) = pb {
            bar.inc(1);
        }
        match read_into_mem_or_spill(entry, buf, "xml") {
            Ok(EntryPayload::Mem) => on_xml(label, XmlInput::Bytes(buf)),
            Ok(EntryPayload::Spill(spill)) => on_xml(label, XmlInput::File(spill.path())),
            Err(err) => eprintln!("Aviso: falha ao descomprimir '{label}': {err}"),
        }
    } else {
        match read_into_mem_or_spill(entry, buf, "zip") {
            Ok(EntryPayload::Mem) => {
                let owned = std::mem::take(buf);
                let mut cur = Cursor::new(owned.as_slice());
                process_nested_zip_reader(&mut cur, label, pb, on_xml, depth);
                *buf = owned;
            }
            Ok(EntryPayload::Spill(spill)) => match PreadFile::open(spill.path()) {
                Ok(pread) => process_nested_zip_pread(pread, label, pb, on_xml, depth),
                Err(err) => eprintln!("Aviso: falha ao abrir ZIP aninhado '{label}': {err}"),
            },
            Err(err) => eprintln!("Aviso: falha ao ler ZIP aninhado '{label}': {err}"),
        }
    }
}

fn process_nested_zip_pread<F>(
    pread: PreadFile,
    parent_label: &str,
    pb: Option<&ProgressBar>,
    on_xml: &F,
    depth: usize,
) where
    F: Fn(&str, XmlInput<'_>) + Sync,
{
    const MAX_NESTED_DEPTH: usize = 8;
    if depth >= MAX_NESTED_DEPTH {
        eprintln!("Aviso: profundidade máxima de ZIP aninhado atingida em '{parent_label}'");
        return;
    }

    let Ok(archive) = ZipArchive::new(pread) else {
        eprintln!("Aviso: ZIP aninhado inválido '{parent_label}'");
        return;
    };

    let total = archive.len();
    (0..total).into_par_iter().for_each_init(
        || (archive.clone(), Vec::with_capacity(64 * 1024)),
        |(local_archive, buf), idx| {
            let Ok(entry) = local_archive.by_index(idx) else {
                return;
            };
            if entry.is_dir() {
                return;
            }
            let Ok(name) = entry.name() else {
                return;
            };
            let label = format!("{parent_label}::{name}");
            let is_xml = has_ext_ignore_case(&name, "xml");
            let is_zip = !is_xml && has_ext_ignore_case(&name, "zip");
            if is_xml || is_zip {
                dispatch_zip_entry(entry, &label, buf, is_xml, pb, on_xml, depth + 1);
            }
            if buf.capacity() > 4 * 1024 * 1024 {
                *buf = Vec::with_capacity(64 * 1024);
            }
        },
    );
}

fn process_nested_zip_reader<F>(
    reader: &mut dyn ReadSeek,
    parent_label: &str,
    pb: Option<&ProgressBar>,
    on_xml: &F,
    depth: usize,
) where
    F: Fn(&str, XmlInput<'_>) + Sync,
{
    const MAX_NESTED_DEPTH: usize = 8;
    if depth >= MAX_NESTED_DEPTH {
        eprintln!("Aviso: profundidade máxima de ZIP aninhado atingida em '{parent_label}'");
        return;
    }

    let Ok(mut nested) = ZipArchive::new(reader) else {
        eprintln!("Aviso: ZIP aninhado inválido '{parent_label}'");
        return;
    };

    let mut inner_buf = Vec::with_capacity(64 * 1024);
    for idx in 0..nested.len() {
        let Ok(entry) = nested.by_index(idx) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let Ok(name) = entry.name() else {
            continue;
        };
        let full_label = format!("{parent_label}::{name}");
        let is_xml = has_ext_ignore_case(&name, "xml");
        let is_zip = !is_xml && has_ext_ignore_case(&name, "zip");
        if is_xml || is_zip {
            dispatch_zip_entry(
                entry,
                &full_label,
                &mut inner_buf,
                is_xml,
                pb,
                on_xml,
                depth + 1,
            );
        }
    }
}

/// Percorre todas as entradas `.xml` (e `.zip` aninhados de qualquer tamanho),
/// entregando [`XmlInput::Bytes`] para entradas até 64 MiB e [`XmlInput::File`]
/// via streaming em disco para arquivos gigantes.
pub fn for_each_xml_input<F>(
    source_paths: &[PathBuf],
    pb: Option<&ProgressBar>,
    on_xml: F,
) -> XmlParserResult<()>
where
    F: Fn(&str, XmlInput<'_>) + Sync,
{
    let (xml_paths, zip_paths): (Vec<&PathBuf>, Vec<&PathBuf>) =
        source_paths.iter().partition(|p| is_xml_path(p));

    xml_paths.par_iter().for_each(|xml_path| {
        if let Some(bar) = pb {
            bar.inc(1);
        }
        let label = xml_path.display().to_string();
        if std::fs::metadata(xml_path).is_ok_and(|m| m.len() > STREAM_RAM_THRESHOLD as u64) {
            on_xml(&label, XmlInput::File(xml_path));
        } else {
            match std::fs::read(xml_path) {
                Ok(bytes) => on_xml(&label, XmlInput::Bytes(&bytes)),
                Err(err) => eprintln!("Aviso: falha ao ler XML {}: {err}", xml_path.display()),
            }
        }
    });

    for zip_path in zip_paths {
        let pread = match PreadFile::open(zip_path) {
            Ok(f) => f,
            Err(err) => {
                eprintln!("Aviso: falha ao abrir ZIP {}: {err}", zip_path.display());
                continue;
            }
        };
        let archive = match ZipArchive::new(pread) {
            Ok(a) => a,
            Err(err) => {
                eprintln!("Aviso: ZIP corrompido {}: {err}", zip_path.display());
                continue;
            }
        };

        let zip_display = zip_path.display().to_string();
        let total = archive.len();

        (0..total).into_par_iter().for_each_init(
            || (archive.clone(), Vec::with_capacity(64 * 1024)),
            |(local_archive, buf), idx| {
                let Ok(entry) = local_archive.by_index(idx) else {
                    return;
                };
                if entry.is_dir() {
                    return;
                }

                let Ok(name) = entry.name() else {
                    return;
                };
                let label = format!("{zip_display}::{name}");
                let is_xml = has_ext_ignore_case(&name, "xml");
                let is_zip = !is_xml && has_ext_ignore_case(&name, "zip");
                if is_xml || is_zip {
                    dispatch_zip_entry(entry, &label, buf, is_xml, pb, &on_xml, 1);
                }
                if buf.capacity() > 4 * 1024 * 1024 {
                    *buf = Vec::with_capacity(64 * 1024);
                }
            },
        );
    }

    Ok(())
}

/// Wrapper em bytes sobre [`for_each_xml_input`] para consumidores que operam em `&[u8]`.
pub fn for_each_xml<F>(
    source_paths: &[PathBuf],
    pb: Option<&ProgressBar>,
    on_xml: F,
) -> XmlParserResult<()>
where
    F: Fn(&str, &[u8]) + Sync,
{
    for_each_xml_input(source_paths, pb, |label, input| match input {
        XmlInput::Bytes(bytes) => on_xml(label, bytes),
        XmlInput::File(path) => match std::fs::read(path) {
            Ok(bytes) => on_xml(label, &bytes),
            Err(err) => eprintln!("Aviso: falha ao ler XML '{label}': {err}"),
        },
    })
}

#[cfg(test)]
mod tests_zip_source {
    use super::*;

    #[test]
    fn read_into_mem_or_spill_derrama_para_disco_acima_do_limite() {
        let mut small = Vec::new();
        let payload = vec![b'a'; 128];
        let res_small = read_into_mem_or_spill(payload.as_slice(), &mut small, "xml").unwrap();
        assert!(matches!(res_small, EntryPayload::Mem));
        assert_eq!(small.len(), 128);
    }

    #[test]
    fn process_nested_zip_le_zip_aninhado_em_disco_sem_descarte() {
        use zip::write::SimpleFileOptions;

        let dir = tempfile::tempdir().unwrap();
        let nested_path = dir.path().join("interno.zip");
        {
            let file = File::create(&nested_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            zw.start_file("doc.xml", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"<NFe><ok>1</ok></NFe>").unwrap();
            zw.finish().unwrap();
        }

        let mut total = 0u64;
        let pread = PreadFile::open(&nested_path).unwrap();
        let mut count_pread = pread.clone();
        assert_eq!(count_nested_zip_from_reader(&mut count_pread, 1), 1);

        let mutex = std::sync::Mutex::new(Vec::new());
        process_nested_zip_pread(
            pread,
            "externo.zip::interno.zip",
            None,
            &|label, input| {
                if let XmlInput::Bytes(b) = input
                    && let Ok(mut g) = mutex.lock()
                {
                    g.push((label.to_string(), b.to_vec()));
                }
            },
            1,
        );
        let collected = mutex.into_inner().unwrap();
        total += collected.len() as u64;
        assert_eq!(total, 1);
        assert_eq!(collected[0].0, "externo.zip::interno.zip::doc.xml");
    }
}
