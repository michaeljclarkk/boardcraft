//! Read Monday account export ZIPs and publish their workbooks.
use super::{ItemImportError, rejected};
use crate::store::item_import::csv::{Workbook, workbook_rows};
use std::{
    collections::{BTreeMap, HashSet},
    fs::File,
    io::{self, Read},
    path::Path,
};
use zip::ZipArchive;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

pub struct AccountArchive {
    archive: ZipArchive<File>,
    assets: HashMap<String, (usize, String)>,
    pub boards: BTreeMap<String, usize>,
    pub updates: BTreeMap<String, usize>,
    pub roster: Vec<BTreeMap<String, String>>,
    roster_rows: Vec<usize>,
}

fn invalid() -> ItemImportError {
    rejected("The account ZIP is damaged or unreadable. Export a fresh copy and retry.")
}

impl AccountArchive {
    /// Keep the archive alive while the native response consumes this one entry.
    pub fn stream_entry(
        path: &Path,
        name: &str,
        send: impl FnOnce(&mut dyn Read, u64),
    ) -> Result<(), ItemImportError> {
        let mut archive =
            ZipArchive::new(File::open(path).map_err(|_| invalid())?).map_err(|_| invalid())?;
        let entry = archive
            .by_name(name)
            .map_err(|_| rejected("The exported file is unavailable."))?;
        let size = entry.size();
        if !entry.is_file()
            || entry.name().map_err(|_| invalid())?.as_ref() != name
            || size > 4 * GIB
        {
            return Err(rejected("Choose an exported file up to 4 GiB."));
        }
        send(&mut entry.take(size), size);
        Ok(())
    }

    /// Read a single original entry by its exact ZIP name. Never extract to disk.
    pub fn download(path: &Path, name: &str) -> Result<Vec<u8>, ItemImportError> {
        const LIMIT: u64 = 50 * MIB;
        let mut archive =
            ZipArchive::new(File::open(path).map_err(|_| invalid())?).map_err(|_| invalid())?;
        let entry = archive
            .by_name(name)
            .map_err(|_| rejected("The exported file is unavailable."))?;
        let size = entry.size();
        if !entry.is_file() || entry.name().map_err(|_| invalid())?.as_ref() != name {
            return Err(rejected("Select a file in the export."));
        }
        if size > LIMIT {
            return Err(rejected(
                "Export downloads support individual files up to 50 MiB.",
            ));
        }
        let mut bytes = Vec::with_capacity(size as usize);
        entry
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid())?;
        if bytes.len() as u64 != size {
            return Err(invalid());
        }
        Ok(bytes)
    }

    pub fn workspace_id(digest: &str) -> Uuid {
        super::stable(Uuid::nil(), "monday-account", digest)
    }

    /// Read only ZIP directory metadata, without decompressing the export.
    pub fn files(
        path: &Path,
        search: &str,
        offset: usize,
    ) -> Result<Vec<(String, u64)>, ItemImportError> {
        let mut archive =
            ZipArchive::new(File::open(path).map_err(|_| invalid())?).map_err(|_| invalid())?;
        let mut rows = Vec::new();
        let mut skip = offset;
        let needle = search.to_lowercase();
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(|_| invalid())?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|_| invalid())?.into_owned();
            if !name.to_lowercase().contains(&needle) {
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            rows.push((name, entry.size()));
            if rows.len() == 101 {
                break;
            }
        }
        Ok(rows)
    }

    pub fn open(
        path: &Path,
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<Self, ItemImportError> {
        let file = File::open(path).map_err(|_| invalid())?;
        if file.metadata().map_err(|_| invalid())?.len() > 128 * GIB {
            return Err(rejected("Choose an account ZIP up to 128 GiB."));
        }
        let mut archive = ZipArchive::new(file).map_err(|_| invalid())?;
        let count = archive.len();
        if !(1..=500_000).contains(&count) {
            return Err(rejected(
                "The account ZIP must contain between 1 and 500,000 entries.",
            ));
        }
        let mut paths = HashSet::new();
        let mut boards = BTreeMap::new();
        let mut assets = HashMap::new();
        let mut updates = BTreeMap::new();
        let mut total = 0;
        let mut team = None;
        let mut buffer = vec![0u8; 256 * 1024];
        for index in 0..count {
            let mut entry = archive.by_index(index).map_err(|_| invalid())?;
            let name = entry.name().map_err(|_| invalid())?.into_owned();
            if name.is_empty()
                || name.len() > 4096
                || name.starts_with('/')
                || name.contains('\\')
                || name.chars().any(char::is_control)
                || name.split('/').any(|s| matches!(s, "." | ".."))
                || !paths.insert(name.clone())
            {
                return Err(rejected("The account ZIP contains ambiguous entry names."));
            }
            let size = entry.size();
            if size > 4 * GIB || size > 256 * GIB - total {
                return Err(rejected(
                    "The expanded account ZIP exceeds the supported import size.",
                ));
            }
            total += size;
            let (folder, leaf) = name.split_once('/').unwrap_or(("", name.as_str()));
            let folder = folder.to_ascii_lowercase();
            if folder == "assets"
                && let Some((id, file_name)) =
                    leaf.rsplit('/').next().unwrap_or_default().split_once('_')
                && numeric(id)
                && assets
                    .insert(id.to_owned(), (index, file_name.to_owned()))
                    .is_some()
            {
                return Err(rejected(format!("Multiple files have asset ID {id}.")));
            }
            if !entry.is_dir() && matches!(folder.as_str(), "boards" | "updates" | "team") {
                if size > 128 * MIB
                    || leaf.contains('/')
                    || !leaf.to_ascii_lowercase().ends_with(".xlsx")
                {
                    return Err(rejected(format!(
                        "Expected a workbook up to 128 MiB in {folder}."
                    )));
                }
                if folder == "team" {
                    if team.replace(index).is_some() {
                        return Err(rejected(
                            "The account ZIP contains multiple team workbooks.",
                        ));
                    }
                } else {
                    let (id, title) = leaf
                        .split_once('_')
                        .ok_or_else(|| rejected("A workbook is missing its source board ID."))?;
                    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) || title.len() <= 5
                    {
                        return Err(rejected(
                            "A workbook has an invalid source board ID or title.",
                        ));
                    }
                    let dest = if folder == "boards" {
                        &mut boards
                    } else {
                        &mut updates
                    };
                    if dest.insert(id.to_owned(), index).is_some() {
                        return Err(rejected(format!(
                            "Multiple {folder} workbooks identify board {id}."
                        )));
                    }
                }
            }
            // Read to EOF to check each CRC before publishing any accounts or boards.
            let mut read = 0;
            loop {
                if !progress(index, count) {
                    return Err(rejected("Account import cancelled."));
                }
                let n = entry.read(&mut buffer).map_err(|_| invalid())?;
                if n == 0 {
                    break;
                }
                read += n as u64;
                if read > size {
                    return Err(invalid());
                }
            }
            if read != size {
                return Err(invalid());
            }
        }
        if boards.is_empty() {
            return Err(rejected("The ZIP has no recognized board workbooks."));
        }
        if updates.keys().any(|id| !boards.contains_key(id)) {
            return Err(rejected("An update workbook has no matching source board."));
        }
        let mut result = Self {
            archive,
            assets,
            boards,
            updates,
            roster: Vec::new(),
            roster_rows: Vec::new(),
        };
        if let Some(index) = team {
            let rows = result.workbook(index)?.rows;
            let headers = rows
                .get(1)
                .ok_or_else(|| rejected("Missing roster headers on row 2."))?;
            if !["Name", "Email"]
                .iter()
                .all(|&h| headers.iter().any(|s| s == h))
                || headers.iter().collect::<HashSet<_>>().len() != headers.len()
            {
                return Err(rejected(
                    "Unrecognized or duplicate roster headers on row 2.",
                ));
            }
            for (index, row) in rows
                .iter()
                .enumerate()
                .skip(2)
                .filter(|(_, r)| r.iter().any(|s| !s.is_empty()))
            {
                result.roster_rows.push(index + 1);
                result.roster.push(
                    headers
                        .iter()
                        .enumerate()
                        .map(|(i, h)| (h.clone(), row.get(i).cloned().unwrap_or_default()))
                        .collect(),
                );
            }
        }
        if !progress(count, count) {
            return Err(rejected("Account import cancelled."));
        }
        Ok(result)
    }

    fn workbook(&mut self, index: usize) -> Result<Workbook, ItemImportError> {
        let entry = self.archive.by_index(index).map_err(|_| invalid())?;
        if entry.size() > 128 * MIB {
            return Err(rejected("A workbook exceeds the 128 MiB limit."));
        }
        let mut bytes = Vec::new();
        io::copy(&mut entry.take(128 * MIB + 1), &mut bytes).map_err(|_| invalid())?;
        workbook_rows(&bytes)
    }
}

