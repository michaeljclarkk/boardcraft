use super::{ItemImportError, ItemImportPreview, rejected};
use std::collections::HashSet;

const MAX_CELL_UNITS: usize = 10_000;
const MAX_COLUMNS: usize = 100;
const MAX_SOURCE_ROWS: usize = 30_000;
const MAX_MATCH_VALUES: usize = 100;
const QUOTING: &str =
    "Malformed CSV quoting. Check the quoted fields near the reported row and save as UTF-8 CSV.";

pub(super) struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Row>,
    pub header_row: u32,
}

pub(super) struct Row {
    pub number: u32,
    pub values: Vec<String>,
}

impl Table {
    pub(super) fn preview(&self) -> ItemImportPreview {
        let mut remaining = 768 * 1024;
        let rows = self
            .rows
            .iter()
            .take(8)
            .map(|row| {
                row.values
                    .iter()
                    .map(|value| {
                        let mut end = value.len().min(512).min(remaining);
                        while !value.is_char_boundary(end) {
                            end -= 1;
                        }
                        remaining -= end;
                        value[..end].to_owned()
                    })
                    .collect()
            })
            .collect();
        let mut distinct_values = vec![Vec::new(); self.headers.len()];
        let mut seen = vec![HashSet::new(); self.headers.len()];
        for row in &self.rows {
            for (index, raw) in row.values.iter().enumerate() {
                let value = raw.as_str();
                if !value.is_empty()
                    && distinct_values[index].len() < MAX_MATCH_VALUES
                    && value.len() <= remaining
                    && seen[index].insert(value)
                {
                    remaining -= value.len();
                    distinct_values[index].push(value.to_owned());
                }
            }
        }
        ItemImportPreview {
            headers: self
                .headers
                .iter()
                .map(|value| value.chars().take(512).collect())
                .collect(),
            rows,
            distinct_values,
            total_rows: self.rows.len() as u32,
            header_row: self.header_row,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Plain,
    Quoted,
    AfterQuote,
}

fn delimiter(input: &str, tab_separated: bool) -> char {
    let choices = [',', '\t', ';', '|'];
    let mut counts = [0u32; 4];
    let mut quoted = false;
    for ch in input.chars().take(64 * 1024) {
        match ch {
            '"' => quoted = !quoted,
            '\r' | '\n' if !quoted && counts.iter().any(|count| *count > 0) => break,
            _ if !quoted => {
                if let Some(index) = choices.iter().position(|choice| *choice == ch) {
                    counts[index] += 1;
                }
            }
            _ => {}
        }
    }
    if tab_separated && counts[1] > 0 {
        return '\t';
    }
    choices
        .into_iter()
        .zip(counts)
        .rev()
        .max_by_key(|(_, count)| *count)
        .map_or(',', |(choice, _)| choice)
}

fn finish_field(row: &mut Vec<String>, value: &mut String) -> Result<(), ItemImportError> {
    if row.len() == MAX_COLUMNS {
        return Err(rejected("Files can contain at most 100 columns."));
    }
    if value.encode_utf16().count() > MAX_CELL_UNITS {
        return Err(rejected("A spreadsheet value exceeds 10,000 characters."));
    }
    row.push(std::mem::take(value));
    Ok(())
}

fn read_rows(input: &str, delimiter: char) -> Result<Vec<Vec<String>>, ItemImportError> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut value = String::new();
    let mut state = Field::Plain;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match (state, ch) {
            (Field::Quoted, '"') if chars.next_if_eq(&'"').is_some() => value.push('"'),
            (Field::Quoted, '"') => state = Field::AfterQuote,
            (Field::Quoted, _) => value.push(ch),
            (_, ch) if ch == delimiter => {
                finish_field(&mut row, &mut value)?;
                state = Field::Plain;
            }
            (_, '\r' | '\n') => {
                if ch == '\r' {
                    chars.next_if_eq(&'\n');
                }
                finish_field(&mut row, &mut value)?;
                rows.push(std::mem::take(&mut row));
                if rows.len() > MAX_SOURCE_ROWS {
                    return Err(rejected(
                        "The file exceeds 30,000 source rows. Split the file before importing.",
                    ));
                }
                state = Field::Plain;
            }
            (Field::Plain, '"') if value.is_empty() => state = Field::Quoted,
            (Field::AfterQuote, ' ') => {}
            (Field::AfterQuote, _) | (Field::Plain, '"') => return Err(rejected(QUOTING)),
            (Field::Plain, _) => value.push(ch),
        }
        if value.len() > MAX_CELL_UNITS * 4 {
            return Err(rejected("A spreadsheet value exceeds 10,000 characters."));
        }
    }
    if state == Field::Quoted {
        return Err(rejected(QUOTING));
    }
    if !row.is_empty() || !value.is_empty() || state == Field::AfterQuote {
        if rows.len() == MAX_SOURCE_ROWS {
            return Err(rejected(
                "The file exceeds 30,000 source rows. Split it before importing.",
            ));
        }
        finish_field(&mut row, &mut value)?;
        rows.push(row);
    }
    Ok(rows)
}

