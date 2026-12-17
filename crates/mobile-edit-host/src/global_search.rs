use crate::{ApiResult, access, read_json, read_json_limit};
use boardcraft_mobile_edit_client::*;
use postgres::{Client, IsolationLevel, Transaction};
use serde::Serialize;
use tiny_http::Method;
use uuid::Uuid;

mod export;
mod profile;
mod query;
mod tables;

const MAXIMUM_CRITERIA_BYTES: u64 = 128 * 1024;

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
) -> ApiResult {
    let actor = actor?;
    let (path, parameters) = path.split_once('?').unwrap_or((path, ""));
    let read = req.method() == &Method::Get
        || (req.method() == &Method::Post
            && matches!(
                path,
                "/navigation/search" | "/navigation/search/typed" | "/navigation/search/export"
            ));
    let mut transaction = db.build_transaction();
    if read {
        transaction = transaction.isolation_level(IsolationLevel::RepeatableRead);
    }
    let mut tx = transaction.start().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?.id;
    let body = match (req.method(), path) {
        (&Method::Post, "/navigation/search/export") if parameters.is_empty() => {
            let input = accepted_input(&mut tx, read_json_limit(req, MAXIMUM_CRITERIA_BYTES)?)?;
            encode(&export::read(&mut tx, account, input)?)?
        }
        (&Method::Post, "/navigation/search" | "/navigation/search/typed")
            if parameters.is_empty() =>
        {
            let input = accepted_input(&mut tx, read_json_limit(req, MAXIMUM_CRITERIA_BYTES)?)?;
            let mut page = query::read(&mut tx, account, &input)?;
            if input.mode == SearchMode::Classic {
                page.board_tables = tables::read(&mut tx, account, &page.results)?;
            }
            if path.ends_with("/typed") {
                let mut data = serde_json::to_value(page).map_err(|_| 503u16)?;
                for table in data["board_tables"].as_array_mut().ok_or(503u16)? {
                    tables::enrich_items(&mut tx, table)?;
                    tables::enrich_columns(&mut tx, account, table)?;
                }
                encode(&data)?
            } else {
                encode(&page)?
            }
        }
        (&Method::Get, "/navigation/search/home") if parameters.is_empty() => {
            encode(&profile::home(&mut tx, account)?)?
        }
        (&Method::Get, "/navigation/search/suggestions") => {
            let (query, _) = query_parameters(parameters)?;
            encode(&profile::suggestions(&mut tx, account, &query)?)?
        }
        (&Method::Get, "/navigation/search/workspaces") => {
            let (query, offset) = query_parameters(parameters)?;
            let input = accepted_input(
                &mut tx,
                GlobalSearchInput {
                    query,
                    offset,
                    limit: 20,
                    types: vec![SearchResultKind::Workspace],
                    ..GlobalSearchInput::default()
                },
            )?;
            let page = query::read(&mut tx, account, &input)?;
            encode(&SearchScopeChoicePage {
                choices: page
                    .results
                    .into_iter()
                    .map(|result| SearchScopeChoice {
                        id: result
                            .workspace_id
                            .expect("workspace result identity")
                            .to_string(),
                        name: result.title,
                        workspace_id: result.workspace_id,
                        board_id: None,
                    })
                    .collect(),
                total_count: page.total_count,
                has_more: page.has_more,
                offset: page.offset,
            })?
        }
        (&Method::Put, "/navigation/search/saved") if parameters.is_empty() => {
            let saved = read_json_limit::<SavedGlobalSearch>(req, MAXIMUM_CRITERIA_BYTES)?;
            encode(&profile::save(&mut tx, account, saved)?)?
        }
        (&Method::Delete, path)
            if parameters.is_empty() && path.starts_with("/navigation/search/saved/") =>
        {
            let id = path
                .trim_start_matches("/navigation/search/saved/")
                .parse::<Uuid>()
                .map_err(|_| 422u16)?;
            if id.is_nil() {
                return Err(422);
            }
            profile::change(&mut tx, account, |_, profile| {
                profile.saved_searches.retain(|saved| saved.id != id);
                Ok(())
            })?;
            b"true".to_vec()
        }
        (&Method::Put, "/navigation/search/recent") if parameters.is_empty() => {
            let input = accepted_input(&mut tx, read_json_limit(req, MAXIMUM_CRITERIA_BYTES)?)?;
            profile::remember(&mut tx, account, input)?;
            b"true".to_vec()
        }
        (&Method::Delete, "/navigation/search/recent") if parameters.is_empty() => {
            profile::change(&mut tx, account, |_, profile| {
                profile.recent_searches.clear();
                Ok(())
            })?;
            b"true".to_vec()
        }
        (&Method::Put, "/navigation/search/preference") if parameters.is_empty() => {
            let value = read_json::<bool>(req)?;
            profile::change(&mut tx, account, |_, profile| {
                profile.use_quick_search_for_toolbar = value;
                Ok(())
            })?;
            b"true".to_vec()
        }
        _ => return Err(404),
    };
    tx.commit().map_err(unavailable)?;
    Ok((body, None))
}

