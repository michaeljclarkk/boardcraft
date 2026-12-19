use super::*;
use boardcraft_client::teams::KeyOperation;
use boardcraft_client::teams::{
    DirectoryAction, DirectoryPage, DirectoryQuery, DirectoryRequest, ManagedUser,
};
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject};

#[derive(GraphQLObject)]
pub(super) struct ApiKeyStatus {
    id: Option<juniper::ID>,
    revision: i32,
    exists: bool,
    prefix: Option<String>,
    created_at: Option<String>,
    last_used_at: Option<String>,
    role: String,
    user_id: String,
}

#[derive(GraphQLObject)]
pub(super) struct ApiKeySecret {
    token: String,
    pub(super) key: ApiKeyStatus,
}

pub(super) fn personal_key(
    c: &GraphqlContext,
    operation: KeyOperation,
    revision: i32,
) -> FieldResult<ApiKeySecret> {
    use crate::teams::Failure;
    use boardcraft_account::Role;
    if !matches!(c.actor, access::Actor::Session(_)) || c.mode == Mode::Scoped {
        return Err(FieldError::new(
            "Log in to manage personal API keys.",
            graphql_value!({"code":"ACCESS"}),
        ));
    }
    if !(0..i32::MAX).contains(&revision) {
        return Err(FieldError::new(
            "Use a valid API key revision.",
            graphql_value!({"code":"VALIDATION"}),
        ));
    }
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('boardcraft.directory'))",
        &[],
    )
    .map_err(|_| internal())?;
    let account = c
        .actor
        .resolve(&mut tx)
        .map_err(|s| status_error(s.into()))?;
    let role = match account.role {
        Role::Owner => "Owner",
        Role::Member => "Member",
        Role::Viewer => "Viewer",
        Role::Guest => return Err(status_error(403u16.into())),
    };
    let status =
        crate::api_keys::manage(&mut tx, account.id, operation, revision).map_err(|failure| {
            match failure {
                Failure::Database => internal(),
                Failure::Message(message) => {
                    let code = if message.contains("changed elsewhere")
                        || message.contains("already exists")
                    {
                        "CONFLICT"
                    } else if message.starts_with("Create a personal API key") {
                        "NOT_FOUND"
                    } else if message.contains("storage") {
                        "KEY_UNAVAILABLE"
                    } else {
                        "VALIDATION"
                    };
                    FieldError::new(message, graphql_value!({"code":code}))
                }
            }
        })?;
    let row = tx
        .query_opt(
            r#"SELECT id::text,
           to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
           to_char(last_used_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
           FROM personal_api_keys WHERE account_id=$1"#,
            &[&account.id],
        )
        .map_err(|_| internal())?;
    tx.commit().map_err(|_| internal())?;
    Ok(ApiKeySecret {
        token: status.secret.unwrap_or_default(),
        key: ApiKeyStatus {
            id: row
                .as_ref()
                .filter(|_| status.prefix.is_some())
                .map(|r| juniper::ID::new(r.get::<_, String>(0))),
            revision: status.revision,
            exists: status.prefix.is_some(),
            prefix: status.prefix,
            created_at: row.as_ref().and_then(|r| r.get(1)),
            last_used_at: row.as_ref().and_then(|r| r.get(2)),
            role: role.into(),
            user_id: account.id.to_string(),
        },
    })
}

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

#[derive(GraphQLObject)]
pub(super) struct AccountPermissionGroup {
    name: String,
    rows: Vec<AccountPermissionRow>,
}
#[derive(GraphQLObject)]
struct AccountPermissionRow {
    label: String,
    detail: String,
    admin: String,
    member: String,
    viewer: String,
    guest: String,
}
pub(super) fn permissions(c: &GraphqlContext) -> FieldResult<Vec<AccountPermissionGroup>> {
    admin(c)?;
    Ok(boardcraft_client::teams::PERMISSION_GROUPS
        .iter()
        .map(|&(name, entries)| AccountPermissionGroup {
            name: name.into(),
            rows: entries
                .iter()
                .map(
                    |&(label, detail, [admin, member, viewer, guest])| AccountPermissionRow {
                        label: label.into(),
                        detail: detail.into(),
                        admin: admin.into(),
                        member: member.into(),
                        viewer: viewer.into(),
                        guest: guest.into(),
                    },
                )
                .collect(),
        })
        .collect())
}

