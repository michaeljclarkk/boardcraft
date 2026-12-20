use super::*;
use crate::{ItemId, automation, store};
use boardcraft_core::{MAXIMUM_FORM_FILES, MAXIMUM_FORM_UPLOAD_BYTES};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormAnswerInput {
    pub column_id: String,
    pub text: Option<String>,
    pub label_id: Option<String>,
    pub people: Option<Vec<String>>,
    pub date: Option<String>,
    pub checked: Option<bool>,
    pub number_text: Option<String>,
    pub label_ids: Option<Vec<String>>,
    pub attachment_ids: Option<Vec<Uuid>>,
    pub timeline_start: Option<String>,
    pub timeline_end: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitBoardForm {
    pub expected_revision: i64,
    pub submission_id: Uuid,
    pub answers: Vec<FormAnswerInput>,
}
#[derive(Clone, Debug)]
pub struct BoardFormUpload {
    pub id: Uuid,
    pub name: String,
    pub content: Vec<u8>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardFormResult {
    pub submission_id: Uuid,
    pub board_id: Uuid,
    pub view_id: Uuid,
    pub item_id: Uuid,
    pub form_revision: i64,
    pub success_title: String,
    pub success_message: String,
    pub submit_again: FormSubmitAgainMode,
}
#[derive(Debug)]
pub enum FormError {
    Rejected { code: &'static str, message: String },
    Database(postgres::Error),
}
impl From<postgres::Error> for FormError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}
fn reject(code: &'static str, message: impl Into<String>) -> FormError {
    FormError::Rejected {
        code,
        message: message.into(),
    }
}
fn invalid(message: impl Into<String>) -> ViewError {
    ViewError::FormInvalid(message.into())
}
fn length(value: &str) -> usize {
    value.encode_utf16().count()
}
fn supports(column: &query::Column) -> bool {
    !column.is_imported_connection
        && !matches!(
            column.legacy_field.as_deref(),
            Some("recorded" | "enteredBy" | "name" | "approved")
        )
        && matches!(
            column.kind.as_str(),
            "text"
                | "status"
                | "people"
                | "date"
                | "checkbox"
                | "number"
                | "dropdown"
                | "timeline"
                | "files"
        )
}

pub(super) fn default_definition(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<BoardFormDefinition, ViewError> {
    let schema = query::Schema::read(db, board, &[])?;
    let mut columns = schema
        .columns
        .values()
        .filter(|column| column.active && supports(column))
        .collect::<Vec<_>>();
    columns.sort_by_key(|column| (column.position, &column.id));
    let mut questions = vec![BoardFormQuestion {
        column_id: "$name".into(),
        title: "Name".into(),
        required: true,
        ..Default::default()
    }];
    for column in columns.into_iter().take(199) {
        questions.push(BoardFormQuestion {
            column_id: column.id.clone(),
            title: column.name.clone(),
            kind: if column.kind == "files" {
                BoardFormQuestionKind::Files
            } else {
                BoardFormQuestionKind::Column
            },
            ..Default::default()
        });
    }
    let name = db
        .query_opt(
            "SELECT name FROM board_policies WHERE board_id=$1",
            &[&board.as_uuid()],
        )
        .map_err(ViewError::Database)?
        .map_or_else(|| "Form".into(), |row| row.get(0));
    let destination=db.query_opt("SELECT id FROM board_groups WHERE board_id=$1 AND active AND NOT deleted ORDER BY position,id LIMIT 1",&[&board.as_uuid()]).map_err(ViewError::Database)?.map_or_else(String::new,|row|row.get(0));
    Ok(BoardFormDefinition {
        title: name,
        destination_group_id: destination,
        questions,
        ..Default::default()
    })
}

pub(super) fn validate_with_schema(
    form: &BoardFormDefinition,
    schema: &query::Schema,
) -> Result<(), ViewError> {
    let color = |value: &str| {
        value.len() == 7
            && value.starts_with('#')
            && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    };
    if form.title.trim().is_empty()
        || length(&form.title) > 240
        || length(&form.description) > 4000
        || form.submit_button_text.trim().is_empty()
        || length(&form.submit_button_text) > 80
        || form.success_title.trim().is_empty()
        || length(&form.success_title) > 240
        || length(&form.success_message) > 4000
        || !color(&form.accent_color)
        || !color(&form.background_color)
    {
        return Err(invalid(
            "Use a form title and success title up to 240 characters, descriptions up to 4,000 and a submit label up to 80.",
        ));
    }
    if form.import_issues.len() > 50 || form.import_issues.iter().any(|issue| length(issue) > 2000)
    {
        return Err(invalid(
            "Form import issues must contain up to 50 descriptions of 2,000 characters.",
        ));
    }
    if length(&form.destination_group_id) > 100
        || (!form.destination_group_id.is_empty()
            && !schema.groups.contains_key(&form.destination_group_id))
    {
        return Err(invalid(
            "Choose a destination group belonging to this board.",
        ));
    }
    let mut earlier: HashMap<&str, &BoardFormQuestion> = HashMap::new();
    if form.questions.is_empty()
        || form.questions.len() > 200
        || form
            .questions
            .iter()
            .map(|q| &q.column_id)
            .collect::<HashSet<_>>()
            .len()
            != form.questions.len()
    {
        return Err(invalid("A form supports 1–200 distinct board questions."));
    }
    if !form
        .questions
        .iter()
        .any(|q| q.column_id == "$name" && q.visible && q.required && q.show_when.is_none())
    {
        return Err(invalid(
            "The item name question must stay visible and required.",
        ));
    }
    for question in &form.questions {
        if length(&question.column_id) > 100
            || question.title.trim().is_empty()
            || length(&question.title) > 240
            || length(&question.description) > 2000
        {
            return Err(invalid(
                "Each question needs a title up to 240 characters and help text up to 2,000.",
            ));
        }
        let column = schema.columns.get(&question.column_id);
        if question.kind == BoardFormQuestionKind::Column
            && question.column_id != "$name"
            && column.is_none_or(|column| {
                column.kind == "files" || (question.visible && !supports(column))
            })
        {
            return Err(invalid(
                "A form question must use a supported writable column on this board.",
            ));
        }
        let files = column.is_some_and(|column| column.kind == "files");
        if (question.column_id == "$name" && question.kind != BoardFormQuestionKind::Column)
            || (question.kind == BoardFormQuestionKind::Files
                && !files
                && !question.column_id.starts_with("$files:"))
            || (question.kind == BoardFormQuestionKind::Signature
                && !files
                && !question.column_id.starts_with("$signature:"))
        {
            return Err(invalid(
                "Use stable file and signature question identities.",
            ));
        }
        if let Some(condition) = &question.show_when {
            if !earlier
                .get(condition.column_id.as_str())
                .is_some_and(|q| q.visible)
            {
                return Err(invalid(
                    "Conditional questions must depend on an earlier visible choice question.",
                ));
            }
            let dependency = schema.columns.get(&condition.column_id);
            if dependency
                .is_none_or(|c| !matches!(c.kind.as_str(), "status" | "checkbox" | "dropdown"))
                || condition.values.is_empty()
                || condition.values.len() > 100
                || condition.values.iter().collect::<HashSet<_>>().len() != condition.values.len()
                || dependency.is_some_and(|c| {
                    condition.values.iter().any(|value| {
                        if c.kind == "checkbox" {
                            !matches!(value.as_str(), "true" | "false")
                        } else {
                            !c.labels.iter().any(|label| label.id == *value)
                        }
                    })
                })
            {
                return Err(invalid(
                    "Choose a status label or checkbox value for the question's condition.",
                ));
            }
        }
        earlier.insert(&question.column_id, question);
    }
    Ok(())
}

pub(super) fn issues(
    db: &mut impl GenericClient,
    board: BoardId,
    form: Option<&BoardFormDefinition>,
) -> Result<Vec<String>, ViewError> {
    let Some(form) = form else {
        return Ok(vec![
            "This form has no saved configuration. Edit the form to configure it.".into(),
        ]);
    };
    let schema = query::Schema::read(db, board, &[])?;
    Ok(issues_with_schema(form, &schema))
}
fn issues_with_schema(form: &BoardFormDefinition, schema: &query::Schema) -> Vec<String> {
    let mut issues = form.import_issues.clone();
    if !schema
        .groups
        .get(&form.destination_group_id)
        .is_some_and(|(_, active)| *active)
    {
        issues.push(
            "The form's destination group is unavailable. Restore it or choose another group."
                .into(),
        );
    }
    for q in form
        .questions
        .iter()
        .filter(|q| q.visible && q.column_id != "$name")
    {
        let column = schema.columns.get(&q.column_id);
        if q.kind == BoardFormQuestionKind::Column
            && column.is_none_or(|c| !c.active || !supports(c))
        {
            issues.push(format!(
                "{}: this column is unavailable. Restore it or hide the question.",
                q.title
            ));
        } else if q.kind != BoardFormQuestionKind::Column
            && column.is_some_and(|c| !c.active || c.kind != "files")
        {
            issues.push(format!(
                "{}: this Files column is unavailable. Restore it or hide the question.",
                q.title
            ));
        }
    }
    issues
}

fn empty(answer: Option<&&FormAnswerInput>) -> bool {
    answer.is_none_or(|a| {
        a.text.as_ref().is_none_or(|text| text.trim().is_empty())
            && a.label_id.is_none()
            && a.people.as_ref().is_none_or(Vec::is_empty)
            && a.label_ids.as_ref().is_none_or(Vec::is_empty)
            && a.attachment_ids.as_ref().is_none_or(Vec::is_empty)
            && a.date.is_none()
            && a.timeline_start.is_none()
            && a.timeline_end.is_none()
            && a.checked != Some(true)
            && a.number_text.is_none()
    })
}
fn fingerprint(answers: &[FormAnswerInput]) -> String {
    let mut canonical = answers.to_vec();
    canonical.sort_by(|a, b| a.column_id.encode_utf16().cmp(b.column_id.encode_utf16()));
    for answer in &mut canonical {
        if let Some(values) = &mut answer.people {
            values.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        }
        if let Some(values) = &mut answer.label_ids {
            values.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        }
        if let Some(values) = &mut answer.attachment_ids {
            values.sort();
        }
    }
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&canonical).expect("form answers serialize"))
    )
}
fn view_error(error: ViewError) -> FormError {
    match error {
        ViewError::Database(error) => FormError::Database(error),
        ViewError::FormInvalid(message) => reject("VALIDATION", message),
        _ => reject(
            "VALIDATION",
            "The form configuration could not be read. Reload and retry.",
        ),
    }
}
fn cell_error(error: store::ColumnError) -> FormError {
    match error {
        store::ColumnError::Database(error) => FormError::Database(error),
        store::ColumnError::TimelineRange => reject(
            "VALIDATION",
            "Choose both timeline dates with the end on or after the start, or clear both dates.",
        ),
        store::ColumnError::NumberFormat | store::ColumnError::NumberInexact => reject(
            "VALIDATION",
            "Use a plain decimal number within the supported precision.",
        ),
        _ => reject(
            "VALIDATION",
            "The value does not match this column's type or available choices.",
        ),
    }
}

