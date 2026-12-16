use super::*;
use boardcraft_mobile_edit_client::teams::{
    DirectoryAction, DirectoryPage, DirectoryQuery, DirectoryRequest, ManagedUser,
};
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject};

#[derive(Copy, Clone, GraphQLEnum)]
pub(super) enum AccountRole {
    Admin,
    Member,
    Viewer,
    Guest,
}
impl AccountRole {
    fn code(&self) -> &'static str {
        match self {
            Self::Admin => "owner",
            Self::Member => "member",
            Self::Viewer => "viewer",
            Self::Guest => "guest",
        }
    }
}
#[derive(GraphQLObject)]
pub(super) struct ManagedAccount {
    id: String,
    username: String,
    email: Option<String>,
    role: AccountRole,
    disabled: bool,
    revision: i32,
    needs_password: bool,
    reset_requested: bool,
}
impl From<ManagedUser> for ManagedAccount {
    fn from(u: ManagedUser) -> Self {
        Self {
            id: u.id.to_string(),
            username: u.username,
            email: (!u.email.is_empty()).then_some(u.email),
            role: match u.role.as_str() {
                "owner" => AccountRole::Admin,
                "member" => AccountRole::Member,
                "viewer" => AccountRole::Viewer,
                _ => AccountRole::Guest,
            },
            disabled: !u.active,
            revision: u.revision,
            needs_password: u.needs_password,
            reset_requested: u.reset_requested,
        }
    }
}
#[derive(GraphQLObject)]
pub(super) struct ManagedAccountDirectory {
    pub(super) users: Vec<ManagedAccount>,
    offset: i32,
    matching_count: i32,
    active_admin_count: i32,
    current_account_id: String,
}
#[derive(GraphQLObject)]
struct AdminSessionAccount {
    id: String,
    username: String,
    disabled: bool,
    revision: i32,
    session_count: i32,
}
#[derive(GraphQLObject)]
pub(super) struct AdminSessionPage {
    accounts: Vec<AdminSessionAccount>,
    offset: i32,
    matching_count: i32,
    current_account_id: String,
}
#[derive(GraphQLObject)]
pub(super) struct MailDnsSetup {
    inbound_domain: Option<String>,
    inbound_mx_host: Option<String>,
    inbound_configured: bool,
    outbound_domain: Option<String>,
    outbound_configured: bool,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveAccountInput {
    id: Option<String>,
    revision: i32,
    username: String,
    email: Option<String>,
    role: AccountRole,
    disabled: bool,
    password: Option<String>,
}

pub(super) fn admin(context: &GraphqlContext) -> FieldResult<()> {
    if !matches!(context.actor, access::Actor::Session(_))
        || context.account.role != boardcraft_account::Role::Owner
    {
        return Err(status_error(ApiError::Status(403)));
    }
    Ok(())
}
fn page(
    c: &GraphqlContext,
    search: Option<String>,
    role: Option<AccountRole>,
    offset: i32,
    action: Option<DirectoryAction>,
) -> FieldResult<DirectoryPage> {
    admin(c)?;
    let request = DirectoryRequest {
        query: DirectoryQuery {
            users: true,
            search: search.unwrap_or_default(),
            role: role.map(|v| v.code().to_string()).unwrap_or_default(),
            offset: usize::try_from(offset).map_err(|_| bad_input())?,
            ..Default::default()
        },
        action,
    };
    let page: DirectoryPage = payload(c.call(
        Method::Post,
        "/navigation/directory".into(),
        Some(&serde_json::to_value(request).map_err(|_| internal())?),
    )?)?;
    if let Some(error) = page.error {
        return Err(FieldError::new(error, graphql_value!({"code":"ACCOUNT"})));
    }
    Ok(page)
}
pub(super) fn directory(
    c: &GraphqlContext,
    search: Option<String>,
    role: Option<AccountRole>,
    offset: i32,
) -> FieldResult<ManagedAccountDirectory> {
    let p = page(c, search, role, offset, None)?;
    Ok(ManagedAccountDirectory {
        users: p.users.into_iter().map(Into::into).collect(),
        offset: offset.min(p.total.saturating_sub(1) as i32 / 50 * 50),
        matching_count: p.total as i32,
        active_admin_count: p.active_admins as i32,
        current_account_id: p.current.to_string(),
    })
}
pub(super) fn sessions(
    c: &GraphqlContext,
    search: Option<String>,
    offset: i32,
) -> FieldResult<AdminSessionPage> {
    let p = page(c, search, None, offset, None)?;
    let accounts = p
        .users
        .into_iter()
        .map(|u| AdminSessionAccount {
            id: u.id.to_string(),
            username: u.username,
            revision: u.revision,
            disabled: !u.active,
            session_count: u.session_count as i32,
        })
        .collect();
    Ok(AdminSessionPage {
        accounts,
        offset: offset.min(p.total.saturating_sub(1) as i32 / 50 * 50),
        matching_count: p.total as i32,
        current_account_id: p.current.to_string(),
    })
}
pub(super) fn mail(c: &GraphqlContext) -> FieldResult<MailDnsSetup> {
    let m = page(c, None, None, 0, None)?.mail;
    Ok(MailDnsSetup {
        inbound_configured: m.inbound_domain.is_some() && m.inbound_mx_host.is_some(),
        outbound_configured: m.outbound_domain.is_some(),
        inbound_domain: m.inbound_domain,
        inbound_mx_host: m.inbound_mx_host,
        outbound_domain: m.outbound_domain,
    })
}
pub(super) fn save(c: &GraphqlContext, input: SaveAccountInput) -> FieldResult<ManagedAccount> {
    let name = input.username.trim().to_string();
    let id = input
        .id
        .map(|id| id.parse())
        .transpose()
        .map_err(|_| bad_input())?;
    let action = DirectoryAction::SaveUser {
        id,
        username: input.username,
        revision: input.revision,
        email: input.email.unwrap_or_default(),
        role: input.role.code().into(),
        active: !input.disabled,
        password: input.password.unwrap_or_default(),
    };
    let mut p = page(c, Some(name.clone()), None, 0, Some(action))?;
    let mut offset = 0;
    loop {
        if let Some(saved) = p
            .users
            .into_iter()
            .find(|u| id.map_or_else(|| u.username == name, |key| u.id == key))
        {
            return Ok(saved.into());
        }
        offset += 50;
        if offset as usize >= p.total {
            return Err(internal());
        }
        p = page(c, Some(name.clone()), None, offset, None)?;
    }
}
pub(super) fn delete(c: &GraphqlContext, id: String, revision: i32) -> FieldResult<bool> {
    page(
        c,
        None,
        None,
        0,
        Some(DirectoryAction::DeleteUser {
            id: id.parse().map_err(|_| bad_input())?,
            revision,
        }),
    )?;
    Ok(true)
}
pub(super) fn revoke(
    c: &GraphqlContext,
    id: String,
    revision: i32,
    confirmed: bool,
) -> FieldResult<i32> {
    let p = page(
        c,
        None,
        None,
        0,
        Some(DirectoryAction::EndSessions {
            id: id.parse().map_err(|_| bad_input())?,
            revision,
            confirmed,
        }),
    )?;
    Ok(p.ended_sessions.unwrap_or_default() as i32)
}

#[derive(Clone, Copy, GraphQLEnum)]
pub(super) enum RecoveryResource {
    Workspace,
    Board,
    Group,
    Column,
    Item,
    Subitem,
}
#[derive(GraphQLObject)]
struct RecoveryEntry {
    kind: RecoveryResource,
    id: String,
    name: String,
    location: String,
    board_id: Option<Uuid>,
    board_revision: i32,
    revision: i32,
    restore_block_reason: Option<String>,
}
#[derive(GraphQLObject)]
pub(super) struct AccountRecoveryPage {
    entries: Vec<RecoveryEntry>,
    next_offset: Option<i32>,
}
pub(super) fn recovery(
    c: &GraphqlContext,
    state: GqlResourceState,
    search: String,
    kind: Option<RecoveryResource>,
    offset: i32,
) -> FieldResult<AccountRecoveryPage> {
    if offset < 0 || search.encode_utf16().count() > 240 || c.mode == Mode::Scoped {
        return Err(bad_input());
    }
    let (code, tag) = match state {
        GqlResourceState::Archived => (1i32, "archived"),
        GqlResourceState::Deleted => (2, "deleted"),
        _ => return Err(bad_input()),
    };
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    let actor = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(ApiError::Status(s)))?;
    let sql=format!("WITH allowed AS (
        SELECT b.board_id,b.name,b.state,w.name AS workspace,w.name||' › '||b.name AS path,
          r.revision,NOT w.active AS hidden,
          CASE WHEN NOT w.active THEN 'Restore the workspace first.'
               WHEN NOT b.active THEN 'Restore the board first.' END AS blocked
        FROM board_policies b JOIN boards r ON r.id=b.board_id JOIN workspaces w ON w.id=b.workspace_id
        WHERE b.state!='staging' AND {ws} AND {board}
    ), resources(kind,id,name,location,board_id,board_revision,revision,blocked) AS (
        SELECT 0,w.id::text,w.name,''::text,NULL::uuid,0::bigint,w.access_revision::bigint,NULL::text
        FROM workspaces w WHERE NOT w.active AND w.archived=($2::integer=1) AND {ws}
        UNION ALL
        SELECT 1,board_id::text,name,workspace,board_id,revision,revision,CASE WHEN hidden THEN blocked END
        FROM allowed WHERE state=$3
        UNION ALL
        SELECT 2,g.id::text,g.name,b.path,b.board_id,b.revision,g.revision,b.blocked
        FROM allowed b JOIN board_groups g ON g.board_id=b.board_id WHERE NOT g.active AND g.deleted=($2=2)
        UNION ALL
        SELECT 3,c.id::text,c.title,b.path,b.board_id,b.revision,c.revision,b.blocked
        FROM allowed b JOIN board_columns c ON c.board_id=b.board_id WHERE c.state::int=$2
        UNION ALL
        SELECT CASE WHEN i.parent_item_id IS NULL THEN 4 ELSE 5 END,i.id::text,i.title,
          concat_ws(' › ',b.path,g.name,p.title),b.board_id,b.revision,i.revision,
          COALESCE(b.blocked,CASE WHEN NOT g.active THEN 'Restore the group first.' WHEN p.state<>0 THEN 'Restore the parent item first.' END)
        FROM allowed b JOIN board_items i ON i.board_id=b.board_id
        JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id
        LEFT JOIN board_items p ON p.board_id=i.board_id AND p.id=i.parent_item_id WHERE i.state=$2
    ) SELECT * FROM resources WHERE ($4::integer IS NULL OR kind=$4)
      AND (strpos(lower(name),lower($5))>0 OR strpos(lower(location),lower($5))>0)
      ORDER BY name,kind,board_id,id LIMIT 101 OFFSET $6",ws=access::workspace_allowed(""),board=access::board_allowed(""));
    let mut rows = tx
        .query(
            &sql,
            &[
                &actor.id,
                &code,
                &tag,
                &kind.map(|k| k as i32),
                &search.trim(),
                &i64::from(offset),
            ],
        )
        .map_err(|_| internal())?;
    let next_offset = if rows.len() > 100 {
        rows.pop();
        offset.checked_add(100)
    } else {
        None
    };
    use RecoveryResource::*;
    let entries = rows
        .into_iter()
        .map(|r| {
            Ok(RecoveryEntry {
                kind: [Workspace, Board, Group, Column, Item, Subitem][r.get::<_, i32>(0) as usize],
                id: r.get(1),
                name: r.get(2),
                location: r.get(3),
                board_id: r.get(4),
                board_revision: i32_revision(r.get(5))?,
                revision: i32_revision(r.get(6))?,
                restore_block_reason: r.get(7),
            })
        })
        .collect::<FieldResult<Vec<_>>>()?;
    Ok(AccountRecoveryPage {
        entries,
        next_offset,
    })
}

