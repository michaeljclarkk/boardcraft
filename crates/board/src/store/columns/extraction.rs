use super::{
    BoardId, CellValue, ColumnError, ItemId, TypedCell, board_revision, save_cell, valid_date,
};
use postgres::{GenericClient, Row, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

const SOURCE_LIMIT: usize = 100_000;
pub const EXTRACTION_NOT_CONFIGURED_MESSAGE: &str = "AI extraction uses the configured OpenAI model. Set ExtractInfo:ApiKey and ExtractInfo:Model on the server; local extraction modes need no service.";
const STALE: &str = "The item or extraction settings changed. Reload and run extraction again before saving; your suggested value is retained.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i16)]
pub enum ExtractionMode {
    NamedField,
    Email,
    Phone,
    Url,
    Number,
    Date,
    Ai,
}

impl ExtractionMode {
    fn read(key: i16) -> Option<Self> {
        [
            Self::NamedField,
            Self::Email,
            Self::Phone,
            Self::Url,
            Self::Number,
            Self::Date,
            Self::Ai,
        ]
        .get(usize::try_from(key).ok()?)
        .copied()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractionSettings {
    /// The nil UUID identifies the board's fixed Item column.
    pub source_column_id: Uuid,
    pub mode: ExtractionMode,
    pub instructions: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractionResult {
    pub text: String,
    pub found: bool,
    pub item_revision: i64,
    pub column_revision: i64,
    pub source_name: String,
}

#[derive(Debug)]
pub enum ExtractionError {
    Missing(&'static str),
    Invalid(&'static str),
    Conflict(&'static str),
    Unavailable(&'static str),
    Cell(ColumnError),
    Database(postgres::Error),
}

impl From<postgres::Error> for ExtractionError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

pub(super) fn read_settings(row: &Row) -> Option<ExtractionSettings> {
    Some(ExtractionSettings {
        source_column_id: row.get::<_, Option<Uuid>>("extraction_source_column_id")?,
        mode: ExtractionMode::read(row.get::<_, Option<i16>>("extraction_mode")?)?,
        instructions: row.get("extraction_instructions"),
    })
}

fn source_column(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    settings: &ExtractionSettings,
) -> Result<(String, String), ColumnError> {
    if settings.source_column_id == column
        || settings.instructions.contains('\0')
        || settings.instructions.encode_utf16().count() > 2_000
    {
        return Err(ColumnError::Extraction(
            "Choose another source column and extraction instructions up to 2,000 characters.",
        ));
    }
    if matches!(
        settings.mode,
        ExtractionMode::NamedField | ExtractionMode::Ai
    ) && settings.instructions.trim().is_empty()
    {
        return Err(ColumnError::Extraction(
            "Enter the field name or AI extraction instructions.",
        ));
    }
    if settings.source_column_id.is_nil() {
        return Ok(("Item".into(), "name".into()));
    }
    db.query_opt(
        "SELECT title,kind FROM board_columns WHERE board_id=$1 AND id=$2 AND state=0
         AND kind IN ('text','doc','files') FOR SHARE",
        &[&board.as_uuid(), &settings.source_column_id],
    )?
    .map(|row| (row.get(0), row.get(1)))
    .ok_or(ColumnError::Extraction(
        "Choose an active Text, Doc or Files column on this board.",
    ))
}

pub(super) fn validate_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    settings: &ExtractionSettings,
) -> Result<(), ColumnError> {
    source_column(db, board, column, settings).map(|_| ())
}

pub(super) fn write_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    settings: &ExtractionSettings,
) -> Result<(), ColumnError> {
    db.execute(
        "UPDATE board_columns SET extraction_source_column_id=$3,extraction_mode=$4,
         extraction_instructions=$5 WHERE board_id=$1 AND id=$2",
        &[
            &board.as_uuid(),
            &column,
            &settings.source_column_id,
            &(settings.mode as i16),
            &settings.instructions,
        ],
    )?;
    Ok(())
}

fn target_settings(
    db: &mut impl GenericClient,
    board: BoardId,
    column: Uuid,
    expected: i64,
) -> Result<Option<ExtractionSettings>, ExtractionError> {
    board_revision(db, board).map_err(ExtractionError::Cell)?;
    let row = db.query_opt(
        "SELECT revision,extraction_source_column_id,extraction_mode,extraction_instructions
         FROM board_columns WHERE board_id=$1 AND id=$2 AND state=0 AND kind='extract_info' FOR SHARE",
        &[&board.as_uuid(), &column],
    )?.ok_or(ExtractionError::Missing("Choose an active Extract info column on this board."))?;
    if row.get::<_, i64>(0) != expected {
        return Err(ExtractionError::Conflict(STALE));
    }
    Ok(read_settings(&row))
}

fn item_snapshot(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    write: bool,
) -> Result<Option<Row>, ExtractionError> {
    let lock = if write {
        "FOR UPDATE OF i FOR SHARE OF g"
    } else {
        "FOR SHARE OF i,g"
    };
    Ok(db.query_opt(
        &format!(
            "SELECT i.revision,i.title,g.active AND (i.parent_item_id IS NULL OR EXISTS(
             SELECT 1 FROM board_items p WHERE p.board_id=i.board_id AND p.id=i.parent_item_id
             AND p.state=0 FOR SHARE))
         FROM board_items i JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
         WHERE i.board_id=$1 AND i.id=$2 AND i.state=0 {lock}"
        ),
        &[&board.as_uuid(), &item.as_uuid()],
    )?)
}

pub fn run_extraction(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    column: Uuid,
    expected_revision: i64,
    expected_column_revision: i64,
) -> Result<ExtractionResult, ExtractionError> {
    let settings = target_settings(db, board, column, expected_column_revision)?.ok_or(
        ExtractionError::Invalid("Configure this column's extraction source first."),
    )?;
    let (source_name, kind) =
        source_column(db, board, column, &settings).map_err(ExtractionError::Cell)?;
    let item_row = item_snapshot(db, board, item, false)?
        .ok_or(ExtractionError::Missing("This item is unavailable."))?;
    if !item_row.get::<_, bool>(2) {
        return Err(ExtractionError::Invalid(
            "Restore the item's group or parent before extracting information.",
        ));
    }
    if item_row.get::<_, i64>(0) != expected_revision {
        return Err(ExtractionError::Conflict(STALE));
    }
    let source = match kind.as_str() {
        "name" => item_row.get(1),
        "files" => file_text(db, board, item, &settings)?,
        _ => {
            let raw = db.query_opt(
                "SELECT text_value FROM item_cells WHERE board_id=$1 AND item_id=$2 AND column_id=$3",
                &[&board.as_uuid(), &item.as_uuid(), &settings.source_column_id],
            )?.and_then(|row| row.get::<_, Option<String>>(0)).unwrap_or_default();
            if kind == "doc" {
                document_text(&raw)
            } else {
                raw
            }
        }
    };
    if source.encode_utf16().count() > SOURCE_LIMIT {
        return Err(ExtractionError::Invalid(
            "The extraction source is limited to 100,000 characters.",
        ));
    }
    let text = local_matches(db, &source, &settings)?;
    Ok(ExtractionResult {
        found: !text.is_empty(),
        text,
        item_revision: expected_revision,
        column_revision: expected_column_revision,
        source_name,
    })
}

pub fn save_extracted_value(
    db: &mut Transaction<'_>,
    board: BoardId,
    item: ItemId,
    column: Uuid,
    expected_revision: i64,
    expected_column_revision: i64,
    text: &str,
) -> Result<(TypedCell, CellValue), ExtractionError> {
    if let Some(settings) = target_settings(db, board, column, expected_column_revision)? {
        validate_settings(db, board, column, &settings).map_err(ExtractionError::Cell)?;
    }
    let row = item_snapshot(db, board, item, true)?.ok_or(ExtractionError::Conflict(STALE))?;
    if row.get::<_, i64>(0) != expected_revision || !row.get::<_, bool>(2) {
        return Err(ExtractionError::Conflict(STALE));
    }
    save_cell(
        db,
        board,
        column,
        item,
        expected_revision,
        CellValue::ExtractInfo(Some(text.to_owned())),
    )
    .map_err(ExtractionError::Cell)
}

fn file_text(
    db: &mut impl GenericClient,
    board: BoardId,
    item: ItemId,
    settings: &ExtractionSettings,
) -> Result<String, ExtractionError> {
    let files = db.query(
        "SELECT id,name,content_type,size FROM column_files
         WHERE board_id=$1 AND item_id=$2 AND column_id=$3 AND NOT deleted
         ORDER BY created_at,id LIMIT 11",
        &[
            &board.as_uuid(),
            &item.as_uuid(),
            &settings.source_column_id,
        ],
    )?;
    if files.len() > 10
        || files.iter().map(|row| row.get::<_, i64>(3)).sum::<i64>() > 20 * 1024 * 1024
    {
        return Err(ExtractionError::Invalid(
            "Extract from at most 10 files totaling 20 MiB. Move extra files to another column first.",
        ));
    }
    if settings.mode == ExtractionMode::Ai {
        return Err(ExtractionError::Unavailable(
            EXTRACTION_NOT_CONFIGURED_MESSAGE,
        ));
    }
    if files.iter().any(|row| {
        let name: &str = row.get(1);
        let content_type: &str = row.get(2);
        !content_type.to_ascii_lowercase().starts_with("text/")
            && !name.rsplit_once('.').is_some_and(|(_, ext)| {
                ["txt", "csv", "json", "md", "xml"]
                    .iter()
                    .any(|known| ext.eq_ignore_ascii_case(known))
            })
    }) {
        return Err(ExtractionError::Invalid(
            "Local extraction reads text, CSV, JSON and Markdown files. Choose AI instructions for PDFs or images.",
        ));
    }
    let ids: Vec<Uuid> = files.iter().map(|row| row.get(0)).collect();
    let mut text = String::new();
    for (index, row) in db
        .query(
            "SELECT content FROM column_files WHERE id=ANY($1) ORDER BY created_at,id",
            &[&ids],
        )?
        .into_iter()
        .enumerate()
    {
        if index != 0 {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(row.get::<_, &[u8]>(0)));
    }
    Ok(text)
}

fn local_matches(
    db: &mut impl GenericClient,
    text: &str,
    settings: &ExtractionSettings,
) -> Result<String, ExtractionError> {
    let field_pattern;
    let pattern = match settings.mode {
        ExtractionMode::NamedField => {
            let mut escaped = String::new();
            for character in settings.instructions.trim().chars() {
                if "\\.^$|?*+()[]{}".contains(character) {
                    escaped.push('\\');
                }
                escaped.push(character);
            }
            field_pattern = format!(r"^\s*{escaped}\s*[:=]\s*([^\r\n]+)");
            &field_pattern
        }
        ExtractionMode::Email => r"\y[A-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[A-Z0-9-]+(?:\.[A-Z0-9-]+)+\y",
        ExtractionMode::Phone => r"(?<!\w)\+?\d[\d ()-]{6,}\d(?!\w)",
        ExtractionMode::Url => r#"https?://[^\s<>"']+"#,
        ExtractionMode::Number => r"(?<![\w.])[-+]?\d+(?:,\d{3})*(?:\.\d+)?(?![\w.])",
        ExtractionMode::Date => r"\y\d{4}-\d{2}-\d{2}\y",
        ExtractionMode::Ai => {
            return Err(ExtractionError::Unavailable(
                EXTRACTION_NOT_CONFIGURED_MESSAGE,
            ));
        }
    };
    let mut seen = HashSet::new();
    let matches = db.query(
        "SELECT m[1] FROM regexp_matches($1,$2,'gim') m",
        &[&text, &pattern],
    )?;
    Ok(matches
        .iter()
        .filter_map(|row| {
            let raw: &str = row.get(0);
            let matched = raw.trim();
            (settings.mode != ExtractionMode::Date || valid_date(matched))
                .then_some(matched)
                .filter(|matched| seen.insert(matched.to_lowercase()))
        })
        .take(50)
        .collect::<Vec<_>>()
        .join(", "))
}

fn document_text(mut html: &str) -> String {
    let mut text = String::new();
    while let Some(start) = html.find('<') {
        append_document_text(&mut text, &html[..start]);
        html = &html[start..];
        if !html
            .as_bytes()
            .get(1)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'/' | b'!' | b'?'))
        {
            text.push('<');
            html = &html[1..];
            continue;
        }
        if let Some(comment) = html.strip_prefix("<!--") {
            html = comment.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        let mut quoted = None;
        let Some(end) =
            html.char_indices()
                .find_map(|(index, character)| match (quoted, character) {
                    (None, '>') => Some(index),
                    (None, '\'' | '"') => {
                        quoted = Some(character);
                        None
                    }
                    (Some(current), quote) if current == quote => {
                        quoted = None;
                        None
                    }
                    _ => None,
                })
        else {
            break;
        };
        let closing = html.starts_with("</");
        let tag = html[1..end]
            .split(|ch: char| ch.is_whitespace() || ch == '/')
            .find(|part| !part.is_empty())
            .unwrap_or("")
            .to_ascii_lowercase();
        html = &html[end + 1..];
        if !closing && matches!(tag.as_str(), "head" | "script" | "style") {
            let close = format!("</{tag}");
            html = html
                .as_bytes()
                .windows(close.len() + 1)
                .position(|window| {
                    window[..close.len()].eq_ignore_ascii_case(close.as_bytes())
                        && (window[close.len()] == b'>'
                            || window[close.len()].is_ascii_whitespace())
                })
                .and_then(|start| html[start..].split_once('>').map(|(_, rest)| rest))
                .unwrap_or("");
        } else if matches!(
            tag.as_str(),
            "p" | "div"
                | "br"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "li"
                | "tr"
                | "td"
                | "th"
                | "blockquote"
                | "pre"
                | "section"
                | "article"
        ) {
            text.push('\n');
        }
    }
    append_document_text(&mut text, html);
    text
}

fn append_document_text(text: &mut String, mut html: &str) {
    while let Some((before, rest)) = html.split_once('&') {
        text.push_str(before);
        if let Some(end) = rest.bytes().take(13).position(|byte| byte == b';') {
            let (entity, after) = (&rest[..end], &rest[end + 1..]);
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .and_then(|digits| u32::from_str_radix(digits, 16).ok())
                    .or_else(|| {
                        entity
                            .strip_prefix('#')
                            .and_then(|digits| digits.parse().ok())
                    })
                    .and_then(char::from_u32)
                    .filter(|character| *character != '\0'),
            };
            if let Some(character) = decoded {
                text.push(character);
                html = after;
                continue;
            }
        }
        text.push('&');
        html = rest;
    }
    text.push_str(html);
}
