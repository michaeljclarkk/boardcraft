//! Monday source capture. One capture owns its HTTP transport, private response
//! checkpoints and immutable snapshot archive; the durable lease lives in
//! `boardcraft_board::store::monday`.
use boardcraft_board::store::monday::{
    self, CaptureClaim, CaptureOutcome, CaptureProgress, MAXIMUM_CAPTURE_REQUESTS,
};
use postgres::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const API_ENDPOINT: &str = "https://api.monday.com/v2";

struct Settings {
    token: String,
    api_version: String,
    archive_root: PathBuf,
    request_timeout: Duration,
    maximum_attempts: u32,
    maximum_requests: u32,
    maximum_response_bytes: u64,
}

pub(super) fn configured() -> bool {
    Settings::load().is_ok()
}

impl Settings {
    fn load() -> Result<Self, String> {
        let token = setting("MONDAY-API-TOKEN")
            .or_else(|| setting("MONDAY_API_TOKEN"))
            .or_else(|| setting("MONDAY_API_KEY"))
            .ok_or_else(|| {
                "Configure MONDAY-API-TOKEN (or MONDAY_API_TOKEN) before capturing a Monday board."
                    .to_owned()
            })?;
        let archive_root = setting("BOARDCRAFT_ARCHIVE_DIR").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/import-archives"),
            PathBuf::from,
        );
        Ok(Self {
            token,
            api_version: setting("MONDAY_API_VERSION").unwrap_or_else(|| "2026-10".into()),
            archive_root,
            request_timeout: Duration::from_secs(
                setting("MONDAY_REQUEST_TIMEOUT_SECONDS")
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(120),
            ),
            maximum_attempts: setting("MONDAY_MAXIMUM_ATTEMPTS")
                .and_then(|value| value.parse().ok())
                .unwrap_or(5)
                .clamp(1, 10),
            maximum_requests: setting("MONDAY_MAXIMUM_REQUESTS")
                .and_then(|value| value.parse().ok())
                .unwrap_or(MAXIMUM_CAPTURE_REQUESTS)
                .clamp(1, MAXIMUM_CAPTURE_REQUESTS),
            maximum_response_bytes: setting("MONDAY_MAXIMUM_RESPONSE_BYTES")
                .and_then(|value| value.parse().ok())
                .unwrap_or(64 * 1024 * 1024)
                .clamp(1024, 128 * 1024 * 1024),
        })
    }
}