use postgres::Transaction;
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

fn numeric(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit())
}

impl AccountArchive {
    fn bind_roster(
        &self,
        tx: &mut Transaction<'_>,
        run: Uuid,
        actor: Uuid,
        subdomain: &str,
    ) -> Result<HashMap<String, Uuid>, ItemImportError> {
        let mut candidates = BTreeMap::new();
        let mut names = HashMap::<String, HashSet<String>>::new();
        for (i, row) in self.roster.iter().enumerate() {
            let name = row["Name"].trim();
            if name.is_empty() {
                continue;
            }
            let email = row["Email"].trim().to_lowercase();
            let key = if email.is_empty() {
                format!("row:{run}:{}", self.roster_rows[i])
            } else {
                format!("email:{email}")
            };
            names
                .entry(name.to_owned())
                .or_default()
                .insert(key.clone());
            candidates.entry(key).or_insert((name.to_owned(), email));
        }
        let bound = super::bind_people(tx, candidates)?;
        let mut directory = HashMap::new();
        // A renamed member may still be credited by an earlier display name.
        // Only reuse a unique historical binding from this source.
        for row in tx.query(
            "SELECT r.profile->>'Name', (array_agg(DISTINCT r.account_id))[1]
             FROM account_import_roster r
             WHERE r.account_id IS NOT NULL AND r.profile->>'Name' <> ''
             AND EXISTS(SELECT FROM board_item_imports b WHERE b.workspace_id=r.workspace_id
                        AND b.source_board_url=$1||b.source_board_id)
             GROUP BY r.profile->>'Name' HAVING count(DISTINCT r.account_id)=1",
            &[&format!("https://{subdomain}.monday.com/boards/")],
        )? {
            let alias: String = row.get(0);
            if !names.contains_key(&alias) && !alias.contains('@') {
                directory.insert(alias, row.get(1));
            }
        }
        for (name, keys) in names {
            if keys.len() == 1 {
                let key = keys.iter().next().unwrap();
                directory.insert(name, bound[key]);
            }
        }
        for (i, row) in self.roster.iter().enumerate() {
            let number = self.roster_rows[i];
            let email = row["Email"].trim().to_lowercase();
            let key = if email.is_empty() {
                format!("row:{run}:{number}")
            } else {
                format!("email:{email}")
            };
            let account = bound.get(&key).copied();
            tx.execute("INSERT INTO account_import_roster(workspace_id,source_row,account_id,profile) VALUES($1,$2,$3,$4::text::jsonb)",
                &[&run,&(number as i32),&account,&json!(row).to_string()])?;
            let Some(member) = account else { continue };
            let Some(teams) = row.get("Teams").or_else(|| row.get("Team")) else {
                continue;
            };
            for team in teams
                .split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let team_id = super::stable(
                    Uuid::nil(),
                    "account-team",
                    &format!("{subdomain}:{}", team.to_lowercase()),
                );
                tx.execute("INSERT INTO teams(id,name,created_by) VALUES($1,$2,$3) ON CONFLICT(id) DO NOTHING",&[&team_id,&team,&actor])?;
                tx.execute("INSERT INTO team_members(team_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING",&[&team_id,&member])?;
                directory.insert(format!("team:{team}"), team_id);
            }
        }
        for (key, id) in bound {
            if let Some(email) = key.strip_prefix("email:") {
                directory.insert(email.to_owned(), id);
            }
        }
        Ok(directory)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The publishing transaction and explicitly selected import context are explicit inputs"
    )]
    fn publish(
        &mut self,
        tx: &mut Transaction<'_>,
        run: Uuid,
        actor: Uuid,
        source: &str,
        subdomain: &str,
        directory: &HashMap<String, Uuid>,
        referenced: &mut HashMap<usize, u64>,
        progress: impl FnMut(&str, usize, usize) -> bool,
    ) -> Result<(String, super::BoardReceipt, Value), ItemImportError> {
        let index = *self
            .boards
            .get(source)
            .ok_or_else(|| rejected("Choose an existing source board."))?;
        let mut directory = directory.clone();
        let book = self.workbook(index)?;
        let mut teams = HashMap::new();
        for token in book.rows.iter().flatten().flat_map(|v| v.split(", ")) {
            if token.len() <= 160
                && token.to_ascii_lowercase().ends_with(" team")
                && !token.contains(',')
                && !directory.contains_key(token)
                && !self.roster.iter().any(|r| r["Name"].trim() == token)
            {
                let key = format!("team:{token}");
                let id = super::stable(
                    Uuid::nil(),
                    "account-team",
                    &format!("{subdomain}:{}", token.to_lowercase()),
                );
                directory.insert(key.clone(), id);
                teams.insert(key, (id, token.to_owned()));
            }
        }
        let mut manifest = board_manifest(source, book, &directory)?;
        // A label alone supplies no membership. Only materialize teams used
        // in fully resolved assignments, never from arbitrary free text.
        for item in super::array(&manifest, "items") {
            for cell in super::array(item, "column_values") {
                if let Some(value) = cell.get("value") {
                    for entry in super::array(value, "personsAndTeams") {
                        if let Some((id, name)) = teams.remove(&super::text(entry, "id")) {
                            tx.execute("INSERT INTO teams(id,name,created_by) VALUES($1,$2,$3) ON CONFLICT(id) DO NOTHING",&[&id,&name,&actor])?;
                        }
                    }
                }
            }
        }
        bind_workbook_links(&mut manifest, &self.assets);
        if let Some(&index) = self.updates.get(source) {
            let rows = self.workbook(index)?;
            manifest["boardUpdates"] = self.posts(rows)?;
            include_history_items(&mut manifest);
        }
        let import = super::stable(run, "account-board", source);
        let receipt =
            super::publish_board(tx, import, actor, &manifest, &directory, progress, |id| {
                let Some((index, _)) = self.assets.get(id) else {
                    return Ok(None);
                };
                let entry = self.archive.by_index(*index).map_err(|_| invalid())?;
                referenced.insert(*index, entry.size());
                let limit = boardcraft_core::MAXIMUM_FILE_BYTES as usize;
                if entry.size() > limit as u64 {
                    return Err(rejected(format!(
                        "Asset {id} exceeds the board file size limit."
                    )));
                }
                let mut bytes = Vec::new();
                entry
                    .take(limit as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| invalid())?;
                Ok(Some(bytes))
            })?;
        let subitems = super::array(&manifest, "items")
            .iter()
            .filter(|i| i.get("parent_item").is_some())
            .count();
        let updates = super::array(&manifest, "boardUpdates").len();
        let summary = json!({
            "sourceBoardId":source, "board":manifest["board"], "complete":true,
            "counts":{"parents":receipt.items as usize-subitems,"subitems":subitems,
                "updates":updates,"replies":(receipt.posts as usize).saturating_sub(updates),
                "assets":receipt.files,"downloadedAssets":receipt.files}
        });
        Ok((super::text(&manifest["board"], "name"), receipt, summary))
    }
}