fn query_parameters(parameters: &str) -> Result<(String, usize), u16> {
    let mut query = None;
    let mut offset = None;
    for parameter in parameters.split('&') {
        match parameter.split_once('=') {
            Some(("query", value)) if query.is_none() => {
                query = Some(
                    percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| 422u16)?
                        .into_owned(),
                );
            }
            Some(("offset", value)) if offset.is_none() => {
                offset = Some(value.parse::<usize>().map_err(|_| 422u16)?);
            }
            _ => return Err(422),
        }
    }
    Ok((query.ok_or(422u16)?, offset.unwrap_or_default()))
}

fn accepted_query(query: &str) -> Result<&str, u16> {
    if query.encode_utf16().count() > 240 || query.chars().any(char::is_control) {
        return Err(422);
    }
    Ok(query.trim())
}

fn accepted_input(
    tx: &mut Transaction<'_>,
    mut input: GlobalSearchInput,
) -> Result<GlobalSearchInput, u16> {
    input.query = accepted_query(&input.query)?.to_owned();
    if input.offset > 1_000_000
        || !(1..=100).contains(&input.limit)
        || input.workspace_ids.len() > 100
        || input.workspace_ids.iter().any(Uuid::is_nil)
        || input.board_ids.len() > 100
        || input.board_ids.iter().any(Uuid::is_nil)
        || !valid_keys(&input.group_ids, 100)
        || !valid_keys(&input.person_ids, 200)
    {
        return Err(422);
    }
    if input.date_from.is_some() || input.date_to.is_some() {
        if let (Some(from), Some(to)) = (&input.date_from, &input.date_to)
            && from > to
        {
            return Err(422);
        }
        for date in [&input.date_from, &input.date_to].into_iter().flatten() {
            if date.len() != 10
                || date.starts_with("0000")
                || !date.bytes().enumerate().all(|(index, byte)| match index {
                    4 | 7 => byte == b'-',
                    _ => byte.is_ascii_digit(),
                })
                || !tx
                    .query_one("SELECT pg_input_is_valid($1,'date')", &[date])
                    .map_err(unavailable)?
                    .get::<_, bool>(0)
            {
                return Err(422);
            }
        }
        if input.date_to.as_deref() == Some("9999-12-31") {
            return Err(422);
        }
    }
    fn deduplicate<T: Ord>(values: &mut Vec<T>) {
        values.sort_unstable();
        values.dedup();
    }
    deduplicate(&mut input.types);
    deduplicate(&mut input.workspace_ids);
    deduplicate(&mut input.board_ids);
    deduplicate(&mut input.group_ids);
    deduplicate(&mut input.person_ids);
    deduplicate(&mut input.post_filters);
    deduplicate(&mut input.file_types);
    Ok(input)
}

fn valid_keys(keys: &[String], limit: usize) -> bool {
    keys.len() <= 100
        && keys.iter().all(|key| {
            !key.trim().is_empty()
                && key.encode_utf16().count() <= limit
                && !key.chars().any(char::is_control)
        })
}

fn encode<T: Serialize>(data: &T) -> Result<Vec<u8>, u16> {
    serde_json::to_vec(data).map_err(|_| 503)
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!(
        "global search unavailable: {}",
        error
            .as_db_error()
            .map_or("connection error", |error| error.message())
    );
    503
}