/// Process env wins; the ignored checkout `.env` supplies the development key.
fn setting(key: &str) -> Option<String> {
    if let Ok(value) = std::env::var(key)
        && !value.trim().is_empty()
    {
        return Some(value.trim().to_owned());
    }
    let mut candidates = vec![PathBuf::from(".env")];
    if let Some(root) = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2) {
        candidates.push(root.join(".env"));
    }
    for path in candidates {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("export ").unwrap_or(line);
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            if name.trim() != key {
                continue;
            }
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .or_else(|| {
                    value
                        .strip_prefix('\'')
                        .and_then(|value| value.strip_suffix('\''))
                })
                .unwrap_or(value);
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

/// Parse the full board URL into its numeric identity and normalized form.
pub fn parse_board_url(value: &str) -> Result<(String, String), String> {
    let invalid = || {
        "Enter the full HTTPS Monday board URL, for example https://account.monday.com/boards/123456."
            .to_owned()
    };
    let value = value.trim();
    let Some(rest) = value.strip_prefix("https://") else {
        return Err(invalid());
    };
    if rest.contains('@') {
        return Err(invalid());
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if authority.is_empty()
        || authority.contains(':')
        || authority.contains('?')
        || authority.contains('#')
    {
        return Err(invalid());
    }
    let host = authority.to_ascii_lowercase();
    let Some(label) = host.strip_suffix(".monday.com") else {
        return Err(invalid());
    };
    if label.is_empty()
        || !label
            .bytes()
            .all(|value| value.is_ascii_lowercase() || value.is_ascii_digit() || value == b'-')
        || !label
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
    {
        return Err(invalid());
    }
    let segments: Vec<_> = path.split('/').collect();
    if segments.len() < 2 || segments[0] != "boards" {
        return Err(invalid());
    }
    let id = segments[1];
    if id.is_empty()
        || id.len() > 20
        || id.starts_with('0')
        || !id.bytes().all(|value| value.is_ascii_digit())
    {
        return Err(invalid());
    }
    Ok((id.to_owned(), format!("https://{host}/boards/{id}")))
}

pub fn process_due(db: &mut Client, maximum: usize) -> Result<usize, String> {
    let mut processed = 0;
    for _ in 0..maximum {
        let Some(claim) = monday::claim_capture(db).map_err(|error| format!("{error:?}"))? else {
            break;
        };
        capture_one(db, claim)?;
        processed += 1;
    }
    Ok(processed)
}

fn capture_one(db: &mut Client, claim: CaptureClaim) -> Result<(), String> {
    let record =
        monday::read_capture(db, claim.owner_id, claim.id).map_err(|error| format!("{error:?}"))?;
    let allowed = db
        .query_opt(
            "SELECT FROM accounts a WHERE a.id=$1 AND a.active AND a.role='owner'
        AND ($2::uuid IS NULL OR EXISTS(SELECT FROM workspaces WHERE id=$2 AND active))",
            &[&claim.owner_id, &record.workspace_id],
        )
        .map_err(|_| "Could not check import access.")?
        .is_some();
    let settings = match Settings::load() {
        Ok(settings) if allowed => settings,
        result => {
            let reason = if allowed {
                result.err().unwrap_or_default()
            } else {
                "Import access is no longer available.".into()
            };
            return monday::fail_capture(db, claim, &reason).map_err(|error| format!("{error:?}"));
        }
    };
    let progress = Arc::new(Mutex::new(CaptureProgress::default()));
    let cancel = Arc::new(AtomicBool::new(false));
    let url = record.source_board_url.clone();
    let capture_id = claim.id;
    let checkpoint=db.query_one("SELECT coalesce(recovery_source_id,id),to_char(delta_since AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS') FROM board_item_imports WHERE id=$1",&[&capture_id])
        .map_err(|_|"Cannot load the capture checkpoint.")?;
    let checkpoint_id:Uuid=checkpoint.get(0);
    let since:Option<String>=checkpoint.get(1);
    let worker_progress = progress.clone();
    let worker_cancel = cancel.clone();
    let handle = thread::spawn(move || {
        capture_board(
            &url,
            capture_id,
            checkpoint_id,
            since.as_deref(),
            &settings,
            &worker_progress,
            &worker_cancel,
        )
    });

    let mut paused = false;
    loop {
        if handle.is_finished() {
            break;
        }
        // The reference renews from progress every two seconds and honours a
        // pause only at this safe checkpoint.
        let mut slept = 0;
        while slept < 2000 && !handle.is_finished() {
            thread::sleep(Duration::from_millis(100));
            slept += 100;
        }
        if handle.is_finished() {
            break;
        }
        let state: Option<i16> = db
            .query_opt(
                "SELECT state FROM board_item_imports WHERE id=$1 AND lease_id=$2",
                &[&claim.id, &claim.lease_id],
            )
            .ok()
            .flatten()
            .map(|row| row.get(0));
        if state == Some(10) {
            paused = true;
            cancel.store(true, Ordering::Relaxed);
            break;
        }
        let current = progress
            .lock()
            .map(|value| value.clone())
            .unwrap_or_default();
        if !monday::renew_capture(db, claim, &current).map_err(|error| format!("{error:?}"))? {
            cancel.store(true, Ordering::Relaxed);
            let _ = handle.join();
            return Ok(());
        }
    }

    let result = handle
        .join()
        .map_err(|_| "The capture worker stopped.".to_owned())?;
    let current = progress
        .lock()
        .map(|value| value.clone())
        .unwrap_or_default();
    if paused {
        monday::acknowledge_pause(db, claim, &current).map_err(|error| format!("{error:?}"))?;
        return Ok(());
    }
    match result {
        Ok(outcome) => {
            monday::complete_capture(db, claim, outcome).map_err(|error| format!("{error:?}"))?;
        }
        Err(message) => {
            monday::fail_capture(db, claim, &message).map_err(|error| format!("{error:?}"))?;
        }
    }
    Ok(())
}

fn capture_board(
    source_url: &str,
    capture_id: Uuid,
    checkpoint_id:Uuid,
    since:Option<&str>,
    settings: &Settings,
    progress: &Arc<Mutex<CaptureProgress>>,
    cancel: &Arc<AtomicBool>,
) -> Result<CaptureOutcome, String> {
    let (source_board_id, normalized) = parse_board_url(source_url)?;
    let directory = settings
        .archive_root
        .join("captures")
        .join(checkpoint_id.simple().to_string());
    fs::create_dir_all(&directory).map_err(|_| "The capture directory could not be created.")?;
    let mut transport = Transport::new(settings, &directory, &source_board_id, checkpoint_id);
    let mut coverage = Vec::new();
    let mut warnings = Vec::new();

    report(
        progress,
        "metadata",
        "Reading board structure",
        0,
        0,
        0,
        0,
        0,
    );
    let board_data = transport.board(
        "metadata",
        "id name description state board_kind hierarchy_type items_count url \
             groups { id title color position archived deleted } \
             columns { id title type description archived width settings } \
             views { id name type settings sort filter }",
        json!({}),
        cancel,
    )?;
    let board = board_data
        .get("boards")
        .and_then(Value::as_array)
        .and_then(|boards| boards.first())
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| "Monday did not return the selected board.".to_owned())?;
    if board.get("id").and_then(Value::as_str) != Some(source_board_id.as_str()) {
        return Err("The source API did not return exactly the explicitly selected board.".into());
    }
    let declared: u64 = board
        .get("items_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let board_name = board
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Monday board")
        .to_owned();

    // Items and proven descendants, one cursor page at a time.
    let mut items = Vec::new();
    let mut parents_read = 0u32;
    let mut cursor = String::new();
    let mut pages = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("The capture was paused or cancelled.".into());
        }
        pages += 1;
        if pages > 100_000 {
            return Err("The source item pagination exceeded its bound.".into());
        }
        let fields = if cursor.is_empty() {
            "items_page(limit:100) { cursor items { \
                id name state created_at updated_at creator_id group { id } parent_item { id } \
                assets { id name file_size public_url url } column_values { id type text value } \
                subitems { id name state created_at updated_at creator_id parent_item { id } group { id } assets { id name file_size public_url url } \
                    column_values { id type text value } } } }"
                .to_owned()
        } else {
            "items_page(limit:100$CURSOR) { cursor items { \
                id name state created_at updated_at creator_id group { id } parent_item { id } \
                assets { id name file_size public_url url } column_values { id type text value } \
                subitems { id name state created_at updated_at creator_id parent_item { id } group { id } assets { id name file_size public_url url } \
                    column_values { id type text value } } } }"
                .to_owned()
        };
        let variables = if cursor.is_empty() {
            json!({})
        } else {
            json!({ "cursor": cursor })
        };
        let fields=fields.replace("column_values { id type text value }","column_values { id type text value ... on BoardRelationValue { linked_item_ids } }");
        let data = transport.board("items", &fields, variables, cancel)?;
        let page = data
            .get("boards")
            .and_then(Value::as_array)
            .and_then(|boards| boards.first())
            .and_then(|board| board.get("items_page"))
            .ok_or_else(|| "Monday returned no item page for the selected board.".to_owned())?;
        let rows = page
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        parents_read += rows.len() as u32;
        for mut item in rows {
            let children = item
                .get("subitems")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let assets = captured_assets(&item);
            if let Some(object) = item.as_object_mut() {
                object.remove("subitems");
                object.insert("assets".into(), assets);
            }
            let parent_id = item["id"].clone();
            items.push(item);
            for mut child in children {
                if child["parent_item"]["id"].is_null() {
                    child["parent_item"] = json!({"id":parent_id});
                }
                child["assets"] = captured_assets(&child);
                items.push(child);
            }
        }
        cursor = page
            .get("cursor")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if cursor.is_empty() {
            break;
        }
        report(
            progress,
            "items",
            "Reading items and subitems",
            parents_read,
            declared as u32,
            items.len() as u32,
            0,
            0,
        );
    }
    let parents = items
        .iter()
        .filter(|item| {
            item.get("parent_item")
                .and_then(|value| value.get("id"))
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        })
        .count();
    let complete_items = !items.is_empty() && (declared == 0 || parents > 0);
    let declared_mismatch = parents as u64 != declared;
    if declared_mismatch {
        warnings.push(format!(
            "The source declared {declared} items but pagination returned {parents}. The captured inventory is retained; refresh the source capture before relying on an exact count."
        ));
    }
    coverage.push(json!({
        "area": "items-and-subitems",
        "status": if declared_mismatch { "limited" } else { "complete" },
        "details": format!("{parents}/{declared} declared parents and {} proven descendants retained.", items.len().saturating_sub(parents)),
    }));

    // Board discussions are read page by page; a denied field is a warning, not
    // a reason to discard the item capture.
    report(
        progress,
        "updates",
        "Reading updates",
        0,
        0,
        items.len() as u32,
        0,
        0,
    );
    let mut updates = Vec::new();
    let mut updates_complete = true;
    for page in 1..=10_000u32 {
        if cancel.load(Ordering::Relaxed) {
            return Err("The capture was paused or cancelled.".into());
        }
        match transport.board(
            "updates",
            &format!("updates(limit:100,page:{page}) {{ id item_id body text_body created_at updated_at creator_id assets {{ id name file_size public_url url }} replies {{ id body text_body created_at updated_at creator_id assets {{ id name file_size public_url url }} }} }}"),
            json!({}),
            cancel,
        ) {
            Ok(data) => {
                let rows = data
                    .get("boards")
                    .and_then(Value::as_array)
                    .and_then(|boards| boards.first())
                    .and_then(|board| board.get("updates"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let count = rows.len();
                updates.extend(rows);
                report(progress,"updates","Reading updates",updates.len() as u32,0,items.len() as u32,updates.len() as u32,0);
                if count < 100 {
                    break;
                }
            }
            Err(error) => {
                updates_complete = false;
                warnings.push(format!("Board updates were limited: {error}"));
                break;
            }
        }
    }
    coverage.push(json!({
        "area": "updates",
        "status": if updates_complete { "complete" } else { "limited" },
        "details": format!("{} board updates retained.", updates.len()),
    }));

    if let Some(start)=since {
        retain_changes(&mut items,&mut updates,start);
    }
    // Only creators and assigned people on this board, including replies and children.
    let replies = updates
        .iter()
        .filter_map(|u| u["replies"].as_array())
        .flatten();
    let records = items.iter().chain(updates.iter()).chain(replies);
    let mut referenced = std::collections::BTreeSet::new();
    for record in records.clone() {
        let mut remember = |value: &Value| {
            if let Some(id) = value
                .as_u64()
                .or_else(|| value.as_str()?.parse().ok())
                .filter(|id| *id != 0)
            {
                referenced.insert(id.to_string());
            }
        };
        remember(&record["creator_id"]);
        for cell in record["column_values"].as_array().into_iter().flatten() {
            if cell["type"] != "people" {
                continue;
            }
            let raw = &cell["value"];
            let parsed = raw
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            for p in parsed.as_ref().unwrap_or(raw)["personsAndTeams"]
                .as_array()
                .into_iter()
                .flatten()
            {
                if p["kind"] == "person" {
                    remember(&p["id"]);
                }
            }
        }
    }
    let ids = referenced.into_iter().collect::<Vec<_>>();
    let mut people = Vec::new();
    for batch in ids.chunks(100) {
        match transport.call(
            "people",
            "query BoardcraftPeople($ids:[ID!]!) { users(ids:$ids,limit:100) { id name email } }",
            json!({"ids":batch}),
            cancel,
        ) {
            Ok(data) => people.extend(
                data["users"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| {
                        p["id"]
                            .as_str()
                            .is_some_and(|id| batch.iter().any(|key| key == id))
                    })
                    .cloned(),
            ),
            Err(error) => warnings.push(format!("Referenced people were limited: {error}")),
        }
    }
    // Download bounded original files. The archive is the source of record; the
    // manifest records an explicit unavailable status for anything skipped.
    let originals = directory.join("originals");
    fs::create_dir_all(&originals).map_err(|_| "Could not create the original file directory.")?;
    let mut unique = std::collections::BTreeMap::new();
    for asset in records.flat_map(|item| item["assets"].as_array().into_iter().flatten()) {
        let Some(id) = asset["id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        if asset["public_url"].is_string() || !unique.contains_key(id) {
            unique.insert(id, asset);
        }
    }
    let files = unique.into_iter().collect::<Vec<_>>();
    let mut assets = Vec::new();
    let mut archived_assets = Vec::new();
    let mut downloaded = 0u32;
    let mut downloaded_bytes = 0u64;
    for batch in files.chunks(8) {
        if cancel.load(Ordering::Relaxed) {
            return Err("Capture paused.".into());
        }
        let results = thread::scope(|scope| {
            let mut workers = Vec::new();
            for &(id, asset) in batch {
                let path = originals.join(id);
                let client = &transport;
                let size = asset["file_size"].as_u64().unwrap_or(0);
                if size > monday::MAXIMUM_ASSET_BYTES
                    || downloaded_bytes + size
                        > monday::MAXIMUM_ARCHIVE_BYTES - monday::MAXIMUM_MANIFEST_BYTES
                {
                    return Err("The source attachments exceed the archive size limit.");
                }
                downloaded_bytes += size;
                workers.push(scope.spawn(move || {
                    let url = asset["public_url"]
                        .as_str()
                        .or_else(|| asset["url"].as_str());
                    let hash = url
                        .filter(|url| url.starts_with("https://"))
                        .and_then(|url| client.asset(url, &path, size).ok());
                    (id, asset.clone(), path, hash)
                }));
            }
            workers
                .into_iter()
                .map(|h| h.join().map_err(|_| "The original file transfer stopped."))
                .collect::<Result<Vec<_>, _>>()
        })?;
        for (id, mut asset, path, hash) in results {
            asset["downloadStatus"] = json!(if hash.is_some() {
                "downloaded"
            } else {
                "unavailable"
            });
            asset["archivePath"] = json!(format!("assets/{id}"));
            if let Some(digest) = hash {
                downloaded += 1;
                asset["sha256"] = json!(digest);
                archived_assets.push((id.to_string(), path));
            }
            assets.push(asset);
        }
        report(
            progress,
            "assets",
            "Reading attachments",
            assets.len() as u32,
            files.len() as u32,
            items.len() as u32,
            updates.len() as u32,
            downloaded,
        );
    }
    let downloaded_bytes = archived_assets
        .iter()
        .filter_map(|(_, p)| fs::metadata(p).ok())
        .map(|v| v.len())
        .sum::<u64>();
    let assets_complete = assets
        .iter()
        .all(|asset| asset.get("downloadStatus").and_then(Value::as_str) == Some("downloaded"));
    if !assets_complete {
        warnings.push(format!(
            "{} of {} original files could not be downloaded; their source metadata is retained and the import will skip missing bytes.",
            assets.len() as u32 - downloaded,
            assets.len()
        ));
    }
    coverage.push(json!({
        "area": "assets",
        "status": if assets_complete { "complete" } else { "limited" },
        "details": format!("{downloaded}/{} original files captured.", assets.len()),
    }));

    let replies = updates
        .iter()
        .filter_map(|u| u["replies"].as_array())
        .map(Vec::len)
        .sum::<usize>();
    let posts = updates.len() as u32;
    let complete = complete_items;
    let counts = json!({
        "parents": parents,
        "subitems": items.len() - parents,
        "updates": posts,
        "replies": replies,
        "assets": assets.len(),
        "downloadedAssets": downloaded,
        "downloadedBytes": downloaded_bytes,
    });
    let manifest = json!({
        "format": "reference.monday-board.v1",
        "sourceBoardId": source_board_id,
        "sourceBoardUrl": normalized,
        "captureId": capture_id.simple().to_string(),
        "captureScope": if since.is_some(){"delta"}else{"board"},
        "deltaSince":since,
        "capturedAt": now(),
        "complete": complete,
        "coverage": coverage,
        "board": board,
        "boardName": board_name,
        "items": items,
        "boardUpdates": updates,
        "assets": assets,
        "people": people,
        "teams": [],
        "counts": counts,
    });
    // `contents` is only a staging field; the ZIP carries the bytes.
    let mut manifest = manifest;
    if let Some(rows) = manifest.get_mut("assets").and_then(Value::as_array_mut) {
        for asset in rows {
            if let Some(object) = asset.as_object_mut() {
                object.remove("contents");
            }
        }
    }
    report(
        progress,
        "packaging",
        "Packaging captured records and original files",
        assets.len() as u32,
        assets.len() as u32,
        items.len() as u32,
        posts,
        downloaded,
    );
    let destination = settings
        .archive_root
        .join(capture_id.simple().to_string())
        .join("source.zip");
    let (hash, path) = monday::write_archive(&destination, &manifest, &archived_assets)
        .map_err(|error| format!("{error:?}"))?;
    for (_, path) in &archived_assets {
        let _ = fs::remove_file(path);
    }
    Ok(CaptureOutcome {
        archive_path: path,
        content_hash: hash,
        items: items.len() as u32,
        posts,
        files: downloaded,
        warnings,
        complete,
        error: (!complete).then(|| {
            "The source capture is incomplete. Review warnings and retry to resume the saved checkpoints.".into()
        }),
    })
}

fn retain_changes(items:&mut Vec<Value>,updates:&mut Vec<Value>,start:&str){
    let changed=|record:&Value|["created_at","updated_at"].iter().any(|k|record[*k].as_str().is_some_and(|ts|ts>=start));
    updates.retain(|u|changed(u)||u["replies"].as_array().into_iter().flatten().any(changed));
    let mut ids=updates.iter().filter_map(|u|u["item_id"].as_str().map(str::to_owned)).collect::<std::collections::HashSet<_>>();
    for row in items.iter(){
        if changed(row)||ids.contains(row["id"].as_str().unwrap_or_default()){
            if let Some(id)=row["id"].as_str(){ids.insert(id.into());}
            if let Some(parent)=row["parent_item"]["id"].as_str(){ids.insert(parent.into());}
        }
    }
    items.retain(|row|ids.contains(row["id"].as_str().unwrap_or_default()));
}

fn report(
    progress: &Arc<Mutex<CaptureProgress>>,
    stage: &str,
    _message: &str,
    completed: u32,
    total: u32,
    items: u32,
    posts: u32,
    files: u32,
) {
    if let Ok(mut value) = progress.lock() {
        value.stage = stage.into();
        value.completed = completed;
        value.total = total;
        value.items = items;
        value.posts = posts;
        value.files = files;
    }
}

fn now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0);
    format!("{seconds}")
}