#[derive(GraphQLObject)]
pub(super) struct AdminUsageSummary {
    window_start_utc: String,
    as_of_utc: String,
    count_limit: i32,
    enabled_accounts: i32,
    active_workspaces: i32,
    active_boards: i32,
    active_items: i32,
    board_visitors: i32,
    boards_visited: i32,
    board_change_entries: i32,
}
pub(super) fn usage(c: &GraphqlContext) -> FieldResult<AdminUsageSummary> {
    admin(c)?;
    let mut db = c.db.lock().map_err(|_| internal())?;
    let row=db.query_one("WITH live AS (
 SELECT b.board_id FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id WHERE b.active AND w.active
 ), visits AS (
 SELECT v.* FROM board_visits v JOIN live USING(board_id) WHERE visited_at>=now()-interval '7 days' AND visited_at<now()
 )
 SELECT to_char((now()-interval '7 days') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
 to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
 (SELECT count(*)::int FROM (SELECT 1 FROM accounts WHERE active LIMIT 100000) a),
 (SELECT count(*)::int FROM (SELECT 1 FROM workspaces WHERE active LIMIT 100000) w),
 (SELECT count(*)::int FROM (SELECT 1 FROM live LIMIT 100000) b),
 (SELECT count(*)::int FROM (SELECT 1 FROM board_items i JOIN live USING(board_id)
 JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id
 LEFT JOIN board_items p ON p.id=i.parent_item_id WHERE g.active AND i.state=0 AND (p.state=0 OR i.parent_item_id IS NULL) LIMIT 100000) items),
 (SELECT count(*)::int FROM (SELECT DISTINCT account_id FROM visits LIMIT 100000) people),
 (SELECT count(*)::int FROM (SELECT DISTINCT board_id FROM visits LIMIT 100000) visited),
 (SELECT count(*)::int FROM (SELECT 1 FROM item_activity JOIN live USING(board_id) WHERE occurred_at>=now()-interval '7 days' AND occurred_at<now() LIMIT 100000) changes)",&[]).map_err(|_|internal())?;
    Ok(AdminUsageSummary {
        window_start_utc: row.get(0),
        as_of_utc: row.get(1),
        count_limit: 100000,
        enabled_accounts: row.get(2),
        active_workspaces: row.get(3),
        active_boards: row.get(4),
        active_items: row.get(5),
        board_visitors: row.get(6),
        boards_visited: row.get(7),
        board_change_entries: row.get(8),
    })
}

#[derive(GraphQLObject)]
struct AdminCleanupBoard {
    id: Uuid,
    revision: i32,
    name: String,
    workspace: String,
    creator: String,
    created_at: Option<String>,
    updated_at: Option<String>,
}
#[derive(GraphQLObject)]
pub(super) struct AdminCleanupBoardPage {
    boards: Vec<AdminCleanupBoard>,
    next_offset: Option<i32>,
    previous_offset: Option<i32>,
}
pub(super) fn cleanup(
    c: &GraphqlContext,
    archived: bool,
    offset: i32,
) -> FieldResult<AdminCleanupBoardPage> {
    admin(c)?;
    if !(0..=i32::MAX - 25).contains(&offset) {
        return Err(bad_input());
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let state = if archived { "archived" } else { "active" };
    let mut rows=db.query("SELECT b.board_id,r.revision,b.name,w.name,COALESCE(a.username,b.creator_id::text),
 to_char(b.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"'),
 to_char(b.modified_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')
 FROM board_policies b JOIN boards r ON r.id=b.board_id JOIN workspaces w ON w.id=b.workspace_id
 LEFT JOIN accounts a ON a.id=b.creator_id WHERE w.active AND b.kind='main' AND b.state=$1 ORDER BY b.name,b.board_id LIMIT 26 OFFSET $2",&[&state,&i64::from(offset)]).map_err(|_|internal())?;
    let next_offset = (rows.len() > 25).then_some(offset + 25);
    rows.truncate(25);
    let boards = rows
        .into_iter()
        .map(|r| {
            Ok(AdminCleanupBoard {
                id: r.get(0),
                revision: i32_revision(r.get(1))?,
                name: r.get(2),
                workspace: r.get(3),
                creator: r.get(4),
                created_at: r.get(5),
                updated_at: r.get(6),
            })
        })
        .collect::<FieldResult<Vec<_>>>()?;
    Ok(AdminCleanupBoardPage {
        boards,
        next_offset,
        previous_offset: (offset > 0).then_some((offset - 25).max(0)),
    })
}
pub(super) fn set_archived(
    c: &GraphqlContext,
    id: Uuid,
    revision: i32,
    archived: bool,
) -> FieldResult<i32> {
    admin(c)?;
    let (before, after) = if archived {
        ("active", "archived")
    } else {
        ("archived", "active")
    };
    let eligible=c.db.lock().map_err(|_|internal())?.query_opt("SELECT 1 FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id WHERE w.active AND b.kind='main' AND b.board_id=$1 AND b.state=$2",&[&id,&before]).map_err(|_|internal())?;
    if eligible.is_none() {
        return Err(status_error(ApiError::Status(404)));
    }
    let saved: GqlBoardRecord = payload(c.call(
        Method::Put,
        format!("/navigation/boards/{id}/state"),
        Some(&serde_json::json!({"state":after,"revision":revision})),
    )?)?;
    Ok(saved.revision)
}