#[derive(GraphQLObject)]
pub(super) struct AccountName {
    display_name: String,
    revision: i32,
}
#[derive(GraphQLObject)]
pub(super) struct PersonProfile {
    id: String,
    name: String,
    label: Option<String>,
    avatar_data_url: Option<String>,
}
#[derive(Copy, Clone, GraphQLEnum)]
pub(super) enum LandingPage {
    Home,
    MyWork,
}
#[derive(GraphQLObject)]
pub(super) struct AccountUserDefaults {
    revision: i32,
    pub(super) landing_page: LandingPage,
    inbox: InboxDefaults,
}
#[derive(GraphQLInputObject)]
pub(super) struct InboxDefaultsInput {
    mentions: bool,
    assignments: bool,
    replies: bool,
    reactions: bool,
    automations: bool,
    push_enabled: bool,
}
#[derive(GraphQLObject)]
struct InboxDefaults {
    mentions: bool,
    assignments: bool,
    replies: bool,
    reactions: bool,
    automations: bool,
    push_enabled: bool,
}

fn require_settings_access(
    c: &GraphqlContext,
    tx: &mut Transaction<'_>,
    owner: bool,
) -> FieldResult<()> {
    if owner {
        tx.batch_execute("LOCK TABLE accounts IN SHARE MODE")
            .map_err(|_| internal())?;
    }
    let account = c.actor.resolve(tx).map_err(|s| status_error(s.into()))?;
    if !matches!(c.actor, access::Actor::Session(_))
        || (owner && account.role != boardcraft_account::Role::Owner)
    {
        return Err(status_error(403u16.into()));
    }
    Ok(())
}
pub(super) fn defaults(
    c: &GraphqlContext,
    owner: bool,
    save: Option<(i32, LandingPage, InboxDefaultsInput)>,
) -> FieldResult<AccountUserDefaults> {
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    require_settings_access(c, &mut tx, owner || save.is_some())?;
    if let Some((revision, page, i)) = save {
        let my_work = matches!(page, LandingPage::MyWork);
        let changed=tx.execute("UPDATE account_defaults SET
          revision=revision+((my_work,mentions,assignments,replies,reactions,automations,push_enabled)
          IS DISTINCT FROM ($2,$3,$4,$5,$6,$7,$8))::int,
          my_work=$2,mentions=$3,assignments=$4,replies=$5,reactions=$6,automations=$7,push_enabled=$8
          WHERE revision=$1",&[&revision,&my_work,&i.mentions,&i.assignments,&i.replies,&i.reactions,&i.automations,&i.push_enabled]).map_err(|_|internal())?;
        if changed != 1 {
            return Err(FieldError::new(
                "Account defaults changed. Reload before saving.",
                graphql_value!({"code":"CONFLICT","http":409}),
            ));
        }
    }
    let r=tx.query_one("SELECT revision,my_work,mentions,assignments,replies,reactions,automations,push_enabled FROM account_defaults",&[]).map_err(|_|internal())?;
    tx.commit().map_err(|_| internal())?;
    Ok(AccountUserDefaults {
        revision: r.get(0),
        landing_page: if r.get(1) {
            LandingPage::MyWork
        } else {
            LandingPage::Home
        },
        inbox: InboxDefaults {
            mentions: r.get(2),
            assignments: r.get(3),
            replies: r.get(4),
            reactions: r.get(5),
            automations: r.get(6),
            push_enabled: r.get(7),
        },
    })
}
pub(super) fn name(c: &GraphqlContext, save: Option<(i32, String)>) -> FieldResult<AccountName> {
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    require_settings_access(c, &mut tx, save.is_some())?;
    if let Some((revision, raw)) = save {
        let name = raw.trim();
        if name.is_empty()
            || name.encode_utf16().count() > 100
            || name.chars().any(char::is_control)
        {
            return Err(FieldError::new(
                "Enter an account name of 1–100 characters on one line.",
                graphql_value!({"code":"VALIDATION","http":422}),
            ));
        }
        if tx.execute("UPDATE account_defaults SET display_name=$2,name_revision=name_revision+(display_name<>$2)::int WHERE name_revision=$1",&[&revision,&name]).map_err(|_|internal())?!=1{
            return Err(FieldError::new("Account name changed. Reload before saving.",graphql_value!({"code":"CONFLICT","http":409})))
        }
    }
    let r = tx
        .query_one(
            "SELECT display_name,name_revision FROM account_defaults",
            &[],
        )
        .map_err(|_| internal())?;
    tx.commit().map_err(|_| internal())?;
    Ok(AccountName {
        display_name: r.get(0),
        revision: r.get(1),
    })
}

pub(super) fn person(c: &GraphqlContext, id: String) -> FieldResult<Option<PersonProfile>> {
    let Ok(key) = Uuid::parse_str(&id) else {
        return Ok(None);
    };
    let mut db = c.db.lock().map_err(|_| internal())?;
    let r=db.query_opt("SELECT a.username,NULLIF(p.title,''),p.avatar_data_url FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id WHERE a.id=$1",&[&key]).map_err(|_|internal())?;
    Ok(r.map(|r| PersonProfile {
        id,
        name: r.get(0),
        label: r.get(1),
        avatar_data_url: r.get(2),
    }))
}

#[derive(GraphQLObject)]
pub(super) struct BoardOwnershipAccount {
    id: String,
    username: String,
    disabled: bool,
}
#[derive(GraphQLObject)]
struct BoardOwnershipCandidate {
    board_id: Uuid,
    name: Option<String>,
    revision: i32,
}
#[derive(GraphQLInputObject)]
pub(super) struct BoardOwnershipSelectionInput {
    board_id: Uuid,
    expected_revision: i32,
}
#[derive(GraphQLObject)]
pub(super) struct BoardOwnershipPreview {
    boards: Vec<BoardOwnershipCandidate>,
    has_more: bool,
}
#[derive(GraphQLObject)]
pub(super) struct BoardOwnershipResult {
    changed: i32,
    skipped: i32,
}

pub(super) fn owners(
    c: &GraphqlContext,
    recipients: bool,
    search: Option<String>,
) -> FieldResult<Vec<BoardOwnershipAccount>> {
    admin(c)?;
    let mut db = c.db.lock().map_err(|_| internal())?;
    owner_choices(&mut *db, recipients, search)
}
fn owner_choices(
    db: &mut impl postgres::GenericClient,
    recipients: bool,
    search: Option<String>,
) -> FieldResult<Vec<BoardOwnershipAccount>> {
    let rows=db.query("SELECT id,username,NOT active FROM accounts a
        WHERE CASE WHEN $1 THEN active AND password_verifier IS NOT NULL AND role IN ('owner','member')
        ELSE EXISTS(SELECT FROM board_owners WHERE account_id=a.id) END
        AND strpos(lower(username),lower($2))>0 ORDER BY lower(username),id LIMIT 50",
        &[&recipients,&search.unwrap_or_default().trim()]).map_err(|_|internal())?;
    Ok(rows
        .iter()
        .map(|r| BoardOwnershipAccount {
            id: r.get::<_, Uuid>(0).to_string(),
            username: r.get(1),
            disabled: r.get(2),
        })
        .collect())
}
pub(super) fn ownership(
    c: &GraphqlContext,
    source: Option<String>,
    recipient: String,
    after: Option<Uuid>,
    selection: Option<Vec<BoardOwnershipSelectionInput>>,
) -> FieldResult<(BoardOwnershipPreview, BoardOwnershipResult)> {
    admin(c)?;
    let invalid = || {
        FieldError::new(
            "Choose distinct accounts and an enabled Admin or Member with sign-in set up.",
            graphql_value!({"code":"VALIDATION","http":422}),
        )
    };
    let recipient = Uuid::parse_str(&recipient).map_err(|_| invalid())?;
    let source = source
        .map(|s| Uuid::parse_str(&s))
        .transpose()
        .map_err(|_| invalid())?;
    let mut db = c.db.lock().map_err(|_| internal())?;
    let mut tx = db.transaction().map_err(|_| internal())?;
    require_settings_access(c, &mut tx, true)?;
    let result = ownership_in(&mut tx, source, recipient, after, selection)?;
    tx.commit().map_err(|_| internal())?;
    Ok(result)
}
fn ownership_in(
    tx: &mut Transaction<'_>,
    source: Option<Uuid>,
    recipient: Uuid,
    after: Option<Uuid>,
    selection: Option<Vec<BoardOwnershipSelectionInput>>,
) -> FieldResult<(BoardOwnershipPreview, BoardOwnershipResult)> {
    let invalid = || {
        FieldError::new(
            "Choose distinct accounts and an enabled Admin or Member with sign-in set up.",
            graphql_value!({"code":"VALIDATION","http":422}),
        )
    };
    if source==Some(recipient) || tx.query_opt("SELECT FROM accounts WHERE id=$1 AND active AND password_verifier IS NOT NULL AND role IN ('owner','member')",&[&recipient]).map_err(|_|internal())?.is_none(){return Err(invalid())}
    let mut ids = None;
    let mut revisions = HashMap::new();
    if let Some(items) = selection {
        let n = items.len();
        revisions.extend(items.into_iter().map(|s| (s.board_id, s.expected_revision)));
        if !(1..=50).contains(&n) || revisions.len() != n {
            return Err(FieldError::new(
                "Select up to 50 distinct previewed boards.",
                graphql_value!({"code":"VALIDATION","http":422}),
            ));
        }
        let keys = revisions.keys().copied().collect::<Vec<_>>();
        tx.query("SELECT FROM boards r JOIN board_policies b ON b.board_id=r.id WHERE r.id=ANY($1) ORDER BY r.id FOR UPDATE OF r,b",&[&keys]).map_err(|_|internal())?;
        tx.query("SELECT FROM workspaces WHERE id IN (SELECT workspace_id FROM board_policies WHERE board_id=ANY($1)) ORDER BY id FOR SHARE",&[&keys]).map_err(|_|internal())?;
        ids = Some(keys);
    }
    let rows=tx.query(&format!("SELECT b.board_id,CASE WHEN b.kind='main' AND w.is_open THEN b.name END,r.revision
        FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id JOIN boards r ON r.id=b.board_id
        WHERE {} AND {} AND ($3::uuid IS NULL OR b.board_id>$3)
        AND ($4::uuid[] IS NULL OR b.board_id=ANY($4))
        AND NOT EXISTS(SELECT FROM board_owners WHERE board_id=b.board_id AND account_id=$1)
        AND CASE WHEN $2::uuid IS NOT NULL THEN EXISTS(SELECT FROM board_owners WHERE board_id=b.board_id AND account_id=$2)
        ELSE NOT EXISTS(SELECT FROM board_owners o JOIN accounts a ON a.id=o.account_id WHERE o.board_id=b.board_id
        AND a.active AND a.password_verifier IS NOT NULL AND a.role IN ('owner','member')) END
        ORDER BY b.board_id LIMIT 51",access::workspace_visible(""),access::board_visible("")),&[&recipient,&source,&after,&ids]).map_err(|_|internal())?;
    let has_more = rows.len() > 50;
    let mut boards = Vec::new();
    let mut changed = 0;
    for r in rows.iter().take(50) {
        let board_id = r.get(0);
        let revision = i32_revision(r.get(2))?;
        if revisions.get(&board_id) == Some(&revision) {
            changed+=tx.execute("INSERT INTO board_owners(board_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING",&[&board_id,&recipient]).map_err(|_|internal())? as i32;
        }
        boards.push(BoardOwnershipCandidate {
            board_id,
            name: r.get(1),
            revision,
        });
    }

    Ok((
        BoardOwnershipPreview { boards, has_more },
        BoardOwnershipResult {
            changed,
            skipped: revisions.len() as i32 - changed,
        },
    ))
}

pub(crate) fn ownership_directory(
    tx: &mut Transaction<'_>,
    action: Option<boardcraft_client::teams::OwnershipAction>,
) -> crate::teams::Result<boardcraft_client::teams::OwnershipPage> {
    use crate::teams::Failure;
    use boardcraft_client::teams::{
        OwnershipAccount, OwnershipAction::*, OwnershipBoard, OwnershipPage,
    };
    let mut page = OwnershipPage::default();
    let selection_error = |error: FieldError| {
        if error.message().starts_with("Choose") || error.message().starts_with("Select") {
            Failure::Message(
                "Check the selection and choose an enabled Admin or Member with sign-in set up.",
            )
        } else {
            Failure::Database
        }
    };
    let mut choices = |recipients, search| -> crate::teams::Result<Vec<OwnershipAccount>> {
        owner_choices(tx, recipients, search)
            .map_err(|_| Failure::Database)?
            .into_iter()
            .map(|r| {
                Ok(OwnershipAccount {
                    id: r.id.parse().map_err(|_| Failure::Database)?,
                    username: r.username,
                    disabled: r.disabled,
                })
            })
            .collect()
    };
    match action {
        None => {
            page.sources = choices(false, None)?;
            page.recipients = choices(true, None)?;
        }
        Some(Choices { recipients, search }) => {
            let rows = choices(recipients, Some(search))?;
            if recipients {
                page.recipients = rows
            } else {
                page.sources = rows
            }
        }
        Some(Preview {
            current_owner_id,
            recipient_id,
            after,
        }) => {
            let (preview, _) = ownership_in(tx, current_owner_id, recipient_id, after, None)
                .map_err(selection_error)?;
            page.has_more = preview.has_more;
            page.boards = preview
                .boards
                .into_iter()
                .map(|b| OwnershipBoard {
                    board_id: b.board_id,
                    name: b.name,
                    revision: b.revision,
                })
                .collect();
        }
        Some(Add {
            current_owner_id,
            recipient_id,
            selection,
        }) => {
            let items = selection
                .into_iter()
                .map(
                    |(board_id, expected_revision)| BoardOwnershipSelectionInput {
                        board_id,
                        expected_revision,
                    },
                )
                .collect();
            let (_, result) = ownership_in(tx, current_owner_id, recipient_id, None, Some(items))
                .map_err(selection_error)?;
            page.result = Some((result.changed, result.skipped));
        }
    }
    Ok(page)
}
