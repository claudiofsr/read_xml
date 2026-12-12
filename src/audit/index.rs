//! Indexacao rapida de arquivos .zip e .xml soltos para auditoria.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::{
    Arguments, AuditOptions, Information, XmlParserError, XmlParserResult,
    get_xml_serialized_from_bytes,
};

const EVENT_MARKERS: [&str; 4] = ["CANCEL", "EVENTO", "_CANC", "INUT"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Nfe,
    Cte,
}

impl DocKind {
    pub fn as_upper_str(self) -> &'static str {
        match self {
            Self::Nfe => "NFE",
            Self::Cte => "CTE",
        }
    }

    pub fn from_filter(filter: &str) -> Option<Self> {
        match filter {
            "nfe" => Some(Self::Nfe),
            "cte" => Some(Self::Cte),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum XmlSource {
    LooseFile(PathBuf),
    ZipEntry {
        zip_path: PathBuf,
        entry_name: String,
    },
}

#[derive(Debug, Clone)]
pub struct DocEntry {
    pub kind: DocKind,
    pub source: XmlSource,
}

impl DocEntry {
    pub fn display_location(&self, full_zip_path: bool) -> String {
        match &self.source {
            XmlSource::LooseFile(path) => path.display().to_string(),
            XmlSource::ZipEntry {
                zip_path,
                entry_name,
            } => {
                if full_zip_path {
                    format!("{} :: {}", zip_path.display(), entry_name)
                } else {
                    let zip_name = zip_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map_or_else(|| zip_path.display().to_string(), str::to_string);
                    format!("{zip_name} :: {entry_name}")
                }
            }
        }
    }

    pub fn read_bytes(&self) -> XmlParserResult<Vec<u8>> {
        match &self.source {
            XmlSource::LooseFile(path) => {
                fs::read(path).map_err(|source| XmlParserError::IoContext {
                    source,
                    path: path.clone(),
                })
            }
            XmlSource::ZipEntry {
                zip_path,
                entry_name,
            } => {
                let file = File::open(zip_path).map_err(|source| XmlParserError::IoContext {
                    source,
                    path: zip_path.clone(),
                })?;
                let mut archive = ZipArchive::new(file).map_err(|err| {
                    XmlParserError::InvalidDocument(format!(
                        "ZIP invalido {}: {err}",
                        zip_path.display()
                    ))
                })?;
                let mut entry = archive.by_name(entry_name).map_err(|err| {
                    XmlParserError::InvalidDocument(format!(
                        "Entrada '{entry_name}' nao encontrada em {}: {err}",
                        zip_path.display()
                    ))
                })?;
                let mut bytes = Vec::with_capacity(entry.size().min(1024 * 1024) as usize);
                entry.read_to_end(&mut bytes)?;
                Ok(bytes)
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct DocIndex {
    pub princ: HashMap<String, DocEntry>,
    pub outros: HashMap<String, Vec<DocEntry>>,
    pub source_paths: Vec<PathBuf>,
    pub zip_count: usize,
    pub loose_xml_count: usize,
}

pub fn normalize_key(value: &str) -> String {
    let stripped = value.trim().trim_matches(|ch| ch == '\'' || ch == '"');
    let clean: String = stripped
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    crate::normalize_key(&clean).unwrap_or_default()
}

pub fn valid_key(key: &str) -> bool {
    if key.len() != 44 || !key.is_ascii() {
        return false;
    }
    key[..6].bytes().all(|b| b.is_ascii_digit())
        && key[6..20].bytes().all(|b| b.is_ascii_alphanumeric())
        && key[20..22].bytes().all(|b| b.is_ascii_digit())
        && key[22..].bytes().all(|b| b.is_ascii_digit())
}

pub fn doc_kind_from_key(key: &str) -> Option<DocKind> {
    if key.len() != 44 {
        return None;
    }
    match &key[20..22] {
        "55" | "65" => Some(DocKind::Nfe),
        "57" | "64" | "67" => Some(DocKind::Cte),
        _ => None,
    }
}

pub fn is_event_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    EVENT_MARKERS.iter().any(|marker| upper.contains(marker))
}

pub fn extract_key_from_filename(name: &str) -> Option<(String, DocKind)> {
    let file_name = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let bytes = file_name.as_bytes();
    if bytes.len() < 44 {
        return None;
    }

    for i in 0..=bytes.len() - 44 {
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        if i + 44 < bytes.len() && bytes[i + 44].is_ascii_alphanumeric() {
            continue;
        }
        let slice = &file_name[i..i + 44];
        if valid_key(slice)
            && let Some(kind) = doc_kind_from_key(slice)
        {
            return Some((slice.to_ascii_uppercase(), kind));
        }
    }
    None
}

fn is_ext_ignore_case(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn discover_sources(options: &AuditOptions) -> XmlParserResult<(Vec<PathBuf>, Vec<PathBuf>)> {
    let roots = if options.xml.is_empty() {
        vec![options.base_dir()]
    } else {
        options.xml.clone()
    };

    let mut zips = Vec::new();
    let mut xmls = Vec::new();

    for root in roots {
        if !root.exists() {
            return Err(XmlParserError::PathNotFound { path: root });
        }
        if root.is_file() {
            if is_ext_ignore_case(&root, "zip") {
                zips.push(root);
            } else if is_ext_ignore_case(&root, "xml") {
                xmls.push(root);
            } else {
                return Err(XmlParserError::InvalidDocument(format!(
                    "fonte nao e .xml nem .zip: {}",
                    root.display()
                )));
            }
            continue;
        }

        for entry in WalkDir::new(&root).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if is_ext_ignore_case(path, "zip") {
                zips.push(entry.into_path());
            } else if is_ext_ignore_case(path, "xml") {
                xmls.push(entry.into_path());
            }
        }
    }

    zips.sort();
    zips.dedup();
    xmls.sort();
    xmls.dedup();
    Ok((zips, xmls))
}

pub fn index_sources(options: &AuditOptions, parser_args: &Arguments) -> XmlParserResult<DocIndex> {
    let (zips, xmls) = discover_sources(options)?;
    let mut source_paths = Vec::with_capacity(zips.len() + xmls.len());
    source_paths.extend(xmls.iter().cloned());
    source_paths.extend(zips.iter().cloned());

    let mut index = DocIndex {
        zip_count: zips.len(),
        loose_xml_count: xmls.len(),
        source_paths,
        ..DocIndex::default()
    };

    for xml_path in xmls {
        let name = xml_path.to_string_lossy();
        if let Some((key, kind)) = extract_key_from_filename(&name) {
            let entry = DocEntry {
                kind,
                source: XmlSource::LooseFile(xml_path.clone()),
            };
            if is_event_name(&name) {
                index.outros.entry(key).or_default().push(entry);
            } else {
                index.princ.entry(key).or_insert(entry);
            }
            continue;
        }

        let Ok(bytes) = fs::read(&xml_path) else {
            continue;
        };
        let label = xml_path.display().to_string();
        let Some(info) = get_xml_serialized_from_bytes(&label, &bytes, parser_args) else {
            continue;
        };
        let source = XmlSource::LooseFile(xml_path);
        match info {
            Information::Nfe(items) => {
                if let Some(key) = items
                    .first()
                    .and_then(|it| it.nfe.as_deref())
                    .map(normalize_key)
                    .filter(|k| valid_key(k))
                {
                    index.princ.entry(key).or_insert(DocEntry {
                        kind: DocKind::Nfe,
                        source,
                    });
                }
            }
            Information::Cte(cte) => {
                if let Some(key) = cte
                    .cte
                    .as_deref()
                    .map(normalize_key)
                    .filter(|k| valid_key(k))
                {
                    index.princ.entry(key).or_insert(DocEntry {
                        kind: DocKind::Cte,
                        source,
                    });
                }
            }
            Information::EventoNfe(ev) => {
                if let Some(key) = ev
                    .nfe
                    .as_deref()
                    .map(normalize_key)
                    .filter(|k| valid_key(k))
                {
                    index.outros.entry(key).or_default().push(DocEntry {
                        kind: DocKind::Nfe,
                        source,
                    });
                }
            }
            Information::CancelamentoNfe(canc) => {
                if let Some(key) = canc
                    .nfe
                    .as_deref()
                    .map(normalize_key)
                    .filter(|k| valid_key(k))
                {
                    index.outros.entry(key).or_default().push(DocEntry {
                        kind: DocKind::Nfe,
                        source,
                    });
                }
            }
            Information::EventoCte(ev) => {
                if let Some(key) = ev
                    .cte
                    .as_deref()
                    .map(normalize_key)
                    .filter(|k| valid_key(k))
                {
                    index.outros.entry(key).or_default().push(DocEntry {
                        kind: DocKind::Cte,
                        source,
                    });
                }
            }
            Information::CancelamentoCte(canc) => {
                if let Some(key) = canc
                    .cte
                    .as_deref()
                    .map(normalize_key)
                    .filter(|k| valid_key(k))
                {
                    index.outros.entry(key).or_default().push(DocEntry {
                        kind: DocKind::Cte,
                        source,
                    });
                }
            }
            Information::EFinanceira(_) | Information::None => {}
        }
    }

    for zip_path in zips {
        let file = match File::open(&zip_path) {
            Ok(f) => f,
            Err(err) => {
                eprintln!("⚠️ Nao foi possivel abrir {}: {err}", zip_path.display());
                continue;
            }
        };
        let archive = match ZipArchive::new(file) {
            Ok(a) => a,
            Err(_) => {
                eprintln!(
                    "⚠️ ZIP corrompido: {}",
                    zip_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                );
                continue;
            }
        };

        for idx in 0..archive.len() {
            let Some(Ok(name)) = archive.name_for_index(idx) else {
                continue;
            };
            let entry_name = name.as_ref();
            if entry_name.ends_with('/') || !entry_name.to_ascii_lowercase().ends_with(".xml") {
                continue;
            }
            let Some((key, kind)) = extract_key_from_filename(entry_name) else {
                continue;
            };
            let entry = DocEntry {
                kind,
                source: XmlSource::ZipEntry {
                    zip_path: zip_path.clone(),
                    entry_name: entry_name.to_string(),
                },
            };
            if is_event_name(entry_name) {
                index.outros.entry(key).or_default().push(entry);
            } else {
                index.princ.entry(key).or_insert(entry);
            }
        }
    }

    let total_ev: usize = index.outros.values().map(Vec::len).sum();
    println!(
        "   {} ZIP(s) e {} XML(s) soltos lidos | {} XML(s) principais | {} cancelamento(s)/evento(s)",
        index.zip_count,
        index.loose_xml_count,
        index.princ.len(),
        total_ev
    );

    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_normalization_removes_quotes_and_separators() {
        assert_eq!(
            normalize_key("'35240112345678000190550010000000011000000010'"),
            "35240112345678000190550010000000011000000010"
        );
    }

    #[test]
    fn key_validation_accepts_numeric_and_alphanumeric_cnpj() {
        assert!(valid_key("35240112345678000190550010000000011000000010"));
        assert!(valid_key("35260112ABC3450001DE570010000001231000000123"));
        assert!(!valid_key("352401"));
    }

    #[test]
    fn extract_key_handles_paths_and_alphanumeric_keys() {
        let path = "NFE/35260112abc3450001de550020001270621082121017_NFe.xml";
        let (key, kind) = extract_key_from_filename(path).unwrap();
        assert_eq!(key, "35260112ABC3450001DE550020001270621082121017");
        assert_eq!(kind, DocKind::Nfe);

        let cte = "CTE/35240311111111000191570520004731931004731930-procCTe.xml";
        let (ckey, ckind) = extract_key_from_filename(cte).unwrap();
        assert_eq!(ckey, "35240311111111000191570520004731931004731930");
        assert_eq!(ckind, DocKind::Cte);
    }
}
