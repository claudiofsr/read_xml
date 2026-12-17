//! # Módulo de Geração de Planilhas Excel
//!
//! Exporta coleções de structs genéricas para XLSX conforme a estratégia de memória.
//! O ajuste de largura de colunas é delegado ao módulo reutilizável [`auto_fit`],
//! e o bloqueio de transbordamento visual em passagem única ao [`overflow_guard`].
use crate::{
    ExcelFormatter, ExcelMemoryMode, FONT_SIZE, FORMAT_RULES, HEADER_FONT_SIZE, REGEX_COLUMN_SET,
    XmlParserError, XmlParserResult,
};
use rayon::prelude::*;
use rust_xlsxwriter::{DocProperties, Table, TableStyle, Workbook, Worksheet};
use serde::{Deserialize, Serialize};
use serde_aux::prelude::serde_introspect;
use std::path::Path;

use super::auto_fit::{ColumnFormat, auto_fit};
use super::overflow_guard::SheetGuard;

const MAX_NUMBER_OF_ROWS: usize = 1_000_000;

/// Extensão para obter os metadados de serialização de cabeçalhos das estruturas.
pub trait InfoExtension {
    fn get_headers<'de>() -> &'static [&'static str]
    where
        Self: Deserialize<'de>,
    {
        serde_introspect::<Self>()
    }
}

/// Escreve o arquivo XLSX com suporte para diferentes estratégias de consumo de memória.
pub fn write_xlsx<'de, T, P>(
    lines: &[T],
    sheet_name: &str,
    output_file: P,
    memory_mode: ExcelMemoryMode,
) -> XmlParserResult<Vec<String>>
where
    P: AsRef<Path> + std::marker::Copy + std::fmt::Debug,
    T: Serialize + Deserialize<'de> + InfoExtension + Sync,
{
    let mut logs = Vec::new();
    if lines.is_empty() {
        return Ok(logs);
    }
    let output_path = output_file.as_ref();
    let file_name = output_path.to_string_lossy();
    logs.push(format!("Generating Excel file: {}", file_name));
    let mut workbook = Workbook::new();
    workbook.set_properties(&get_properties()?);
    let number_of_rows = lines.len();
    let number_of_columns = T::get_headers().len();
    let number_of_sheets = number_of_rows.div_ceil(MAX_NUMBER_OF_ROWS);
    logs.push(format!(
        "Info: Dataset '{}' contains {} rows and {} columns. Partitioning into {} worksheet chunk(s)...",
        sheet_name, number_of_rows, number_of_columns, number_of_sheets
    ));
    if memory_mode.is_parallel() {
        logs.push(
            "Info: Starting concurrent worksheet generation across thread pool...".to_string(),
        );
        let worksheets = lines
            .par_chunks(MAX_NUMBER_OF_ROWS)
            .enumerate()
            .map(
                |(index, chunk)| -> XmlParserResult<(Worksheet, Vec<String>)> {
                    let name = determine_sheet_name(sheet_name, index);
                    let thread_logs =
                        vec![format!("Info: Thread working on worksheet '{}'...", name)];
                    let mut worksheet = Worksheet::new();
                    worksheet.set_name(&name)?;
                    populate_worksheet(&mut worksheet, chunk)?;
                    Ok((worksheet, thread_logs))
                },
            )
            .collect::<Result<Vec<(Worksheet, Vec<String>)>, _>>()?;
        for (worksheet, thread_logs) in worksheets {
            logs.extend(thread_logs);
            workbook.push_worksheet(worksheet);
        }
    } else {
        logs.push(format!(
            "Info: Starting sequential worksheet generation (memory mode: {:?})...",
            memory_mode
        ));
        for (index, chunk) in lines.chunks(MAX_NUMBER_OF_ROWS).enumerate() {
            let name = determine_sheet_name(sheet_name, index);
            logs.push(format!(
                "Info: Writing worksheet '{}' sequentially...",
                name
            ));
            let worksheet = memory_mode.add_worksheet_to_workbook(&mut workbook)?;
            worksheet.set_name(&name)?;
            populate_worksheet(worksheet, chunk)?;
        }
    }
    logs.push("Info: Writing workbook data to disk...".to_string());
    workbook
        .save(output_file)
        .map_err(|xlsx_error| XmlParserError::ExcelWrite {
            source: xlsx_error,
            path: output_path.to_path_buf(),
        })?;
    logs.push(format!(
        "Success: Excel document saved to '{}'\n",
        file_name
    ));
    Ok(logs)
}

