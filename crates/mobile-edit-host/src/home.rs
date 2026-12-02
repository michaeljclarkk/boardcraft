//! Home and My Work reads plus Home's per-account star and visit.
//!
//! The recipient is always the resolved session. Every query joins the same
//! workspace/board visibility predicates the navigation list uses, so Home can
//! never advertise a destination the account cannot open.
use crate::{ApiResult, access, read_json};
use boardcraft_mobile_edit_client::{
    HomeData, HomeDestination, HomeWorkspace, MyWorkData, MyWorkItem,
};
use postgres::{Client, Transaction};
use tiny_http::Method;
use uuid::Uuid;

pub(super) fn route(
    db: &mut Client,
    req: &mut dyn crate::wire::WireRequest,
    path: &str,
    actor: Result<access::Actor, u16>,
    hub: &crate::realtime::Hub,
) -> ApiResult {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let segments: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let surface = query_value(query, "surface").unwrap_or("app");
    // The phone reports its platform appearance so `system` resolves the way
    // the device is set. A caller that does not report one keeps the dark
    // palette, which is what the phone used before this field existed.
    let appearance = query_value(query, "appearance").unwrap_or("dark");
    let appearance = if appearance == "light" {
        "light".to_owned()
    } else {
        "dark".to_owned()
    };
    let action = match (req.method(), segments.as_slice()) {
        (&Method::Get, ["navigation", "home"]) => Action::Home(appearance.clone()),
        (&Method::Get, ["navigation", "my-work"]) => Action::MyWork,
        (&Method::Get, ["navigation", "theme"]) => {
            Action::Theme(surface.into(), appearance.clone())
        }
        (&Method::Put, ["navigation", "theme"]) => {
            let draft = read_json::<ThemeDraft>(req)?;
            Action::SetTheme(draft.surface, draft.preference, draft.appearance)
        }
        (&Method::Get, ["navigation", "profile"]) => Action::Profile,
        (&Method::Put, ["navigation", "profile", "title"]) if query.is_empty() => {
            Action::SaveProfileTitle(read_json(req)?)
        }
        (&Method::Get, ["navigation", "notification-settings"]) => Action::NotificationSettings,
        (&Method::Put, ["navigation", "notification-settings"]) => {
            Action::SaveNotificationSettings(read_json(req)?)
        }
        (&Method::Put, ["navigation", "boards", board, "favorite"]) => {
            Action::Favorite(uuid(board)?, read_json::<FavoriteDraft>(req)?.favorite)
        }
        (&Method::Put, ["navigation", "boards", board, "visit"]) => {
            let _: serde_json::Value = read_json(req)?;
            Action::Visit(uuid(board)?)
        }
        _ => return Err(404),
    };
    let actor = actor?;
    let mut tx = db.transaction().map_err(unavailable)?;
    let account = actor.resolve(&mut tx)?;
    let profile_changed = matches!(&action, Action::SaveProfileTitle(_));
    let body = match action {
        Action::Home(appearance) => {
            let data = home(&mut tx, account.id, &appearance)?;
            serde_json::to_vec(&data).expect("serializable home")
        }
        Action::MyWork => {
            let data = my_work(&mut tx, account.id)?;
            serde_json::to_vec(&data).expect("serializable my work")
        }
        Action::Theme(surface, appearance) => {
            let preference = crate::theme::preference(&mut tx, account.id, &surface)?;
            serde_json::to_vec(&crate::theme::state(&preference, &appearance))
                .expect("serializable theme")
        }
        Action::SetTheme(surface, preference, appearance) => {
            crate::theme::set_preference(&mut tx, account.id, &surface, &preference)?;
            let resolved = crate::theme::preference(&mut tx, account.id, &surface)?;
            serde_json::to_vec(&crate::theme::state(&resolved, &appearance))
                .expect("serializable theme")
        }
        Action::Profile => {
            let data = crate::settings::profile(&mut tx, account.id)?;
            serde_json::to_vec(&data).expect("serializable profile")
        }
        Action::SaveProfileTitle(input) => {
            let data = crate::settings::save_profile_title(&mut tx, account.id, input)?;
            serde_json::to_vec(&data).expect("serializable profile")
        }
        Action::NotificationSettings => {
            let data = crate::settings::notification_settings(&mut tx, account.id)?;
            serde_json::to_vec(&data).expect("serializable notification settings")
        }
        Action::SaveNotificationSettings(draft) => {
            let data = crate::settings::save_notification_settings(&mut tx, account.id, draft)?;
            serde_json::to_vec(&data).expect("serializable notification settings")
        }
        Action::Favorite(board, favorite) => {
            set_favorite(&mut tx, account.id, board, favorite)?;
            b"true".to_vec()
        }
        Action::Visit(board) => {
            record_visit(&mut tx, account.id, board)?;
            b"true".to_vec()
        }
    };
    tx.commit().map_err(unavailable)?;
    if profile_changed {
        hub.publish_profile_title(account.id);
    }
    Ok((body, None))
}

