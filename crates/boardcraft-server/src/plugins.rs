//! Private installations. Only manifests are cached; operator grants are live.
use crate::{access, realtime, web_session};
use boardcraft_api::plugins::{
    API_VERSION, BoardTitles, Manifest, Permission, TitlesChanged, events_path, titles_path,
};
use boardcraft_api::plugins::{automation::AutomationExtension, ui::Installed};
use postgres::{Client, Config, GenericClient, NoTls};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
    sync::{
        Mutex,
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
};
use tiny_http::{Header, Method, Request, Response};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Registry {
    installations: BTreeMap<String, Installation>,
}

struct Installation {
    manifest: Manifest,
    watcher: Mutex<Option<Watcher>>,
}

struct Watcher {
    board: Uuid,
    account: Uuid,
    changed: SyncSender<()>,
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Grant {
    // A manifest-only installation needs no external process or bearer token.
    #[serde(default)]
    token_sha256: String,
    workspace_id: Uuid,
    account_id: Uuid,
    board_id: Uuid,
    permissions: Vec<Permission>,
}

fn valid_permissions(scopes: &[Permission]) -> bool {
    use Permission::*;
    !scopes.is_empty()
        && (!scopes.contains(&WatchTitles) || scopes.contains(&ReadTitles))
        && scopes
            .iter()
            .enumerate()
            .all(|(i, scope)| !scopes[..i].contains(scope))
}

fn manifest(path: &Path) -> Result<Manifest, &'static str> {
    let raw = fs::read_to_string(path.join("boardcraft.toml"))
        .map_err(|_| "unreadable boardcraft.toml")?;
    let manifest: Manifest = toml::from_str(&raw).map_err(|_| "invalid boardcraft.toml")?;
    if manifest.api_version != API_VERSION {
        return Err("unsupported api_version");
    }
    if path.file_name().and_then(|s| s.to_str()) != Some(&manifest.id)
        || manifest.id.is_empty()
        || !manifest
            .id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err("invalid or mismatched id");
    }
    if !valid_permissions(&manifest.permissions) {
        return Err("invalid permissions");
    }
    if !manifest.ui.is_valid()
        || (!manifest.ui.is_empty() && !manifest.permissions.contains(&Permission::ContributeUi))
    {
        return Err("invalid UI contribution or missing contribute_ui");
    }
    if manifest.automations.len() > 32
        || manifest.automations.iter().any(|block| !block.is_valid())
        || (!manifest.automations.is_empty()
            && !manifest
                .permissions
                .contains(&Permission::ContributeAutomations))
    {
        return Err("invalid automation contribution or missing contribute_automations");
    }
    Ok(manifest)
}

fn read_grant(id: &str) -> Option<Grant> {
    let raw = fs::read_to_string(format!("plugin_grants/{id}.toml")).ok()?;
    toml::from_str(&raw).ok()
}

impl Registry {
    pub(super) fn discover() -> Self {
        let mut registry = Self::default();
        let entries = match fs::read_dir("custom_plugins") {
            Ok(entries) => entries,
            Err(err) => {
                if err.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("Cannot read custom_plugins: {err}");
                }
                return registry;
            }
        };
        for entry in entries {
            let Ok(entry) = entry else {
                eprintln!("Unreadable custom_plugins entry");
                continue;
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            match manifest(&entry.path()) {
                Ok(manifest) => {
                    eprintln!("Registered required plugin {}", manifest.id);
                    registry.installations.insert(
                        manifest.id.clone(),
                        Installation {
                            manifest,
                            watcher: Mutex::default(),
                        },
                    );
                }
                Err(err) => eprintln!("Skipping {:?}: {err}", entry.path()),
            }
        }
        registry
    }