pub fn submit_board_form(
    db: &mut postgres::Transaction<'_>,
    board: BoardId,
    view: Uuid,
    actor: Uuid,
    input: &SubmitBoardForm,
    uploads: &[BoardFormUpload],
) -> Result<BoardFormResult, FormError> {
    if input.submission_id.is_nil()
        || input.expected_revision < 1
        || input.answers.is_empty()
        || input.answers.len() > 200
        || input
            .answers
            .iter()
            .map(|a| &a.column_id)
            .collect::<HashSet<_>>()
            .len()
            != input.answers.len()
        || input.answers.iter().any(|a| {
            length(&a.column_id) > 100
                || a.text.as_ref().is_some_and(|v| length(v) > 100000)
                || a.number_text.as_ref().is_some_and(|v| length(v) > 1000)
                || a.label_id.as_ref().is_some_and(|v| length(v) > 100)
                || a.people.as_ref().is_some_and(|v| v.len() > 10000)
                || a.label_ids.as_ref().is_some_and(|v| v.len() > 100)
                || a.attachment_ids.as_ref().is_some_and(|v| v.len() > 10)
        })
        || input
            .answers
            .iter()
            .map(|a| {
                a.text.as_ref().map_or(0, |s| length(s))
                    + a.people
                        .as_ref()
                        .map_or(0, |p| p.iter().map(|s| length(s)).sum::<usize>())
            })
            .sum::<usize>()
            > 1000000
    {
        return Err(reject(
            "VALIDATION",
            "Choose a stable response identity and up to 200 distinct answers within the form limits.",
        ));
    }
    if uploads.len() > MAXIMUM_FORM_FILES
        || uploads.iter().map(|u| u.id).collect::<HashSet<_>>().len() != uploads.len()
        || uploads.iter().map(|u| u.content.len()).sum::<usize>() > MAXIMUM_FORM_UPLOAD_BYTES
    {
        return Err(reject(
            "VALIDATION",
            "A response supports up to 10 files totaling 20 MiB, with each file up to 10 MiB.",
        ));
    }
    let mut prepared = Vec::new();
    for upload in uploads {
        let name=store::prepare_form_file(upload.id,&upload.name,&upload.content).map_err(|_|reject("VALIDATION","Use a stable upload identity, a file name up to 240 characters and 1–10 MiB per file."))?;
        prepared.push((upload.id, name, &upload.content));
    }
    prepared.sort_by_key(|(id, _, _)| *id);
    let upload_hash = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(
                &prepared
                    .iter()
                    .map(|(id, name, content)| (id, name, format!("{:x}", Sha256::digest(content))))
                    .collect::<Vec<_>>()
            )
            .expect("file metadata serializes")
        )
    );
    let request_hash = fingerprint(&input.answers);
    db.query_opt(
        "SELECT id FROM boards WHERE id=$1 FOR UPDATE",
        &[&board.as_uuid()],
    )?
    .ok_or_else(|| reject("NOT_FOUND", "This board is no longer available."))?;
    if let Some(row)=db.query_opt("SELECT board_id,view_id,actor_id,request_hash,upload_hash,item_id,form_revision,success_title,success_message,submit_again FROM form_submissions WHERE id=$1",&[&input.submission_id])? {
        if row.get::<_,Uuid>(0)!=board.as_uuid() || row.get::<_,Uuid>(1)!=view || row.get::<_,Uuid>(2)!=actor
            || row.get::<_,String>(3)!=request_hash || (!uploads.is_empty() && row.get::<_,String>(4)!=upload_hash) {
            return Err(reject("CONFLICT","That response identity was already used for different answers. Start a new response."));
        }
        return Ok(BoardFormResult {submission_id:input.submission_id,board_id:board.as_uuid(),view_id:view,item_id:row.get(5),
            form_revision:row.get(6),success_title:row.get(7),success_message:row.get(8),
            submit_again:if row.get::<_,String>(9)=="button" {FormSubmitAgainMode::Button}else{FormSubmitAgainMode::None}});
    }
    let row=db.query_opt("SELECT settings::text,revision FROM saved_views WHERE board_id=$1 AND id=$2 AND kind='form' AND NOT deleted AND(shared OR created_by=$3)",&[&board.as_uuid(),&view,&actor])?.ok_or_else(||reject("NOT_FOUND","This form is no longer available on this board."))?;
    let revision: i64 = row.get(1);
    if revision != input.expected_revision {
        return Err(reject(
            "CONFLICT",
            "This form changed while you were answering. Your answers are retained; review the latest form before retrying.",
        ));
    }
    let settings: ViewSettings = serde_json::from_str(&row.get::<_, String>(0))
        .map_err(|_| reject("VALIDATION", "This form has no saved configuration."))?;
    let form = settings
        .form
        .ok_or_else(|| reject("VALIDATION", "This form has no saved configuration."))?;
    if !form.accept_responses {
        return Err(reject(
            "INACTIVE",
            "This form is no longer accepting responses. Your answers are retained.",
        ));
    }
    let schema = query::Schema::read(db, board, &[]).map_err(view_error)?;
    validate_with_schema(&form, &schema).map_err(view_error)?;
    let issues = issues_with_schema(&form, &schema);
    if !issues.is_empty() {
        return Err(reject("INACTIVE", issues.join(" ")));
    }
    let answers = input
        .answers
        .iter()
        .map(|answer| (answer.column_id.as_str(), answer))
        .collect::<HashMap<_, _>>();
    let mut visible = HashSet::new();
    for question in &form.questions {
        if !question.visible
            || question.show_when.as_ref().is_some_and(|condition| {
                !visible.contains(condition.column_id.as_str())
                    || !condition.values.iter().any(|value| {
                        answers.get(condition.column_id.as_str()).is_some_and(|a| {
                            a.label_id.as_ref() == Some(value)
                                || a.label_ids
                                    .as_ref()
                                    .is_some_and(|values| values.contains(value))
                                || a.checked
                                    .is_some_and(|checked| checked.to_string() == *value)
                        })
                    })
            })
        {
            continue;
        }
        visible.insert(question.column_id.as_str());
        if question.required && empty(answers.get(question.column_id.as_str())) {
            return Err(reject(
                "VALIDATION",
                format!("{} is required.", question.title),
            ));
        }
    }
    if answers.keys().any(|id| !visible.contains(id)) {
        return Err(reject(
            "VALIDATION",
            "An answer refers to a hidden question or a column outside this form. Review the current questions before submitting.",
        ));
    }
    let attachments = input
        .answers
        .iter()
        .flat_map(|a| a.attachment_ids.as_deref().unwrap_or_default())
        .copied()
        .collect::<Vec<_>>();
    if attachments.iter().copied().collect::<HashSet<_>>().len() != attachments.len()
        || attachments.iter().copied().collect::<HashSet<_>>()
            != uploads.iter().map(|u| u.id).collect()
    {
        return Err(reject(
            "VALIDATION",
            "Reselect the files for this response. Every file must belong to one visible file or signature question.",
        ));
    }
    let mut cells = Vec::new();
    let mut item_name = None;
    for answer in &input.answers {
        let question = form
            .questions
            .iter()
            .find(|q| q.column_id == answer.column_id)
            .expect("visible question");
        let has_files = answer
            .attachment_ids
            .as_ref()
            .is_some_and(|ids| !ids.is_empty());
        let has_scalar = answer.text.is_some()
            || answer.label_id.is_some()
            || answer.people.as_ref().is_some_and(|v| !v.is_empty())
            || answer.label_ids.as_ref().is_some_and(|v| !v.is_empty())
            || answer.date.is_some()
            || answer.checked.is_some()
            || answer.number_text.is_some()
            || answer.timeline_start.is_some()
            || answer.timeline_end.is_some();
        if question.kind != BoardFormQuestionKind::Column {
            if has_scalar {
                return Err(reject(
                    "VALIDATION",
                    format!("{} accepts files only.", question.title),
                ));
            }
            if question.kind == BoardFormQuestionKind::Signature {
                if answer
                    .attachment_ids
                    .as_ref()
                    .is_some_and(|ids| ids.len() > 1)
                {
                    return Err(reject(
                        "VALIDATION",
                        "Use one signature image per signature question.",
                    ));
                }
                for id in answer.attachment_ids.as_deref().unwrap_or_default() {
                    let content = &uploads
                        .iter()
                        .find(|u| u.id == *id)
                        .expect("matched upload")
                        .content;
                    if !content.starts_with(b"\x89PNG\r\n\x1a\n")
                        && !content.starts_with(b"\xff\xd8\xff")
                    {
                        return Err(reject(
                            "VALIDATION",
                            "Signatures must be PNG or JPEG images.",
                        ));
                    }
                }
            }
            continue;
        }
        if has_files {
            return Err(reject(
                "VALIDATION",
                "Files can only answer file or signature questions.",
            ));
        }
        if answer.column_id == "$name" {
            if answer.text.is_none()
                || answer.label_id.is_some()
                || answer.people.as_ref().is_some_and(|v| !v.is_empty())
                || answer.label_ids.as_ref().is_some_and(|v| !v.is_empty())
                || answer.date.is_some()
                || answer.checked.is_some()
                || answer.number_text.is_some()
                || answer.timeline_start.is_some()
                || answer.timeline_end.is_some()
            {
                return Err(reject("VALIDATION", "The item name answer must be text."));
            }
            item_name = answer.text.clone();
            continue;
        }
        let column = &schema.columns[&answer.column_id];
        let wrong = (answer.text.is_some() && column.kind != "text")
            || (answer.label_id.is_some() && column.kind != "status")
            || (answer.people.as_ref().is_some_and(|v| !v.is_empty()) && column.kind != "people")
            || (answer.label_ids.as_ref().is_some_and(|v| !v.is_empty())
                && column.kind != "dropdown")
            || (answer.date.is_some() && column.kind != "date")
            || (answer.checked.is_some() && column.kind != "checkbox")
            || (answer.number_text.is_some() && column.kind != "number")
            || ((answer.timeline_start.is_some() || answer.timeline_end.is_some())
                && column.kind != "timeline");
        if wrong {
            return Err(reject(
                "VALIDATION",
                "The value does not match this column's type.",
            ));
        }
        if let Some(ids) = &answer.people {
            let principals = super::view_principals(db, board, ids).map_err(view_error)?;
            if ids
                .iter()
                .any(|id| !principals.iter().any(|p| p.id == *id && p.eligible))
            {
                return Err(reject(
                    "VALIDATION",
                    "Choose eligible local people or teams for this answer.",
                ));
            }
        }
        if let Some(ids) = &answer.label_ids {
            let active = db
                .query(
                    "SELECT id FROM dropdown_options WHERE column_id=$1 AND NOT archived",
                    &[&Uuid::parse_str(&answer.column_id).expect("column identity")],
                )?
                .into_iter()
                .map(|r| r.get::<_, String>(0))
                .collect::<HashSet<_>>();
            if ids.iter().any(|id| !active.contains(id)) {
                return Err(reject("VALIDATION", "Choose an active dropdown label."));
            }
        }
        let value = match column.kind.as_str() {
            "text" => store::CellValue::Text(answer.text.clone()),
            "status" => store::CellValue::Status(answer.label_id.clone()),
            "people" => {
                store::CellValue::People(answer.people.clone().map(store::PeopleValue::new))
            }
            "date" => store::CellValue::Date(
                answer
                    .date
                    .clone()
                    .map(|date| store::DateValue::new(date, None)),
            ),
            "checkbox" => store::CellValue::Checkbox(answer.checked),
            "number" => store::CellValue::Number(answer.number_text.clone()),
            "dropdown" => {
                store::CellValue::Dropdown(answer.label_ids.clone().map(store::DropdownValue::new))
            }
            "timeline" => match (&answer.timeline_start, &answer.timeline_end) {
                (None, None) => store::CellValue::Timeline(None),
                (Some(start), Some(end)) => store::CellValue::Timeline(Some(
                    store::TimelineValue::new(start.clone(), end.clone()),
                )),
                _ => {
                    return Err(reject(
                        "VALIDATION",
                        "Choose both timeline dates with the end on or after the start, or clear both dates.",
                    ));
                }
            },
            _ => return Err(reject("VALIDATION", "This column is unavailable in forms.")),
        };
        cells.push((
            Uuid::parse_str(&answer.column_id).expect("column identity"),
            value,
        ));
    }
    let item = ItemId::new(input.submission_id).expect("validated submission identity");
    if db
        .query_opt(
            "SELECT id FROM board_items WHERE id=$1",
            &[&input.submission_id],
        )?
        .is_some()
    {
        return Err(reject(
            "CONFLICT",
            "That response identity is already in use. Start a new response.",
        ));
    }
    store::create_group_item(
        db,
        board,
        &form.destination_group_id,
        item,
        actor,
        item_name.as_deref().unwrap_or_default(),
    )
    .map_err(|error| match error {
        store::CreateError::Database(error) => FormError::Database(error),
        _ => reject(
            "VALIDATION",
            "An item needs a valid name and active destination group.",
        ),
    })?;
    for (column, value) in cells {
        let revision = db
            .query_one(
                "SELECT revision FROM board_items WHERE id=$1",
                &[&input.submission_id],
            )?
            .get(0);
        store::save_cell(db, board, column, item, revision, value).map_err(cell_error)?;
    }
    // The complete initial snapshot is one item creation, before automatic effects.
    db.execute(
        "UPDATE board_items SET revision=1 WHERE id=$1",
        &[&input.submission_id],
    )?;
    db.execute(
        "UPDATE item_cells SET revision=1 WHERE board_id=$1 AND item_id=$2",
        &[&board.as_uuid(), &input.submission_id],
    )?;
    db.execute(
        "UPDATE item_field_revisions SET revision=1 WHERE board_id=$1 AND item_id=$2",
        &[&board.as_uuid(), &input.submission_id],
    )?;
    let engine = |error| match error {
        automation::EngineError::Database(error) => FormError::Database(error),
        automation::EngineError::Rejected(message) => reject("VALIDATION", message),
    };
    automation::apply(db, board, item, automation::Event::item_created(actor)).map_err(engine)?;
    for (id, name, content) in prepared {
        let answer = input
            .answers
            .iter()
            .find(|a| {
                a.attachment_ids
                    .as_ref()
                    .is_some_and(|ids| ids.contains(&id))
            })
            .expect("matched answer");
        let column = schema
            .columns
            .get(&answer.column_id)
            .filter(|c| c.kind == "files")
            .map(|_| Uuid::parse_str(&answer.column_id).expect("column identity"));
        store::attach_form_file(db, board, item, column, actor, id, &name, content).map_err(
            |error| match error {
                store::FileError::Database(error) => FormError::Database(error),
                _ => reject(
                    "CONFLICT",
                    "That file identity is already in use. Reselect the files and retry.",
                ),
            },
        )?;
    }
    let again = if form.submit_again == FormSubmitAgainMode::Button {
        "button"
    } else {
        "none"
    };
    db.execute("INSERT INTO form_submissions(id,board_id,view_id,item_id,actor_id,request_hash,upload_hash,form_revision,success_title,success_message,submit_again) VALUES($1,$2,$3,$1,$4,$5,$6,$7,$8,$9,$10)",
        &[&input.submission_id,&board.as_uuid(),&view,&actor,&request_hash,&upload_hash,&revision,&form.success_title,&form.success_message,&again])?;
    Ok(BoardFormResult {
        submission_id: input.submission_id,
        board_id: board.as_uuid(),
        view_id: view,
        item_id: input.submission_id,
        form_revision: revision,
        success_title: form.success_title,
        success_message: form.success_message,
        submit_again: form.submit_again,
    })
}