enum Action {
    Home(String),
    MyWork,
    Theme(String, String),
    SetTheme(String, String, String),
    Profile,
    SaveProfileTitle(boardcraft_mobile_edit_client::SaveProfileTitle),
    NotificationSettings,
    SaveNotificationSettings(crate::settings::NotificationSettingsDraft),
    Favorite(Uuid, bool),
    Visit(Uuid),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeDraft {
    surface: String,
    preference: String,
    /// The platform's current appearance; omitted by callers that only read.
    #[serde(default = "dark_appearance")]
    appearance: String,
}

fn dark_appearance() -> String {
    "dark".into()
}

/// The value of one query parameter, undecoded. These parameters are simple
/// tokens (`app`, `web`, `light`, `dark`), not free text.
fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key && !value.is_empty()).then_some(value)
    })
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FavoriteDraft {
    favorite: bool,
}

fn home(tx: &mut Transaction<'_>, account: Uuid, appearance: &str) -> Result<HomeData, u16> {
    let person_name: String = tx
        .query_one("SELECT username FROM accounts WHERE id=$1", &[&account])
        .map_err(unavailable)?
        .get(0);
    let unread: i64 = tx
        .query_one(
            "SELECT count(*) FROM inbox_notifications
             WHERE recipient_id=$1 AND read_at IS NULL AND deleted_at IS NULL",
            &[&account],
        )
        .map_err(unavailable)?
        .get(0);
    let workspaces = tx
        .query(
            &format!(
                "SELECT w.id,w.name FROM workspaces w WHERE {}
                 ORDER BY w.position,w.name,w.id LIMIT 20",
                access::workspace_visible("")
            ),
            &[&account],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| HomeWorkspace {
            id: row.get(0),
            name: row.get(1),
        })
        .collect::<Vec<_>>();
    let favorites = tx
        .query(
            &format!(
                "SELECT b.board_id,b.name,w.name FROM board_favorites f
                 JOIN board_policies b ON b.board_id=f.board_id
                 JOIN workspaces w ON w.id=b.workspace_id
                 WHERE f.account_id=$1 AND {} AND {}
                 ORDER BY f.created_at DESC,b.name LIMIT 12",
                access::board_visible(""),
                access::workspace_visible("")
            ),
            &[&account],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| HomeDestination {
            board_id: row.get(0),
            name: row.get(1),
            workspace_name: row.get(2),
            favorite: true,
        })
        .collect::<Vec<_>>();
    let recent = tx
        .query(
            &format!(
                "SELECT b.board_id,b.name,w.name,
                        EXISTS (SELECT 1 FROM board_favorites f
                                WHERE f.account_id=v.account_id AND f.board_id=b.board_id)
                 FROM board_visits v
                 JOIN board_policies b ON b.board_id=v.board_id
                 JOIN workspaces w ON w.id=b.workspace_id
                 WHERE v.account_id=$1 AND {} AND {}
                 ORDER BY v.visited_at DESC LIMIT 12",
                access::board_visible(""),
                access::workspace_visible("")
            ),
            &[&account],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| HomeDestination {
            board_id: row.get(0),
            name: row.get(1),
            workspace_name: row.get(2),
            favorite: row.get(3),
        })
        .collect::<Vec<_>>();
    Ok(HomeData {
        person_name,
        unread,
        favorites,
        recent,
        workspaces,
        theme: crate::theme::resolve(&crate::theme::preference(tx, account, "app")?, appearance)
            .into(),
    })
}

