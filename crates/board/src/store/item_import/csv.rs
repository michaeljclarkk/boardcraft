use super::{ItemImportError, ItemImportPreview, rejected};
use std::collections::HashSet;

const MAX_CELL_UNITS: usize = 10_000;
const MAX_COLUMNS: usize = 100;
const MAX_SOURCE_ROWS: usize = 30_000;
const MAX_MATCH_VALUES: usize = 100;
const QUOTING: &str =
    "Malformed CSV quoting. Check the quoted fields near the reported row and save as UTF-8 CSV.";

pub(super) struct Table {
    pub sheets: Vec<String>,
    pub sheet: Option<String>,
    pub delimiter: char,
    pub suggested_monday_layout: bool,
    pub excluded_rows: usize,
    pub warnings: Vec<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Row>,
    pub header_row: u32,
}

pub(super) struct Row {
    pub group: Option<String>,
    pub parent: Option<u32>,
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
            sheets: self.sheets.clone(),
            sheet: self.sheet.clone(),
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
    parse_delimited(bytes, file_name, header_row, None, None)
}

pub(super) fn parse_delimited(
    bytes: &[u8],
    file_name: &str,
    header_row: u32,
    requested: Option<&str>,
    sheet: Option<&str>,
) -> Result<Table, ItemImportError> {
    parse_table(
        bytes,
        file_name,
        header_row,
        requested,
        false,
        super::MAX_ROWS,
        sheet,
    )
}

#[derive(Default)]
pub(in crate::store) struct Workbook {
    pub rows: Vec<Vec<String>>,
    pub numbers: std::collections::HashSet<(usize, usize)>,
    pub fills: std::collections::HashMap<(usize, usize), u32>,
    pub fonts: std::collections::HashMap<usize, u32>,
    pub description_row: bool,
}

pub(in crate::store) fn workbook_rows(bytes: &[u8]) -> Result<Workbook, ItemImportError> {
    let mut book = Workbook::default();
    book.rows = read_sheet(bytes, None, Some(&mut book))?.0;
    Ok(book)
}

fn read_sheet(
    bytes: &[u8],
    selected: Option<&str>,
    mut account: Option<&mut Workbook>,
) -> Result<(Vec<Vec<String>>, Vec<String>, String), ItemImportError> {
    use calamine::{Data, DataRef, Reader, Xlsx};
    use std::io::Cursor;

    let invalid =
        || rejected("Cannot read this Excel workbook. Save a new unencrypted XLSX file and retry.");
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        total = total.saturating_add(zip.by_index_raw(i).map_err(|_| invalid())?.size());
        if zip.len() > 20_000 || total > 160 * 1024 * 1024 {
            return Err(rejected(
                "The workbook expands beyond the 160 MB processing limit. Export the intended sheet as CSV.",
            ));
        }
    }
    drop(zip);
    let mut book = Xlsx::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    let sheets = book.sheet_names();
    let sheet = match selected {
        Some(name) if sheets.iter().any(|s| s == name) => name.to_owned(),
        Some(_) => return Err(rejected("Choose an existing worksheet.")),
        None => sheets.first().cloned().ok_or_else(invalid)?,
    };
    let mut cells = book.worksheet_cells_reader(&sheet).map_err(|_| invalid())?;
    let mut rows = Vec::<Vec<String>>::new();
    let mut remaining = 160usize * 1024 * 1024;
    while let Some((cell, style)) = cells.next_cell_with_style_id().map_err(|_| invalid())? {
        let (r, c) = cell.get_position();
        let (r, c) = (r as usize, c as usize);
        if r >= MAX_SOURCE_ROWS || c >= MAX_COLUMNS {
            return Err(rejected(
                "Split the worksheet into at most 30,000 rows and 100 columns.",
            ));
        }
        if let Some(book) = account.as_deref_mut() {
            if (r, c) == (1, 0) && style == 5 {
                book.description_row = true;
            }
            if matches!(cell.get_value(), DataRef::Float(_) | DataRef::Int(_)) {
                book.numbers.insert((r, c));
            }
            if let Some(style) = cells.styles().get(style) {
                if let Some(rgb) = style
                    .fill
                    .as_ref()
                    .and_then(|f| f.foreground_color.as_ref())
                    .map(|v| v.to_argb() & 0xffffff)
                {
                    if rgb != 0xffffff && rgb != 0 {
                        book.fills.insert((r, c), rgb);
                    }
                }
                if c == 0 {
                    if let Some(rgb) = style
                        .font
                        .as_ref()
                        .and_then(|f| f.color.as_ref())
                        .map(|v| v.to_argb() & 0xffffff)
                    {
                        if rgb != 0xffffff && rgb != 0 {
                            book.fonts.insert(r, rgb);
                        }
                    }
                }
            }
        }
        let value = match cell.get_value() {
            DataRef::DateTime(serial) if !serial.is_duration() => {
                let date = serial.as_datetime().ok_or_else(invalid)?;
                if date.time() == Default::default() {
                    date.date().to_string()
                } else {
                    format!("{}T{}", date.date(), date.time())
                }
            }
            DataRef::Error(error) => {
                return Err(rejected(format!(
                    "Excel error {error} at row {}, column {}. Correct the cell and retry.",
                    r + 1,
                    c + 1
                )));
            }
            other => Data::from(other.clone()).to_string(),
        };
        remaining = remaining
            .checked_sub(value.len())
            .ok_or_else(|| rejected("The worksheet exceeds 160 MB of cell values."))?;
        let limit = if account.is_some() {
            160 * 1024 * 1024
        } else {
            MAX_CELL_UNITS
        };
        if value.encode_utf16().count() > limit {
            return Err(rejected(format!(
                "Row {}, column {} exceeds {limit} characters.",
                r + 1,
                c + 1
            )));
        }
        if rows.len() <= r {
            rows.resize_with(r + 1, Vec::new);
        }
        if rows[r].len() <= c {
            rows[r].resize(c + 1, String::new());
        }
        rows[r][c] = value;
    }
    Ok((rows, sheets, sheet))
}

