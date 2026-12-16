use crate::{ApiResult, access, wire::WireRequest};
use base64::{Engine, engine::general_purpose::STANDARD};
use boardcraft_account::{Account, Role, users};
use boardcraft_mobile_edit_client::teams::*;
use postgres::{Client, Row, Transaction};
use sha2::{Digest, Sha256};
use tiny_http::Method;
use uuid::Uuid;

const CONFLICT: &str = "CONFLICT: This team changed elsewhere. Reload before trying again.";
const DENIED: &str = "ACCESS: Only a team owner or the development Owner can manage this team.";
const MISSING: &str = "This team is unavailable or deleted. Reload the teams directory.";
const ADMIN: &str = "ACCESS: Only administrators can manage users.";
const INVALID: &str = "Choose a canonical local person, not an imported user or team.";
type Result<T> = std::result::Result<T, Failure>;
enum Failure {
    Message(&'static str),
    Database,
}
impl From<&'static str> for Failure {
    fn from(s: &'static str) -> Self {
        Self::Message(s)
    }
}
impl From<postgres::Error> for Failure {
    fn from(e: postgres::Error) -> Self {
        log::error!("directory database error: {:?}", e.code());
        Self::Database
    }
}
pub(super) fn forgot(db: &mut Client, req: &mut dyn WireRequest) -> ApiResult {
    if req.method() != &Method::Post {
        return Err(405);
    }
    #[derive(serde::Deserialize)]
    struct Reset {
        login: String,
    }
    let Reset { login } = crate::read_json(req)?;
    if !login.trim().is_empty() && login.encode_utf16().count() <= 320 && !login.contains('\0') {
        db.execute("UPDATE accounts SET reset_requested=true,revision=revision+1 WHERE active AND password_verifier IS NOT NULL AND NOT reset_requested AND (lower(username)=lower($1) OR lower(email)=lower($1))", &[&login.trim()]).map_err(|_| 503u16)?;
    }
    Ok((b"true".to_vec(), None))
}
pub(super) fn directory(
    db: &mut Client,
    req: &mut dyn WireRequest,
    actor: access::Actor,
) -> ApiResult {
    if req.method() != &Method::Post {
        return Err(405);
    }
    let request: DirectoryRequest = crate::read_json_limit(req, 512 * 1024)?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    if request.action.is_some() {
        tx.execute(
            "SELECT pg_advisory_xact_lock(hashtext('boardcraft.directory'))",
            &[],
        )
        .map_err(|_| 503u16)?;
    }
    let account = actor.resolve(&mut tx)?;
    let page = match process(&mut tx, &account, request) {
        Ok(page) => {
            tx.commit().map_err(|_| 503u16)?;
            page
        }
        Err(Failure::Message(message)) => DirectoryPage {
            error: Some(message.into()),
            current: account.id,
            role: account.role.as_str().into(),
            ..Default::default()
        },
        Err(Failure::Database) => return Err(503),
    };
    Ok((serde_json::to_vec(&page).map_err(|_| 500u16)?, None))
}
fn process(
    tx: &mut Transaction<'_>,
    actor: &Account,
    request: DirectoryRequest,
) -> Result<DirectoryPage> {
    if actor.role == Role::Guest {
        return Err("ACCESS: Guest accounts can open their invited shareable boards.".into());
    }
    let mut q = request.query;
    let mut ended_sessions = None;
    let admin = actor.role == Role::Owner;
    if (q.users || q.inspect.is_some() || q.deleted) && !admin {
        return Err(ADMIN.into());
    }
    if let Some(action) = request.action {
        use DirectoryAction::*;
        match action {
            SaveUser {
                id,
                revision,
                username,
                email,
                role,
                active,
                password,
            } => {
                users::save(
                    tx,
                    actor,
                    users::UserEdit {
                        id,
                        revision,
                        username: &username,
                        email: &email,
                        role: &role,
                        active,
                        password: &password,
                    },
                )?;
            }
            EndSessions {
                id,
                revision,
                confirmed,
            } => {
                if !admin {
                    return Err(ADMIN.into());
                }
                if actor.id == id {
                    return Err("You cannot end your own sessions here.".into());
                }
                if !confirmed {
                    return Err("Confirm that you want to end this account's sessions.".into());
                }
                if tx
                    .query_opt(
                        "SELECT 1 FROM accounts WHERE id=$1 AND revision=$2 FOR UPDATE",
                        &[&id, &revision],
                    )?
                    .is_none()
                {
                    return Err(
                        "CONFLICT: The account changed. Reload sessions and review it again."
                            .into(),
                    );
                }
                ended_sessions = Some(
                    tx.execute("DELETE FROM account_sessions WHERE account_id=$1", &[&id])?
                        as usize,
                );
            }
            DeleteUser { id, revision } => {
                if !admin {
                    return Err(ADMIN.into());
                }
                if actor.id == id {
                    return Err("You cannot delete your own account.".into());
                }
                // Cascading removals change what an already-open team editor reviewed.
                tx.execute("UPDATE teams SET revision=revision+1 WHERE id IN (SELECT team_id FROM team_members WHERE account_id=$1 UNION SELECT team_id FROM team_requests WHERE account_id=$1 AND state='pending')", &[&id])?;
                tx.execute("DELETE FROM workspace_members WHERE account_id=$1", &[&id])?;
                if tx.execute(
                    "DELETE FROM accounts WHERE id=$1 AND revision=$2",
                    &[&id, &revision],
                )? != 1
                {
                    return Err(users::CONFLICT.into());
                }
                q.inspect = None;
            }
            CreateTeam {
                id,
                name,
                avatar,
                mut members,
            } => {
                if actor.role.is_read_only() {
                    return Err(DENIED.into());
                }
                if id.is_nil() {
                    return Err("Choose a valid team or operation identity.".into());
                }
                let name = validate(&name, avatar.as_deref())?;
                members.push(actor.id);
                members.sort();
                members.dedup();
                let fingerprint =
                    Sha256::digest(serde_json::to_vec(&(name, &avatar, &members)).unwrap())
                        .to_vec();
                if let Some(row) = tx.query_opt(
                    "SELECT created_by,fingerprint,deleted FROM teams WHERE id=$1",
                    &[&id],
                )? {
                    if row.get::<_, bool>(2) {
                        return Err(MISSING.into());
                    }
                    if row.get::<_, Option<Uuid>>(0) != Some(actor.id)
                        || row.get::<_, Option<Vec<u8>>>(1) != Some(fingerprint)
                    {
                        return Err(CONFLICT.into());
                    }
                } else {
                    tx.execute("INSERT INTO teams(id,name,avatar,created_by,fingerprint) VALUES ($1,$2,$3,$4,$5)", &[&id, &name, &avatar, &actor.id, &fingerprint])?;
                    for member in members {
                        person(tx, member)?;
                        tx.execute("INSERT INTO team_members(team_id,account_id,is_owner) VALUES ($1,$2,$3)", &[&id, &member, &(member == actor.id)])?;
                    }
                }
                q.team = Some(id);
                q.deleted = false;
            }
            ChangeTeam {
                id,
                revision,
                change,
            } => {
                let lifecycle = matches!(change, TeamChange::Delete | TeamChange::Restore);
                change_team(tx, actor, id, revision, change)?;
                q.team = if lifecycle { None } else { Some(id) };
            }
            RequestJoin { team, request } => join(tx, actor, team, request, None)?,
            ResolveJoin {
                team,
                revision,
                request,
                decision,
            } => join(tx, actor, team, request, Some((revision, decision)))?,
        }
    }
    let mut page = DirectoryPage {
        ended_sessions,
        current: actor.id,
        role: actor.role.as_str().into(),
        ..Default::default()
    };
    if q.users {
        user_page(tx, &q, &mut page)?;
    } else {
        team_page(tx, actor, &q, &mut page)?;
    }
    Ok(page)
}