// A deleted or archived item may exist only in the account's update workbook.
// Give it a distinct group so its conversation and original files stay together.
fn include_history_items(manifest: &mut Value) {
    let present: HashSet<_> = super::array(manifest, "items")
        .iter()
        .map(|i| super::text(i, "id"))
        .collect();
    let mut missing = BTreeMap::new();
    for root in super::array(manifest, "boardUpdates") {
        let id = super::text(root, "item_id");
        if present.contains(&id) {
            continue;
        }
        let date = super::text(root, "created_at");
        let name = super::text(root, "item_name");
        let earliest = missing.entry(id).or_insert((name, date.clone()));
        if date < earliest.1 {
            earliest.1 = date
        }
    }
    if missing.is_empty() {
        return;
    }
    manifest["board"]["groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":"history-items","title":"Items found only in exported updates","color":"#80868b"
        }));
    for (id, (name, date)) in missing {
        let title = if name.is_empty() {
            format!("Source item {id}")
        } else {
            name
        };
        manifest["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":id,"name":title,"created_at":date,
            "group":{"id":"history-items"},"column_values":[]}));
    }
}

fn assignment(value: &str, directory: &HashMap<String, Uuid>) -> Option<Vec<Value>> {
    let names = if directory.contains_key(value) {
        vec![value]
    } else {
        value.split(", ").collect()
    };
    names
        .into_iter()
        .map(|name| {
            if directory.contains_key(name) {
                Some(json!({"kind":"person","id":name}))
            } else if name.contains('@') && directory.contains_key(&name.to_lowercase()) {
                Some(json!({"kind":"person","id":name.to_lowercase()}))
            } else {
                let key = format!("team:{name}");
                directory
                    .contains_key(&key)
                    .then(|| json!({"kind":"team","id":key}))
            }
        })
        .collect()
}

