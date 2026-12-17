//! Comparacao campo a campo entre XML (fonte da verdade) e CSV,
//! distinguindo rigorosamente os 3 estados do Mandamento 02 (ausente, zero real, tag vazia),
//! CSTs RFB, valor proporcional VB01-10 e exibicao do XML original.

use csv::{ReaderBuilder, StringRecord};
use encoding_rs::WINDOWS_1252;
use quick_xml::{
    Reader, Writer,
    events::{BytesText, Event},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
};

use crate::{
    Arguments, AuditOptions, CteAuditGraph, DvConfig, DvReport, Information, XmlBufReadExt,
    XmlParserError, XmlParserResult,
    audit::index::{DocEntry, doc_kind_from_key, normalize_key, valid_key},
    get_xml_serialized_from_bytes, lookup_cst_oficial_desc, lookup_cst_pis_cofins_desc,
    nfe_chunk_proportional_values,
};

pub struct CsvData {
    pub headers: StringRecord,
    pub rows: Vec<StringRecord>,
}

pub struct AuditCtx<'a> {
    pub csv: &'a CsvData,
    pub options: &'a AuditOptions,
    pub parser_args: &'a Arguments,
    pub dv_config: DvConfig,
}

pub struct DocAuditOutcome {
    pub key: String,
    pub divergent: usize,
    pub divergent_fields: Vec<String>,
    pub report: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareKind {
    Exact,
    Text,
    Digits,
    Doc,
    Date,
    Num,
    Aliq,
    Cst { is_entrada: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Match,
    MatchCollapsedSpaces,
    Divergent,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagState {
    Absent,
    PresentEmpty,
    ExplicitValue,
}

pub fn normalize_label(value: &str) -> String {
    value
        .trim()
        .to_lowercase()
        .chars()
        .map(|ch| match ch {
            'á' | 'à' | 'ã' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'õ' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            _ => ch,
        })
        .collect()
}

pub fn limpa(value: Option<&str>) -> &str {
    let trimmed = value.unwrap_or_default().trim();
    if trimmed.is_empty() { "" } else { trimmed }
}

pub fn limpa_chave(value: Option<&str>) -> &str {
    let trimmed = value
        .unwrap_or_default()
        .trim()
        .trim_matches(|ch| ch == '\'' || ch == '"');
    if trimmed.is_empty() { "" } else { trimmed }
}

pub fn read_csv(path: &Path) -> XmlParserResult<CsvData> {
    let bytes = fs::read(path).map_err(|source| XmlParserError::IoContext {
        source,
        path: path.to_path_buf(),
    })?;
    let raw = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let text: std::borrow::Cow<'_, str> = match std::str::from_utf8(raw) {
        Ok(s) => std::borrow::Cow::Borrowed(s),
        Err(_) => WINDOWS_1252.decode(raw).0,
    };
    let first_line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let delimiter = if first_line.matches(';').count() >= first_line.matches(',').count() {
        b';'
    } else {
        b','
    };
    let mut reader = ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers = reader.headers()?.clone();
    let rows = reader.records().collect::<Result<Vec<_>, _>>()?;
    Ok(CsvData { headers, rows })
}

pub fn find_col(headers: &StringRecord, keywords: &[&str]) -> Option<usize> {
    headers.iter().position(|header| {
        let norm = normalize_label(header);
        keywords.iter().all(|kw| norm.contains(kw))
    })
}

pub fn find_col_any(headers: &StringRecord, candidates: &[&[&str]]) -> Option<usize> {
    candidates.iter().find_map(|kws| find_col(headers, kws))
}

pub fn find_key_column(headers: &StringRecord) -> Option<usize> {
    headers
        .iter()
        .position(|h| normalize_label(h).starts_with("chave da nota"))
        .or_else(|| find_col(headers, &["chave do documento fiscal"]))
        .or_else(|| find_col(headers, &["chave"]))
}

pub fn find_item_column(headers: &StringRecord) -> Option<usize> {
    find_col_any(
        headers,
        &[&["numero do item"], &["nº do item"], &["n do item"]],
    )
    .or_else(|| headers.iter().position(|h| normalize_label(h) == "nitem"))
}

pub fn group_rows_by_key(csv: &CsvData) -> XmlParserResult<HashMap<String, Vec<usize>>> {
    let key_col = find_key_column(&csv.headers).ok_or_else(|| {
        XmlParserError::InvalidDocument(
            "nenhuma coluna de chave encontrada no cabecalho do CSV".into(),
        )
    })?;
    let mut grupos: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, row) in csv.rows.iter().enumerate() {
        let key = normalize_key(limpa_chave(row.get(key_col)));
        grupos.entry(key).or_default().push(idx);
    }
    Ok(grupos)
}

fn parse_num(value: &str) -> Option<f64> {
    let s = value.trim();
    if s.is_empty() {
        return None;
    }
    let normalized = if s.contains(',') {
        s.replace('.', "").replace(',', ".")
    } else {
        s.to_owned()
    };
    normalized.parse::<f64>().ok()
}

fn strip_digits_lstrip_zero(value: &str) -> String {
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    digits.trim_start_matches('0').to_string()
}

fn norm_doc(value: &str) -> String {
    let alnum: String = value
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    alnum.trim_start_matches('0').to_string()
}

fn normalize_date(value: &str) -> Option<String> {
    let s = value.trim().split(['T', ' ']).next().unwrap_or_default();
    let parts: Vec<&str> = s.split(['-', '/']).collect();
    if parts.len() != 3 {
        return None;
    }
    let (year, month, day) = if parts[0].len() == 4 {
        (parts[0], parts[1], parts[2])
    } else {
        (parts[2], parts[1], parts[0])
    };
    if year.len() == 4
        && month.len() == 2
        && day.len() == 2
        && year.bytes().all(|b| b.is_ascii_digit())
        && month.bytes().all(|b| b.is_ascii_digit())
        && day.bytes().all(|b| b.is_ascii_digit())
    {
        Some(format!("{year}-{month}-{day}"))
    } else {
        None
    }
}

fn leading_digits(value: &str) -> Option<String> {
    let digits: String = value
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then_some(digits)
}

fn cst_short_desc_and_keywords(code: u8) -> Option<(&'static str, &'static [&'static str])> {
    Some(match code {
        1 => ("tributavel aliq. basica", &["tributavel", "basica"]),
        2 => ("tributavel aliq. diferenciada", &["diferenciada"]),
        3 => ("tributavel por unidade", &["unidade"]),
        4 => ("monofasica aliq. zero", &["monofasic"]),
        5 => ("substituicao tributaria", &["substituicao"]),
        6 => ("aliquota zero", &["aliquota zero"]),
        7 => ("isenta", &["isent"]),
        8 => ("sem incidencia", &["sem incidencia"]),
        9 => ("suspensao", &["suspens"]),
        49 => ("outras saidas", &["outras"]),
        50..=56 => ("operacao com direito a credito", &["direito a credito"]),
        60..=67 => ("credito presumido", &["credito presumido"]),
        70 => ("aquisicao sem credito", &["sem credito"]),
        71 => ("aquisicao isenta", &["isent"]),
        72 => ("aquisicao com suspensao", &["suspens"]),
        73 => ("aquisicao aliquota zero", &["aliquota zero"]),
        74 => ("aquisicao sem incidencia", &["sem incidencia"]),
        75 => ("aquisicao com ST", &["substituicao"]),
        98 => ("outras entradas", &["outras"]),
        99 => ("outras operacoes", &["outras"]),
        _ => return None,
    })
}

fn compare_cst(xml_code: Option<u8>, is_entrada: bool, csv_val: &str) -> Verdict {
    let Some(code) = xml_code else {
        return if csv_val.is_empty() {
            Verdict::Match
        } else {
            Verdict::Manual
        };
    };

    if let Some(digits) = leading_digits(csv_val) {
        return if digits.parse::<u8>().ok() == Some(code) {
            Verdict::Match
        } else {
            Verdict::Divergent
        };
    }

    let code_str = format!("{code:02}");
    let csv_norm = normalize_label(csv_val);

    let rfb_expected = lookup_cst_pis_cofins_desc(&code_str, is_entrada);
    if !rfb_expected.is_empty() && csv_norm == normalize_label(rfb_expected) {
        return Verdict::Match;
    }

    let official_expected = lookup_cst_oficial_desc(&code_str);
    if !official_expected.is_empty() && csv_norm == normalize_label(official_expected) {
        return Verdict::Match;
    }

    if let Some((_, kws)) = cst_short_desc_and_keywords(code)
        && kws.iter().all(|kw| csv_norm.contains(kw))
    {
        return Verdict::Match;
    }

    if !rfb_expected.is_empty() || !official_expected.is_empty() {
        Verdict::Divergent
    } else {
        Verdict::Manual
    }
}

pub fn compare_value(
    kind: CompareKind,
    xml_val: &str,
    csv_val: &str,
    options: &AuditOptions,
) -> Verdict {
    match kind {
        CompareKind::Exact => {
            if xml_val == csv_val {
                return Verdict::Match;
            }
            if xml_val.split_whitespace().eq(csv_val.split_whitespace()) {
                if options.strict_spaces {
                    Verdict::Divergent
                } else if options.collapse_spaces {
                    Verdict::Match
                } else {
                    Verdict::MatchCollapsedSpaces
                }
            } else {
                Verdict::Divergent
            }
        }
        CompareKind::Text => {
            if normalize_label(xml_val) == normalize_label(csv_val) {
                Verdict::Match
            } else {
                Verdict::Divergent
            }
        }

        CompareKind::Digits | CompareKind::Doc => {
            // Mandamento 02: ausencia no XML exige celula vazia; zeros fabricados
            // ("00000000") nunca podem passar como equivalentes a ausencia.
            if xml_val.trim().is_empty() || csv_val.trim().is_empty() {
                return if xml_val.trim().is_empty() && csv_val.trim().is_empty() {
                    Verdict::Match
                } else {
                    Verdict::Divergent
                };
            }
            let igual = if matches!(kind, CompareKind::Digits) {
                strip_digits_lstrip_zero(xml_val) == strip_digits_lstrip_zero(csv_val)
            } else {
                norm_doc(xml_val) == norm_doc(csv_val)
            };
            if igual {
                Verdict::Match
            } else {
                Verdict::Divergent
            }
        }
        CompareKind::Date => match (normalize_date(xml_val), normalize_date(csv_val)) {
            (Some(xd), Some(cd)) => {
                if xd == cd {
                    Verdict::Match
                } else {
                    Verdict::Divergent
                }
            }
            _ => {
                if xml_val == csv_val {
                    Verdict::Match
                } else {
                    Verdict::Divergent
                }
            }
        },
        CompareKind::Num | CompareKind::Aliq => {
            if xml_val.trim().is_empty() {
                return if csv_val.trim().is_empty() {
                    Verdict::Match
                } else {
                    Verdict::Divergent
                };
            }
            let (Some(nx), Some(nc)) = (parse_num(xml_val), parse_num(csv_val)) else {
                return Verdict::Divergent;
            };
            const TOLERANCIA_AUDIT: f64 = 0.005;
            if crate::dentro_tolerancia(nx, nc, TOLERANCIA_AUDIT) {
                return Verdict::Match;
            }
            if matches!(kind, CompareKind::Aliq)
                && crate::dentro_tolerancia(nx / 100.0, nc, TOLERANCIA_AUDIT / 10.0)
            {
                return Verdict::Match;
            }
            Verdict::Divergent
        }
        CompareKind::Cst { is_entrada } => {
            let parsed = xml_val.trim().parse::<u8>().ok();
            compare_cst(parsed, is_entrada, csv_val)
        }
    }
}

struct XmlFieldVal<'a> {
    raw: Option<&'a str>,
    disp: &'a str,
    state: TagState,
}

impl<'a> XmlFieldVal<'a> {
    fn from_opt(raw: Option<&'a str>, disp: &'a str) -> Self {
        Self {
            raw,
            disp,
            state: if raw.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
        }
    }