fn validate<'a>(name: &'a str, avatar: Option<&str>) -> Result<&'a str> {
    if name.trim().is_empty()
        || name.trim().encode_utf16().count() > 160
        || name.chars().any(char::is_control)
    {
        return Err("Enter a team name of 1–160 characters without control characters.".into());
    }
    if let Some(data) = avatar {
        let error = "Choose a PNG avatar up to 256 × 256 pixels and 128 KB.";
        if data.len() > 174784 {
            return Err(error.into());
        }
        let bytes = STANDARD
            .decode(data.strip_prefix("data:image/png;base64,").ok_or(error)?)
            .map_err(|_| error)?;
        if !(57..=131072).contains(&bytes.len())
            || !matches!(&bytes[24..29], [8, 2 | 6, 0, 0, 0])
            || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            || !bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
            || [16, 20].into_iter().any(|i| {
                !(1..=256).contains(&u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()))
            })
        {
            return Err(error.into());
        }
        let mut chunks = &bytes[8..];
        let mut payload = 0;
        while !chunks.is_empty() {
            if chunks.len() < 12 {
                return Err(error.into());
            }
            let length = u32::from_be_bytes(chunks[..4].try_into().unwrap()) as usize;
            if length > chunks.len() - 12 {
                return Err(error.into());
            }
            let (chunk, next) = chunks.split_at(length + 12);
            match &chunk[4..8] {
                b"IHDR" if chunks.len() == bytes.len() - 8 => (),
                b"IDAT" => payload += length,
                b"IEND" if next.is_empty() && payload > 0 => (),
                b"acTL" => return Err(error.into()),
                _ if chunk[4] & 32 != 0 => (),
                _ => return Err(error.into()),
            }
            let mut crc = !0u32;
            for &byte in &chunk[4..8 + length] {
                crc ^= byte as u32;
                for _ in 0..8 {
                    crc = (crc >> 1) ^ if crc & 1 != 0 { 0xedb88320 } else { 0 };
                }
            }
            if (!crc).to_be_bytes() != chunk[8 + length..] {
                return Err(error.into());
            }
            chunks = next;
        }
        // Decode only after checking dimensions, color depth and the PNG envelope.
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).map_err(|_| error)?;
    }
    Ok(name.trim())
}
fn person(tx: &mut Transaction<'_>, id: Uuid) -> Result<String> {
    Ok(tx
        .query_opt(
            "SELECT role FROM accounts WHERE id=$1 AND active FOR SHARE",
            &[&id],
        )?
        .ok_or(INVALID)?
        .get(0))
}
fn owner(tx: &mut Transaction<'_>, team: Uuid, user: Uuid) -> Result<Option<bool>> {
    Ok(tx
        .query_opt(
            "SELECT is_owner FROM team_members WHERE team_id=$1 AND account_id=$2",
            &[&team, &user],
        )?
        .map(|r| r.get(0)))
}
fn bump(tx: &mut Transaction<'_>, team: Uuid) -> Result<()> {
    if tx.execute(
        "UPDATE teams SET revision=revision+1 WHERE id=$1 AND revision<2147483647",
        &[&team],
    )? != 1
    {
        return Err(CONFLICT.into());
    }
    Ok(())
}
fn change_team(
    tx: &mut Transaction<'_>,
    actor: &Account,
    id: Uuid,
    revision: i32,
    change: TeamChange,
) -> Result<()> {
    use TeamChange::*;
    let row = tx
        .query_opt(
            "SELECT revision,deleted FROM teams WHERE id=$1 FOR UPDATE",
            &[&id],
        )?
        .ok_or(MISSING)?;
    let mine = owner(tx, id, actor.id)?;
    let admin = actor.role == Role::Owner;
    if actor.role.is_read_only()
        || matches!(change, Restore) && !admin
        || matches!(change, Claim) && mine != Some(true)
        || !admin && mine != Some(true) && !matches!(change,Remove(user) if user==actor.id)
    {
        return Err(DENIED.into());
    }
    if row.get::<_, bool>(1) && !matches!(change, Restore) {
        return Err(MISSING.into());
    }
    if row.get::<_, i32>(0) != revision {
        return Err(CONFLICT.into());
    }
    let changed = match change {
        Edit { name, avatar } => {
            let name = validate(&name, avatar.as_deref())?;
            tx.execute("UPDATE teams SET name=$2,avatar=$3 WHERE id=$1 AND (name<>$2 OR avatar IS DISTINCT FROM $3)", &[&id, &name, &avatar])?
        }
        Add(user) => {
            person(tx, user)?;
            let count = tx.execute("INSERT INTO team_members(team_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING", &[&id, &user])?;
            tx.execute("UPDATE team_requests SET state='approved',resolved_by=$3 WHERE team_id=$1 AND account_id=$2 AND state='pending'", &[&id, &user, &actor.id])?;
            count
        }
        Remove(user) | Promote(user) | Demote(user) => {
            let role = person(tx, user)?;
            let was = owner(tx, id, user)?;
            if was == Some(true) && !matches!(change, Promote(_)) && tx.query_opt("SELECT 1 FROM team_members WHERE team_id=$1 AND is_owner AND account_id<>$2 LIMIT 1", &[&id, &user])?.is_none() {
                return Err("A team must retain at least one owner. Promote another member first.".into());
            }
            if matches!(change, Remove(_)) {
                tx.execute("DELETE FROM team_members WHERE team_id=$1 AND account_id=$2", &[&id, &user])?
            } else {
                if was.is_none() {
                    return Err("Add this person before changing team ownership.".into());
                }
                let promote = matches!(change, Promote(_));
                if promote && matches!(role.as_str(), "viewer" | "guest") {
                    return Err("A read-only user cannot manage a team.".into());
                }
                tx.execute("UPDATE team_members SET is_owner=$3 WHERE team_id=$1 AND account_id=$2 AND is_owner<>$3", &[&id, &user, &promote])?
            }
        }
        Claim => tx.execute("UPDATE team_members SET is_owner=false WHERE team_id=$1 AND account_id<>$2 AND is_owner", &[&id, &actor.id])?,
        Delete => {
            tx.execute("UPDATE team_requests SET state='cancelled',cancelled_by_deletion=true WHERE team_id=$1 AND state='pending'", &[&id])?;
            tx.execute("UPDATE teams SET deleted=true WHERE id=$1", &[&id])?
        }
        Restore => tx.execute("UPDATE teams SET deleted=false WHERE id=$1 AND deleted", &[&id])?,
        Subscribe { board, subscribed } => {
            if !subscribed {
                tx.execute("DELETE FROM team_boards WHERE team_id=$1 AND board_id=$2", &[&id, &board])?
            } else {
                if !access::can_read_board(tx, actor.id, crate::BoardId::new(board).ok_or("Invalid board.")?).map_err(|_| Failure::Database)? {
                    return Err("Choose an active board in an active workspace.".into());
                }
                let count = tx.execute("INSERT INTO team_boards(team_id,board_id) VALUES ($1,$2) ON CONFLICT DO NOTHING", &[&id, &board])?;
                if tx.query_one("SELECT count(*) FROM team_boards WHERE team_id=$1", &[&id])?.get::<_, i64>(0) > 100 {
                    return Err("A team can subscribe to at most 100 boards.".into());
                }
                count
            }
        }
    };
    if changed > 0 {
        bump(tx, id)?
    }
    Ok(())
}