fn board_manifest(
    source: &str,
    book: Workbook,
    directory: &HashMap<String, Uuid>,
) -> Result<Value, ItemImportError> {
    let rows = book.rows;
    let mut numbers = HashMap::<String, usize>::new();
    let mut fills = HashMap::<String, Vec<(&str, u32)>>::new();
    let name = rows
        .first()
        .and_then(|r| r.first())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| rejected("The first row must name the board."))?;
    let mut groups = Vec::new();
    let mut columns = Vec::new();
    let mut items = Vec::new();
    let mut headers: [Option<&[String]>; 2] = [None, None];
    let mut awaiting = false;
    let mut parent = None::<&str>;
    let mut ids = HashSet::new();
    let mut values = HashMap::<String, Vec<&str>>::new();
    for (i, row) in rows.iter().enumerate().skip(1) {
        let Some(last) = row.iter().rposition(|s| !s.is_empty()) else {
            continue;
        };
        let row = &row[..=last];
        let first = row[0].as_str();
        let bad = || {
            rejected(format!(
                "Board {source}, row {} has no matching group, header or item ID.",
                i + 1
            ))
        };
        if last == 0 {
            // Monday inserts a spacer row between its description and first group.
            if i == 1 && book.description_row {
                continue;
            }
            if awaiting {
                return Err(bad());
            }
            groups.push(json!({"id":format!("g{}",groups.len()+1),"title":first}));
            if let Some(rgb) = book.fonts.get(&i) {
                groups.last_mut().unwrap()["color"] = json!(format!("#{rgb:06x}"));
            }
            parent = None;
            awaiting = true;
            continue;
        }
        if awaiting || (first == "Subitems" && row[last] == "Item ID (auto generated)") {
            let child = !awaiting;
            if row[last] != "Item ID (auto generated)" || (child && (parent.is_none() || last < 2))
            {
                return Err(bad());
            }
            let slot = &mut headers[child as usize];
            if let Some(previous) = slot {
                if *previous != row {
                    return Err(bad());
                }
            } else {
                *slot = Some(row);
                for (j, h) in row.iter().enumerate().skip(if child { 2 } else { 1 }) {
                    let title = if h.trim().is_empty() {
                        format!("Column {}", j + 1)
                    } else {
                        h.clone()
                    };
                    columns.push(json!({"id":format!("{}{}",if child{"s"}else{"c"},j+1),
                       "title":if child{format!("Subitem · {title}")}else{title},"type":"text"}));
                }
            }
            awaiting = false;
            continue;
        }
        let child = first.is_empty();
        if child && row[1].is_empty() && headers[0].is_some_and(|h| row.len() < h.len()) {
            continue;
        }
        if headers[child as usize].is_none_or(|h| h.len() != row.len())
            || !numeric(&row[last])
            || (child && parent.is_none())
            || !ids.insert(&row[last])
        {
            return Err(bad());
        }
        let mut cells = Vec::new();
        for (j, value) in row.iter().enumerate().skip(if child { 2 } else { 1 }) {
            if value.is_empty() {
                continue;
            }
            let key = format!("{}{}", if child { "s" } else { "c" }, j + 1);
            if j != last {
                values.entry(key.clone()).or_default().push(value);
                if book.numbers.contains(&(i, j)) {
                    *numbers.entry(key.clone()).or_default() += 1;
                }
                if let Some(&rgb) = book.fills.get(&(i, j)) {
                    fills.entry(key.clone()).or_default().push((value, rgb));
                }
            }
            cells.push(json!({"id":key,"text":value}));
        }
        let mut item = json!({"id":row[last],"name":row[child as usize],"group":{"id":format!("g{}",groups.len())},"column_values":cells});
        if child {
            item["parent_item"] = json!({"id":parent})
        } else {
            parent = Some(&row[last])
        }
        items.push(item);
    }
    if awaiting || headers[0].is_none() {
        return Err(rejected("A board group is missing its column schema."));
    }
    for column in &mut columns {
        let key = column["id"].as_str().unwrap();
        let Some(data) = values.get(key) else {
            continue;
        };
        let title = column["title"].as_str().unwrap().to_lowercase();
        let mut labels = Vec::new();
        if let Some(colors) = fills.get(key).filter(|colors| colors.len() == data.len()) {
            let mut seen = HashMap::new();
            for &(text, rgb) in colors {
                if text.trim().is_empty()
                    || text.encode_utf16().count() > 160
                    || seen.insert(text, rgb).is_some_and(|prev| prev != rgb)
                {
                    labels.clear();
                    break;
                }
                if seen.len() > labels.len() {
                    labels.push(
                        json!({"index":labels.len(),"label":text,"hex":format!("#{rgb:06x}")}),
                    );
                }
            }
        }
        let kind = if !labels.is_empty() && labels.len() <= 40 {
            column["settings"] = json!({"labels":labels});
            "status"
        } else if numbers.get(key) == Some(&data.len())
            && data
                .iter()
                .all(|v| crate::store::columns::exact_number(v).is_some())
        {
            "numbers"
        } else if data.iter().all(|s| crate::store::columns::valid_date(s)) {
            "date"
        } else if data.iter().all(|s| matches!(*s, "true" | "false" | "v")) {
            "checkbox"
        } else if (matches!(
            title.trim_start_matches("subitem · "),
            "owner"
                | "owners"
                | "person"
                | "people"
                | "assigned"
                | "assigned to"
                | "assignee"
                | "assignees"
                | "rep"
                | "notify"
                | "entered"
                | "created by"
                | "reported by"
                | "claimant"
                | "installer"
                | "nominated driver"
                | "sales rep"
                | "person requested"
                | "people interested"
        ) || (data.iter().all(|s| !s.contains('@'))
            && data
                .iter()
                .any(|s| s.split(", ").any(|name| directory.contains_key(name)))))
            && data.iter().all(|s| assignment(s, directory).is_some())
        {
            for item in &mut items {
                for cell in item["column_values"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .filter(|c| c["id"] == key)
                {
                    let people = assignment(cell["text"].as_str().unwrap(), directory).unwrap();
                    cell["value"] = json!({"personsAndTeams":people});
                }
            }
            "people"
        } else {
            "text"
        };
        column["type"] = json!(kind);
    }
    Ok(
        json!({"sourceBoardId":source,"board":{"id":source,"name":name,"description":book.description_row.then(||rows.get(1).and_then(|r|r.first())),"columns":columns,"groups":groups},"items":items}),
    )
}