    fn exact(val: &'a str) -> Self {
        Self {
            raw: Some(val),
            disp: val,
            state: TagState::ExplicitValue,
        }
    }
}

struct CsvCell<'a> {
    value: Option<&'a str>,
    col_name: Option<&'a str>,
}

fn emit_line(
    rot: &str,
    kind: CompareKind,
    xml: XmlFieldVal<'_>,
    csv: CsvCell<'_>,
    options: &AuditOptions,
    sink: &mut Vec<String>,
) -> bool {
    let only_diff = options.conflitantes || options.primeiro_divergente;
    let Some(c) = csv.value else {
        if !only_diff {
            sink.push(format!(
                "    {rot:<12}: CSV=— (coluna nao localizada) | XML={}",
                xml.disp
            ));
        }
        return false;
    };

    let verdict = if matches!(kind, CompareKind::Num | CompareKind::Aliq) {
        match xml.state {
            TagState::Absent | TagState::PresentEmpty => {
                if c.trim().is_empty() {
                    Verdict::Match
                } else {
                    Verdict::Divergent
                }
            }
            TagState::ExplicitValue => {
                if c.trim().is_empty() {
                    Verdict::Divergent
                } else {
                    compare_value(kind, xml.raw.unwrap_or_default(), c, options)
                }
            }
        }
    } else {
        compare_value(kind, xml.raw.unwrap_or_default(), c, options)
    };

    let is_diff = verdict == Verdict::Divergent;
    if only_diff && !is_diff {
        return false;
    }

    let status = match verdict {
        Verdict::Match => "✅",
        Verdict::MatchCollapsedSpaces => "✅ (--collapse-spaces)",
        Verdict::Divergent => "❌ DIVERGENTE",
        Verdict::Manual => "ℹ️ conferir manualmente",
    };
    let c_disp = if c.is_empty() { "∅" } else { c };
    sink.push(format!(
        "    {rot:<12}: CSV={c_disp} | XML={} {status}",
        xml.disp
    ));
    if (only_diff || is_diff)
        && let Some(col) = csv.col_name
    {
        sink.push(format!("                  ↳ coluna CSV: {col}"));
    }
    is_diff
}

#[derive(Default)]
struct XmlNode {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn format_into(&self, out: &mut String, indent: usize) {
        for _ in 0..indent {
            out.push_str("  ");
        }
        out.push('<');
        out.push_str(&self.tag);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            for ch in v.chars() {
                match ch {
                    '"' => out.push_str("&quot;"),
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    _ => out.push(ch),
                }
            }
            out.push('"');
        }
        let trimmed_text = self.text.trim();
        if self.children.is_empty() && trimmed_text.is_empty() {
            out.push_str(" />\n");
            return;
        }
        out.push('>');
        if self.children.is_empty() {
            for ch in trimmed_text.chars() {
                match ch {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    _ => out.push(ch),
                }
            }
        } else {
            out.push('\n');
            for child in &self.children {
                child.format_into(out, indent + 1);
            }
            for _ in 0..indent {
                out.push_str("  ");
            }
        }
        out.push_str("</");
        out.push_str(&self.tag);
        out.push_str(">\n");
    }

    fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        self.format_into(&mut out, 0);
        out.trim_end().to_string()
    }
}

fn local_tag(raw: &str) -> &str {
    raw.split(':').next_back().unwrap_or(raw)
}

fn run_xml_events<R: std::io::BufRead>(
    mut reader: quick_xml::Reader<quick_xml::encoding::DecodingReader<R>>,
    on_event: &mut impl FnMut(Event<'_>) -> bool,
) -> Result<(), quick_xml::Error> {
    let mut buf = Vec::with_capacity(512);
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(ev) => {
                if !on_event(ev) {
                    break;
                }
            }
            Err(err) => return Err(err),
        }
        buf.clear();
    }
    Ok(())
}

fn scan_xml_events(bytes: &[u8], mut on_event: impl FnMut(Event<'_>) -> bool) {
    let Ok(reader) = bytes.into_xml_reader() else {
        return;
    };
    if matches!(
        run_xml_events(reader, &mut on_event),
        Err(quick_xml::Error::Encoding(_))
    ) {
        let mut decoder = quick_xml::encoding::DecodingReader::new(bytes);
        decoder.set_encoding(encoding_rs::WINDOWS_1252);
        let fallback = quick_xml::Reader::from_reader(decoder);
        let _ = run_xml_events(fallback, &mut on_event);
    }
}

fn extract_xml_decl_encoding(head: &str) -> Option<&str> {
    let lower = head.to_ascii_lowercase();
    let idx = lower.find("encoding=")?;
    let rest = head[idx + 9..].trim_start();
    let quote = rest.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let after = &rest[1..];
    let end = after.find(quote)?;
    Some(&after[..end])
}

/// Formata um XML com indentação de 2 espaços preservando declaração, namespaces, atributos e entidades.
pub fn format_xml_indented(xml: &str) -> String {
    use std::io::Write;

    let mut reader = Reader::from_str(xml);
    let mut writer = Writer::new_with_indent(Vec::new(), b' ', 2);
    let mut buf = Vec::with_capacity(512);
    let mut pending_ws: Option<String> = None;
    let mut saw_inline_content = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Eof) => break,
            Ok(Event::Decl(e)) => {
                pending_ws = None;
                saw_inline_content = false;
                if writer.write_event(Event::Decl(e)).is_err() {
                    return xml.to_string();
                }
                let _ = writer.get_mut().write_all(b"\n");
            }
            Ok(Event::Text(e)) => {
                let raw = e.into_inner();
                if raw.chars().all(char::is_whitespace) {
                    if saw_inline_content {
                        if writer
                            .write_event(Event::Text(BytesText::from_escaped(raw)))
                            .is_err()
                        {
                            return xml.to_string();
                        }
                    } else {
                        pending_ws = Some(raw.into_owned());
                    }
                } else {
                    if let Some(ws) = pending_ws.take()
                        && writer
                            .write_event(Event::Text(BytesText::from_escaped(ws)))
                            .is_err()
                    {
                        return xml.to_string();
                    }
                    saw_inline_content = true;
                    if writer
                        .write_event(Event::Text(BytesText::from_escaped(raw)))
                        .is_err()
                    {
                        return xml.to_string();
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(ws) = pending_ws.take()
                    && writer
                        .write_event(Event::Text(BytesText::from_escaped(ws)))
                        .is_err()
                {
                    return xml.to_string();
                }
                saw_inline_content = true;
                if writer.write_event(Event::GeneralRef(e)).is_err() {
                    return xml.to_string();
                }
            }
            Ok(Event::CData(e)) => {
                if let Some(ws) = pending_ws.take()
                    && writer
                        .write_event(Event::Text(BytesText::from_escaped(ws)))
                        .is_err()
                {
                    return xml.to_string();
                }
                saw_inline_content = true;
                if writer.write_event(Event::CData(e)).is_err() {
                    return xml.to_string();
                }
            }
            Ok(Event::End(e)) => {
                if saw_inline_content
                    && let Some(ws) = pending_ws.take()
                    && writer
                        .write_event(Event::Text(BytesText::from_escaped(ws)))
                        .is_err()
                {
                    return xml.to_string();
                }
                pending_ws = None;
                saw_inline_content = false;
                if writer.write_event(Event::End(e)).is_err() {
                    return xml.to_string();
                }
            }
            Ok(ev) => {
                pending_ws = None;
                saw_inline_content = false;
                if writer.write_event(ev).is_err() {
                    return xml.to_string();
                }
            }
            Err(_) => return xml.to_string(),
        }
        buf.clear();
    }

    String::from_utf8(writer.into_inner()).unwrap_or_else(|_| xml.to_string())
}

/// Decodifica o XML original completo preservando exatamente tags, atributos e namespaces.
pub fn decode_xml_original(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(b"\xff\xfe") {
        return encoding_rs::UTF_16LE.decode(rest).0.into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(b"\xfe\xff") {
        return encoding_rs::UTF_16BE.decode(rest).0.into_owned();
    }
    let raw = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let head = String::from_utf8_lossy(&raw[..raw.len().min(256)]);
    if let Some(enc_name) = extract_xml_decl_encoding(&head)
        && let Some(enc) = encoding_rs::Encoding::for_label(enc_name.as_bytes())
        && enc != encoding_rs::UTF_8
    {
        return enc.decode_without_bom_handling(raw).0.into_owned();
    }
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) => WINDOWS_1252.decode(raw).0.into_owned(),
    }
}