/// Escreve o arquivo XLSX em streaming a partir de um iterador (ex.: K-way merge).
pub fn write_xlsx_from_iter<'de, T, P, I>(
    iter: I,
    sheet_name: &str,
    output_file: P,
    memory_mode: ExcelMemoryMode,
) -> XmlParserResult<(usize, Vec<String>)>
where
    P: AsRef<Path> + std::marker::Copy + std::fmt::Debug,
    T: Serialize + Deserialize<'de> + InfoExtension + Sync,
    I: IntoIterator<Item = XmlParserResult<T>>,
{
    let mut logs = Vec::new();
    let mut workbook = Workbook::new();
    workbook.set_properties(&get_properties()?);
    let output_path = output_file.as_ref();
    let file_name = output_path.to_string_lossy();
    let mut chunk: Vec<T> = Vec::with_capacity(64 * 1024);
    let mut chunk_index = 0usize;
    let mut total_rows = 0usize;
    for item_res in iter {
        let item = item_res?;
        chunk.push(item);
        total_rows += 1;
        if chunk.len() >= MAX_NUMBER_OF_ROWS {
            let name = determine_sheet_name(sheet_name, chunk_index);
            logs.push(format!(
                "Info: Writing worksheet '{}' ({} rows)...",
                name,
                chunk.len()
            ));
            let worksheet = memory_mode.add_worksheet_to_workbook(&mut workbook)?;
            worksheet.set_name(&name)?;
            populate_worksheet(worksheet, &chunk)?;
            chunk.clear();
            chunk_index += 1;
        }
    }
    if total_rows == 0 {
        return Ok((0, logs));
    }
    if !chunk.is_empty() {
        let name = determine_sheet_name(sheet_name, chunk_index);
        logs.push(format!(
            "Info: Writing worksheet '{}' ({} rows)...",
            name,
            chunk.len()
        ));
        let worksheet = memory_mode.add_worksheet_to_workbook(&mut workbook)?;
        worksheet.set_name(&name)?;
        populate_worksheet(worksheet, &chunk)?;
        chunk.clear();
    }
    workbook
        .save(output_file)
        .map_err(|xlsx_error| XmlParserError::ExcelWrite {
            source: xlsx_error,
            path: output_path.to_path_buf(),
        })?;
    logs.push(format!(
        "Success: Excel document saved to '{}'\n",
        file_name
    ));
    Ok((total_rows, logs))
}

#[inline]
fn determine_sheet_name(base_name: &str, chunk_index: usize) -> String {
    if chunk_index == 0 {
        base_name.to_string()
    } else {
        format!("{} {}", base_name, chunk_index + 1)
    }
}

fn get_properties() -> XmlParserResult<DocProperties> {
    Ok(DocProperties::new()
        .set_title("Read XML")
        .set_subject("Read NFe/CTe XML files recursively and write XLSX files")
        .set_author("Claudio FSR (https://github.com/claudiofsr/read_xml)")
        .set_keywords("read, NFe, CTe, xml")
        .set_comment("Built with Rust")
        .set_hyperlink_base("https://github.com/claudiofsr/read_xml"))
}

/// Extensão para a estrutura `Table` da biblioteca `rust_xlsxwriter`.
pub trait TableExt {
    /// Cria tabela com autofiltro e alternância de cores Azul/Cinza.
    fn new_alternated(index: usize) -> Self;
}

impl TableExt for Table {
    fn new_alternated(index: usize) -> Self {
        let style = if index.is_multiple_of(2) {
            TableStyle::Medium5
        } else {
            TableStyle::Medium2
        };
        Table::new()
            .set_autofilter(true)
            .set_total_row(false)
            .set_style(style)
    }
}