fn my_work(tx: &mut Transaction<'_>, account: Uuid) -> Result<MyWorkData, u16> {
    let items = tx
        .query(
            &format!(
                "SELECT b.board_id,b.name,g.name,i.id,i.title,st.label
                 FROM item_cells c
                 JOIN board_columns col ON col.board_id=c.board_id AND col.id=c.column_id
                      AND col.kind='people'
                 JOIN board_policies b ON b.board_id=c.board_id
                 JOIN workspaces w ON w.id=b.workspace_id
                 JOIN board_items i ON i.board_id=c.board_id AND i.id=c.item_id AND i.state=0
                 JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id) AND g.active
                 LEFT JOIN LATERAL (
                     SELECT ch.label FROM item_cells sc
                     JOIN status_choices ch ON ch.key=sc.value
                     WHERE sc.board_id=i.board_id AND sc.item_id=i.id AND sc.kind='status'
                     LIMIT 1
                 ) st ON true
                 WHERE $2 = ANY(c.people) AND {} AND {}
                 ORDER BY b.name,g.position,i.position LIMIT 200",
                access::board_visible(""),
                access::workspace_visible("")
            ),
            &[&account, &account.to_string()],
        )
        .map_err(unavailable)?
        .into_iter()
        .map(|row| {
            let status: Option<String> = row.get(5);
            let done = status.as_deref().is_some_and(|label| {
                matches!(
                    label.to_lowercase().as_str(),
                    "done" | "complete" | "completed"
                )
            });
            MyWorkItem {
                board_id: row.get(0),
                board_name: row.get(1),
                group_name: row.get(2),
                item_id: row.get(3),
                item_name: row.get(4),
                status,
                done,
            }
        })
        .collect();
    Ok(MyWorkData { items })
}

fn set_favorite(
    tx: &mut Transaction<'_>,
    account: Uuid,
    board: Uuid,
    favorite: bool,
) -> Result<(), u16> {
    if !visible_board(tx, account, board)? {
        return Err(403);
    }
    if favorite {
        tx.execute(
            "INSERT INTO board_favorites (account_id,board_id) VALUES ($1,$2)
             ON CONFLICT (account_id,board_id) DO NOTHING",
            &[&account, &board],
        )
        .map_err(unavailable)?;
    } else {
        tx.execute(
            "DELETE FROM board_favorites WHERE account_id=$1 AND board_id=$2",
            &[&account, &board],
        )
        .map_err(unavailable)?;
    }
    Ok(())
}

fn record_visit(tx: &mut Transaction<'_>, account: Uuid, board: Uuid) -> Result<(), u16> {
    if !visible_board(tx, account, board)? {
        return Err(403);
    }
    tx.execute(
        "INSERT INTO board_visits (account_id,board_id) VALUES ($1,$2)
         ON CONFLICT (account_id,board_id) DO UPDATE SET visited_at=now()",
        &[&account, &board],
    )
    .map_err(unavailable)?;
    Ok(())
}

fn visible_board(tx: &mut Transaction<'_>, account: Uuid, board: Uuid) -> Result<bool, u16> {
    Ok(tx
        .query_opt(
            &format!(
                "SELECT 1 FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id
                 WHERE b.board_id=$2 AND {} AND {}",
                access::board_visible(""),
                access::workspace_visible("")
            ),
            &[&account, &board],
        )
        .map_err(unavailable)?
        .is_some())
}

fn uuid(raw: &str) -> Result<Uuid, u16> {
    Uuid::parse_str(raw)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(400u16)
}

fn unavailable(error: postgres::Error) -> u16 {
    log::error!("home unavailable sqlstate={:?}", error.code());
    503
}