fn extract_xml_header_meta(bytes: &[u8]) -> (String, String) {
    let mut in_ide = false;
    let mut in_serie = false;
    let mut serie = String::new();
    let mut versao = String::new();

    scan_xml_events(bytes, |ev| match ev {
        Event::Start(e) => {
            let tag = local_tag(e.name().into_inner());
            if tag == "infNFe" || tag == "infCte" || versao.is_empty() {
                for a in e.attributes().flatten() {
                    if a.key.into_inner() == "versao" {
                        let v = a.value.trim().to_string();
                        if !v.is_empty() {
                            versao = v;
                        }
                    }
                }
            }
            if tag == "ide" {
                in_ide = true;
            } else if in_ide && tag == "serie" {
                in_serie = true;
            }
            true
        }
        Event::End(e) => {
            let tag = local_tag(e.name().into_inner());
            if tag == "serie" {
                in_serie = false;
            } else if tag == "ide" {
                return false;
            }
            true
        }
        Event::Text(e) if in_serie => {
            serie = e.into_inner().trim().to_string();
            false
        }
        _ => true,
    });

    (serie, versao)
}

fn extract_cte_ref_origins(bytes: &[u8], own_key: &str) -> HashMap<String, String> {
    let mut origins = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut in_inf_cte = false;

    scan_xml_events(bytes, |ev| match ev {
        Event::Start(e) => {
            let tag = local_tag(e.name().into_inner()).to_string();
            if tag == "infCte" {
                in_inf_cte = true;
            }
            if in_inf_cte {
                stack.push(tag);
            }
            true
        }
        Event::End(e) => {
            if in_inf_cte {
                stack.pop();
                if local_tag(e.name().into_inner()) == "infCte" {
                    return false;
                }
            }
            true
        }
        Event::Text(e) if in_inf_cte => {
            let val = normalize_key(&e.into_inner());
            if valid_key(&val) && val != own_key && doc_kind_from_key(&val).is_some() {
                origins.entry(val).or_insert_with(|| stack.join("/"));
            }
            true
        }
        _ => true,
    });

    origins
}

fn build_xml_node(e: &quick_xml::events::BytesStart<'_>) -> XmlNode {
    let tag = local_tag(e.name().into_inner()).to_string();
    let attrs = e
        .attributes()
        .flatten()
        .map(|a| (a.key.into_inner().to_string(), a.value.into_owned()))
        .collect();
    XmlNode {
        tag,
        attrs,
        text: String::new(),
        children: Vec::new(),
    }
}

fn capture_pretty_blocks(
    bytes: &[u8],
    mut match_target: impl FnMut(&str, &str, &quick_xml::events::BytesStart<'_>) -> Option<String>,
) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut path: Vec<String> = Vec::new();
    let mut capture_stack: Vec<XmlNode> = Vec::new();
    let mut active_key: Option<String> = None;

    scan_xml_events(bytes, |ev| {
        match ev {
            Event::Start(e) => {
                let tag = local_tag(e.name().into_inner()).to_string();
                if active_key.is_none() {
                    let parent = path.last().map(String::as_str).unwrap_or("");
                    if let Some(key) = match_target(parent, &tag, &e) {
                        active_key = Some(key);
                        capture_stack.push(build_xml_node(&e));
                    }
                } else {
                    capture_stack.push(build_xml_node(&e));
                }
                path.push(tag);
            }

            Event::Empty(e) => {
                if let Some(parent) = capture_stack.last_mut() {
                    parent.children.push(build_xml_node(&e));
                } else {
                    // Alvo self-closed (ex.: <det nItem="1"/>) tambem deve ser capturado.
                    let parent_tag = path.last().map(String::as_str).unwrap_or("");
                    let tag = local_tag(e.name().into_inner());
                    if let Some(key) = match_target(parent_tag, tag, &e) {
                        out.insert(key, build_xml_node(&e).to_pretty_string());
                    }
                }
            }
            Event::Text(e) => {
                if let Some(top) = capture_stack.last_mut() {
                    top.text.push_str(&e.into_inner());
                }
            }
            Event::CData(e) => {
                if let Some(top) = capture_stack.last_mut() {
                    top.text.push_str(&e.into_inner());
                }
            }
            Event::GeneralRef(e) => {
                if let Some(top) = capture_stack.last_mut() {
                    if let Ok(Some(ch)) = e.resolve_char_ref() {
                        top.text.push(ch);
                    } else {
                        match e.into_inner().as_ref() {
                            "amp" => top.text.push('&'),
                            "lt" => top.text.push('<'),
                            "gt" => top.text.push('>'),
                            "quot" => top.text.push('"'),
                            "apos" => top.text.push('\''),
                            other => {
                                top.text.push('&');
                                top.text.push_str(other);
                                top.text.push(';');
                            }
                        }
                    }
                }
            }
            Event::End(_) => {
                path.pop();
                if let Some(finished) = capture_stack.pop() {
                    if let Some(parent) = capture_stack.last_mut() {
                        parent.children.push(finished);
                    } else if let Some(key) = active_key.take() {
                        out.insert(key, finished.to_pretty_string());
                    }
                }
            }
            _ => {}
        }
        true
    });

    out
}

fn extract_nfe_pretty_blocks(
    bytes: &[u8],
    wanted_dets: &BTreeSet<String>,
    want_all_dets: bool,
    want_total: bool,
) -> HashMap<String, String> {
    capture_pretty_blocks(bytes, |parent, tag, e| {
        if parent == "infNFe" && tag == "det" {
            let n_item = e
                .attributes()
                .flatten()
                .find(|a| a.key.into_inner() == "nItem")
                .map(|a| a.value.trim().to_string())
                .unwrap_or_default();
            (want_all_dets || wanted_dets.contains(&n_item)).then(|| format!("det:{n_item}"))
        } else if want_total && parent == "ide" && tag == "tpNF" {
            Some("tpNF".to_string())
        } else if want_total && parent == "infNFe" && tag == "total" {
            Some("total".to_string())
        } else {
            None
        }
    })
}

fn extract_cte_pretty_blocks(
    bytes: &[u8],
    wanted: &BTreeSet<&'static str>,
) -> HashMap<String, String> {
    capture_pretty_blocks(bytes, |parent, tag, _| {
        if parent != "infCte" {
            return None;
        }
        if tag == "total" && wanted.contains("vPrest") {
            return Some("vPrest".to_string());
        }
        wanted
            .iter()
            .copied()
            .find(|&w| w == tag)
            .map(str::to_string)
    })
}

fn map_det_tag_key(group: Option<&str>, tag: &str) -> Option<String> {
    match (group, tag) {
        (Some("ICMS"), "vBC" | "pICMS") => Some(format!("ICMS_{tag}")),
        (Some("ICMS"), "vICMS" | "vICMSMono") => Some("ICMS_vICMS".to_string()),
        (Some("PIS"), "CST" | "vPIS") => Some(format!("PIS_{tag}")),
        (Some("COFINS"), "CST" | "vCOFINS") => Some(format!("COFINS_{tag}")),
        (Some("IPI"), "vIPI") => Some("IPI_vIPI".to_string()),
        (Some("prod"), "xProd" | "NCM" | "CFOP" | "vProd" | "vDesc") => Some(tag.to_string()),
        _ => None,
    }
}

fn extract_nfe_tag_states(bytes: &[u8]) -> HashMap<(String, String), TagState> {
    let mut states = HashMap::new();
    let mut current_det: Option<String> = None;
    let mut active_group: Option<String> = None;
    let mut active_leaf: Option<String> = None;

    scan_xml_events(bytes, |ev| match ev {
        Event::Start(e) => {
            let tag = local_tag(e.name().into_inner());
            if current_det.is_none() && tag == "det" {
                let n_item = e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.into_inner() == "nItem")
                    .map(|a| a.value.trim().to_string())
                    .unwrap_or_default();
                current_det = Some(n_item);
            } else if let Some(ref det_id) = current_det {
                if matches!(tag, "prod" | "ICMS" | "PIS" | "COFINS" | "IPI") {
                    active_group = Some(tag.to_string());
                } else if let Some(key_name) = map_det_tag_key(active_group.as_deref(), tag) {
                    states
                        .entry((det_id.clone(), key_name.clone()))
                        .or_insert(TagState::PresentEmpty);
                    active_leaf = Some(key_name);
                }
            }
            true
        }
        Event::Empty(e) => {
            let tag = local_tag(e.name().into_inner());
            if let Some(ref det_id) = current_det
                && let Some(key_name) = map_det_tag_key(active_group.as_deref(), tag)
            {
                states
                    .entry((det_id.clone(), key_name))
                    .or_insert(TagState::PresentEmpty);
            }
            true
        }
        Event::Text(e) => {
            if let (Some(det_id), Some(leaf)) = (&current_det, &active_leaf)
                && !e.into_inner().trim().is_empty()
            {
                states.insert((det_id.clone(), leaf.clone()), TagState::ExplicitValue);
            }
            true
        }
        Event::End(e) => {
            let tag = local_tag(e.name().into_inner());
            if tag == "det" {
                current_det = None;
                active_group = None;
                active_leaf = None;
            } else if matches!(tag, "prod" | "ICMS" | "PIS" | "COFINS" | "IPI") {
                active_group = None;
                active_leaf = None;
            } else {
                active_leaf = None;
            }
            true
        }
        _ => true,
    });

    states
}

fn map_cte_tag_key(group: Option<&str>, tag: &str) -> Option<String> {
    match (group, tag) {
        (Some("vPrest" | "total"), "vTPrest") => Some("vTPrest".to_string()),
        (Some("ICMS"), "vBC" | "vBCOutraUF") => Some("ICMS_vBC".to_string()),
        (Some("ICMS"), "pICMS" | "pICMSOutraUF") => Some("ICMS_pICMS".to_string()),
        (Some("ICMS"), "vICMS" | "vICMSOutraUF") => Some("ICMS_vICMS".to_string()),
        _ => None,
    }
}

