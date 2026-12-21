//! Bounded spreadsheet reader supporting OOXML `.xlsx` workbooks (without formula execution or
//! macros) and delimited `.csv` / `.tsv` sheets under strict sheet, row, cell, and expansion caps.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::xml::{XmlEvent, XmlReader, attr};
use crate::zip::{ZipArchive, ZipError, ZipLimits};

/// Bounds applied while reading a spreadsheet into plain rows of text.
#[derive(Debug, Clone, Copy)]
pub struct SpreadsheetReadLimits {
    pub max_sheets: usize,
    pub max_rows: usize,
    pub max_cells: usize,
    pub max_cols_per_row: usize,
    pub max_cell_chars: usize,
    pub max_shared_strings: usize,
    pub max_total_text_bytes: usize,
    pub max_zip_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_uncompressed_bytes: usize,
    pub max_compression_ratio: usize,
}

impl Default for SpreadsheetReadLimits {
    fn default() -> Self {
        Self {
            max_sheets: 8,
            max_rows: 500,
            max_cells: 20_000,
            max_cols_per_row: 256,
            max_cell_chars: 4_096,
            max_shared_strings: 65_536,
            max_total_text_bytes: 768 * 1024,
            max_zip_entries: 256,
            max_entry_bytes: 16 * 1024 * 1024,
            max_total_uncompressed_bytes: 32 * 1024 * 1024,
            max_compression_ratio: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpreadsheetError {
    Cancelled,
    LimitExceeded(&'static str),
    InvalidFormat(&'static str),
}

impl From<ZipError> for SpreadsheetError {
    fn from(value: ZipError) -> Self {
        match value {
            ZipError::Cancelled => Self::Cancelled,
            ZipError::LimitExceeded(msg) => Self::LimitExceeded(msg),
            ZipError::InvalidArchive(msg) => Self::InvalidFormat(msg),
        }
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        text.chars().take(max_chars).collect()
    }
}

/// Reads an `.xlsx`, `.csv`, or `.tsv` document into bounded sheets of cell text.
/// Never executes formulas or reads VBA macro streams.
pub fn read_spreadsheet(
    bytes: &[u8],
    mime_type: &str,
    name: &str,
    limits: SpreadsheetReadLimits,
    cancel: &AtomicBool,
) -> Result<Vec<ParsedSheet>, SpreadsheetError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(SpreadsheetError::Cancelled);
    }
    let is_zip = bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04";
    let lower_name = name.to_ascii_lowercase();
    let lower_mime = mime_type.to_ascii_lowercase();
    if is_zip || lower_name.ends_with(".xlsx") || lower_mime.contains("spreadsheetml") {
        return read_xlsx(bytes, limits, cancel);
    }
    if lower_name.ends_with(".tsv") || lower_mime.contains("tab-separated") {
        return read_delimited(bytes, name, b'\t', limits, cancel);
    }
    if lower_name.ends_with(".csv") || lower_mime.contains("csv") || lower_mime.starts_with("text/")
    {
        return read_delimited(bytes, name, b',', limits, cancel);
    }
    Err(SpreadsheetError::InvalidFormat(
        "unsupported spreadsheet format (expected XLSX, CSV, or TSV)",
    ))
}

fn read_xlsx(
    bytes: &[u8],
    limits: SpreadsheetReadLimits,
    cancel: &AtomicBool,
) -> Result<Vec<ParsedSheet>, SpreadsheetError> {
    let zip_limits = ZipLimits {
        max_entries: limits.max_zip_entries,
        max_entry_bytes: limits.max_entry_bytes,
        max_total_uncompressed_bytes: limits.max_total_uncompressed_bytes,
        max_compression_ratio: limits.max_compression_ratio,
    };
    let mut archive = ZipArchive::open(bytes, zip_limits)?;

    let shared_strings = match archive.read_entry("xl/sharedStrings.xml", cancel)? {
        Some(raw) => {
            let xml = std::str::from_utf8(&raw)
                .map_err(|_| SpreadsheetError::InvalidFormat("sharedStrings.xml is not UTF-8"))?;
            parse_shared_strings(xml, &limits, cancel)?
        }
        None => Vec::new(),
    };

    let rels = match archive.read_entry("xl/_rels/workbook.xml.rels", cancel)? {
        Some(raw) => {
            let xml = std::str::from_utf8(&raw)
                .map_err(|_| SpreadsheetError::InvalidFormat("workbook.xml.rels is not UTF-8"))?;
            parse_workbook_rels(xml)
        }
        None => BTreeMap::new(),
    };

    let sheet_specs = match archive.read_entry("xl/workbook.xml", cancel)? {
        Some(raw) => {
            let xml = std::str::from_utf8(&raw)
                .map_err(|_| SpreadsheetError::InvalidFormat("workbook.xml is not UTF-8"))?;
            parse_workbook_sheets(xml, &rels)
        }
        None => fallback_sheet_specs(&archive),
    };

    if sheet_specs.is_empty() {
        return Err(SpreadsheetError::InvalidFormat(
            "XLSX archive contains no worksheets",
        ));
    }

    let mut sheets = Vec::new();
    let mut total_cells = 0usize;
    let mut total_text_bytes = 0usize;

    for (sheet_name, target_path) in sheet_specs.into_iter().take(limits.max_sheets) {
        if cancel.load(Ordering::Relaxed) {
            return Err(SpreadsheetError::Cancelled);
        }
        let Some(raw) = archive.read_entry(&target_path, cancel)? else {
            continue;
        };
        let xml = std::str::from_utf8(&raw)
            .map_err(|_| SpreadsheetError::InvalidFormat("worksheet XML is not UTF-8"))?;
        let sheet = parse_worksheet(
            &sheet_name,
            xml,
            &shared_strings,
            &limits,
            &mut total_cells,
            &mut total_text_bytes,
            cancel,
        )?;
        sheets.push(sheet);
    }

    Ok(sheets)
}

fn parse_shared_strings(
    xml: &str,
    limits: &SpreadsheetReadLimits,
    cancel: &AtomicBool,
) -> Result<Vec<String>, SpreadsheetError> {
    let mut reader = XmlReader::new(xml);
    let mut strings = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut in_phonetic = false;
    let mut current = String::new();
    let mut total_bytes = 0usize;

    while let Some(ev) = reader.next_event() {
        if strings.len() % 512 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(SpreadsheetError::Cancelled);
        }
        match ev {
            XmlEvent::Start { name, empty, .. } => match name {
                "si" if !empty => {
                    in_si = true;
                    current.clear();
                }
                "si" if empty => {
                    if strings.len() >= limits.max_shared_strings {
                        return Err(SpreadsheetError::LimitExceeded(
                            "shared string table exceeds limit",
                        ));
                    }
                    strings.push(String::new());
                }
                "rPh" if !empty => in_phonetic = true,
                "t" if in_si && !in_phonetic && !empty => in_t = true,
                _ => {}
            },
            XmlEvent::End(name) => match name {
                "si" if in_si => {
                    in_si = false;
                    in_t = false;
                    in_phonetic = false;
                    if strings.len() >= limits.max_shared_strings {
                        return Err(SpreadsheetError::LimitExceeded(
                            "shared string table exceeds limit",
                        ));
                    }
                    let entry = truncate_chars(&current, limits.max_cell_chars);
                    total_bytes = total_bytes.saturating_add(entry.len());
                    if total_bytes > limits.max_entry_bytes {
                        return Err(SpreadsheetError::LimitExceeded(
                            "shared string table bytes exceed limit",
                        ));
                    }
                    strings.push(entry);
                }
                "rPh" => in_phonetic = false,
                "t" => in_t = false,
                _ => {}
            },
            XmlEvent::Text(text)
                if in_si
                    && in_t
                    && !in_phonetic
                    && current.len() < limits.max_cell_chars.saturating_mul(4) =>
            {
                current.push_str(&text);
            }
            _ => {}
        }
    }
    Ok(strings)
}

fn parse_workbook_rels(xml: &str) -> BTreeMap<String, String> {
    let mut reader = XmlReader::new(xml);
    let mut rels = BTreeMap::new();
    while let Some(ev) = reader.next_event() {
        if let XmlEvent::Start {
            name: "Relationship",
            attrs,
            ..
        } = ev
        {
            let Some(id) = attr(&attrs, "Id") else {
                continue;
            };
            let Some(target) = attr(&attrs, "Target") else {
                continue;
            };
            let rel_type = attr(&attrs, "Type").unwrap_or("");
            if !rel_type.is_empty() && !rel_type.ends_with("/worksheet") {
                continue;
            }
            let normalized = if let Some(stripped) = target.strip_prefix('/') {
                stripped.to_owned()
            } else if target.starts_with("xl/") {
                target.to_owned()
            } else {
                format!("xl/{target}")
            };
            rels.insert(id.to_owned(), normalized);
        }
    }
    rels
}

fn parse_workbook_sheets(xml: &str, rels: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut reader = XmlReader::new(xml);
    let mut out = Vec::new();
    let mut index = 0usize;
    while let Some(ev) = reader.next_event() {
        if let XmlEvent::Start {
            name: "sheet",
            attrs,
            ..
        } = ev
        {
            index += 1;
            let sheet_name = attr(&attrs, "name")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Sheet{index}"));
            let target = attr(&attrs, "id")
                .and_then(|rid| rels.get(rid))
                .cloned()
                .unwrap_or_else(|| format!("xl/worksheets/sheet{index}.xml"));
            out.push((sheet_name, target));
        }
    }
    out
}

fn fallback_sheet_specs(archive: &ZipArchive<'_>) -> Vec<(String, String)> {
    let mut paths: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|p| p.starts_with("xl/worksheets/sheet") && p.ends_with(".xml"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .enumerate()
        .map(|(i, p)| (format!("Sheet{}", i + 1), p))
        .collect()
}

/// Converts an OOXML cell reference like `"C12"` or `"AA4"` into a 0-based column index.
fn column_index_from_ref(cell_ref: &str) -> Option<usize> {
    let mut col: usize = 0;
    let mut saw_letter = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw_letter = true;
            let digit = usize::from(b.to_ascii_uppercase() - b'A') + 1;
            col = col.checked_mul(26)?.checked_add(digit)?;
        } else {
            break;
        }
    }
    if saw_letter { col.checked_sub(1) } else { None }
}

fn parse_worksheet(
    sheet_name: &str,
    xml: &str,
    shared_strings: &[String],
    limits: &SpreadsheetReadLimits,
    total_cells: &mut usize,
    total_text_bytes: &mut usize,
    cancel: &AtomicBool,
) -> Result<ParsedSheet, SpreadsheetError> {
    let mut reader = XmlReader::new(xml);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;

    let mut in_row = false;
    let mut current_row: Vec<String> = Vec::new();
    let mut in_cell = false;
    let mut cell_type = String::new();
    let mut cell_col: Option<usize> = None;
    let mut in_value = false;
    let mut in_inline_str = false;
    let mut in_inline_t = false;
    let mut in_formula = false;
    let mut cell_buf = String::new();

    while let Some(ev) = reader.next_event() {
        match ev {
            XmlEvent::Start { name, attrs, empty } => match name {
                "row" => {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(SpreadsheetError::Cancelled);
                    }
                    if rows.len() >= limits.max_rows || *total_cells >= limits.max_cells {
                        truncated = true;
                        break;
                    }
                    if !empty {
                        in_row = true;
                        current_row.clear();
                    }
                }
                "c" if in_row => {
                    cell_type.clear();
                    if let Some(t) = attr(&attrs, "t") {
                        cell_type.push_str(t);
                    }
                    cell_col = attr(&attrs, "r").and_then(column_index_from_ref);
                    cell_buf.clear();
                    in_value = false;
                    in_inline_str = false;
                    in_inline_t = false;
                    in_formula = false;
                    if !empty {
                        in_cell = true;
                    }
                }
                "f" if in_cell && !empty => {
                    // Never execute or emit raw formulas; skip formula body completely.
                    in_formula = true;
                }
                "v" if in_cell && !in_formula && !empty => {
                    in_value = true;
                }
                "is" if in_cell && !empty => {
                    in_inline_str = true;
                }
                "t" if in_cell && in_inline_str && !empty => {
                    in_inline_t = true;
                }
                _ => {}
            },
            XmlEvent::End(name) => match name {
                "f" => in_formula = false,
                "v" => in_value = false,
                "t" => in_inline_t = false,
                "is" => in_inline_str = false,
                "c" if in_cell => {
                    in_cell = false;
                    let resolved = resolve_cell_text(&cell_type, &cell_buf, shared_strings);
                    let target_col = cell_col.unwrap_or(current_row.len());
                    if target_col < limits.max_cols_per_row {
                        let extra_cells = target_col
                            .saturating_add(1)
                            .saturating_sub(current_row.len());
                        if *total_cells + extra_cells > limits.max_cells {
                            truncated = true;
                            break;
                        }
                        if current_row.len() <= target_col {
                            current_row.resize(target_col + 1, String::new());
                        }
                        let trimmed = truncate_chars(&resolved, limits.max_cell_chars);
                        if *total_text_bytes + trimmed.len() > limits.max_total_text_bytes {
                            truncated = true;
                            break;
                        }
                        *total_text_bytes += trimmed.len();
                        *total_cells += extra_cells;
                        current_row[target_col] = trimmed;
                    } else {
                        truncated = true;
                    }
                }
                "row" if in_row => {
                    in_row = false;
                    while current_row.last().is_some_and(String::is_empty) {
                        current_row.pop();
                    }
                    rows.push(std::mem::take(&mut current_row));
                }
                _ => {}
            },
            XmlEvent::Text(text)
                if in_cell
                    && !in_formula
                    && (in_value || in_inline_t)
                    && cell_buf.len() < limits.max_cell_chars.saturating_mul(4) =>
            {
                cell_buf.push_str(&text);
            }
            _ => {}
        }
    }