pub(super) fn parse(
    bytes: &[u8],
    file_name: &str,
    header_row: u32,
) -> Result<Table, ItemImportError> {
    parse_delimited(bytes,file_name,header_row,None)
}

pub(super) fn parse_delimited(bytes:&[u8],file_name:&str,header_row:u32,requested:Option<&str>)->Result<Table,ItemImportError>{
    let input = std::str::from_utf8(bytes)
        .map_err(|_| rejected("Unsupported text encoding. Save the file as UTF-8 CSV and retry."))?
        .trim_start_matches('\u{feff}');
    if input.contains('\0') {
        return Err(rejected(
            "The file is not supported UTF-8 text. Save it as UTF-8 CSV and retry.",
        ));
    }
    let separator = delimiter(
        input,
        file_name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("tsv")),
    );
    let separator=match requested.unwrap_or_default(){
        ""|"auto"|"Auto"=>separator,
        ","|"comma"=>',',
        ";"|"semicolon"=>';',
        "\t"|"tab"=>'\t',
        "|"|"pipe"=>'|',
        _=>return Err(rejected("Choose a supported delimiter.")),
    };
    let rows = read_rows(input, separator)?;
    let header_index = header_row as usize;
    if header_index > rows.len() {
        return Err(rejected(
            "Header row must be a source row number, or 0 for a file without headers.",
        ));
    }
    let width = rows
        .iter()
        .skip(header_index.saturating_sub(1))
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    if width == 0 {
        return Err(rejected("The selected sheet contains no columns."));
    }
    let mut used = HashSet::new();
    let headers = (0..width)
        .map(|index| {
            let source = if header_index == 0 {
                ""
            } else {
                rows[header_index - 1]
                    .get(index)
                    .map_or("", |name| name.trim())
            };
            let base = if source.is_empty() {
                format!("Column {}", index + 1)
            } else {
                source.to_owned()
            };
            let mut name = base.clone();
            let mut suffix = 2;
            while !used.insert(name.to_lowercase()) {
                name = format!("{base} ({suffix})");
                suffix += 1;
            }
            name
        })
        .collect();
    let rows: Vec<_> = rows
        .into_iter()
        .enumerate()
        .skip(header_index)
        .filter(|(_, row)| row.iter().any(|value| !value.is_empty()))
        .map(|(index, mut values)| {
            values.resize(width, String::new());
            Row {
                number: index as u32 + 1,
                values,
            }
        })
        .collect();
    if rows.is_empty() {
        return Err(rejected(
            "Import failed – your file has column headers but no data rows to import.",
        ));
    }
    if rows.len() > super::MAX_ROWS {
        return Err(rejected(
            "Add up to 1,000 items per import. Split larger files before importing.",
        ));
    }
    Ok(Table {
        headers,
        rows,
        header_row,
    })
}