fn extract_cte_tag_states(bytes: &[u8]) -> HashMap<String, TagState> {
    let mut states = HashMap::new();
    let mut in_inf_cte = false;
    let mut active_group: Option<String> = None;
    let mut active_leaf: Option<String> = None;

    scan_xml_events(bytes, |ev| match ev {
        Event::Start(e) => {
            let tag = local_tag(e.name().into_inner());
            if tag == "infCte" {
                in_inf_cte = true;
            } else if in_inf_cte {
                if matches!(tag, "vPrest" | "total" | "ICMS") {
                    active_group = Some(tag.to_string());
                } else if let Some(key_name) = map_cte_tag_key(active_group.as_deref(), tag) {
                    states
                        .entry(key_name.clone())
                        .or_insert(TagState::PresentEmpty);
                    active_leaf = Some(key_name);
                }
            }
            true
        }
        Event::Empty(e) => {
            let tag = local_tag(e.name().into_inner());
            if in_inf_cte && let Some(key_name) = map_cte_tag_key(active_group.as_deref(), tag) {
                states.entry(key_name).or_insert(TagState::PresentEmpty);
            }
            true
        }
        Event::Text(e) => {
            if let Some(leaf) = &active_leaf
                && !e.into_inner().trim().is_empty()
            {
                states.insert(leaf.clone(), TagState::ExplicitValue);
            }
            true
        }
        Event::End(e) => {
            let tag = local_tag(e.name().into_inner());
            if tag == "infCte" {
                return false;
            } else if matches!(tag, "vPrest" | "total" | "ICMS") {
                active_group = None;
                active_leaf = None;
            } else {
                active_leaf = None;
            }
            true
        }
        _ => true,
    });

    states
}

fn fmt_opt_f64_state(opt: Option<f64>, state: TagState) -> (Option<String>, String, TagState) {
    match opt {
        Some(v) => {
            let s = format!("{v:.2}");
            (Some(s.clone()), s, TagState::ExplicitValue)
        }
        None => {
            let disp = match state {
                TagState::PresentEmpty => "∅ (tag vazia)".to_string(),
                TagState::Absent | TagState::ExplicitValue => "∅".to_string(),
            };
            (None, disp, state)
        }
    }
}

fn fmt_cst_xml_state(code: Option<u8>, state: TagState) -> (Option<String>, String, TagState) {
    match code {
        Some(c) => {
            let raw = format!("{c:02}");
            let disp = if let Some((short, _)) = cst_short_desc_and_keywords(c) {
                format!("{c:02} ({short})")
            } else {
                format!("{c:02}")
            };
            (Some(raw), disp, TagState::ExplicitValue)
        }
        None => {
            let disp = match state {
                TagState::PresentEmpty => "∅ (tag vazia)".to_string(),
                TagState::Absent | TagState::ExplicitValue => "∅".to_string(),
            };
            (None, disp, state)
        }
    }
}

fn append_dv_alerts(out: &mut Vec<String>, cfg: DvConfig, report: &DvReport) {
    if !cfg.any() || !report.has_invalid() {
        return;
    }
    out.push("\n  ⚠️ Digito Verificador (DV) invalido no XML:".to_string());
    if cfg.chaves {
        for s in &report.amostras_chaves {
            out.push(format!("    - chave ({s})"));
        }
    }
    if cfg.cnpjs {
        for s in &report.amostras_cnpjs {
            out.push(format!("    - CNPJ ({s})"));
        }
    }
    if cfg.cpfs {
        for s in &report.amostras_cpfs {
            out.push(format!("    - CPF ({s})"));
        }
    }
}

fn append_full_xml_section(out: &mut Vec<String>, bytes: &[u8]) {
    out.push("\n  --- XML original completo (fonte da verdade) ---".to_string());
    out.push(
        format_xml_indented(&decode_xml_original(bytes))
            .trim_end()
            .to_string(),
    );
}