pub(super) fn parse_table(
    bytes: &[u8],
    file_name: &str,
    header_row: u32,
    requested: Option<&str>,
    grouped: bool,
    limit: usize,
    sheet: Option<&str>,
) -> Result<Table, ItemImportError> {
    if file_name.to_ascii_lowercase().ends_with(".xlsx") {
        let (rows, sheets, selected) = read_sheet(bytes, sheet, None)?;
        let mut table = build_table(',', rows, header_row, grouped, limit)?;
        table.sheets = sheets;
        table.sheet = Some(selected);
        return Ok(table);
    }
    if sheet.is_some() {
        return Err(rejected("Worksheet selection requires an Excel file."));
    }
    let (separator, rows) = delimited_rows(bytes, file_name, requested)?;
    build_table(separator, rows, header_row, grouped, limit)
}

fn delimited_rows(
    bytes: &[u8],
    file_name: &str,
    requested: Option<&str>,
) -> Result<(char, Vec<Vec<String>>), ItemImportError> {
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
    let separator = match requested.unwrap_or_default() {
        "" | "auto" | "Auto" => separator,
        "," | "comma" => ',',
        ";" | "semicolon" => ';',
        "\t" | "tab" => '\t',
        "|" | "pipe" => '|',
        _ => return Err(rejected("Choose a supported delimiter.")),
    };
    Ok((separator, read_rows(input, separator)?))
}