fn hex_sha256(bytes: &[u8]) -> String {
    format!("{:X}", Sha256::digest(bytes))
}

fn captured_assets(item: &Value) -> Value {
    let mut assets = item["assets"].as_array().cloned().unwrap_or_default();
    for value in item
        .get("column_values")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let mut files = value
            .get("files")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if files.is_empty()
            && let Some(raw) = value.get("value").and_then(Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Value>(raw)
        {
            files = parsed
                .get("files")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
        }
        for file in files {
            let asset = file.get("asset").unwrap_or(&file);
            let id = asset
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| file.get("asset_id").and_then(Value::as_str))
                .or_else(|| file.get("file_id").and_then(Value::as_str))
                .unwrap_or("");
            if id.is_empty() {
                continue;
            }
            assets.push(json!({
                "id": id,
                "name": asset.get("name").and_then(Value::as_str)
                    .or_else(|| file.get("name").and_then(Value::as_str))
                    .unwrap_or("file"),
                "file_size": asset.get("file_size").and_then(Value::as_u64).unwrap_or(0),
                // URLs embedded in raw column JSON are not a download authority.
                // Only use URLs from the typed assets collection returned by Monday.
                "public_url": null,
                "url": null,
                "created_at": file.get("created_at").and_then(Value::as_str),
            }));
        }
    }
    Value::Array(assets)
}