pub fn auditar_nfe(
    chave: &str,
    entry: &DocEntry,
    row_indices: &[usize],
    ctx: &AuditCtx<'_>,
) -> DocAuditOutcome {
    let err_outcome = |msg: String| DocAuditOutcome {
        key: chave.to_string(),
        divergent: 1,
        divergent_fields: vec!["XML.leitura".to_string()],
        report: Some(msg),
    };

    let bytes = match entry.read_bytes() {
        Ok(b) => b,
        Err(err) => return err_outcome(format!("❌ {chave}: erro ao ler XML ({err})")),
    };
    let label = entry.display_location(true);
    let Some(Information::Nfe(items)) =
        get_xml_serialized_from_bytes(&label, &bytes, ctx.parser_args)
    else {
        return err_outcome(format!("❌ {chave}: XML invalido ou nao e NF-e."));
    };
    if items.is_empty() {
        return err_outcome(format!("❌ {chave}: NF-e sem itens."));
    }

    let csv = ctx.csv;
    let options = ctx.options;
    let only_diff = options.conflitantes || options.primeiro_divergente;
    let (serie, xml_versao) = extract_xml_header_meta(&bytes);
    let first = &items[0];
    let versao = first
        .versao
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&xml_versao);
    let numero = first
        .numero_da_nota
        .map_or_else(String::new, |n| n.to_string());
    let data = first
        .data_emissao
        .map_or_else(String::new, |d| d.format("%Y-%m-%d").to_string());
    let loc =
        entry.display_location(only_diff || options.mostrar_xml || options.mostrar_xml_completo);

    let mut out = vec![
        format!(
            "\n{}\nNFe {chave}\nXML: {loc}\n{}",
            "=".repeat(80),
            "=".repeat(80)
        ),
        format!(
            "Numero: {numero} | Serie: {serie} | Versao: {versao} | Data: {data} | Itens XML: {}",
            items.len()
        ),
    ];

    let Some(c_item) = find_item_column(&csv.headers) else {
        if options.quiet {
            return DocAuditOutcome {
                key: chave.to_string(),
                divergent: 1,
                divergent_fields: vec!["CSV.item_col".to_string()],
                report: Some(format!("❌ NFe {chave}: coluna de item ausente no CSV.")),
            };
        }
        out.push("❌ Coluna de numero do item nao encontrada no CSV.".to_string());
        return DocAuditOutcome {
            key: chave.to_string(),
            divergent: 1,
            divergent_fields: vec!["CSV.item_col".to_string()],
            report: Some(out.join("\n")),
        };
    };

    let c_val_tot = find_col_any(
        &csv.headers,
        &[&["valor total", "soma"], &["valor total da nfe"]],
    );
    let c_val_prop = find_col_any(
        &csv.headers,
        &[
            &["valor da nota proporcional"],
            &["valor total do item"],
            &["valor do item"],
        ],
    );
    let colmap = [
        (
            "descricao",
            find_col_any(
                &csv.headers,
                &[&["descricao da mercadoria"], &["descricao"]],
            ),
        ),
        (
            "ncm",
            find_col_any(&csv.headers, &[&["codigo ncm"], &["ncm"]]),
        ),
        (
            "cfop",
            find_col_any(&csv.headers, &[&["codigo cfop"], &["cfop"]]),
        ),
        ("valor", c_val_prop),
        (
            "desconto",
            find_col_any(
                &csv.headers,
                &[&["valor dos descontos"], &["valor do desconto"]],
            ),
        ),
        (
            "icms_bc",
            find_col_any(
                &csv.headers,
                &[&["icms: base de calculo"], &["base de calculo do icms"]],
            ),
        ),
        (
            "icms_aliq",
            find_col_any(&csv.headers, &[&["icms: aliquota"], &["aliquota de icms"]]),
        ),
        (
            "icms_valor",
            find_col_any(
                &csv.headers,
                &[&["icms: valor do tributo"], &["valor de icms"]],
            ),
        ),
        (
            "cst_pis",
            find_col_any(&csv.headers, &[&["cst pis"], &["cst de pis"]]),
        ),
        (
            "pis_valor",
            find_col_any(
                &csv.headers,
                &[&["pis: valor do tributo"], &["valor de pis"]],
            ),
        ),
        (
            "cst_cofins",
            find_col_any(&csv.headers, &[&["cst cofins"], &["cst de cofins"]]),
        ),
        (
            "cofins_valor",
            find_col_any(
                &csv.headers,
                &[&["cofins: valor do tributo"], &["valor de cofins"]],
            ),
        ),
        (
            "ipi_valor",
            find_col_any(
                &csv.headers,
                &[&["ipi: valor do tributo"], &["valor de ipi"]],
            ),
        ),
    ];

    let mut csv_item: BTreeMap<String, usize> = BTreeMap::new();
    for &r_idx in row_indices {
        let key_item = limpa(csv.rows[r_idx].get(c_item)).to_string();
        csv_item.insert(key_item, r_idx);
    }

    let multi = items.len() > 1;
    let v_nf = first.valor_total_nfe;
    let prop_values = nfe_chunk_proportional_values(&items);
    let tag_states = extract_nfe_tag_states(&bytes);
    let is_entrada = match first.tp_nf.as_deref().map(str::trim) {
        Some("0") => true,
        Some("1") => false,
        _ => first.cfop.is_some_and(|c| matches!(c / 1000, 1..=3)),
    };

    let col_header = |idx: Option<usize>| -> Option<&str> { idx.and_then(|i| csv.headers.get(i)) };

    let mut div = 0usize;
    let mut div_fields: Vec<String> = Vec::new();
    let mut show_total_xml = false;
    let mut divergent_dets: BTreeSet<String> = BTreeSet::new();

    let is_receita_val_tot = c_val_tot
        .and_then(|i| csv.headers.get(i))
        .is_some_and(|h| normalize_label(h).contains("soma"));
    let is_receita_layout = is_receita_val_tot
        || c_val_prop
            .and_then(|i| csv.headers.get(i))
            .is_some_and(|h| normalize_label(h).contains("proporcional"));

    if multi && is_receita_layout {
        if let Some(&r0_idx) = csv_item.get("0") {
            let total_conhecido = v_nf.is_some() || items.iter().any(crate::nfe_item_tem_valor);
            let r0 = &csv.rows[r0_idx];
            let mut item0_buf = Vec::new();
            let mut item0_div = 0usize;
            if let Some(ci) = c_val_tot {
                let expected_tot = v_nf.or_else(|| {
                    total_conhecido.then(|| {
                        items
                            .iter()
                            .zip(&prop_values)
                            .filter(|(it, _)| crate::nfe_item_tem_valor(it))
                            .map(|(_, &v)| v)
                            .sum()
                    })
                });
                let tot_str = expected_tot.map(|v| format!("{v:.2}"));
                let xml_val = match tot_str.as_deref() {
                    Some(s) => XmlFieldVal::exact(s),
                    None => XmlFieldVal {
                        raw: None,
                        disp: "∅",
                        state: TagState::Absent,
                    },
                };
                if emit_line(
                    "valor_total",
                    CompareKind::Num,
                    xml_val,
                    CsvCell {
                        value: Some(limpa(r0.get(ci))),
                        col_name: col_header(Some(ci)),
                    },
                    options,
                    &mut item0_buf,
                ) {
                    item0_div += 1;
                    div_fields.push("NFe.valor_total".to_string());
                }
            }
            if let Some(ci) = c_val_prop {
                let xml_val = if total_conhecido {
                    XmlFieldVal::exact("0.00")
                } else {
                    XmlFieldVal {
                        raw: None,
                        disp: "∅",
                        state: TagState::Absent,
                    }
                };
                if emit_line(
                    "valor_prop",
                    CompareKind::Num,
                    xml_val,
                    CsvCell {
                        value: Some(limpa(r0.get(ci))),
                        col_name: col_header(Some(ci)),
                    },
                    options,
                    &mut item0_buf,
                ) {
                    item0_div += 1;
                    div_fields.push("NFe.valor_prop".to_string());
                }
            }
            div += item0_div;
            if item0_div > 0 {
                show_total_xml = true;
            }
            if !only_diff || item0_div > 0 {
                out.push("\nItem 0 (totalizador)".to_string());
                out.extend(item0_buf);
            }
        } else {
            div += 1;
            div_fields.push("NFe.item0_ausente_csv".to_string());
            out.push("\nItem 0 (totalizador)\n    ⚠️ NAO encontrado no CSV.".to_string());
        }
    }

    struct PendingItemBlock {
        n_str: String,
        header_line: String,
        lines: Vec<String>,
        has_diff: bool,
    }
    let mut item_blocks: Vec<PendingItemBlock> = Vec::with_capacity(items.len());

    for (idx, (it, prop_val)) in items.iter().zip(prop_values.iter()).enumerate() {
        let n_str = it
            .n_item
            .map_or_else(|| (idx + 1).to_string(), |n| n.to_string());
        let mut item_buf = Vec::new();
        let mut item_div = 0usize;

        let Some(&r_idx) = csv_item.get(&n_str) else {
            item_buf.push("    ⚠️ NAO encontrado no CSV.".to_string());
            div += 1;
            div_fields.push("NFe.item_ausente_csv".to_string());
            if only_diff {
                divergent_dets.insert(n_str.clone());
            }
            item_blocks.push(PendingItemBlock {
                n_str: n_str.clone(),
                header_line: format!("\n  Item {n_str}"),
                lines: item_buf,
                has_diff: true,
            });
            continue;
        };

        let r = &csv.rows[r_idx];
        let mut val_div = false;
        if let Some(ci) = c_val_tot {
            let cell = CsvCell {
                value: Some(limpa(r.get(ci))),
                col_name: col_header(Some(ci)),
            };
            let d_tot = if multi && is_receita_val_tot {
                let total_conhecido = v_nf.is_some() || items.iter().any(crate::nfe_item_tem_valor);
                if total_conhecido {
                    emit_line(
                        "valor_total",
                        CompareKind::Num,
                        XmlFieldVal::exact("0.00"),
                        cell,
                        options,
                        &mut item_buf,
                    )
                } else {
                    emit_line(
                        "valor_total",
                        CompareKind::Num,
                        XmlFieldVal {
                            raw: None,
                            disp: "∅",
                            state: TagState::Absent,
                        },
                        cell,
                        options,
                        &mut item_buf,
                    )
                }
            } else if let Some(vnf_val) = v_nf {
                let vnf_str = format!("{vnf_val:.2}");
                emit_line(
                    "valor_total",
                    CompareKind::Num,
                    XmlFieldVal::exact(&vnf_str),
                    cell,
                    options,
                    &mut item_buf,
                )
            } else if !multi && is_receita_val_tot {
                let tem = crate::nfe_item_tem_valor(it);
                let s = format!("{prop_val:.2}");
                let xml_val = if tem {
                    XmlFieldVal::exact(&s)
                } else {
                    XmlFieldVal {
                        raw: None,
                        disp: "∅",
                        state: TagState::Absent,
                    }
                };
                emit_line(
                    "valor_total",
                    CompareKind::Num,
                    xml_val,
                    cell,
                    options,
                    &mut item_buf,
                )
            } else {
                false
            };
            if d_tot {
                item_div += 1;
                div_fields.push("NFe.valor_total".to_string());
                val_div = true;
            }
        }
        for (rot, col_idx_opt) in colmap {
            let csv_cell = CsvCell {
                value: col_idx_opt.map(|ci| limpa(r.get(ci))),
                col_name: col_header(col_idx_opt),
            };
            let st_for = |tag: &str| {
                tag_states
                    .get(&(n_str.clone(), tag.to_string()))
                    .copied()
                    .unwrap_or(TagState::Absent)
            };
            let d_field = match rot {
                "descricao" => {
                    let raw = it.descricao.as_deref();
                    let disp = raw.filter(|s| !s.is_empty()).unwrap_or("∅");
                    emit_line(
                        rot,
                        CompareKind::Exact,
                        XmlFieldVal::from_opt(raw, disp),
                        csv_cell,
                        options,
                        &mut item_buf,
                    )
                }
                "ncm" => {
                    let digits = it
                        .ncm
                        .as_deref()
                        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
                        .filter(|s| !s.is_empty());
                    let disp = digits.as_deref().unwrap_or("∅");
                    emit_line(
                        rot,
                        CompareKind::Digits,
                        XmlFieldVal::from_opt(digits.as_deref(), disp),
                        csv_cell,
                        options,
                        &mut item_buf,
                    )
                }
                "cfop" => {
                    let s = it.cfop.map(|c| c.to_string());
                    let disp = s.as_deref().unwrap_or("∅");
                    emit_line(
                        rot,
                        CompareKind::Digits,
                        XmlFieldVal::from_opt(s.as_deref(), disp),
                        csv_cell,
                        options,
                        &mut item_buf,
                    )
                }

                "valor" => {
                    let tem =
                        crate::nfe_item_tem_valor(it) || (!multi && it.valor_total_nfe.is_some());
                    let s = format!("{prop_val:.2}");
                    let xml_val = if tem {
                        XmlFieldVal::exact(&s)
                    } else {
                        XmlFieldVal {
                            raw: None,
                            disp: "∅",
                            state: TagState::Absent,
                        }
                    };
                    emit_line(
                        rot,
                        CompareKind::Num,
                        xml_val,
                        csv_cell,
                        options,
                        &mut item_buf,
                    )
                }
                _ => {
                    let (kind, raw, disp, state) = match rot {
                        "desconto" => {
                            let (r, d, s) = fmt_opt_f64_state(it.v_desc, st_for("vDesc"));
                            (CompareKind::Num, r, d, s)
                        }
                        "icms_bc" => {
                            let (r, d, s) = fmt_opt_f64_state(it.v_bc_icms, st_for("ICMS_vBC"));
                            (CompareKind::Num, r, d, s)
                        }
                        "icms_aliq" => {
                            let (r, d, s) = fmt_opt_f64_state(it.aliq_icms, st_for("ICMS_pICMS"));
                            (CompareKind::Aliq, r, d, s)
                        }
                        "icms_valor" => {
                            let (r, d, s) = fmt_opt_f64_state(it.v_icms, st_for("ICMS_vICMS"));
                            (CompareKind::Num, r, d, s)
                        }
                        "cst_pis" => {
                            let (r, d, s) = fmt_cst_xml_state(it.cst_pis, st_for("PIS_CST"));
                            (CompareKind::Cst { is_entrada }, r, d, s)
                        }
                        "pis_valor" => {
                            let (r, d, s) = fmt_opt_f64_state(it.v_pis, st_for("PIS_vPIS"));
                            (CompareKind::Num, r, d, s)
                        }
                        "cst_cofins" => {
                            let (r, d, s) = fmt_cst_xml_state(it.cst_cofins, st_for("COFINS_CST"));
                            (CompareKind::Cst { is_entrada }, r, d, s)
                        }
                        "cofins_valor" => {
                            let (r, d, s) =
                                fmt_opt_f64_state(it.v_cofins, st_for("COFINS_vCOFINS"));
                            (CompareKind::Num, r, d, s)
                        }
                        "ipi_valor" => {
                            let (r, d, s) = fmt_opt_f64_state(it.v_ipi, st_for("IPI_vIPI"));
                            (CompareKind::Num, r, d, s)
                        }
                        _ => (CompareKind::Exact, None, "∅".to_string(), TagState::Absent),
                    };
                    emit_line(
                        rot,
                        kind,
                        XmlFieldVal {
                            raw: raw.as_deref(),
                            disp: &disp,
                            state,
                        },
                        csv_cell,
                        options,
                        &mut item_buf,
                    )
                }
            };
            if d_field {
                item_div += 1;
                div_fields.push(format!("NFe.{rot}"));
                if rot == "valor" {
                    val_div = true;
                }
            }
        }

        if val_div {
            show_total_xml = true;
        }
        div += item_div;
        if (only_diff || options.mostrar_xml) && item_div > 0 {
            divergent_dets.insert(n_str.clone());
        }
        item_blocks.push(PendingItemBlock {
            n_str: n_str.clone(),
            header_line: format!("\n  Item {n_str}"),
            lines: item_buf,
            has_diff: item_div > 0,
        });
    }

    if options.quiet {
        return DocAuditOutcome {
            key: chave.to_string(),
            divergent: usize::from(div > 0),
            divergent_fields: div_fields,
            report: (div > 0).then(|| format!("❌ NFe {chave}: {div} divergencia(s)")),
        };
    }

    let want_all_dets = options.mostrar_xml && !only_diff;
    let want_total_block = options.mostrar_xml || (only_diff && show_total_xml);
    let need_blocks = !options.mostrar_xml_completo
        && ((only_diff && (!divergent_dets.is_empty() || show_total_xml)) || options.mostrar_xml);
    let pretty_blocks = need_blocks.then(|| {
        extract_nfe_pretty_blocks(&bytes, &divergent_dets, want_all_dets, want_total_block)
    });

    for block in item_blocks {
        if !only_diff || block.has_diff {
            out.push(block.header_line);
            out.extend(block.lines);
            let show_det_xml = !options.mostrar_xml_completo
                && ((only_diff && block.has_diff) || options.mostrar_xml);
            if show_det_xml
                && let Some(ref pb) = pretty_blocks
                && let Some(xml_txt) = pb.get(&format!("det:{}", block.n_str))
            {
                out.push("    --- Tags XML do item (fonte da verdade) ---".to_string());
                for ln in xml_txt.lines() {
                    out.push(format!("    {ln}"));
                }
            }
        }
    }

    let mut nums_xml: BTreeSet<String> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            it.n_item
                .map_or_else(|| (i + 1).to_string(), |n| n.to_string())
        })
        .collect();
    if is_receita_layout && multi {
        nums_xml.insert("0".to_string());
    }
    let desc_col = colmap[0].1;
    for (n, &r_idx) in &csv_item {
        if !nums_xml.contains(n) {
            let desc = desc_col.map_or("", |ci| limpa(csv.rows[r_idx].get(ci)));
            out.push(format!("\n  📋 So no CSV — Item {n}: {desc}"));
            if only_diff {
                div += 1;
                div_fields.push("NFe.item_extra_csv".to_string());
            }
        }
    }

    if !options.mostrar_xml_completo
        && want_total_block
        && (!only_diff || div > 0)
        && let Some(ref pb) = pretty_blocks
        && let Some(total_txt) = pb.get("total")
    {
        out.push("\n  --- Tags XML de <total> / <ide/tpNF> ---".to_string());
        if let Some(tp_txt) = pb.get("tpNF") {
            out.push(format!("  {tp_txt}"));
        }
        for ln in total_txt.lines() {
            out.push(format!("  {ln}"));
        }
    }

    if options.mostrar_xml_completo && (!only_diff || div > 0) {
        append_full_xml_section(&mut out, &bytes);
    }

    let mut dv_rep = DvReport::default();
    dv_rep.check_nfe_doc(first, ctx.dv_config, 20);
    append_dv_alerts(&mut out, ctx.dv_config, &dv_rep);

    let res_msg = if div == 0 {
        "✅ sem divergencias".to_string()
    } else {
        format!("❌ {div} divergencia(s)")
    };
    out.push(format!("\n  Resultado: {res_msg}"));

    DocAuditOutcome {
        key: chave.to_string(),
        divergent: usize::from(div > 0),
        divergent_fields: div_fields,
        report: (!only_diff || div > 0).then(|| out.join("\n")),
    }
}