impl AccountArchive {
    fn posts(&self, book: Workbook) -> Result<Value, ItemImportError> {
        let rows = book.rows;
        let headers = rows
            .get(1)
            .ok_or_else(|| rejected("Missing update headers on row 2."))?;
        let mut indices = HashMap::new();
        for name in [
            "Item ID",
            "Item Name",
            "User",
            "Created At",
            "Update Content",
            "Likes Count",
            "Asset IDs",
            "Post ID",
            "Parent Post ID",
        ] {
            let index = headers
                .iter()
                .position(|s| s == name)
                .ok_or_else(|| rejected(format!("Missing update column {name}.")))?;
            indices.insert(name, index);
        }
        let mut posts = Vec::new();
        let mut replies = Vec::new();
        let mut ids = HashSet::new();
        let mut parents = HashMap::new();
        for (i, row) in rows.iter().enumerate().skip(2) {
            if row.iter().all(String::is_empty) {
                continue;
            }
            let cell = |name: &str| row.get(indices[name]).map_or("", String::as_str);
            let id = cell("Post ID");
            let item = cell("Item ID");
            let parent = cell("Parent Post ID");
            if id.is_empty() || item.is_empty() || !ids.insert(id) {
                return Err(rejected(format!(
                    "Missing item or duplicate update ID on row {}.",
                    i + 1
                )));
            }
            let date = export_date(cell("Created At")).ok_or_else(|| {
                rejected(format!("Invalid creation date on update row {}.", i + 1))
            })?;
            let mut assets = Vec::new();
            for id in cell("Asset IDs")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some((_, name)) = self.assets.get(id) {
                    assets.push(json!({"id":id,"name":name}));
                }
            }
            let likes = match cell("Likes Count") {
                "" => 0,
                value => value.parse::<u32>().map_err(|_| {
                    rejected(format!("Invalid likes count on update row {}.", i + 1))
                })?,
            };
            let post = json!({"id":id,"item_id":item,"item_name":cell("Item Name"),"likes":likes,"creator_id":cell("User"),"created_at":date,"text_body":cell("Update Content"),"assets":assets,"replies":[]});
            if parent.is_empty() {
                parents.insert(id, posts.len());
                posts.push(post)
            } else {
                replies.push((parent, post))
            }
        }
        for (parent, reply) in replies {
            let root = parents
                .get(parent)
                .and_then(|&i| posts.get_mut(i))
                .filter(|p| p["item_id"] == reply["item_id"])
                .ok_or_else(|| rejected("A reply has no parent update on the same item."))?;
            root["replies"].as_array_mut().unwrap().push(reply);
        }
        Ok(Value::Array(posts))
    }
}

// Monday exports use Brisbane wall time, including in winter.
fn export_date(value: &str) -> Option<String> {
    let mut words = value.split_whitespace();
    let mut date = words.next()?.split('/');
    let day = date.next()?.parse::<u32>().ok()?;
    let month = date.next()?;
    let month = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ]
    .iter()
    .position(|m| m.eq_ignore_ascii_case(month))?
        + 1;
    let year = date.next()?;
    let ymd = format!("{year}-{month:02}-{day:02}");
    if date.next().is_some() || !crate::store::columns::valid_date(&ymd) {
        return None;
    }
    let mut time = words.next()?.split(':');
    let hour = time.next()?.parse::<u32>().ok()?;
    let minute = time.next()?.parse::<u32>().ok()?;
    let second = time.next()?.parse::<u32>().ok()?;
    let offset = match words.next()? {
        "AM" => 0,
        "PM" => 12,
        _ => return None,
    };
    if !(1..=12).contains(&hour)
        || minute > 59
        || second > 59
        || words.next().is_some()
        || time.next().is_some()
    {
        return None;
    }
    Some(format!(
        "{ymd}T{:02}:{minute:02}:{second:02}+10:00",
        hour % 12 + offset
    ))
}