    if !current_row.is_empty() && rows.len() < limits.max_rows {
        while current_row.last().is_some_and(String::is_empty) {
            current_row.pop();
        }
        if !current_row.is_empty() {
            rows.push(current_row);
        }
    }

    Ok(ParsedSheet {
        name: sheet_name.to_owned(),
        rows,
        truncated,
    })
}

fn resolve_cell_text(cell_type: &str, raw: &str, shared_strings: &[String]) -> String {
    match cell_type {
        "s" => raw
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|idx| shared_strings.get(idx))
            .cloned()
            .unwrap_or_default(),
        "b" => match raw.trim() {
            "1" | "true" | "TRUE" => "TRUE".to_owned(),
            "0" | "false" | "FALSE" => "FALSE".to_owned(),
            other => other.to_owned(),
        },
        "inlineStr" | "str" | "e" | "n" | "" => raw.to_owned(),
        _ => raw.to_owned(),
    }
}

fn read_delimited(
    bytes: &[u8],
    name: &str,
    delimiter: u8,
    limits: SpreadsheetReadLimits,
    cancel: &AtomicBool,
) -> Result<Vec<ParsedSheet>, SpreadsheetError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| SpreadsheetError::InvalidFormat("delimited spreadsheet is not valid UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut total_cells = 0usize;
    let mut total_text_bytes = 0usize;
    let mut current_row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let bytes_iter = text.as_bytes();
    let mut i = 0usize;

    let push_cell = |row: &mut Vec<String>,
                     cell: &mut String,
                     total_cells: &mut usize,
                     total_text_bytes: &mut usize,
                     truncated: &mut bool|
     -> bool {
        if row.len() >= limits.max_cols_per_row || *total_cells >= limits.max_cells {
            *truncated = true;
            cell.clear();
            return false;
        }
        let bounded = truncate_chars(cell, limits.max_cell_chars);
        cell.clear();
        if *total_text_bytes + bounded.len() > limits.max_total_text_bytes {
            *truncated = true;
            return false;
        }
        *total_text_bytes += bounded.len();
        *total_cells += 1;
        row.push(bounded);
        true
    };

    while i < bytes_iter.len() {
        if i.is_multiple_of(4096) && cancel.load(Ordering::Relaxed) {
            return Err(SpreadsheetError::Cancelled);
        }
        let b = bytes_iter[i];
        if in_quotes {
            if b == b'"' {
                if i + 1 < bytes_iter.len() && bytes_iter[i + 1] == b'"' {
                    field.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            let ch = text[i..].chars().next().unwrap_or('\0');
            field.push(ch);
            i += ch.len_utf8();
        } else if b == b'"' && field.is_empty() {
            in_quotes = true;
            i += 1;
        } else if b == delimiter {
            if !push_cell(
                &mut current_row,
                &mut field,
                &mut total_cells,
                &mut total_text_bytes,
                &mut truncated,
            ) {
                break;
            }
            i += 1;
        } else if b == b'\r' || b == b'\n' {
            if !push_cell(
                &mut current_row,
                &mut field,
                &mut total_cells,
                &mut total_text_bytes,
                &mut truncated,
            ) {
                break;
            }
            if rows.len() >= limits.max_rows {
                truncated = true;
                current_row.clear();
                break;
            }
            rows.push(std::mem::take(&mut current_row));
            if b == b'\r' && i + 1 < bytes_iter.len() && bytes_iter[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
        } else {
            let ch = text[i..].chars().next().unwrap_or('\0');
            field.push(ch);
            i += ch.len_utf8();
        }
    }

    if (!field.is_empty() || !current_row.is_empty()) && !truncated {
        if rows.len() >= limits.max_rows {
            truncated = true;
        } else if push_cell(
            &mut current_row,
            &mut field,
            &mut total_cells,
            &mut total_text_bytes,
            &mut truncated,
        ) {
            rows.push(current_row);
        }
    }

    let sheet_name = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("Sheet1")
        .to_owned();

    Ok(vec![ParsedSheet {
        name: sheet_name,
        rows,
        truncated,
    }])
}