struct CteFieldSpec<'a> {
    rot: &'a str,
    kind: CompareKind,
    raw: Option<&'a str>,
    disp: &'a str,
    state: TagState,
    cols: &'a [&'a [&'a str]],
    block: &'static str,
}

pub fn auditar_cte(
    chave: &str,
    entry: &DocEntry,
    row_indices: &[usize],
    grafo: Option<&CteAuditGraph>,
    ctx: &AuditCtx<'_>,
) -> DocAuditOutcome {
    let err_outcome = |msg: String| DocAuditOutcome {
        key: chave.to_string(),
        divergent: 1,
        divergent_fields: vec!["XML.leitura".to_string()],
        report: Some(msg),
    };

    let bytes = match entry.read_bytes() {
        Ok(b) => b,
        Err(err) => return err_outcome(format!("❌ {chave}: erro ao ler XML ({err})")),
    };
    let label = entry.display_location(true);
    let Some(Information::Cte(info)) =
        get_xml_serialized_from_bytes(&label, &bytes, ctx.parser_args)
    else {
        return err_outcome(format!("❌ {chave}: XML invalido ou nao e CT-e."));
    };

    let csv = ctx.csv;
    let options = ctx.options;
    let only_diff = options.conflitantes || options.primeiro_divergente;
    let (serie, xml_versao) = extract_xml_header_meta(&bytes);
    let versao = info
        .versao
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&xml_versao);
    let numero_s = info.numero_da_nota.map(|n| n.to_string());
    let data_s = info.data_emissao.map(|d| d.format("%Y-%m-%d").to_string());
    let loc =
        entry.display_location(only_diff || options.mostrar_xml || options.mostrar_xml_completo);

    let direct_nfes: BTreeSet<String> = info
        .get_correlated_nfes()
        .into_iter()
        .map(|k| normalize_key(&k))
        .filter(|k| valid_key(k))
        .collect();
    let direct_ctes: BTreeSet<String> = info
        .get_same_model_cte_refs()
        .into_iter()
        .map(|k| normalize_key(&k))
        .filter(|k| valid_key(k) && k != chave)
        .collect();
    let g_entry = grafo.and_then(|g| g.get(chave));
    let g_info = g_entry.map_or_else(String::new, |g| {
        format!(
            " | Grafo DSU: {} NFes + {} CTes",
            g.expected_nfes.len(),
            g.expected_ctes.len()
        )
    });

    let mut out = vec![
        format!(
            "\n{}\nCTe {chave}\nXML: {loc}\n{}",
            "=".repeat(80),
            "=".repeat(80)
        ),
        format!(
            "Numero: {} | Serie: {serie} | Versao: {versao} | Data: {} | {}/{} → {}/{} | Diretas XML: {} NFes, {} CTes{g_info}",
            numero_s.as_deref().unwrap_or(""),
            data_s.as_deref().unwrap_or(""),
            info.mun_inicio.as_deref().unwrap_or(""),
            info.uf_inicio.as_deref().unwrap_or(""),
            info.mun_termino.as_deref().unwrap_or(""),
            info.uf_termino.as_deref().unwrap_or(""),
            direct_nfes.len(),
            direct_ctes.len(),
        ),
    ];

    if row_indices.is_empty() {
        if options.quiet {
            return DocAuditOutcome {
                key: chave.to_string(),
                divergent: 1,
                divergent_fields: vec!["CSV.chave_ausente".to_string()],
                report: Some(format!("❌ CTe {chave}: chave nao encontrada no CSV.")),
            };
        }
        out.push("⚠️ Chave nao encontrada no CSV.".to_string());
        if options.mostrar_xml_completo {
            append_full_xml_section(&mut out, &bytes);
        }
        return DocAuditOutcome {
            key: chave.to_string(),
            divergent: 1,
            divergent_fields: vec!["CSV.chave_ausente".to_string()],
            report: Some(out.join("\n")),
        };
    }
    if row_indices.len() > 1 && !only_diff {
        out.push(format!(
            "ℹ️ {} linhas no CSV para esta chave; usando a primeira.",
            row_indices.len()
        ));
    }

    let row = &csv.rows[row_indices[0]];
    let mut div = 0usize;
    let mut div_fields: Vec<String> = Vec::new();
    let mut bad_blocks: BTreeSet<&'static str> = BTreeSet::new();

    let cte_states = extract_cte_tag_states(&bytes);
    let st_cte = |k: &str| cte_states.get(k).copied().unwrap_or(TagState::Absent);

    let emit_doc = info
        .emitente_cnpj
        .as_deref()
        .or(info.emitente_cpf.as_deref());
    let dest_doc = info
        .destinatario_cnpj
        .as_deref()
        .or(info.destinatario_cpf.as_deref());
    let cfop_s = info.cfop.map(|c| c.to_string());
    let (vtot_raw, vtot_disp, vtot_st) = fmt_opt_f64_state(info.valor_total, st_cte("vTPrest"));
    let (bc_raw, bc_disp, bc_st) = fmt_opt_f64_state(info.v_bc_icms, st_cte("ICMS_vBC"));
    let (aliq_raw, aliq_disp, aliq_st) = fmt_opt_f64_state(info.aliq_icms, st_cte("ICMS_pICMS"));
    let (vicms_raw, vicms_disp, vicms_st) = fmt_opt_f64_state(info.v_icms, st_cte("ICMS_vICMS"));

    let fields = [
        CteFieldSpec {
            rot: "numero",
            kind: CompareKind::Digits,
            raw: numero_s.as_deref(),
            disp: numero_s.as_deref().unwrap_or("∅"),
            state: if numero_s.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[
                &["numero da nota"],
                &["nº do documento fiscal"],
                &["n do documento fiscal"],
            ],
            block: "ide",
        },
        CteFieldSpec {
            rot: "data",
            kind: CompareKind::Date,
            raw: data_s.as_deref(),
            disp: data_s.as_deref().unwrap_or("∅"),
            state: if data_s.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["dia da emissao"], &["data de emissao"]],
            block: "ide",
        },
        CteFieldSpec {
            rot: "emit_cnpj",
            kind: CompareKind::Doc,
            raw: emit_doc,
            disp: emit_doc.unwrap_or("∅"),
            state: if emit_doc.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["cnpj do contribuinte"], &["cnpj do emitente"]],
            block: "emit",
        },
        CteFieldSpec {
            rot: "dest_cnpj",
            kind: CompareKind::Doc,
            raw: dest_doc,
            disp: dest_doc.unwrap_or("∅"),
            state: if dest_doc.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["destinatario do ct-e: cnpj"], &["cnpj do destinatario"]],
            block: "dest",
        },
        CteFieldSpec {
            rot: "uf_ini",
            kind: CompareKind::Text,
            raw: info.uf_inicio.as_deref(),
            disp: info.uf_inicio.as_deref().unwrap_or("∅"),
            state: if info.uf_inicio.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["uf do inicio"], &["uf de inicio"]],
            block: "ide",
        },
        CteFieldSpec {
            rot: "mun_ini",
            kind: CompareKind::Text,
            raw: info.mun_inicio.as_deref(),
            disp: info.mun_inicio.as_deref().unwrap_or("∅"),
            state: if info.mun_inicio.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["municipio do inicio"], &["municipio de inicio"]],
            block: "ide",
        },
        CteFieldSpec {
            rot: "uf_fim",
            kind: CompareKind::Text,
            raw: info.uf_termino.as_deref(),
            disp: info.uf_termino.as_deref().unwrap_or("∅"),
            state: if info.uf_termino.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["uf do termino"], &["uf de termino"]],
            block: "ide",
        },
        CteFieldSpec {
            rot: "mun_fim",
            kind: CompareKind::Text,
            raw: info.mun_termino.as_deref(),
            disp: info.mun_termino.as_deref().unwrap_or("∅"),
            state: if info.mun_termino.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["municipio do termino"], &["municipio de termino"]],
            block: "ide",
        },
        CteFieldSpec {
            rot: "cfop",
            kind: CompareKind::Digits,
            raw: cfop_s.as_deref(),
            disp: cfop_s.as_deref().unwrap_or("∅"),
            state: if cfop_s.is_some() {
                TagState::ExplicitValue
            } else {
                TagState::Absent
            },
            cols: &[&["codigo cfop"], &["cfop"]],
            block: "ide",
        },
        CteFieldSpec {
            rot: "valor_total",
            kind: CompareKind::Num,
            raw: vtot_raw.as_deref(),
            disp: &vtot_disp,
            state: vtot_st,
            cols: &[&["valor total"]],
            block: "vPrest",
        },
        CteFieldSpec {
            rot: "icms_bc",
            kind: CompareKind::Num,
            raw: bc_raw.as_deref(),
            disp: &bc_disp,
            state: bc_st,
            cols: &[&["icms: base de calculo"], &["base de calculo do icms"]],
            block: "imp",
        },
        CteFieldSpec {
            rot: "icms_aliq",
            kind: CompareKind::Aliq,
            raw: aliq_raw.as_deref(),
            disp: &aliq_disp,
            state: aliq_st,
            cols: &[&["icms: aliquota"], &["aliquota de icms"]],
            block: "imp",
        },
        CteFieldSpec {
            rot: "icms_valor",
            kind: CompareKind::Num,
            raw: vicms_raw.as_deref(),
            disp: &vicms_disp,
            state: vicms_st,
            cols: &[&["icms: valor do tributo"], &["valor de icms"]],
            block: "imp",
        },
    ];

    for f in fields {
        let col_idx = find_col_any(&csv.headers, f.cols);
        let d_f = emit_line(
            f.rot,
            f.kind,
            XmlFieldVal {
                raw: f.raw,
                disp: f.disp,
                state: f.state,
            },
            CsvCell {
                value: col_idx.map(|ci| limpa(row.get(ci))),
                col_name: col_idx.and_then(|ci| csv.headers.get(ci)),
            },
            options,
            &mut out,
        );
        if d_f {
            div += 1;
            div_fields.push(format!("CTe.{}", f.rot));
            bad_blocks.insert(f.block);
        }
    }

    let col_chave = find_key_column(&csv.headers);
    let csv_chave = col_chave.map(|ci| normalize_key(limpa_chave(row.get(ci))));
    let xml_key = info
        .cte
        .as_deref()
        .map(normalize_key)
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| chave.to_string());
    if emit_line(
        "chave_nfe",
        CompareKind::Exact,
        XmlFieldVal::exact(&xml_key),
        CsvCell {
            value: csv_chave.as_deref(),
            col_name: col_chave.and_then(|ci| csv.headers.get(ci)),
        },
        options,
        &mut out,
    ) {
        div += 1;
        div_fields.push("CTe.chave_nfe".to_string());
    }

    let col_ref = find_col_any(
        &csv.headers,
        &[
            &["inf. nfe", "chave de acesso"],
            &["informacoes de nfes relacionados"],
        ],
    );
    if let Some(ci) = col_ref {
        let raw_ref = limpa(row.get(ci));
        let nfe_exp = g_entry.map_or(&direct_nfes, |g| &g.expected_nfes);
        let cte_exp = g_entry.map_or(&direct_ctes, |g| &g.expected_ctes);
        let full_exp: BTreeSet<String> = nfe_exp.union(cte_exp).cloned().collect();

        if raw_ref == "*DIVERSOS*" {
            let ok = nfe_exp.len() >= 2;
            if !only_diff || !ok {
                out.push(format!(
                    "    {:<12}: CSV=*DIVERSOS* | Grafo/XML={} NFes {}",
                    "chaves_acesso",
                    nfe_exp.len(),
                    if ok { "✅" } else { "❌ DIVERGENTE" }
                ));
            }
            if !ok {
                div += 1;
                div_fields.push("CTe.chaves_acesso".to_string());
                bad_blocks.insert("infCTeNorm");
            }
        } else {
            let csv_set: BTreeSet<String> = raw_ref
                .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
                .map(normalize_key)
                .filter(|k| !k.is_empty())
                .collect();

            let (ok, alvo): (bool, &BTreeSet<String>) = if g_entry.is_some() {
                let matches_full = csv_set == full_exp;
                let matches_nfe = csv_set == *nfe_exp;
                (
                    matches_full || matches_nfe,
                    if matches_nfe { nfe_exp } else { &full_exp },
                )
            } else {
                let ok =
                    csv_set == direct_nfes || csv_set == full_exp || full_exp.is_subset(&csv_set);
                (ok, &full_exp)
            };

            if ok {
                if !only_diff {
                    out.push(format!(
                        "    {:<12}: CSV={} chaves | Grafo/XML={} NFes + {} CTes ✅",
                        "chaves_acesso",
                        csv_set.len(),
                        nfe_exp.len(),
                        cte_exp.len()
                    ));
                }
            } else {
                let origins = extract_cte_ref_origins(&bytes, &xml_key);
                out.push(format!(
                    "    {:<12}: CSV={} chaves | Esperado={} chaves ❌ DIVERGENTE",
                    "chaves_acesso",
                    csv_set.len(),
                    alvo.len()
                ));
                if let Some(h) = csv.headers.get(ci) {
                    out.push(format!("                  ↳ coluna CSV: {h}"));
                }
                for k in alvo.symmetric_difference(&csv_set) {
                    let lado = if alvo.contains(k) {
                        "so XML/Grafo"
                    } else {
                        "so CSV"
                    };
                    let tag = origins
                        .get(k)
                        .map(String::as_str)
                        .unwrap_or_else(|| if alvo.contains(k) { "grafo DSU" } else { "—" });
                    let model = doc_kind_from_key(k).map_or_else(
                        || {
                            crate::ModeloDoc::from_chave(k)
                                .map_or_else(|| "?".to_string(), |m| m.to_string())
                        },
                        |dk| dk.as_upper_str().to_string(),
                    );
                    out.push(format!(
                        "        {lado}: {k} (modelo {model}, origem: {tag})"
                    ));
                }
                div += 1;
                div_fields.push("CTe.chaves_acesso".to_string());
                bad_blocks.insert("infCTeNorm");
            }
        }
    }

    if options.quiet {
        return DocAuditOutcome {
            key: chave.to_string(),
            divergent: usize::from(div > 0),
            divergent_fields: div_fields,
            report: (div > 0).then(|| format!("❌ CTe {chave}: {div} divergencia(s)")),
        };
    }

    if !options.mostrar_xml_completo && (!only_diff || div > 0) {
        let wanted_blocks: BTreeSet<&'static str> = if options.mostrar_xml {
            ["ide", "emit", "dest", "vPrest", "imp", "infCTeNorm"]
                .into_iter()
                .collect()
        } else if only_diff && div > 0 {
            bad_blocks
        } else {
            BTreeSet::new()
        };

        if !wanted_blocks.is_empty() {
            let blocks = extract_cte_pretty_blocks(&bytes, &wanted_blocks);
            for bname in ["ide", "emit", "dest", "vPrest", "imp", "infCTeNorm"] {
                if wanted_blocks.contains(bname)
                    && let Some(xml_txt) = blocks.get(bname)
                {
                    out.push(format!(
                        "\n  --- Tags XML de <{bname}> (fonte da verdade) ---"
                    ));
                    for ln in xml_txt.lines() {
                        out.push(format!("  {ln}"));
                    }
                }
            }
        }
    }

    if options.mostrar_xml_completo && (!only_diff || div > 0) {
        append_full_xml_section(&mut out, &bytes);
    }

    let mut dv_rep = DvReport::default();
    dv_rep.check_cte(&info, ctx.dv_config, 20);
    append_dv_alerts(&mut out, ctx.dv_config, &dv_rep);

    let res_msg = if div == 0 {
        "✅ sem divergencias".to_string()
    } else {
        format!("❌ {div} divergencia(s)")
    };
    out.push(format!("\n  Resultado: {res_msg}"));

    DocAuditOutcome {
        key: chave.to_string(),
        divergent: usize::from(div > 0),
        divergent_fields: div_fields,
        report: (!only_diff || div > 0).then(|| out.join("\n")),
    }
}