    // Callers have already authorized the requesting user. Independently enforce
    // the installation account ceiling, including workspace moves and revocation.
    fn approved<'a>(
        &'a self,
        db: &mut impl GenericClient,
        scope: Permission,
        visible: impl Fn(Uuid) -> bool,
    ) -> Vec<(Uuid, &'a Manifest)> {
        self.installations
            .values()
            .filter_map(|app| {
                let manifest = &app.manifest;
                if !manifest.permissions.contains(&scope) {
                    return None;
                }
                let grant = read_grant(&manifest.id)?;
                if !visible(grant.board_id) || !grant.allows(manifest, grant.board_id, scope) {
                    return None;
                }
                grant.snapshot(db, false).ok()?;
                Some((grant.board_id, manifest))
            })
            .collect()
    }

    pub(super) fn ui(
        &self,
        db: &mut impl GenericClient,
        visible: impl Fn(Uuid) -> bool,
    ) -> BTreeMap<Uuid, Vec<Installed>> {
        let mut boards = BTreeMap::<Uuid, Vec<Installed>>::new();
        for (board, manifest) in self.approved(db, Permission::ContributeUi, visible) {
            if !manifest.ui.is_empty() {
                boards.entry(board).or_default().push(Installed {
                    id: manifest.id.clone(),
                    ui: manifest.ui.clone(),
                });
            }
        }
        boards
    }

    pub(super) fn automations(
        &self,
        db: &mut impl GenericClient,
        board: Uuid,
    ) -> Vec<AutomationExtension> {
        self.approved(db, Permission::ContributeAutomations, |id| id == board)
            .into_iter()
            .flat_map(|(_, manifest)| {
                manifest.automations.iter().cloned().map(|mut block| {
                    block.plugin_id.clone_from(&manifest.id);
                    block.name = format!("{} · {}", manifest.id, block.name);
                    block
                })
            })
            .collect()
    }

    // Never wait for an app in the publish path. One hint covers all pending renames.
    pub(super) fn renamed(&self, board: Uuid, readers: &HashSet<Uuid>) {
        for app in self.installations.values() {
            if let Some(watcher) = &*app.watcher.lock().expect("plugin watcher")
                && watcher.board == board
                && readers.contains(&watcher.account)
            {
                let _ = watcher.changed.try_send(());
            }
        }
    }

    fn authorize(&self, req: &Request) -> Result<(&Installation, Grant, bool), u16> {
        if req.method() != &Method::Get {
            return Err(404);
        }
        let path = req.url();
        let board = path
            .split('/')
            .nth(4)
            .and_then(|s| s.parse().ok())
            .ok_or(404u16)?;
        let events = path == events_path(board);
        if !events && path != titles_path(board) {
            return Err(404);
        }
        let token = web_session::one(req, "Authorization")?
            .and_then(|h| h.strip_prefix("Bearer "))
            .ok_or(401u16)?;
        let (id, secret) = token.split_once('.').ok_or(401u16)?;
        let app = self.installations.get(id).ok_or(401u16)?;
        if secret.len() != 64
            || !secret
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return Err(401);
        }
        let grant = read_grant(id).ok_or(401u16)?;
        if grant.token_sha256 != format!("{:x}", Sha256::digest(token)) {
            return Err(401);
        }
        let needed = if events {
            Permission::WatchTitles
        } else {
            Permission::ReadTitles
        };
        if !grant.allows(&app.manifest, board, needed) {
            return Err(403);
        }
        Ok((app, grant, events))
    }

    pub(super) fn route(&self, config: &Config, db: &mut Client, req: Request) {
        let result = self.authorize(&req).and_then(|(app, grant, events)| {
            let body = grant.snapshot(db, !events)?;
            if read_grant(&app.manifest.id).as_ref() != Some(&grant) {
                return Err(401);
            }
            Ok((app, grant, events, body))
        });
        let (app, grant, events, body) = match result {
            Ok(approved) => approved,
            Err(code) => {
                let _ = req.respond(Response::empty(code));
                return;
            }
        };
        if !events {
            let _ = req.respond(
                Response::from_data(body)
                    .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
                    .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap()),
            );
            return;
        }
        let Ok(mut connection) = config.connect(NoTls) else {
            let _ = req.respond(Response::empty(503));
            return;
        };
        let id = app.manifest.id.clone();
        let (changed, changes) = mpsc::sync_channel(1);
        *app.watcher.lock().expect("plugin watcher") = Some(Watcher {
            board: grant.board_id,
            account: grant.account_id,
            changed,
        });
        realtime::stream(req, move || {
            let changed = match changes.recv_timeout(realtime::HEARTBEAT) {
                Ok(()) => true,
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return None,
            };
            grant.snapshot(&mut connection, false).ok()?;
            if read_grant(&id)? != grant {
                return None;
            }
            if !changed {
                return Some(realtime::comment_frame("keep-alive"));
            }
            let event = serde_json::to_string(&TitlesChanged {
                board_id: grant.board_id,
            })
            .ok()?;
            let mut frame = format!("data: {event}\n\n:").into_bytes();
            realtime::pad(&mut frame);
            frame.push(b'\n');
            Some(frame)
        });
    }
}

impl Grant {
    fn allows(&self, manifest: &Manifest, board: Uuid, needed: Permission) -> bool {
        self.board_id == board
            && valid_permissions(&self.permissions)
            && self.permissions.contains(&needed)
            && manifest.permissions.contains(&needed)
    }