impl AccountArchive {
    /// Publish in the caller's transaction. The signed-in owner is the only
    /// member of the new private boards until they deliberately share them.
    #[expect(
        clippy::too_many_arguments,
        reason = "Exposes the complete account import request without introducing a second request type"
    )]
    pub fn publish_account(
        &mut self,
        tx: &mut Transaction<'_>,
        actor: Uuid,
        subdomain: &str,
        archive_path: &Path,
        digest: &str,
        skip_existing: bool,
        mut progress: impl FnMut(&str, usize, usize) -> bool,
    ) -> Result<String, ItemImportError> {
        let workspace = Self::workspace_id(digest);
        tx.query_one("SELECT pg_advisory_xact_lock(hashtext($1))", &[&subdomain])?;
        let mut sources = Vec::new();
        let mut skipped = Vec::new();
        for source in self.boards.keys() {
            let url = format!("https://{subdomain}.monday.com/boards/{source}");
            if tx.query_opt("SELECT id FROM board_item_imports WHERE format=1 AND state=5 AND source_board_url=$1 LIMIT 1",&[&url])?.is_some(){
                skipped.push(source.clone());
            } else {
                sources.push(source.clone());
            }
        }
        let noun = |n: usize| if n == 1 { "board" } else { "boards" };
        let mut message = format!("Imported {} {}.", sources.len(), noun(sources.len()));
        if !skipped.is_empty() {
            let list = skipped
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let more = if skipped.len() > 10 { "…" } else { "" };
            if !skip_existing {
                return Err(ItemImportError::Conflict(format!(
                    "Nothing imported. Review {} existing {} ({list}{more}) or choose to skip existing boards.",
                    skipped.len(),
                    noun(skipped.len())
                )));
            }
            message.push_str(&format!(
                " Skipped {} existing {} ({list}{more}). Local edits were kept.",
                skipped.len(),
                noun(skipped.len())
            ));
        }
        if sources.is_empty() {
            return Ok(message);
        }
        if tx
            .query_opt("SELECT id FROM workspaces WHERE id=$1", &[&workspace])?
            .is_some()
        {
            return Err(ItemImportError::Conflict(
                "This ZIP already belongs to an imported workspace. Check the account subdomain."
                    .into(),
            ));
        }
        tx.execute(
            "INSERT INTO workspaces(id,creator_id,name,position,active,is_open)
            SELECT $1,$2,$3,COALESCE(MAX(position)+1,0),true,false FROM workspaces",
            &[&workspace, &actor, &format!("Monday account · {subdomain}")],
        )?;
        let directory = self.bind_roster(tx, workspace, actor, subdomain)?;
        let mut referenced = HashMap::new();
        let mut attached = 0u64;
        for (position, source) in sources.iter().enumerate() {
            if !progress("Importing boards", position, sources.len()) {
                return Err(rejected("Account import cancelled."));
            }
            let (name, receipt, summary) = self.publish(
                tx,
                workspace,
                actor,
                source,
                subdomain,
                &directory,
                &mut referenced,
                |stage, done, total| {
                    progress(
                        &format!("Board {} of {} · {stage}", position + 1, sources.len()),
                        done,
                        total,
                    )
                },
            )?;
            let title = name.chars().take(160).collect::<String>();
            attached += u64::from(receipt.files);
            tx.execute("INSERT INTO board_policies(board_id,workspace_id,name,position,kind,creator_id,active)
                VALUES($1,$2,$3,$4,'private',$5,true)",&[&receipt.board_id,&workspace,&title,&(position as i32),&actor])?;
            tx.execute(
                "INSERT INTO board_owners(board_id,account_id) VALUES($1,$2)",
                &[&receipt.board_id, &actor],
            )?;
            let import = super::stable(workspace, "account-board", source);
            let url = format!("https://{subdomain}.monday.com/boards/{source}");
            let stored = json!({"added":receipt.items,"updated":0,"skipped":0,"updated_item":null})
                .to_string();
            tx.execute("INSERT INTO board_item_imports(id,board_id,owner_id,file_name,content,state,format,workspace_id,board_name,
                source_board_url,source_board_id,source_archive_path,content_hash,receipt,progress_stage,
                processed_rows,total_rows,processed_posts,total_posts,processed_files,total_files,configuration)
                VALUES($1,$2,$3,'account.zip',''::bytea,5,1,$4,$5,$6,$7,$8,$9,$10::text::jsonb,'Complete',$11,$11,$12,$12,$13,$13,$14::text::jsonb)",
                &[&import,&receipt.board_id,&actor,&workspace,&title,&url,source,&archive_path.to_string_lossy().as_ref(),&digest,&stored,
                  &(receipt.items as i32),&(receipt.posts as i32),&(receipt.files as i32),&json!({"accountExport":summary}).to_string()])?;
        }
        message.push_str(&format!(
            " Saved {attached} {}.",
            if attached == 1 {
                "attachment"
            } else {
                "attachments"
            }
        ));
        let empty = referenced.values().filter(|&&bytes| bytes == 0).count();
        if empty > 0 {
            message.push_str(&format!(
                " Kept {empty} empty {} in the ZIP.",
                if empty == 1 { "file" } else { "files" }
            ));
        }
        // Skipped boards can reference assets too. Only a complete pass can
        // identify the entries with no destination in the workbooks.
        if skipped.is_empty() && referenced.len() < self.assets.len() {
            let count = self.assets.len() - referenced.len();
            message.push_str(&format!(
                " Kept {count} unlinked {} in the ZIP.",
                if count == 1 { "file" } else { "files" }
            ));
        }
        // All item IDs are available now, including targets in later workbooks.
        // Only new source boards can receive links. Skipped boards stay untouched.
        let targets = tx.query(
            "SELECT DISTINCT r.board_id, t.board_id FROM imported_relationship_columns r
            JOIN board_item_imports s ON s.board_id=r.board_id
            JOIN board_item_imports t ON t.source_board_id=ANY(r.target_source_board_ids)
            WHERE s.workspace_id=$1 AND t.format=1 AND t.state=5
            AND t.source_board_url=$2||t.source_board_id",
            &[
                &workspace,
                &format!("https://{subdomain}.monday.com/boards/"),
            ],
        )?;
        for row in targets {
            super::resolve_connections(tx, row.get(0), row.get(1), None)?;
        }
        let dependencies = tx.query(
            "SELECT c.board_id,c.id FROM board_columns c
             JOIN board_item_imports s ON s.board_id=c.board_id
             WHERE s.workspace_id=$1 AND c.kind='connect_boards'
             AND lower(c.title) IN ('dependency','dependencies','depends on')
             AND c.connected_board_ids=ARRAY[c.board_id]
             AND NOT EXISTS(SELECT FROM imported_relationship_edges e WHERE e.column_id=c.id AND e.target_item_id IS NULL)",
            &[&workspace])?;
        let mut converted = HashSet::new();
        for row in dependencies {
            let board: Uuid = row.get(0);
            let column: Uuid = row.get(1);
            if !converted.insert(board) {
                return Err(rejected(
                    "A board has multiple dependency columns. Review the workbook before importing.",
                ));
            }
            if tx.query_one("WITH RECURSIVE paths(origin,id) AS (
                SELECT item_id,target_item_id FROM item_connections WHERE column_id=$1
                UNION SELECT p.origin,e.target_item_id FROM paths p JOIN item_connections e ON e.item_id=p.id AND e.column_id=$1
            ) SELECT EXISTS(SELECT FROM paths WHERE origin=id)",&[&column])?.get::<_,bool>(0){
                return Err(rejected("The workbook contains a circular dependency. Correct the linked items and retry."));
            }
            // Dependencies store their current value exclusively in item_connections.
            // Once every edge resolves, discard the temporary URL cells before
            // the column-kind foreign key cascades. The ZIP retains the source text.
            tx.execute(
                "DELETE FROM item_cells WHERE column_id=$1 AND kind='connect_boards'",
                &[&column],
            )?;
            tx.execute("UPDATE board_columns SET kind='dependency',allow_multiple_connections=true WHERE id=$1",&[&column])?;
        }
        let unresolved:i64=tx.query_one("SELECT count(*) FROM imported_relationship_edges e JOIN board_item_imports b ON e.source_board_id=b.board_id WHERE b.workspace_id=$1 AND e.target_item_id IS NULL",&[&workspace])?.get(0);
        if unresolved > 0 {
            message.push_str(&format!(" {unresolved} links need review."))
        }
        if !progress("Importing boards", sources.len(), sources.len()) {
            return Err(rejected("Account import cancelled."));
        }
        Ok(format!(
            "{message} Open Monday account · {subdomain} in Workspaces."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn streams_large_account_entry_without_buffering_the_file() {
        let file = std::env::temp_dir().join(format!("{}.zip", Uuid::new_v4()));
        let mut zip = ZipWriter::new(File::create_new(&file).unwrap());
        zip.start_file(
            "assets/60.bin",
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        let length = 60 * MIB;
        io::copy(&mut io::repeat(0).take(length), &mut zip).unwrap();
        drop(zip.finish().unwrap());
        AccountArchive::stream_entry(&file, "assets/60.bin", |reader, size| {
            assert_eq!(size, length);
            assert_eq!(io::copy(reader, &mut io::sink()).unwrap(), length);
        })
        .unwrap();
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn excel_preview_account_zip() {
        let file = std::env::temp_dir().join(format!("{}.zip", Uuid::new_v4()));
        let mut zip = ZipWriter::new(File::create_new(&file).unwrap());
        let options = SimpleFileOptions::default();
        for (path, rows) in [
            (
                "boards/123_tasks.xlsx",
                vec![
                    vec!["Tasks"],
                    vec!["Open"],
                    vec![
                        "Name",
                        "Owner",
                        "Files",
                        "Linked",
                        "Item ID (auto generated)",
                    ],
                    vec![
                        "Parent",
                        "Sam",
                        "https://demo.monday.com/protected_static/45/resources/33/note.txt",
                        "https://demo.monday.com/boards/456/pulses/12",
                        "10",
                    ],
                    vec!["Subitems", "Name", "Item ID (auto generated)"],
                    vec!["", "Child", "11"],
                    vec!["Empty"],
                    vec![
                        "Name",
                        "Owner",
                        "Files",
                        "Linked",
                        "Item ID (auto generated)",
                    ],
                ],
            ),
            (
                "boards/456_links.xlsx",
                vec![
                    vec!["Links"],
                    vec!["New"],
                    vec!["Name", "Dependencies", "Item ID (auto generated)"],
                    vec!["Target", "", "12"],
                    vec![
                        "Depends on target",
                        "https://demo.monday.com/boards/456/pulses/12",
                        "13",
                    ],
                ],
            ),
            (
                "team/roster.xlsx",
                vec![
                    vec!["Team"],
                    vec!["Name", "Email", "Teams"],
                    vec!["Sam", "sam@example.invalid", "Launch Team"],
                    vec!["Sam Example", " SAM@EXAMPLE.INVALID ", "Launch Team"],
                    vec!["Alex", "alex1@example.invalid", ""],
                    vec!["Alex", "alex2@example.invalid", ""],
                ],
            ),
            (
                "updates/123_tasks.xlsx",
                vec![
                    vec!["Updates"],
                    vec![
                        "Item ID",
                        "Item Name",
                        "User",
                        "Created At",
                        "Update Content",
                        "Likes Count",
                        "Asset IDs",
                        "Post ID",
                        "Parent Post ID",
                    ],
                    vec![
                        "10",
                        "Parent",
                        "Sam",
                        "1/May/2026 12:00:01 PM",
                        "Reply",
                        "0",
                        "",
                        "2",
                        "1",
                    ],
                    vec![
                        "10",
                        "Parent",
                        "Sam",
                        "1/May/2026 12:00:01 AM",
                        "Original",
                        "3",
                        "33",
                        "1",
                        "",
                    ],
                    vec![
                        "99",
                        "Old task",
                        "Sam",
                        "2/May/2026 1:02:03 PM",
                        "Archived",
                        "0",
                        "44",
                        "3",
                        "",
                    ],
                ],
            ),
        ] {
            let values = rows
                .into_iter()
                .map(|row| row.into_iter().map(str::to_owned).collect())
                .collect();
            let book = crate::history::search_workbook(&[("Export".into(), values)]).unwrap();
            zip.start_file(path, options).unwrap();
            zip.write_all(&book).unwrap();
        }
        zip.start_file("assets/33_note.txt", options).unwrap();
        zip.write_all(b"original").unwrap();
        zip.start_file("assets/44_empty.txt", options).unwrap();
        zip.start_file("assets/55_unlinked.txt", options).unwrap();
        zip.write_all(b"unlinked").unwrap();
        drop(zip.finish().unwrap());
        assert!(AccountArchive::open(&file, |_, _| false).is_err());
        let mut archive = AccountArchive::open(&file, |_, _| true).unwrap();
        assert_eq!(archive.roster[0]["Email"], "sam@example.invalid");
        assert_eq!(
            AccountArchive::files(&file, "NOTE", 0).unwrap(),
            vec![("assets/33_note.txt".to_string(), 8)]
        );
        assert!(AccountArchive::files(&file, "NOTE", 1).unwrap().is_empty());
        assert_eq!(
            AccountArchive::download(&file, "assets/33_note.txt").unwrap(),
            b"original"
        );
        assert!(AccountArchive::download(&file, "../33_note.txt").is_err());
        let links = archive.workbook(archive.boards["456"]).unwrap();
        let mut dependencies = board_manifest("456", links, &HashMap::new()).unwrap();
        bind_workbook_links(&mut dependencies, &archive.assets);
        assert_eq!(
            dependencies["items"][1]["column_values"][0]["linked_item_ids"][0],
            "12"
        );
        let rows = archive.workbook(archive.boards["123"]).unwrap();
        let mut manifest = board_manifest(
            "123",
            rows,
            &HashMap::from([("Sam".into(), Uuid::new_v4())]),
        )
        .unwrap();
        assert_eq!(manifest["board"]["groups"][1]["title"], "Empty");
        assert_eq!(manifest["board"]["columns"][0]["type"], "people");
        assert_eq!(manifest["items"][1]["parent_item"]["id"], "10");
        bind_workbook_links(&mut manifest, &archive.assets);
        assert_eq!(manifest["items"][0]["assets"][0]["column"], "c3");
        assert_eq!(
            manifest["items"][0]["column_values"][2]["linked_item_ids"][0],
            "12"
        );
        assert_eq!(
            manifest["board"]["columns"][2]["settings"]["boardIds"][0],
            "456"
        );
        let rows = archive.workbook(archive.updates["123"]).unwrap();
        let posts = archive.posts(rows).unwrap();
        assert_eq!(posts[0]["replies"][0]["text_body"], "Reply");
        assert_eq!(posts[0]["created_at"], "2026-05-01T00:00:01+10:00");
        assert_eq!(posts[0]["assets"][0]["name"], "note.txt");
        assert_eq!(posts[0]["likes"], 3);
        manifest["boardUpdates"] = posts;
        include_history_items(&mut manifest);
        assert_eq!(manifest["items"][2]["name"], "Old task");
        assert_eq!(manifest["items"][2]["group"]["id"], "history-items");
        assert_eq!(super::super::array(&manifest, "items").len(), 3);
        drop(archive);
        std::fs::remove_file(file).unwrap();
    }
}

// Read IDs from links embedded in workbook cells. Never follow a source URL.
fn bind_workbook_links(manifest: &mut Value, assets: &HashMap<String, (usize, String)>) {
    let mut files = HashMap::<String, Vec<Value>>::new();
    let mut links = HashMap::<String, Vec<(String, String)>>::new();
    let mut mixed = HashSet::new();
    for item in super::array(manifest, "items") {
        for cell in super::array(item, "column_values") {
            let key = super::text(cell, "id");
            let value = super::text(cell, "text");
            if !value.starts_with("https://") {
                mixed.insert(key);
                continue;
            }
            for url in value.split(", ").map(str::trim) {
                let path = url
                    .trim_end_matches('/')
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default();
                let parts = path
                    .strip_prefix("https://")
                    .unwrap_or_default()
                    .split('/')
                    .collect::<Vec<_>>();
                match parts.as_slice() {
                    [host, "protected_static", account, "resources", id, _, ..]
                        if host.ends_with(".monday.com")
                            && numeric(account)
                            && numeric(id)
                            && assets.contains_key(*id) =>
                    {
                        files.entry(key.clone()).or_default().push(
                            json!({"item":item["id"],"column":key,"id":id,"name":assets[*id].1}),
                        );
                    }
                    [host, "boards", board, "pulses", id]
                        if host.ends_with(".monday.com") && numeric(board) && numeric(id) =>
                    {
                        links
                            .entry(key.clone())
                            .or_default()
                            .push((board.to_string(), id.to_string()));
                    }
                    _ => {
                        mixed.insert(key.clone());
                    }
                }
            }
        }
    }
    let Some(mut columns) = manifest["board"]["columns"].take().as_array().cloned() else {
        return;
    };
    for col in &mut columns {
        let key = super::text(col, "id");
        if mixed.contains(&key) {
            continue;
        }
        if let Some(entries) = files.remove(&key) {
            if links.contains_key(&key) {
                continue;
            }
            col["type"] = json!("files");
            let mut by_item = HashMap::<String, Vec<Value>>::new();
            for file in entries {
                by_item
                    .entry(super::text(&file, "item"))
                    .or_default()
                    .push(file)
            }
            for item in manifest["items"].as_array_mut().unwrap() {
                if let Some(entries) = by_item.remove(&super::text(item, "id")) {
                    if item["assets"].is_null() {
                        item["assets"] = json!([])
                    }
                    item["assets"].as_array_mut().unwrap().extend(entries);
                }
            }
        } else if let Some(entries) = links.remove(&key) {
            col["type"] = json!("board_relation");
            col["settings"] =
                json!({"boardIds":entries.iter().map(|(board,_)|board).collect::<HashSet<_>>()});
            let mut ids = entries.into_iter().map(|(_, id)| id);
            for item in manifest["items"].as_array_mut().unwrap() {
                for cell in item["column_values"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .filter(|c| c["id"] == key)
                {
                    let count = super::text(cell, "text").split(", ").count();
                    cell["linked_item_ids"] = json!(ids.by_ref().take(count).collect::<Vec<_>>());
                }
            }
        }
    }
    manifest["board"]["columns"] = Value::Array(columns);
}

#[test]
#[ignore = "requires BOARDCRAFT_TEST_ACCOUNT_ZIP pointing to a local account export"]
fn excel_preview_local_account_workbooks() {
    let path = std::env::var_os("BOARDCRAFT_TEST_ACCOUNT_ZIP").expect("local account ZIP path");
    let mut archive = AccountArchive::open(Path::new(&path), |_, _| true).unwrap();
    let mut errors = Vec::new();
    let mut items = 0;
    let mut posts = 0;
    let mut recovered = 0;
    let mut seen = HashMap::new();
    let mut links = 0;
    let mut files = 0;
    let mut references = HashSet::new();
    let mut bindings = 0;
    let mut collect = |row: &Value| {
        for file in super::array(row, "assets") {
            references.insert(super::text(file, "id"));
            bindings += 1;
        }
    };
    let directory = archive
        .roster
        .iter()
        .map(|p| (p["Name"].clone(), Uuid::new_v4()))
        .collect::<HashMap<_, _>>();
    for (source, index) in archive.boards.clone() {
        let result = archive
            .workbook(index)
            .and_then(|rows| board_manifest(&source, rows, &directory));
        match result {
            Ok(mut manifest) => {
                bind_workbook_links(&mut manifest, &archive.assets);
                super::array(&manifest, "items")
                    .iter()
                    .for_each(&mut collect);
                items += super::array(&manifest, "items").len();
                seen.insert(
                    source,
                    super::array(&manifest, "items")
                        .iter()
                        .map(|i| super::text(i, "id"))
                        .collect::<HashSet<_>>(),
                );
                for col in super::array(&manifest["board"], "columns") {
                    if col["type"] == "board_relation" {
                        links += 1
                    }
                    if col["type"] == "files" {
                        files += 1
                    }
                }
            }
            Err(e) => errors.push(format!("Board {source}: {e:?}")),
        }
    }
    for (source, index) in archive.updates.clone() {
        match archive.workbook(index).and_then(|rows| archive.posts(rows)) {
            Ok(values) => {
                if let Some(ids) = seen.get_mut(&source) {
                    for p in values.as_array().unwrap() {
                        collect(p);
                        super::array(p, "replies").iter().for_each(&mut collect);
                        if ids.insert(super::text(p, "item_id")) {
                            recovered += 1
                        }
                    }
                }
                posts += values
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| 1 + super::array(p, "replies").len())
                    .sum::<usize>()
            }
            Err(e) => errors.push(format!("Updates {source}: {e:?}")),
        }
    }
    let mut empty = 0;
    let mut bytes = 0;
    for id in &references {
        let entry = archive.archive.by_index(archive.assets[id].0).unwrap();
        empty += usize::from(entry.size() == 0);
        bytes += entry.size();
    }
    eprintln!(
        "{bindings} file references, {} distinct assets ({empty} empty, {bytes} bytes), {} archive-only assets",
        references.len(),
        archive.assets.len() - references.len()
    );
    eprintln!(
        "{} boards, {} roster rows, {} items, {recovered} additional items from updates, {} posts, {} file columns, {} relation columns, {} invalid workbooks",
        archive.boards.len(),
        archive.roster.len(),
        items,
        posts,
        files,
        links,
        errors.len()
    );
    assert!(
        errors.is_empty(),
        "{:?}",
        errors.iter().take(10).collect::<Vec<_>>()
    );
}