pub fn auditar_cancelado(
    chave: &str,
    docs: &[DocEntry],
    row_indices: &[usize],
    ctx: &AuditCtx<'_>,
) -> DocAuditOutcome {
    let first = &docs[0];
    let options = ctx.options;
    let only_diff = options.conflitantes || options.primeiro_divergente;
    let loc =
        first.display_location(only_diff || options.mostrar_xml || options.mostrar_xml_completo);
    let col = find_col_any(&ctx.csv.headers, &[&["cancelada"], &["cancelado"]]);
    let val = if let (Some(&r_idx), Some(ci)) = (row_indices.first(), col) {
        limpa(ctx.csv.rows[r_idx].get(ci))
    } else {
        ""
    };
    let val_disp = if val.is_empty() { "∅" } else { val };
    let ok = matches!(normalize_label(val).as_str(), "sim" | "s" | "true");

    if options.quiet {
        return DocAuditOutcome {
            key: chave.to_string(),
            divergent: usize::from(!ok),
            divergent_fields: if ok {
                Vec::new()
            } else {
                vec!["Cancelada".to_string()]
            },
            report: (!ok).then(|| {
                format!(
                    "❌ {} {chave}: cancelamento inconsistente (CSV={val_disp})",
                    first.kind.as_upper_str()
                )
            }),
        };
    }

    if only_diff && ok {
        return DocAuditOutcome {
            key: chave.to_string(),
            divergent: 0,
            divergent_fields: Vec::new(),
            report: None,
        };
    }

    let mut out = vec![
        format!(
            "\n{}\n{} {chave}\nXML: {loc}\n{}",
            "=".repeat(80),
            first.kind.as_upper_str(),
            "=".repeat(80)
        ),
        format!(
            "  So existe XML de cancelamento/evento ({} arq.). CSV 'Cancelada' = {val_disp} {}",
            docs.len(),
            if ok {
                "✅ consistente"
            } else {
                "❌ INCONSISTENTE"
            }
        ),
    ];

    if (options.mostrar_xml || options.mostrar_xml_completo || (only_diff && !ok))
        && let Ok(bytes) = first.read_bytes()
    {
        append_full_xml_section(&mut out, &bytes);
    }

    DocAuditOutcome {
        key: chave.to_string(),
        divergent: usize::from(!ok),
        divergent_fields: if ok {
            Vec::new()
        } else {
            vec!["Cancelada".to_string()]
        },
        report: Some(out.join("\n")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_cst_accepts_rfb_descriptions_official_and_numeric() {
        let opts = AuditOptions::default();
        assert_eq!(
            compare_value(CompareKind::Cst { is_entrada: true }, "7", "ISENTA", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(
                CompareKind::Cst { is_entrada: false },
                "4",
                "TRIBUTADO MONOFASICO",
                &opts
            ),
            Verdict::Match
        );
        assert_eq!(
            compare_value(
                CompareKind::Cst { is_entrada: true },
                "50",
                "CREDITO/TRIB (MI)",
                &opts
            ),
            Verdict::Match
        );
        assert_eq!(
            compare_value(
                CompareKind::Cst { is_entrada: false },
                "1",
                "01 - Operacao Tributavel",
                &opts
            ),
            Verdict::Match
        );
        assert_eq!(
            compare_value(
                CompareKind::Cst { is_entrada: false },
                "7",
                "TRIBUTADO AD VALOREM",
                &opts
            ),
            Verdict::Divergent
        );
    }

    #[test]
    fn compare_exact_handles_collapse_and_strict_spaces() {
        let def = AuditOptions::default();
        assert_eq!(
            compare_value(CompareKind::Exact, "A   B", "A B", &def),
            Verdict::MatchCollapsedSpaces
        );

        let col = AuditOptions {
            collapse_spaces: true,
            ..AuditOptions::default()
        };
        assert_eq!(
            compare_value(CompareKind::Exact, "A   B", "A B", &col),
            Verdict::Match
        );

        let strict = AuditOptions {
            strict_spaces: true,
            ..AuditOptions::default()
        };
        assert_eq!(
            compare_value(CompareKind::Exact, "A   B", "A B", &strict),
            Verdict::Divergent
        );
    }

    #[test]
    fn compare_aliq_accepts_percentage_and_decimal_fraction() {
        let opts = AuditOptions::default();
        assert_eq!(
            compare_value(CompareKind::Aliq, "18.00", "0.1800", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Aliq, "18.00", "18.00", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Aliq, "18.00", "0.1200", &opts),
            Verdict::Divergent
        );
    }

    #[test]
    fn header_meta_and_original_xml_decode_work() {
        let xml = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><nfeProc versao=\"4.00\"><NFe><infNFe versao=\"4.00\"><ide><serie>2</serie></ide></infNFe></NFe></nfeProc>";
        let (serie, versao) = extract_xml_header_meta(xml);
        assert_eq!(serie, "2");
        assert_eq!(versao, "4.00");
        assert!(decode_xml_original(xml).contains("<nfeProc versao=\"4.00\">"));
    }

    #[test]
    fn pretty_xml_blocks_strips_namespaces_and_indents_cleanly() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc xmlns="http://www.portalfiscal.inf.br/nfe">
  <NFe>
    <infNFe Id="NFe35240600000000000100550010000000011000000011" versao="4.00">
      <ide><tpNF>1</tpNF></ide>
      <det nItem="1"><prod><vProd>33.64</vProd></prod></det>
      <total><ICMSTot><vNF>33.64</vNF></ICMSTot></total>
    </infNFe>
  </NFe>
</nfeProc>"#;

        let dets = BTreeSet::from(["1".to_string()]);
        let blocks = extract_nfe_pretty_blocks(xml, &dets, false, true);
        assert_eq!(
            blocks.get("tpNF").map(String::as_str),
            Some("<tpNF>1</tpNF>")
        );

        let indented = format_xml_indented(std::str::from_utf8(xml).unwrap());
        assert!(indented.contains("\n<nfeProc "));
        assert!(indented.contains("\n  <NFe>\n    <infNFe "));
        assert!(indented.contains("\n          <vProd>33.64</vProd>"));

        let xml_ent = br#"<nfeProc><NFe><infNFe><det nItem="1"><prod><xProd>A &amp; B</xProd></prod></det></infNFe></NFe></nfeProc>"#;
        let blocks_ent = extract_nfe_pretty_blocks(xml_ent, &dets, false, false);
        assert!(
            blocks_ent
                .get("det:1")
                .unwrap()
                .contains("<xProd>A &amp; B</xProd>")
        );
        let indented_ent = format_xml_indented(std::str::from_utf8(xml_ent).unwrap());
        assert!(indented_ent.contains("<xProd>A &amp; B</xProd>"));
        let det1 = blocks.get("det:1").expect("det 1 extraido");
        assert!(det1.contains("<det nItem=\"1\">"));
        assert!(det1.contains("    <vProd>33.64</vProd>"));
        assert!(blocks.get("total").unwrap().contains("<vNF>33.64</vNF>"));
    }

    #[test]
    fn mandamento_02_distingue_ausente_zero_real_e_tag_vazia() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc><NFe><infNFe Id="NFe35260111111111000191550010000000011000000011" versao="4.00">
  <det nItem="1">
    <prod><xProd>PRODUTO</xProd><vProd>100.00</vProd><vDesc>0.00</vDesc></prod>
    <imposto><ICMS><ICMS00><vBC/><vICMS>0.00</vICMS></ICMS00></ICMS></imposto>
  </det>
</infNFe></NFe></nfeProc>"#;

        let states = extract_nfe_tag_states(xml);
        assert_eq!(
            states.get(&("1".into(), "vDesc".into())),
            Some(&TagState::ExplicitValue)
        );
        assert_eq!(
            states.get(&("1".into(), "ICMS_vBC".into())),
            Some(&TagState::PresentEmpty)
        );
        assert_eq!(states.get(&("1".into(), "IPI_vIPI".into())), None);

        let (_, disp_empty, st_empty) = fmt_opt_f64_state(None, TagState::PresentEmpty);
        assert_eq!(disp_empty, "∅ (tag vazia)");
        assert_eq!(st_empty, TagState::PresentEmpty);

        let (_, disp_absent, st_absent) = fmt_opt_f64_state(None, TagState::Absent);
        assert_eq!(disp_absent, "∅");
        assert_eq!(st_absent, TagState::Absent);

        let (_, disp_zero, st_zero) = fmt_opt_f64_state(Some(0.0), TagState::ExplicitValue);
        assert_eq!(disp_zero, "0.00");
        assert_eq!(st_zero, TagState::ExplicitValue);

        let opts = AuditOptions::default();
        assert_eq!(
            compare_value(CompareKind::Num, "0.00", "", &opts),
            Verdict::Divergent
        );
        assert_eq!(
            compare_value(CompareKind::Num, "", "", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Num, "", "0.00", &opts),
            Verdict::Divergent
        );
        assert_eq!(
            compare_value(CompareKind::Num, "0", "0.00", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Num, "0.0", "0.00", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Num, "0.00", "   ", &opts),
            Verdict::Divergent
        );
    }
}

#[cfg(test)]
mod tests_mandamento_02_extremos {
    use super::*;

    #[test]
    fn digits_e_doc_ausente_nao_aceita_zeros_fabricados() {
        let opts = AuditOptions::default();
        assert_eq!(
            compare_value(CompareKind::Digits, "", "00000000", &opts),
            Verdict::Divergent
        );
        assert_eq!(
            compare_value(CompareKind::Digits, "", "", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Digits, "0012", "12", &opts),
            Verdict::Match
        );
        assert_eq!(
            compare_value(CompareKind::Digits, "0", "", &opts),
            Verdict::Divergent
        );
        assert_eq!(
            compare_value(CompareKind::Doc, "", "00000000000000", &opts),
            Verdict::Divergent
        );
        assert_eq!(
            compare_value(
                CompareKind::Doc,
                "11.111.111/0001-91",
                "11111111000191",
                &opts
            ),
            Verdict::Match
        );
    }

    #[test]
    fn blocos_self_closed_sao_capturados() {
        let xml = br#"<nfeProc><NFe><infNFe><det nItem="1"/><total/></infNFe></NFe></nfeProc>"#;
        let dets = BTreeSet::from(["1".to_string()]);
        let blocks = extract_nfe_pretty_blocks(xml, &dets, false, true);
        assert!(blocks.get("det:1").unwrap().contains("nItem=\"1\""));
        assert!(blocks.get("total").unwrap().contains("<total"));
    }
}