fn build_table(
    separator: char,
    mut rows: Vec<Vec<String>>,
    header_row: u32,
    grouped: bool,
    limit: usize,
) -> Result<Table, ItemImportError> {
    let source_rows = rows.len();
    let suggested_monday_layout = rows.iter().take(20).any(|r| parent_header(r));
    let mut links = std::collections::HashMap::new();
    let header_row = if grouped {
        group_rows(&mut rows, &mut links)?
    } else {
        header_row
    };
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
    let mut warnings = Vec::new();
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
                if header_index != 0 {
                    warnings.push(format!(
                        "Column {} has no header; give it a destination name in mapping.",
                        index + 1
                    ));
                }
                format!("Column {}", index + 1)
            } else {
                source.to_owned()
            };
            let mut name = base.clone();
            let mut suffix = index + 1;
            if used.contains(&name.to_lowercase()) {
                warnings.push(format!(
                    "Duplicate header in column {}; columns are mapped by position.",
                    index + 1
                ));
            }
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
            let (group, parent) = links.remove(&index).unzip();
            Row {
                group,
                parent: parent.flatten(),
                number: index as u32 + 1,
                values,
            }
        })
        .collect();
    if rows.is_empty() && limit == super::MAX_ROWS {
        return Err(rejected(
            "Import failed – your file has column headers but no data rows to import.",
        ));
    }
    if rows.len() > limit {
        if limit == 25_000 {
            return Err(rejected("An import can contain at most 25,000 data rows."));
        }
        return Err(rejected(
            "Add up to 1,000 items per import. Split larger files before importing.",
        ));
    }
    if grouped {
        let excluded = source_rows - rows.len();
        let children = rows.iter().filter(|r| r.parent.is_some()).count();
        warnings.push(format!("Grouped export layout: {excluded} title/header/aggregate/empty rows excluded; {children} subitems will be linked to their parents. Subitem fields are preserved in separate columns."));
        warnings.push("People names are not accounts. Map each source value to local identities or preserve that column as text.".into());
    } else if header_index > 1 {
        warnings.push(format!(
            "The first {} rows precede the selected header and will be excluded.",
            header_index - 1
        ));
    }
    Ok(Table {
        sheets: Vec::new(),
        sheet: None,
        delimiter: separator,
        suggested_monday_layout,
        excluded_rows: source_rows - rows.len(),
        warnings,
        headers,
        rows,
        header_row,
    })
}

fn parent_header(r: &[String]) -> bool {
    matches!(r, [a,b,..] if a=="Name" && b=="Subitems")
        && r.iter().any(|v| v == "Item ID (auto generated)")
}

fn aggregate(row: &[String]) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let count = |s: &str| {
        s.split_once('/')
            .is_some_and(|(a, b)| digits(a) && digits(b))
    };
    let date = |s: &str| {
        let valid = crate::store::columns::valid_date;
        if valid(s) {
            return true;
        }
        if !s.is_ascii() || s.len() != 26 {
            return false;
        }
        let part = |a, b, max| digits(&s[a..b]) && s[a..b].parse::<u32>().is_ok_and(|v| v <= max);
        &s[2..3] == "/"
            && &s[5..6] == "/"
            && &s[10..11] == " "
            && &s[13..14] == ":"
            && &s[16..17] == ":"
            && &s[19..20] == " "
            && matches!(&s[20..21], "+" | "-")
            && &s[23..24] == ":"
            && valid(&format!("{}-{}-{}", &s[6..10], &s[..2], &s[3..5]))
            && part(11, 13, 23)
            && part(14, 16, 59)
            && part(17, 19, 59)
            && part(21, 23, 14)
            && part(24, 26, 59)
    };
    row.iter().any(|s| count(s))
        && row.iter().all(|s| {
            s.is_empty()
                || s == "null"
                || count(s)
                || date(s)
                || s.split_once(" to ")
                    .is_some_and(|(a, b)| date(a) && date(b))
        })
}

