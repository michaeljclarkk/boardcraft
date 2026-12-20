use crate::{ApiResult, access, wire::WireRequest};
use base64::{Engine, engine::general_purpose::STANDARD};
use boardcraft_account::{Account, Role, directory, teams as account_teams, users};
use boardcraft_api::teams::*;
use boardcraft_board::workspaces::{self, WorkspaceRecord, WorkspaceState};
use postgres::{Client, Row, Transaction};
use sha2::{Digest, Sha256};
use tiny_http::Method;
use uuid::Uuid;

const CONFLICT: &str = "CONFLICT: This team changed elsewhere. Reload before trying again.";
const DENIED: &str = "ACCESS: Only a team owner or the development Owner can manage this team.";
pub(super) const MISSING: &str = "This team is unavailable or deleted. Reload the teams directory.";
const ADMIN: &str = "ACCESS: Only administrators can manage users.";
const INVALID: &str = "Choose a canonical local person, not an imported user or team.";
pub(super) type Result<T> = std::result::Result<T, Failure>;
pub(super) enum Failure {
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
impl From<account_teams::TeamError> for Failure {
    fn from(error: account_teams::TeamError) -> Self {
        use account_teams::TeamError;
        match error {
            TeamError::Database(error) => Self::from(error),
            TeamError::Missing => Self::Message(MISSING),
            TeamError::Conflict => Self::Message(CONFLICT),
            TeamError::InvalidPerson => Self::Message(INVALID),
            TeamError::LastOwner => Self::Message(
                "A team must retain at least one owner. Promote another member first.",
            ),
            TeamError::NotMember => {
                Self::Message("Add this person before changing team ownership.")
            }
            TeamError::ReadOnlyMember => Self::Message("A read-only user cannot manage a team."),
            TeamError::BoardLimit => Self::Message("A team can subscribe to at most 100 boards."),
        }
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
        directory::request_password_reset(db, login.trim()).map_err(|_| 503u16)?;
    }
    Ok((b"true".to_vec(), None))
}
// Only the typed Team API requests these projections. Ordinary directory
// clients keep their existing payloads and page size.
#[derive(serde::Deserialize)]
struct TeamQuery {
    take: i32,
    user: Option<Uuid>,
}
#[derive(serde::Deserialize)]
struct Request {
    #[serde(flatten)]
    request: DirectoryRequest,
    team_query: Option<TeamQuery>,
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct TeamMetadata {
    pub deleted_at: Option<String>,
    pub joined_at: std::collections::HashMap<Uuid, String>,
    pub resolved_at: std::collections::HashMap<Uuid, String>,
    pub resolved_by: std::collections::HashMap<Uuid, Uuid>,
    pub workspace_ids: std::collections::HashMap<Uuid, Uuid>,
    pub request_status: Option<String>,
}

pub(super) fn directory(
    db: &mut Client,
    req: &mut dyn WireRequest,
    actor: access::Actor,
    hub: &crate::realtime::Hub,
) -> ApiResult {
    if req.method() != &Method::Post {
        return Err(405);
    }
    let Request {
        request,
        team_query,
    } = crate::read_json_limit(req, 512 * 1024)?;
    if !matches!(actor, access::Actor::Session(_))
        && (request.query.ownership
            || matches!(&request.action, Some(DirectoryAction::Ownership(_)))
            || request.query.permissions
            || request.query.users
            || request.query.inspect.is_some()
            || matches!(
                &request.action,
                Some(
                    DirectoryAction::ApiKey { .. }
                        | DirectoryAction::SaveUser { .. }
                        | DirectoryAction::DeleteUser { .. }
                        | DirectoryAction::EndSessions { .. }
                )
            ))
    {
        return Err(403);
    }
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    if request.action.is_some() {
        tx.execute(
            "SELECT pg_advisory_xact_lock(hashtext('boardcraft.directory'))",
            &[],
        )
        .map_err(|_| 503u16)?;
    }
    if request.query.ownership {
        tx.batch_execute("LOCK TABLE accounts IN SHARE MODE")
            .map_err(|_| 503u16)?;
    }
    let account = actor.resolve(&mut tx)?;
    let mut metadata = TeamMetadata::default();
    let access_change = match &request.action {
        Some(DirectoryAction::WorkspaceAccess { change, .. }) => match change {
            WorkspaceChange::Member { account, .. } => Some(Some(*account)),
            WorkspaceChange::Read | WorkspaceChange::Recovery => None,
            _ => Some(None),
        },
        _ => None,
    };
    let page = match process(
        &mut tx,
        &account,
        request,
        team_query.as_ref(),
        &mut metadata,
    ) {
        Ok(page) => {
            tx.commit().map_err(|_| 503u16)?;
            if let Some(recipient) = access_change {
                hub.publish_search_access(recipient);
            }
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
    if team_query.is_some() {
        if page.error.is_some() {
            metadata = TeamMetadata::default();
        }
        return Ok((
            serde_json::to_vec(&(&page, &metadata)).map_err(|_| 500u16)?,
            None,
        ));
    }
    Ok((serde_json::to_vec(&page).map_err(|_| 500u16)?, None))
}
fn process(
    tx: &mut Transaction<'_>,
    actor: &Account,
    request: DirectoryRequest,
    team_query: Option<&TeamQuery>,
    metadata: &mut TeamMetadata,
) -> Result<DirectoryPage> {
    if actor.role == Role::Guest {
        return Err("ACCESS: Guest accounts can open their invited shareable boards.".into());
    }
    let mut q = request.query;
    let mut ended_sessions = None;
    let mut deletion_receipt = false;
    let admin = actor.role == Role::Owner;
    let base = || DirectoryPage {
        current: actor.id,
        role: actor.role.as_str().into(),
        ..Default::default()
    };
    if q.ownership {
        if !admin {
            return Err(ADMIN.into());
        }
        let action = match request.action {
            None => None,
            Some(DirectoryAction::Ownership(action)) => Some(action),
            _ => return Err("Reload Board ownership.".into()),
        };
        let page = crate::graphql::accounts::ownership_directory(tx, action)?;
        return Ok(DirectoryPage {
            ownership: Some(page),
            ..base()
        });
    }
    if q.permissions {
        if !admin {
            return Err(ADMIN.into());
        }
        return Ok(base());
    }
    if (q.users || q.inspect.is_some() || q.deleted) && !admin {
        return Err(ADMIN.into());
    }
    if let Some(action) = request.action {
        use DirectoryAction::*;
        match action {
            Ownership(_) => return Err("Open Board ownership first.".into()),
            ApiKey {
                operation,
                revision,
            } => {
                return Ok(DirectoryPage {
                    key: Some(crate::api_keys::manage(tx, actor.id, operation, revision)?),
                    ..base()
                });
            }
            WorkspaceAccess { id, change } => {
                let mut page = base();
                workspace(tx, actor, id, change, &mut page)?;
                let Some(info) = &page.sharing else {
                    return Ok(page);
                };
                let manager = admin || actor.id == info.creator;
                page.people =
                    directory::workspace_people(tx, manager, info.creator, &info.members)?
                        .into_iter()
                        .map(|person| TeamPerson {
                            id: person.id,
                            name: person.username,
                            email: person.email,
                            role: person.role,
                            title: person.title,
                            avatar: None,
                            owner: person.id == info.creator,
                        })
                        .collect();
                return Ok(page);
            }
            SaveUser {
                id,
                revision,
                username,
                email,
                role,
                active,
                password,
            } => {
                let saved = users::save(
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
                if id.is_none() {
                    directory::create_notification_preferences(tx, saved)?;
                }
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
                let Some(ended) = directory::end_sessions(tx, id, revision)? else {
                    return Err(
                        "CONFLICT: The account changed. Reload sessions and review it again."
                            .into(),
                    );
                };
                ended_sessions = Some(ended);
            }
            DeleteUser { id, revision } => {
                if !admin {
                    return Err(ADMIN.into());
                }
                if actor.id == id {
                    return Err("You cannot delete your own account.".into());
                }
                // Cascading removals change what an already-open team editor reviewed.
                account_teams::bump_account_teams(tx, id)?;
                workspaces::delete_account_memberships(tx, id)?;
                if !directory::delete_user(tx, id, revision)? {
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
                account_teams::create_team(
                    tx,
                    id,
                    actor.id,
                    name,
                    avatar.as_deref(),
                    &fingerprint,
                    &members,
                )?;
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
                deletion_receipt = lifecycle && team_query.is_some();
                q.team = if lifecycle && !deletion_receipt {
                    None
                } else {
                    Some(id)
                };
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
        team_page(
            tx,
            actor,
            &q,
            &mut page,
            team_query,
            deletion_receipt,
            metadata,
        )?;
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
    Ok(account_teams::person_role(tx, id)?.ok_or(INVALID)?)
}
fn owner(tx: &mut Transaction<'_>, team: Uuid, user: Uuid) -> Result<Option<bool>> {
    Ok(account_teams::member_owner(tx, team, user)?)
}
fn bump(tx: &mut Transaction<'_>, team: Uuid) -> Result<()> {
    Ok(account_teams::bump_team(tx, team)?)
}
fn change_team(
    tx: &mut Transaction<'_>,
    actor: &Account,
    id: Uuid,
    revision: i32,
    change: TeamChange,
) -> Result<()> {
    use TeamChange::*;
    let row = account_teams::lock_team(tx, id)?.ok_or(MISSING)?;
    let mine = owner(tx, id, actor.id)?;
    let admin = actor.role == Role::Owner;
    if actor.role.is_read_only()
        || matches!(change, Restore) && !admin
        || matches!(change, Claim) && mine != Some(true)
        || !admin && mine != Some(true) && !matches!(change,Remove(user) if user==actor.id)
    {
        return Err(DENIED.into());
    }
    if row.deleted && !matches!(change, Restore) {
        return Err(MISSING.into());
    }
    if row.revision != revision {
        return Err(CONFLICT.into());
    }
    let changed = match change {
        Edit { name, avatar } => {
            let name = validate(&name, avatar.as_deref())?;
            account_teams::edit_team(tx, id, name, avatar.as_deref())?
        }
        Add(user) => account_teams::add_team_member(tx, id, user, actor.id)?,
        Remove(user) => account_teams::change_team_member(
            tx,
            id,
            user,
            account_teams::MemberRoleChange::Remove,
        )?,
        Promote(user) => account_teams::change_team_member(
            tx,
            id,
            user,
            account_teams::MemberRoleChange::Promote,
        )?,
        Demote(user) => account_teams::change_team_member(
            tx,
            id,
            user,
            account_teams::MemberRoleChange::Demote,
        )?,
        Claim => account_teams::claim_team(tx, id, actor.id)?,
        Delete => account_teams::delete_team(tx, id, actor.id)?,
        Restore => account_teams::restore_team(tx, id)?,
        Subscribe { board, subscribed } => {
            if !subscribed {
                account_teams::remove_team_board(tx, id, board)?
            } else {
                if !access::can_read_board(
                    tx,
                    actor.id,
                    crate::BoardId::new(board).ok_or("Invalid board.")?,
                )
                .map_err(|_| Failure::Database)?
                {
                    return Err("Choose an active board in an active workspace.".into());
                }
                account_teams::add_team_board(tx, id, board)?
            }
        }
    };
    if changed > 0 {
        account_teams::bump_team(tx, id)?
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
    let revision: i32 = account_teams::lock_joinable_team(tx, team)?.ok_or(MISSING)?;
    let previous = account_teams::join_request(tx, request)?;
    if let Some((expected, decision)) = decision {
        let row = previous.ok_or("This membership request is unavailable. Reload the team.")?;
        if row.team_id != team {
            return Err(CONFLICT.into());
        }
        let user = row.account_id;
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
        if row.state != "pending" {
            if row.state == state && row.resolved_by == Some(actor.id) && !row.cancelled_by_deletion
            {
                return Ok(());
            }
            return Err(CONFLICT.into());
        }
        if revision != expected {
            return Err(CONFLICT.into());
        }
        if state == "approved" {
            account_teams::add_join_member(tx, team, user)?;
        }
        account_teams::resolve_join_request(tx, request, state, actor.id)?;
    } else {
        if let Some(row) = previous {
            if row.team_id != team || row.account_id != actor.id {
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
        if !account_teams::create_join_request(tx, request, team, actor.id)? {
            return Err("CONFLICT: You already have a pending request. Reload to view or cancel that request.".into());
        }
    }
    bump(tx, team)
}
fn user_page(tx: &mut Transaction<'_>, q: &DirectoryQuery, page: &mut DirectoryPage) -> Result<()> {
    let listing = directory::user_listing(tx, &q.search, &q.role, q.offset)?;
    page.total = listing.total;
    page.active_admins = listing.active_admins;
    page.users = listing
        .users
        .into_iter()
        .map(|user| ManagedUser {
            id: user.id,
            username: user.username,
            email: user.email,
            role: user.role,
            active: user.active,
            revision: user.revision,
            needs_password: user.needs_password,
            reset_requested: user.reset_requested,
            session_count: user.session_count,
        })
        .collect();
    page.mail = MailSetup {
        inbound_domain: std::env::var("BOARDCRAFT_INBOUND_DOMAIN").ok(),
        inbound_mx_host: std::env::var("BOARDCRAFT_INBOUND_MX_HOST").ok(),
        outbound_domain: std::env::var("BOARDCRAFT_OUTBOUND_DOMAIN").ok(),
    };
    if let Some(id) = q.inspect {
        let user = directory::inspect_user(tx, id)?.ok_or(users::CONFLICT)?;
        let role = user.role.as_str();
        page.access.push(format!("{} · {role}", user.username));
        if !user.active || !user.can_sign_in {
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
        for b in visible_boards(tx, id, None)? {
            page.access
                .push(format!("{} / {} · {permission}", b.workspace, b.name))
        }
        for membership in account_teams::account_team_memberships(tx, id)? {
            page.access.push(format!(
                "{} · {} · {} subscriptions (no access grant)",
                membership.name,
                if membership.is_owner {
                    "Team owner"
                } else {
                    "Team member"
                },
                membership.board_count
            ));
        }
    }
    Ok(())
}
fn visible_boards(
    tx: &mut Transaction<'_>,
    id: Uuid,
    mut metadata: Option<&mut TeamMetadata>,
) -> Result<Vec<TeamBoard>> {
    Ok(tx
        .query(&format!("SELECT b.board_id,b.name,w.name,w.id FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id WHERE {} AND {} ORDER BY b.name,b.board_id", access::workspace_visible(""), access::board_visible("")), &[&id])?
        .into_iter()
        .map(|r| {
            if let Some(meta)=metadata.as_deref_mut() { meta.workspace_ids.insert(r.get(0),r.get(3)); }
            TeamBoard { id: r.get(0), name: r.get(1), workspace: r.get(2) }
        })
        .collect())
}
fn summary(record: account_teams::TeamSummaryRecord) -> TeamSummary {
    TeamSummary {
        id: record.id,
        name: record.name,
        avatar: record.avatar,
        revision: record.revision,
        deleted: record.deleted,
        count: record.count,
        member: record.member,
        owner: record.owner,
    }
}
fn team_page(
    tx: &mut Transaction<'_>,
    actor: &Account,
    q: &DirectoryQuery,
    page: &mut DirectoryPage,
    team_query: Option<&TeamQuery>,
    deletion_receipt: bool,
    metadata: &mut TeamMetadata,
) -> Result<()> {
    let take = team_query.map_or(50, |q| q.take);
    if !(1..=100).contains(&take) {
        return Err("Choose a page of 1–100 teams within the first 10,000 results.".into());
    }
    let target = team_query
        .and_then(|q| q.user)
        .or_else(|| q.mine.then_some(actor.id));
    if let Some(user) = target {
        person(tx, user)?;
    }
    if q.offset > 10000
        || q.search.encode_utf16().count() > 160
        || q.search.chars().any(char::is_control)
    {
        return Err("Search supports at most 160 characters without control characters.".into());
    }
    let listing = account_teams::team_page(
        tx,
        &account_teams::TeamPageQuery {
            actor: actor.id,
            deleted: q.deleted,
            target,
            search: &q.search,
            offset: q.offset,
            take,
        },
    )?;
    page.total = listing.total;
    page.teams = listing.teams.into_iter().map(summary).collect();
    let mut members = Vec::new();
    for row in account_teams::team_members(tx, q.team)? {
        let owner = row.owner;
        let p = TeamPerson {
            id: row.id,
            name: row.username,
            email: row.email,
            role: row.role,
            title: row.title,
            avatar: row.avatar,
            owner: owner.unwrap_or(false),
        };
        if owner.is_some() {
            if let Some(date) = row.joined_at {
                metadata.joined_at.insert(p.id, date);
            }
            members.push(p.clone())
        }
        page.people.push(p);
    }
    if let Some(id) = q.team {
        let head =
            account_teams::team_detail_head(tx, actor.id, id, q.deleted || deletion_receipt)?
                .ok_or(MISSING)?;
        metadata.deleted_at = head.deleted_at;
        let team = summary(head.team);
        let manager = !actor.role.is_read_only() && (team.owner || actor.role == Role::Owner);
        let requests = account_teams::team_requests(tx, id, manager, actor.id)?
            .into_iter()
            .map(|r| {
                if let Some(date) = r.resolved_at {
                    metadata.resolved_at.insert(r.id, date);
                }
                if let Some(user) = r.resolved_by {
                    metadata.resolved_by.insert(r.id, user);
                }
                JoinRequest {
                    id: r.id,
                    user: r.user,
                    name: r.username,
                    state: r.state,
                    created: if team_query.is_some() {
                        r.created_iso
                    } else {
                        r.created_text
                    },
                    cancelled_by_deletion: r.cancelled_by_deletion,
                }
            })
            .collect();
        if team_query.is_some() {
            metadata.request_status = account_teams::team_request_status(tx, id, actor.id)?;
        }
        page.boards = visible_boards(tx, actor.id, team_query.map(|_| metadata))?;
        let ids = account_teams::team_board_ids(tx, id)?;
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

fn workspace_entry(row: Row) -> WorkspaceEntry {
    WorkspaceEntry {
        id: row.get("id"),
        name: row.get("name"),
        revision: row.get("access_revision"),
        active: row.get("active"),
        archived: row.get("archived"),
        open: row.get("is_open"),
    }
}

fn workspace_entry_from_record(record: WorkspaceRecord) -> WorkspaceEntry {
    WorkspaceEntry {
        id: record.id,
        name: record.name,
        revision: record.revision,
        active: record.active,
        archived: record.archived,
        open: record.open,
    }
}

fn workspace_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.contains('\0') || name.encode_utf16().count() > 160 {
        return Err("Use a name of 1–160 characters.".into());
    }
    Ok(name)
}

fn workspace(
    tx: &mut Transaction<'_>,
    actor: &Account,
    id: Uuid,
    change: WorkspaceChange,
    page: &mut DirectoryPage,
) -> Result<()> {
    use WorkspaceChange::*;
    const CONFLICT: &str = "This workspace changed elsewhere. Reload before trying again.";
    if !matches!(change, Read | Member { .. } | SetOpen { .. }) && actor.role != Role::Owner {
        return Err("ACCESS: Only administrators can manage workspaces.".into());
    }
    if id.is_nil() && !matches!(change, Recovery) {
        return Err("Choose a valid workspace.".into());
    }
    let position = match &change {
        Save { position, .. } => Some(*position),
        _ => None,
    };
    match &change {
        Create { name }
        | Save {
            name, revision: 0, ..
        } => {
            let name = workspace_name(name)?;
            // Retrying the same creator's request must not overwrite a later edit or restore.
            let record =
                workspaces::create_workspace(tx, id, actor.id, name, position)?.ok_or(CONFLICT)?;
            page.workspaces.push(workspace_entry_from_record(record));
            return Ok(());
        }
        Rename { name, revision } | Save { name, revision, .. } => {
            let name = workspace_name(name)?;
            let record =
                workspaces::rename_workspace(tx, id, *revision, name, position)?.ok_or(CONFLICT)?;
            page.workspaces.push(workspace_entry_from_record(record));
            return Ok(());
        }
        Archive { revision } | Delete { revision } | Restore { revision } => {
            let state = match &change {
                Restore { .. } => WorkspaceState::Active,
                Archive { .. } => WorkspaceState::Archived,
                _ => WorkspaceState::Deleted,
            };
            let record =
                workspaces::set_workspace_state(tx, id, *revision, state)?.ok_or(CONFLICT)?;
            page.workspaces.push(workspace_entry_from_record(record));
            return Ok(());
        }
        Read | Member { .. } | SetOpen { .. } => {}
        Recovery => {
            page.workspaces = tx
                .query(
                    "SELECT id,name,access_revision,active,is_open,archived FROM workspaces
                 WHERE NOT active ORDER BY position,lower(name),id",
                    &[],
                )?
                .into_iter()
                .map(workspace_entry)
                .collect();
            return Ok(());
        }
    }
    let sql = format!(
        "SELECT w.creator_id,w.is_open,w.access_revision,w.name FROM workspaces w WHERE w.id=$2 AND {} FOR UPDATE",
        access::workspace_visible("")
    );
    let row = tx
        .query_opt(&sql, &[&actor.id, &id])?
        .ok_or("Workspace unavailable. Reload your workspaces.")?;
    let creator = row.get::<_, Uuid>(0);
    let mut open = row.get(1);
    let mut revision = row.get::<_, i32>(2);
    let changed = match change {
        WorkspaceChange::Read => false,
        WorkspaceChange::SetOpen {
            open: value,
            revision: expected,
        } => {
            if actor.role != Role::Owner {
                return Err("Only administrators can change the workspace type.".into());
            }
            if revision != expected {
                return Err(CONFLICT.into());
            }
            open = value;
            true
        }
        WorkspaceChange::Member { account, joined } => {
            if actor.id != account && actor.id != creator && actor.role != Role::Owner {
                return Err(
                    "Only administrators and the workspace owner can manage other members.".into(),
                );
            }
            if account == creator {
                return Err("The workspace creator remains its owner.".into());
            }
            if joined {
                if person(tx, account)? == "guest" {
                    return Err("Invite guests to an individual shareable board.".into());
                }
            }
            workspaces::set_workspace_member(tx, id, account, joined)?
        }
        _ => unreachable!("Workspace administration returns before membership handling"),
    };
    if changed {
        revision = workspaces::set_workspace_open(tx, id, open)?;
    }
    let members = tx
        .query(
            "SELECT account_id FROM workspace_members WHERE workspace_id=$1 ORDER BY account_id",
            &[&id],
        )?
        .into_iter()
        .map(|r| r.get(0))
        .collect();
    page.workspaces.push(WorkspaceEntry {
        id,
        name: row.get(3),
        revision,
        active: true,
        archived: false,
        open,
    });
    page.sharing = Some(WorkspaceSharing {
        creator,
        open,
        revision,
        members,
    });
    Ok(())
}