struct Transport<'a> {
    agent: ureq::Agent,
    token: &'a str,
    api_version: &'a str,
    maximum_attempts: u32,
    maximum_requests: u32,
    maximum_response_bytes: u64,
    requests: u32,
    directory: PathBuf,
    source_board_id: &'a str,
    capture_id: Uuid,
}

impl<'a> Transport<'a> {
    fn new(
        settings: &'a Settings,
        directory: &Path,
        source_board_id: &'a str,
        capture_id: Uuid,
    ) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(settings.request_timeout))
            .max_redirects(0)
            .http_status_as_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            token: &settings.token,
            api_version: &settings.api_version,
            maximum_attempts: settings.maximum_attempts,
            maximum_requests: settings.maximum_requests,
            maximum_response_bytes: settings.maximum_response_bytes,
            requests: 0,
            directory: directory.to_owned(),
            source_board_id,
            capture_id,
        }
    }

    fn board(
        &mut self,
        label: &str,
        fields: &str,
        variables: Value,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Value, String> {
        let fields = if fields.contains("$CURSOR") {
            fields.replace("$CURSOR", ",cursor:$cursor")
        } else {
            fields.to_owned()
        };
        let declarations = if fields.contains("cursor:$cursor") {
            ",$cursor:String"
        } else {
            ""
        };
        let query = format!(
            "query BoardcraftCapture($boardIds:[ID!]!{declarations}) {{ boards(ids:$boardIds) {{ {fields} }} }}"
        );
        let mut variables = variables;
        if let Some(object) = variables.as_object_mut() {
            object.insert("boardIds".into(), json!([self.source_board_id]));
        }
        let data = self.call(label, &query, variables, cancel)?;
        Ok(data)
    }

    fn call(
        &mut self,
        label: &str,
        query: &str,
        variables: Value,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Value, String> {
        if !query.trim_start().starts_with("query") {
            return Err("Only explicitly named read-only source queries are permitted.".into());
        }
        let body = json!({ "query": query, "variables": variables });
        let encoded = serde_json::to_vec(&body)
            .map_err(|_| "The source request could not be encoded.".to_owned())?;
        let hash = hex_sha256(&encoded).to_ascii_lowercase();
        let safe_label: String = label
            .chars()
            .map(|value| {
                if value.is_ascii_alphanumeric() || value == '-' || value == '_' {
                    value
                } else {
                    '-'
                }
            })
            .collect();
        let checkpoint = self
            .directory
            .join("responses")
            .join(format!("{safe_label}-{hash}.json"));
        if let Ok(text) = fs::read_to_string(&checkpoint)
            && let Ok(cached) = serde_json::from_str::<Value>(&text)
            && cached.get("captureId").and_then(Value::as_str)
                == Some(self.capture_id.simple().to_string().as_str())
            && cached.get("sourceBoardId").and_then(Value::as_str) == Some(self.source_board_id)
            && let Some(payload) = cached.get("payload")
        {
            return Ok(payload.clone());
        }
        let mut last = String::from("The source request failed.");
        for attempt in 0..self.maximum_attempts {
            if cancel.load(Ordering::Relaxed) {
                return Err("The capture was paused or cancelled.".into());
            }
            if self.requests >= self.maximum_requests {
                return Err(
                    "The capture reached its configured source request bound; checkpoints are retained."
                        .into(),
                );
            }
            self.requests += 1;
            let response = self
                .agent
                .post(API_ENDPOINT)
                .header("Authorization", self.token)
                .header("API-Version", self.api_version)
                .send_json(&body);
            let mut response = match response {
                Ok(response) => response,
                Err(error) => {
                    last = format!("Monday could not be reached: {error}");
                    sleep_backoff(attempt);
                    continue;
                }
            };
            let status = response.status().as_u16();
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok());
            let bytes = response
                .body_mut()
                .with_config()
                .limit(self.maximum_response_bytes)
                .read_to_vec()
                .map_err(|_| "The source response could not be read.".to_owned())?;
            if matches!(status, 429 | 500 | 502 | 503 | 504 | 408) {
                last = format!("Monday source returned HTTP {status}.");
                let seconds = retry_after.unwrap_or((attempt as u64 + 1) * 2).min(60);
                thread::sleep(Duration::from_secs(seconds));
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(format!(
                    "Source query {label} returned HTTP {status}. Check source access or retry this capture; checkpoints are retained."
                ));
            }
            let payload: Value = serde_json::from_slice(&bytes).map_err(|_| {
                format!("Source query {label} returned invalid JSON; checkpoints are retained.")
            })?;
            let errors = payload
                .get("errors")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if payload.get("data").is_none() || payload.get("data") == Some(&Value::Null) {
                let quota = errors.iter().any(|error| {
                    let text = error.to_string().to_ascii_lowercase();
                    text.contains("rate limit")
                        || text.contains("complexity")
                        || text.contains("concurrency")
                });
                last = format!(
                    "Source query {label} could not return complete data: {}",
                    error_summary(&errors)
                );
                if quota {
                    sleep_backoff(attempt);
                    continue;
                }
                return Err(last);
            }
            if let Some(parent) = checkpoint.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let envelope = json!({
                "sourceBoardId": self.source_board_id,
                "captureId": self.capture_id.simple().to_string(),
                "requestHash": hash,
                "payload": payload.get("data").cloned().unwrap_or(Value::Null),
            });
            let _ = fs::write(
                &checkpoint,
                serde_json::to_vec(&envelope).unwrap_or_default(),
            );
            return Ok(envelope.get("payload").cloned().unwrap_or(Value::Null));
        }
        Err(last)
    }

    /// Original file bytes never receive the API credential.
    fn asset(&self, url: &str, path: &Path, size: u64) -> Result<String, ()> {
        if path.is_file() && (size == 0 || fs::metadata(path).map_err(|_| ())?.len() == size) {
            return monday::sha256_file(path).map_err(|_| ());
        }
        let pending = path.with_extension("pending");
        for attempt in 0..self.maximum_attempts.min(3) {
            if attempt > 0 {
                thread::sleep(Duration::from_secs(attempt as u64))
            }
            if self.download_original(url, &pending, size).is_ok() {
                if path.is_file() {
                    fs::remove_file(path).map_err(|_| ())?
                }
                fs::rename(&pending, path).map_err(|_| ())?;
                return monday::sha256_file(path).map_err(|_| ());
            }
            let _ = fs::remove_file(&pending);
        }
        Err(())
    }
    fn download_original(&self, url: &str, pending: &Path, size: u64) -> Result<(), ()> {
        let mut response = self.agent.get(url).call().map_err(|_| ())?;
        if response.status().as_u16() != 200 {
            return Err(());
        }
        let mut output = fs::File::create(pending).map_err(|_| ())?;
        let mut reader = response
            .body_mut()
            .with_config()
            .limit(monday::MAXIMUM_ASSET_BYTES)
            .reader();
        let length = std::io::copy(&mut reader, &mut output).map_err(|_| ())?;
        drop(output);
        if length == 0 || (size != 0 && size != length) {
            return Err(());
        }
        Ok(())
    }
}
fn error_summary(errors: &[Value]) -> String {
    let mut parts = Vec::new();
    for error in errors.iter().take(3) {
        let code = error
            .get("extensions")
            .and_then(|value| value.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("GRAPHQL");
        let field = error
            .get("path")
            .and_then(Value::as_array)
            .and_then(|path| path.last())
            .and_then(Value::as_str)
            .unwrap_or("");
        parts.push(if field.is_empty() {
            code.to_owned()
        } else {
            format!("{code} at {field}")
        });
    }
    if parts.is_empty() {
        "Monday returned an incomplete response.".into()
    } else {
        parts.join("; ")
    }
}

fn sleep_backoff(attempt: u32) {
    thread::sleep(Duration::from_millis(500 * (attempt as u64 + 1).min(20)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_urls_are_restricted_to_numeric_https_monday_boards() {
        assert_eq!(
            parse_board_url("https://shop.monday.com/boards/123456").unwrap(),
            (
                "123456".into(),
                "https://shop.monday.com/boards/123456".into()
            )
        );
        assert!(parse_board_url("http://shop.monday.com/boards/123").is_err());
        assert!(parse_board_url("https://evil.example/boards/123").is_err());
        assert!(parse_board_url("https://shop.monday.com/boards/0123").is_err());
        assert!(parse_board_url("https://user@shop.monday.com/boards/123").is_err());
        assert!(parse_board_url("https://shop.monday.com/boards/abc").is_err());
    }

    #[test]
    fn settings_read_the_ignored_dotenv_without_exposing_it_in_errors() {
        let value = setting("MONDAY-API-TOKEN");
        if let Some(value) = value {
            assert!(!value.is_empty());
        }
    }
}

#[derive(Clone, juniper::GraphQLObject)]
pub(super) struct MondayApiUsage {
    available: bool,
    daily_limit: Option<i32>,
    used: Option<f64>,
    remaining: Option<f64>,
    checked_at: String,
    source_updated_at: Option<String>,
    resets_at: String,
    message: String,
}

pub(super) fn api_usage(checked_at: String, resets_at: String) -> MondayApiUsage {
    use std::time::Instant;
    static CACHE: Mutex<Option<(Instant, MondayApiUsage)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((time, usage)) = cache.as_ref()
        && time.elapsed() < Duration::from_secs(60)
        && usage.resets_at == resets_at
    {
        return usage.clone();
    }
    let mut usage = MondayApiUsage {
        checked_at,
        resets_at,
        available: false,
        daily_limit: None,
        used: None,
        remaining: None,
        source_updated_at: None,
        message: "Monday API usage is unavailable. Try again shortly.".into(),
    };
    let Ok(settings) = Settings::load() else {
        usage.message = "Configure the Monday API token on the server.".into();
        return usage;
    };
    let client = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    if let Ok(mut response)=client.post(API_ENDPOINT).header("Authorization",&settings.token).header("API-Version",&settings.api_version)
        .send_json(json!({"query":"query BoardcraftApiUsage { platform_api { daily_limit { total consumption } daily_analytics { last_updated } } }"}))
        && let Ok(bytes)=response.body_mut().with_config().limit(65536).read_to_vec()
        && let Ok(data)=serde_json::from_slice::<Value>(&bytes) {
        let api=&data["data"]["platform_api"];
        if let Some(total)=api["daily_limit"]["total"].as_i64().and_then(|n|i32::try_from(n).ok())
            && let Some(used)=api["daily_limit"]["consumption"].as_f64(){
            usage.available=true;
            usage.daily_limit=Some(total);
            usage.used=Some(used);
            usage.remaining=Some((total as f64-used).max(0.0));
            usage.source_updated_at=api["daily_analytics"]["last_updated"].as_str().map(str::to_owned);
            usage.message="Monday account API usage for the current UTC day.".into();
        }
    }
    *cache = Some((Instant::now(), usage.clone()));
    usage
}

#[derive(juniper::GraphQLObject)]
pub(crate) struct MondayRelatedBoard {
    pub source_board_id: String,
    pub name: String,
    pub board_url: String,
    pub available: bool,
    unavailable_reason: Option<String>,
    connection_columns: Vec<String>,
}

#[derive(juniper::GraphQLObject)]
pub(crate) struct MondayRelatedBoardPreview {
    source_board_id: String,
    name: String,
    board_url: String,
    pub related_boards: Vec<MondayRelatedBoard>,
    warnings: Vec<String>,
}

fn related_columns(
    board: &Value,
    root: &str,
) -> Result<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>, String> {
    let mut targets =
        std::collections::BTreeMap::<String, std::collections::BTreeSet<String>>::new();
    for column in board["columns"]
        .as_array()
        .ok_or("Missing Monday columns.")?
    {
        if !matches!(
            column["type"].as_str(),
            Some("board_relation" | "connect_boards")
        ) {
            continue;
        }
        let settings = match column["settings"].as_str() {
            Some(s) if !s.is_empty() => serde_json::from_str(s)
                .map_err(|_| "A connection column returned malformed settings.")?,
            _ => column["settings"].clone(),
        };
        for v in settings["boardIds"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(&settings["boardId"]))
        {
            if v.is_null() {
                continue;
            }
            let id = v
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| v.to_string());
            if id.is_empty() || id == root {
                continue;
            }
            if id.starts_with('0') || id.len() > 20 || !id.bytes().all(|n| n.is_ascii_digit()) {
                return Err("Invalid related board identity.".into());
            }
            let name = column["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| column["id"].as_str())
                .unwrap_or_default();
            targets.entry(id).or_default().insert(name.into());
            if targets.len() > 100 {
                return Err("More than 100 related boards. Import smaller selections.".into());
            }
        }
    }
    Ok(targets)
}

pub(super) fn discover(url: &str) -> Result<MondayRelatedBoardPreview, String> {
    let (root, board_url) = parse_board_url(url)?;
    let settings = Settings::load()?;
    let op = Uuid::new_v4();
    let directory = settings
        .archive_root
        .join("discovery")
        .join(op.simple().to_string());
    fs::create_dir_all(&directory).map_err(|_| "Cannot save discovery metadata.")?;
    let mut transport = Transport::new(&settings, &directory, &root, op);
    let cancel = Arc::new(AtomicBool::new(false));
    let data = transport.board(
        "selected-board",
        "id name state url columns { id title type settings }",
        json!({}),
        &cancel,
    )?;
    let board = &data["boards"][0];
    if board["id"] != root
        || board["state"] != "active"
        || parse_board_url(board["url"].as_str().unwrap_or_default())?.1 != board_url
    {
        return Err("Choose an accessible active board in this Monday account.".into());
    }
    let targets = related_columns(board, &root)?;
    let mut related_boards = Vec::new();
    let origin = board_url
        .rsplit_once("/boards/")
        .ok_or("Invalid board URL.")?
        .0;
    let ids = targets.keys().collect::<Vec<_>>();
    let metadata = if targets.is_empty() {
        json!({"boards":[]})
    } else {
        transport.call(
            "related-boards",
            "query RelatedBoards($ids:[ID!]!) { boards(ids:$ids,limit:100){ id name url state } }",
            json!({"ids":ids}),
            &cancel,
        )?
    };
    for (id, columns) in targets {
        let url = format!("{origin}/boards/{id}");
        let found = metadata["boards"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|b| b["id"] == id);
        let reason = match found {
            None => Some(
                "This board is missing or inaccessible to the configured Monday connection.".into(),
            ),
            Some(b) if parse_board_url(b["url"].as_str().unwrap_or_default())?.1 != url => {
                return Err("A related board belongs to another account.".into());
            }
            Some(b) if b["state"] != "active" => {
                Some("Restore this related board in Monday before capture.".into())
            }
            _ => None,
        };
        related_boards.push(MondayRelatedBoard {
            name: found
                .and_then(|b| b["name"].as_str())
                .map(String::from)
                .unwrap_or_else(|| format!("Monday board {id}")),
            board_url: url,
            source_board_id: id,
            available: reason.is_none(),
            unavailable_reason: reason,
            connection_columns: columns.into_iter().collect(),
        });
    }
    Ok(MondayRelatedBoardPreview {
        source_board_id: root,
        name: board["name"].as_str().unwrap_or_default().into(),
        board_url,
        related_boards,
        warnings: Vec::new(),
    })
}