fn join(
    tx: &mut Transaction<'_>,
    actor: &Account,
    team: Uuid,
    request: Uuid,
    decision: Option<(i32, JoinDecision)>,
) -> Result<()> {
    if request.is_nil() {
        return Err("Choose a valid team or operation identity.".into());
    }
    let revision: i32 = tx
        .query_opt(
            "SELECT revision FROM teams WHERE id=$1 AND NOT deleted FOR UPDATE",
            &[&team],
        )?
        .ok_or(MISSING)?
        .get(0);
    let previous = tx.query_opt("SELECT team_id,account_id,state,resolved_by,cancelled_by_deletion FROM team_requests WHERE id=$1", &[&request])?;
    if let Some((expected, decision)) = decision {
        let row = previous.ok_or("This membership request is unavailable. Reload the team.")?;
        if row.get::<_, Uuid>(0) != team {
            return Err(CONFLICT.into());
        }
        let user: Uuid = row.get(1);
        if matches!(decision, JoinDecision::Cancel) {
            if user != actor.id {
                return Err("ACCESS: Only the requester can cancel this request.".into());
            }
        } else if actor.role.is_read_only()
            || actor.role != Role::Owner && owner(tx, team, actor.id)? != Some(true)
        {
            return Err(DENIED.into());
        }
        let state = match decision {
            JoinDecision::Cancel => "cancelled",
            JoinDecision::Approve => "approved",
            JoinDecision::Reject => "rejected",
        };
        if row.get::<_, &str>(2) != "pending" {
            if row.get::<_, &str>(2) == state
                && row.get::<_, Option<Uuid>>(3) == Some(actor.id)
                && !row.get::<_, bool>(4)
            {
                return Ok(());
            }
            return Err(CONFLICT.into());
        }
        if revision != expected {
            return Err(CONFLICT.into());
        }
        if state == "approved" {
            person(tx, user)?;
            tx.execute("INSERT INTO team_members(team_id,account_id) VALUES ($1,$2) ON CONFLICT DO NOTHING", &[&team, &user])?;
        }
        tx.execute(
            "UPDATE team_requests SET state=$2,resolved_by=$3 WHERE id=$1",
            &[&request, &state, &actor.id],
        )?;
    } else {
        if let Some(row) = previous {
            if row.get::<_, Uuid>(0) != team || row.get::<_, Uuid>(1) != actor.id {
                return Err(CONFLICT.into());
            }
            return Ok(());
        }
        if actor.role.is_read_only() {
            return Err("ACCESS: Read-only users cannot request membership.".into());
        }
        if owner(tx, team, actor.id)?.is_some() {
            return Err("You are already a member of this team.".into());
        }
        if tx.execute("INSERT INTO team_requests(id,team_id,account_id,state) VALUES ($1,$2,$3,'pending') ON CONFLICT DO NOTHING", &[&request, &team, &actor.id])? == 0 {
            return Err("CONFLICT: You already have a pending request. Reload to view or cancel that request.".into());
        }
    }
    bump(tx, team)
}
fn user_page(tx: &mut Transaction<'_>, q: &DirectoryQuery, page: &mut DirectoryPage) -> Result<()> {
    let text = q.search.trim();
    let args: &[&(dyn postgres::types::ToSql + Sync)] = &[&text, &q.role];
    let filter = "FROM accounts WHERE ($2='' OR role=$2) AND (strpos(lower(username),lower($1))>0 OR strpos(lower(email),lower($1))>0)";
    page.total = tx
        .query_one(&format!("SELECT count(*) {filter}"), args)?
        .get::<_, i64>(0) as usize;
    page.active_admins = tx.query_one("SELECT count(*) FROM accounts WHERE active AND role='owner' AND password_verifier IS NOT NULL", &[])?.get::<_, i64>(0) as usize;
    let offset = q.offset.min(page.total.saturating_sub(1) / 50 * 50) as i64;
    page.users = tx
        .query(&format!("SELECT id,username,email,role,active,revision,password_verifier IS NULL,reset_requested,(SELECT count(*) FROM account_sessions s WHERE s.account_id=accounts.id) {filter} ORDER BY lower(username),id LIMIT 50 OFFSET $3"), &[&text, &q.role, &offset])?
        .into_iter()
        .map(|r| ManagedUser { id: r.get(0), username: r.get(1), email: r.get(2), role: r.get(3), active: r.get(4), revision: r.get(5), needs_password: r.get(6), reset_requested: r.get(7), session_count: r.get::<_, i64>(8) as usize })
        .collect();
    page.mail = MailSetup {
        inbound_domain: std::env::var("BOARDCRAFT_INBOUND_DOMAIN").ok(),
        inbound_mx_host: std::env::var("BOARDCRAFT_INBOUND_MX_HOST").ok(),
        outbound_domain: std::env::var("BOARDCRAFT_OUTBOUND_DOMAIN").ok(),
    };
    if let Some(id) = q.inspect {
        let r = tx.query_opt("SELECT username,role,active,password_verifier IS NOT NULL FROM accounts WHERE id=$1", &[&id])?.ok_or(users::CONFLICT)?;
        let role = r.get::<_, &str>(1);
        page.access
            .push(format!("{} · {role}", r.get::<_, &str>(0)));
        if !r.get::<_, bool>(2) || !r.get::<_, bool>(3) {
            page.access.push("Cannot sign in".into());
            return Ok(());
        }
        let permission = match role {
            "owner" => "Administrator · edit",
            "member" => "Edit",
            _ => "View only",
        };
        for row in tx.query(
            &format!(
                "SELECT w.name FROM workspaces w WHERE {} ORDER BY w.name",
                access::workspace_visible("")
            ),
            &[&id],
        )? {
            page.access
                .push(format!("Workspace · {}", row.get::<_, &str>(0)));
        }
        for b in visible_boards(tx, id)? {
            page.access
                .push(format!("{} / {} · {permission}", b.workspace, b.name))
        }
        for row in tx.query("SELECT t.name,m.is_owner,(SELECT count(*) FROM team_boards b WHERE b.team_id=t.id) FROM teams t JOIN team_members m ON t.id=m.team_id WHERE NOT t.deleted AND m.account_id=$1 ORDER BY t.name", &[&id])? {
            page.access.push(format!("{} · {} · {} subscriptions (no access grant)", row.get::<_, &str>(0), if row.get::<_, bool>(1) { "Team owner" } else { "Team member" }, row.get::<_, i64>(2)));
        }
    }
    Ok(())
}
fn visible_boards(tx: &mut Transaction<'_>, id: Uuid) -> Result<Vec<TeamBoard>> {
    Ok(tx
        .query(&format!("SELECT b.board_id,b.name,w.name FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id WHERE {} AND {} ORDER BY b.name,b.board_id", access::workspace_visible(""), access::board_visible("")), &[&id])?
        .into_iter()
        .map(|r| TeamBoard { id: r.get(0), name: r.get(1), workspace: r.get(2) })
        .collect())
}
fn summary(r: Row) -> TeamSummary {
    TeamSummary {
        id: r.get(0),
        name: r.get(1),
        avatar: r.get(2),
        revision: r.get(3),
        deleted: r.get(4),
        count: r.get::<_, i64>(5) as usize,
        member: r.get(6),
        owner: r.get(7),
    }
}
fn team_page(
    tx: &mut Transaction<'_>,
    actor: &Account,
    q: &DirectoryQuery,
    page: &mut DirectoryPage,
) -> Result<()> {
    if q.offset > 10000
        || q.search.encode_utf16().count() > 160
        || q.search.chars().any(char::is_control)
    {
        return Err("Search supports at most 160 characters without control characters.".into());
    }
    let base = "FROM teams t LEFT JOIN team_members m ON t.id=m.team_id AND m.account_id=$1";
    let fields = "t.id,t.name,t.avatar,t.revision,t.deleted,(SELECT count(*) FROM team_members x WHERE x.team_id=t.id),m.account_id IS NOT NULL,coalesce(m.is_owner,false)";
    let filter = format!(
        "{base} WHERE t.deleted=$2 AND (NOT $3 OR m.account_id IS NOT NULL) AND strpos(lower(t.name),lower($4))>0"
    );
    let text = q.search.trim();
    page.total = tx
        .query_one(
            &format!("SELECT count(*) {filter}"),
            &[&actor.id, &q.deleted, &q.mine, &text],
        )?
        .get::<_, i64>(0) as usize;
    page.teams = tx
        .query(
            &format!("SELECT {fields} {filter} ORDER BY t.name,t.id LIMIT 50 OFFSET $5"),
            &[&actor.id, &q.deleted, &q.mine, &text, &(q.offset as i64)],
        )?
        .into_iter()
        .map(summary)
        .collect();
    let mut members = Vec::new();
    for row in tx.query(
        "SELECT a.id,a.username,a.email,a.role,coalesce(p.title,''),p.avatar_data_url,m.is_owner FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id LEFT JOIN team_members m ON m.account_id=a.id AND m.team_id=$1 WHERE a.active ORDER BY lower(a.username),a.id",
        &[&q.team],
    )? {
        let owner: Option<bool> = row.get(6);
        let p = TeamPerson { id: row.get(0), name: row.get(1), email: row.get(2), role: row.get(3), title: row.get(4), avatar: row.get(5), owner: owner.unwrap_or(false) };
        if owner.is_some() {
            members.push(p.clone())
        }
        page.people.push(p);
    }
    if let Some(id) = q.team {
        let team = summary(
            tx.query_opt(
                &format!("SELECT {fields} {base} WHERE t.id=$2 AND (NOT t.deleted OR $3)"),
                &[&actor.id, &id, &q.deleted],
            )?
            .ok_or(MISSING)?,
        );
        let manager = !actor.role.is_read_only() && (team.owner || actor.role == Role::Owner);
        let requests = tx
            .query(
                "SELECT r.id,r.account_id,a.username,r.state,r.created::text,r.cancelled_by_deletion FROM team_requests r JOIN accounts a ON a.id=r.account_id WHERE r.team_id=$1 AND ($2 OR r.account_id=$3) ORDER BY (r.state='pending') DESC,r.created DESC,r.id DESC LIMIT 100",
                &[&id, &manager, &actor.id],
            )?
            .into_iter()
            .map(|r| JoinRequest { id: r.get(0), user: r.get(1), name: r.get(2), state: r.get(3), created: r.get(4), cancelled_by_deletion: r.get(5) })
            .collect();
        page.boards = visible_boards(tx, actor.id)?;
        let ids: Vec<Uuid> = tx
            .query("SELECT board_id FROM team_boards WHERE team_id=$1", &[&id])?
            .into_iter()
            .map(|r| r.get(0))
            .collect();
        let boards = page
            .boards
            .iter()
            .filter(|b| ids.contains(&b.id))
            .cloned()
            .collect();
        page.detail = Some(TeamDetail {
            team,
            members,
            requests,
            boards,
        });
    }
    Ok(())
}