fn group_rows(
    rows: &mut [Vec<String>],
    links: &mut std::collections::HashMap<usize, (String, Option<u32>)>,
) -> Result<u32, ItemImportError> {
    let first = rows.iter().position(|r|parent_header(r)).ok_or_else(||rejected(
        "This sheet has no recognised grouped export header. Use the ordinary table layout and choose its header row."))?;
    let mut group = if first == 0 {
        "Items".into()
    } else {
        rows[first - 1].first().cloned().unwrap_or_default()
    };
    let parent = rows[first].clone();
    let mut headers = parent.clone();
    let trim = |r: &[String]| r.iter().rposition(|v| !v.is_empty()).map_or(0, |i| i + 1);
    let mut columns = std::collections::HashMap::new();
    let mut fields = None;
    let mut parent_row = None;
    let indices: Vec<_> = (first + 1..rows.len())
        .filter(|&i| rows[i].iter().any(|s| !s.is_empty()))
        .collect();
    let title = |r: &[String]| trim(r) == 1;
    for (pos, &i) in indices.iter().enumerate() {
        let number = i + 1;
        let mut values = std::mem::take(&mut rows[i]);
        let next = indices.get(pos + 1).map(|&j| &rows[j]);
        if parent_header(&values) {
            if values[..trim(&values)] != parent[..trim(&parent)] {
                return Err(rejected(format!(
                    "The repeated parent header at row {number} differs from the first header. Correct the source headers or use the ordinary table layout to preserve every field."
                )));
            }
            fields = None;
        } else if matches!(values.as_slice(),[a,b,..] if a=="Subitems" && b=="Name") {
            let mut occurrences = std::collections::HashMap::new();
            let mut mapping = Vec::new();
            for (index, field) in values[..trim(&values)].iter().enumerate().skip(2) {
                let name = if field.trim().is_empty() {
                    format!("Column {}", index + 1)
                } else {
                    field.clone()
                };
                let n = occurrences.entry(name.clone()).or_insert(0usize);
                *n += 1;
                mapping.push(*columns.entry((name.clone(), *n)).or_insert_with(|| {
                    headers.push(format!("Subitem: {name}"));
                    headers.len() - 1
                }));
                if headers.len() > MAX_COLUMNS {
                    return Err(rejected(
                        "Parent and subitem fields together exceed the 100-column import limit.",
                    ));
                }
            }
            fields = Some(mapping);
        } else if title(&values) && next.is_some_and(|r| parent_header(r)) {
            group = values[0].clone();
            fields = None;
            parent_row = None;
        } else if values[0].is_empty() && values.get(1).is_none_or(String::is_empty) {
            let boundary = next.is_none()
                || (next.is_some_and(|r| title(r))
                    && indices
                        .get(pos + 2)
                        .is_some_and(|&j| parent_header(&rows[j])));
            if !boundary || !aggregate(&values) {
                return Err(rejected(format!(
                    "Row {number} has no item name and is not a recognised group summary. Correct the source or use the ordinary table layout to preserve this row."
                )));
            }
            fields = None;
        } else if values[0].is_empty()
            && let Some(mapping) = &fields
        {
            if parent_row.is_none() {
                return Err(rejected(format!(
                    "Subitem at row {number} has no preceding parent item."
                )));
            }
            if trim(&values) > mapping.len() + 2 {
                return Err(rejected(format!(
                    "Subitem row {number} contains values beyond its declared header."
                )));
            }
            let mut child = vec![String::new(); headers.len()];
            child[0] = std::mem::take(&mut values[1]);
            for (&target, value) in mapping.iter().zip(values.into_iter().skip(2)) {
                child[target] = value;
            }
            rows[i] = child;
            links.insert(i, (group.clone(), parent_row));
        } else {
            if trim(&values) > parent.len() {
                return Err(rejected(format!(
                    "Item row {number} contains values beyond its declared parent header."
                )));
            }
            fields = None;
            parent_row = Some(number as u32);
            values.truncate(parent.len());
            rows[i] = values;
            links.insert(i, (group.clone(), None));
        }
    }
    rows[first] = headers;
    Ok(first as u32 + 1)
}

#[test]
fn excel_preview_reads_board_export_with_empty_columns() {
    let bytes = crate::history::search_workbook(&[
        (
            "Tasks".into(),
            vec![
                vec!["Name".into(), "".into(), "Done".into()],
                vec!["One, two".into(), "".into(), "true".into()],
            ],
        ),
        (
            "Backlog".into(),
            vec![vec!["Task".into()], vec!["Later".into()]],
        ),
    ])
    .unwrap();
    let preview = parse(&bytes, "Tasks.XLSX", 1).unwrap().preview();
    assert_eq!(preview.sheets, ["Tasks", "Backlog"]);
    assert_eq!(preview.sheet.as_deref(), Some("Tasks"));
    let second = parse_delimited(&bytes, "Tasks.xlsx", 1, None, Some("Backlog"))
        .unwrap()
        .preview();
    assert_eq!(second.rows[0], ["Later"]);
    assert!(parse_delimited(&bytes, "Tasks.xlsx", 1, None, Some("Missing")).is_err());
    assert_eq!(preview.headers, ["Name", "Column 2", "Done"]);
    assert_eq!(preview.rows[0], ["One, two", "", "true"]);
    assert!(parse(b"not an archive", "Tasks.xlsx", 1).is_err());
}