    // Evaluate the account ceiling and projection at one PostgreSQL snapshot.
    fn snapshot(&self, db: &mut impl GenericClient, titles: bool) -> Result<Vec<u8>, u16> {
        let sql = format!(
            "SELECT i.title FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id
             JOIN accounts a ON a.id=$1 AND a.active
             LEFT JOIN LATERAL (
               SELECT item.title FROM board_items item
               JOIN board_groups g ON (g.board_id,g.id)=(item.board_id,item.group_id)
               WHERE $4 AND item.board_id=b.board_id AND item.state=0 AND g.active AND NOT g.deleted
               AND (item.parent_item_id IS NULL OR EXISTS (
                 SELECT FROM board_items p JOIN board_groups pg ON (pg.board_id,pg.id)=(p.board_id,p.group_id)
                 WHERE p.board_id=item.board_id AND p.id=item.parent_item_id AND p.state=0 AND pg.active AND NOT pg.deleted))
               ORDER BY item.id LIMIT 1001
             ) i ON true
             WHERE b.board_id=$2 AND w.id=$3 AND {} AND {}",
             access::board_visible(""),access::workspace_visible("")
        );
        let rows = db
            .query(
                &sql,
                &[
                    &self.account_id,
                    &self.board_id,
                    &self.workspace_id,
                    &titles,
                ],
            )
            .map_err(|_| 503u16)?;
        if rows.is_empty() {
            return Err(403);
        }
        if !titles {
            return Ok(Vec::new());
        }
        if rows.len() > 1000 {
            return Err(413);
        }
        Ok(serde_json::to_vec(&BoardTitles {
            board_id: self.board_id,
            titles: rows
                .iter()
                .filter_map(|row| row.get::<_, Option<String>>(0))
                .collect(),
        })
        .expect("titles"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_is_the_intersection_of_registration_and_current_grant_on_one_board() {
        use Permission::*;
        let board = Uuid::new_v4();
        let mut app = Manifest {
            id: "jobs".into(),
            api_version: API_VERSION,
            permissions: vec![ReadTitles],
            ui: Default::default(),
            automations: Vec::new(),
        };
        let mut grant = Grant {
            token_sha256: String::new(),
            workspace_id: Uuid::new_v4(),
            account_id: Uuid::new_v4(),
            board_id: board,
            permissions: vec![ReadTitles, WatchTitles],
        };
        assert!(grant.allows(&app, board, ReadTitles));
        assert!(!grant.allows(&app, Uuid::new_v4(), ReadTitles));
        assert!(!grant.allows(&app, board, WatchTitles));
        app.permissions.push(WatchTitles);
        assert!(grant.allows(&app, board, WatchTitles));
        grant.permissions = vec![ReadTitles];
        assert!(!grant.allows(&app, board, WatchTitles));
        grant.permissions.clear();
        assert!(!grant.allows(&app, board, ReadTitles));
    }

    #[test]
    fn native_manifest_requires_separate_capabilities_and_host_attribution() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../boardcraft-plugin/examples/review-tools");
        let app = manifest(&dir).unwrap();
        assert!(app.ui.workspace_sidebar.is_some() && app.ui.item_panel.is_some());
        assert_eq!(app.automations.len(), 3);
        let raw = fs::read_to_string(dir.join("boardcraft.toml")).unwrap();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("review-tools");
        fs::create_dir(&dir).unwrap();
        for invalid in [
            raw.replace("\"contribute_ui\", ", ""),
            raw.replace(", \"contribute_automations\"", ""),
            raw.replace("[[automations]]", "[[automations]]\nplugin_id = 'other'"),
            raw.replace("Has a title", " "),
        ] {
            fs::write(dir.join("boardcraft.toml"), invalid).unwrap();
            assert!(manifest(&dir).is_err());
        }
    }

    #[test]
    fn manifest_requires_matching_id_version_and_minimum_scope() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("jobs");
        fs::create_dir(&dir).unwrap();
        let file = dir.join("boardcraft.toml");
        let good = "id='jobs'\napi_version=1\npermissions=['read_titles']";
        fs::write(&file, good).unwrap();
        assert_eq!(
            manifest(&dir).unwrap().permissions,
            [Permission::ReadTitles]
        );
        for invalid in [
            good.replace("jobs", "other"),
            good.replace('1', "2"),
            good.replace("read_titles", "watch_titles"),
            good.replace("read_titles", "read_titles','read_titles"),
            good.replace("read_titles", "write_titles"),
            format!("{good}\ntoken='private'"),
        ] {
            fs::write(&file, invalid).unwrap();
            assert!(manifest(&dir).is_err());
        }
    }
}