/// Extrai a última palavra de uma string delimitada por espaços.
///
/// ```rust
/// use read_xml::last_word;
/// assert_eq!(last_word("Nome do Contribuinte"), Some("Contribuinte"));
/// assert_eq!(last_word("   "), None);
/// ```
pub fn last_word(name: &str) -> Option<&str> {
    name.split_whitespace().next_back()
}

/// Mapeia o cabeçalho ao formato de largura usando as mesmas regras do `ExcelFormatter`.
fn coluna_kind(nome: &str) -> ColumnFormat {
    match REGEX_COLUMN_SET
        .matches(nome)
        .iter()
        .next()
        .map(|i| FORMAT_RULES[i].key)
    {
        Some("aliq") => ColumnFormat::aliquota(),
        Some("value") => ColumnFormat::moeda(),
        Some("date") => ColumnFormat::Date,
        _ => ColumnFormat::Text,
    }
}

fn populate_worksheet<'de, T>(worksheet: &mut Worksheet, lines: &[T]) -> XmlParserResult<()>
where
    T: Serialize + Deserialize<'de> + InfoExtension + Sync,
{
    let column_names = T::get_headers();
    let row_number: u32 = lines.len().try_into()?;
    let formatter = ExcelFormatter::new();
    let header_fmt = formatter.header_format().ok_or_else(|| {
        rust_xlsxwriter::XlsxError::ParameterError(
            "Header format registration is missing".to_string(),
        )
    })?;
    worksheet
        .set_row_height(0, 64)?
        .set_row_format(0, header_fmt)?
        .set_freeze_panes(1, 0)?;
    worksheet.deserialize_headers::<T>(0, 0)?;
    formatter.apply_column_formats(worksheet, column_names)?;
    if !column_names.is_empty() {
        let total_cols = column_names.len();
        let split_idx = column_names
            .iter()
            .position(|name| {
                name.contains("Chave do Documento Fiscal")
                    || name.contains("Chave da Nota Fiscal Eletrônica")
            })
            .unwrap_or(total_cols);
        let (grouped_columns, details_columns) = column_names
            .split_at_checked(split_idx)
            .unwrap_or((column_names, &[]));
        let mut col_offset = 0;
        let mut table_index = 0;
        for chunk in grouped_columns.chunk_by(|a, b| last_word(a) == last_word(b)) {
            let start = col_offset;
            let end = col_offset + chunk.len() - 1;
            col_offset += chunk.len();
            let table = Table::new_alternated(table_index);
            worksheet.add_table(0, start as u16, row_number, end as u16, &table)?;
            table_index += 1;
        }
        if !details_columns.is_empty() {
            let start = col_offset;
            let end = total_cols - 1;
            let table = Table::new_alternated(table_index);
            worksheet.add_table(0, start as u16, row_number, end as u16, &table)?;
        }
    }
    let kinds: Vec<ColumnFormat> = column_names.iter().map(|&n| coluna_kind(n)).collect();
    auto_fit(
        worksheet,
        lines,
        column_names,
        &kinds,
        FONT_SIZE,
        HEADER_FONT_SIZE,
    )?;
    worksheet.serialize(&SheetGuard::new(lines, column_names, &kinds))?;
    Ok(())
}

#[cfg(test)]
mod tests_excel {
    use super::*;

    #[test]
    fn coluna_kind_regras_receita() {
        assert_eq!(coluna_kind("CRT : NF (Todos)"), ColumnFormat::Text);
        assert_eq!(
            coluna_kind("ICMS: Alíquota : NF Item (Todos) NOISE OR"),
            ColumnFormat::aliquota()
        );
        assert_eq!(
            coluna_kind("Valor Total : NF (Todos) SOMA"),
            ColumnFormat::moeda()
        );
        assert_eq!(
            coluna_kind("Dia da Emissão : NF Item (Todos)"),
            ColumnFormat::Date
        );
        assert_eq!(
            coluna_kind("Nome do Contribuinte : NF Item (Todos)"),
            ColumnFormat::Text
        );
    }
}
