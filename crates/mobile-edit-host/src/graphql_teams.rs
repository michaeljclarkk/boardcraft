//! Typed Tuesday team operations backed by the shared directory transaction.
use super::*;
use crate::teams::{MISSING, TeamMetadata};
use boardcraft_mobile_edit_client::teams::{
    self as wire, DirectoryAction, DirectoryPage, DirectoryQuery, DirectoryRequest, JoinDecision,
    TeamChange,
};
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject};
use serde_json::json;

#[derive(GraphQLObject)]
pub(super) struct TeamPage {
    items: Vec<TeamSummary>,
    total_count: i32,
    has_more: bool,
}
#[derive(GraphQLObject)]
pub(super) struct TeamSummary {
    id: Uuid,
    principal_id: String,
    name: String,
    avatar_data_url: Option<String>,
    revision: i32,
    member_count: i32,
    is_member: bool,
    is_owner: bool,
    deleted_at: Option<String>,
}
#[derive(GraphQLObject)]
pub(super) struct TeamMemberDetail {
    user_id: String,
    name: String,
    role: String,
    is_owner: bool,
    joined_at: Option<String>,
    email: Option<String>,
    title: Option<String>,
    avatar_data_url: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, GraphQLEnum)]
pub(super) enum TeamJoinRequestState {
    Pending,
    Approved,
    Rejected,
    Cancelled,
}
impl TeamJoinRequestState {
    fn parse(state: &str) -> FieldResult<Self> {
        match state {
            "pending" => Ok(Self::Pending),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(internal()),
        }
    }
}
#[derive(GraphQLObject)]
pub(super) struct TeamJoinRequestDetail {
    id: Uuid,
    user_id: String,
    name: String,
    state: TeamJoinRequestState,
    created_at: String,
    resolved_at: Option<String>,
    resolved_by: Option<String>,
    cancelled_by_team_deletion: bool,
}
#[derive(GraphQLObject)]
pub(super) struct TeamBoardContent {
    board_id: Uuid,
    name: String,
    workspace_id: Uuid,
    workspace_name: String,
}
#[derive(GraphQLObject)]
pub(super) struct TeamDetail {
    team: TeamSummary,
    members: Vec<TeamMemberDetail>,
    join_requests: Vec<TeamJoinRequestDetail>,
    boards: Vec<TeamBoardContent>,
    can_manage: bool,
    can_delete: bool,
    can_claim_ownership: bool,
    can_request_membership: bool,
    request_status: Option<TeamJoinRequestState>,
}

#[derive(GraphQLInputObject)]
pub(super) struct CreateTeamInput {
    id: Uuid,
    name: String,
    avatar_data_url: Option<String>,
    member_ids: Option<Vec<String>>,
}
#[derive(GraphQLInputObject)]
pub(super) struct SaveTeamInput {
    team_id: Uuid,
    expected_revision: i32,
    name: String,
    avatar_data_url: Option<String>,
}
#[derive(Clone, Copy, GraphQLEnum)]
pub(super) enum TeamMemberAction {
    Add,
    Remove,
    Promote,
    Demote,
    ClaimOwnership,
}
#[derive(GraphQLInputObject)]
pub(super) struct ChangeTeamMemberInput {
    team_id: Uuid,
    expected_revision: i32,
    user_id: String,
    action: TeamMemberAction,
}
#[derive(GraphQLInputObject)]
pub(super) struct RequestTeamMembershipInput {
    team_id: Uuid,
    request_id: Uuid,
}
#[derive(Clone, Copy, GraphQLEnum)]
pub(super) enum TeamJoinRequestAction {
    Approve,
    Reject,
    Cancel,
}
#[derive(GraphQLInputObject)]
pub(super) struct ResolveTeamMembershipInput {
    team_id: Uuid,
    request_id: Uuid,
    expected_revision: i32,
    action: TeamJoinRequestAction,
}
#[derive(GraphQLInputObject)]
pub(super) struct SetTeamBoardSubscriptionInput {
    team_id: Uuid,
    board_id: Uuid,
    expected_revision: i32,
    subscribed: bool,
}
#[derive(GraphQLInputObject)]
pub(super) struct TeamLifecycleInput {
    team_id: Uuid,
    expected_revision: i32,
}

fn error(code: &str, message: &str) -> FieldError {
    FieldError::new(message, graphql_value!({"code":code}))
}
fn validation(message: &str) -> FieldError {
    error("VALIDATION", message)
}
fn local_user(value: &str) -> FieldResult<Uuid> {
    Uuid::parse_str(value)
        .ok()
        .filter(|id| !id.is_nil() && id.to_string() == value)
        .ok_or_else(|| validation("Choose a canonical local person, not an imported user or team."))
}
fn role(value: &str) -> String {
    match value {
        "owner" => "Owner",
        "member" => "Member",
        "viewer" => "Viewer",
        "guest" => "Guest",
        other => other,
    }
    .to_owned()
}
fn directory(
    context: &GraphqlContext,
    query: DirectoryQuery,
    action: Option<DirectoryAction>,
    take: i32,
    user: Option<Uuid>,
) -> FieldResult<(DirectoryPage, TeamMetadata)> {
    if query.offset > 10000 || !(1..=100).contains(&take) {
        return Err(validation(
            "Choose a page of 1–100 teams within the first 10,000 results.",
        ));
    }
    if query.team.is_some_and(|id| id.is_nil()) {
        return Err(validation("Choose a valid team or operation identity."));
    }
    let optional = action.is_none() && query.team.is_some();
    let mut body =
        serde_json::to_value(DirectoryRequest { query, action }).map_err(|_| internal())?;
    body["team_query"] = json!({"take":take,"user":user});
    let (page, metadata): (DirectoryPage, TeamMetadata) =
        payload(context.call(Method::Post, "/navigation/directory".into(), Some(&body))?)?;
    if let Some(message) = &page.error {
        if optional && message == MISSING {
            return Ok((page, metadata));
        }
        if let Some((code, text)) = message.split_once(": ")
            && matches!(code, "ACCESS" | "CONFLICT")
        {
            return Err(error(code, text));
        }
        if message == MISSING || message.starts_with("This membership request is unavailable") {
            return Err(error("UNAVAILABLE", message));
        }
        return Err(validation(message));
    }
    Ok((page, metadata))
}
fn summary(team: wire::TeamSummary, deleted_at: Option<String>) -> TeamSummary {
    TeamSummary {
        id: team.id,
        principal_id: format!("team:{}", team.id),
        name: team.name,
        avatar_data_url: team.avatar,
        revision: team.revision,
        member_count: team.count as i32,
        is_member: team.member,
        is_owner: team.owner,
        deleted_at,
    }
}
fn manager(role: &str, team: &wire::TeamSummary) -> bool {
    !team.deleted && (role == "owner" || (role == "member" && team.owner))
}
fn detail(mut page: DirectoryPage, mut meta: TeamMetadata) -> FieldResult<TeamDetail> {
    let d = page
        .detail
        .take()
        .ok_or_else(|| error("UNAVAILABLE", MISSING))?;
    let can_manage = manager(&page.role, &d.team);
    let writable = !d.team.deleted && matches!(page.role.as_str(), "member" | "owner");
    let request_status = meta
        .request_status
        .as_deref()
        .map(TeamJoinRequestState::parse)
        .transpose()?;
    let mut members = d.members;
    members.sort_by_key(|m| (!m.owner, m.id));
    let members = members
        .into_iter()
        .take(100)
        .map(|p| TeamMemberDetail {
            user_id: p.id.to_string(),
            name: p.name,
            role: role(&p.role),
            is_owner: p.owner,
            joined_at: meta.joined_at.remove(&p.id),
            email: (!p.email.is_empty()).then_some(p.email),
            title: (!p.title.is_empty()).then_some(p.title),
            avatar_data_url: p.avatar,
        })
        .collect();
    let join_requests = d
        .requests
        .into_iter()
        .map(|r| {
            Ok(TeamJoinRequestDetail {
                id: r.id,
                user_id: r.user.to_string(),
                name: r.name,
                state: TeamJoinRequestState::parse(&r.state)?,
                created_at: r.created,
                resolved_at: meta.resolved_at.remove(&r.id),
                resolved_by: meta.resolved_by.remove(&r.id).map(|id| id.to_string()),
                cancelled_by_team_deletion: r.cancelled_by_deletion,
            })
        })
        .collect::<FieldResult<_>>()?;
    let boards = d
        .boards
        .into_iter()
        .take(100)
        .map(|b| {
            Ok(TeamBoardContent {
                board_id: b.id,
                name: b.name,
                workspace_id: meta.workspace_ids.remove(&b.id).ok_or_else(internal)?,
                workspace_name: b.workspace,
            })
        })
        .collect::<FieldResult<_>>()?;
    Ok(TeamDetail {
        can_manage,
        can_delete: can_manage,
        can_claim_ownership: writable && d.team.owner,
        can_request_membership: writable
            && !d.team.member
            && request_status != Some(TeamJoinRequestState::Pending),
        team: summary(d.team, meta.deleted_at),
        members,
        boards,
        join_requests,
        request_status,
    })
}

pub(super) fn teams(
    context: &GraphqlContext,
    search: Option<String>,
    mine_only: bool,
    skip: i32,
    take: i32,
) -> FieldResult<TeamPage> {
    let (page, _) = directory(
        context,
        DirectoryQuery {
            search: search.unwrap_or_default(),
            mine: mine_only,
            offset: skip as usize,
            ..Default::default()
        },
        None,
        take,
        None,
    )?;
    Ok(TeamPage {
        total_count: page.total as i32,
        has_more: skip as usize + page.teams.len() < page.total,
        items: page.teams.into_iter().map(|t| summary(t, None)).collect(),
    })
}
pub(super) fn team(
    context: &GraphqlContext,
    id: Uuid,
    include_deleted: bool,
) -> FieldResult<Option<TeamDetail>> {
    let (page, meta) = directory(
        context,
        DirectoryQuery {
            team: Some(id),
            deleted: include_deleted,
            ..Default::default()
        },
        None,
        50,
        None,
    )?;
    if page.detail.is_none() {
        return Ok(None);
    }
    detail(page, meta).map(Some)
}
pub(super) fn my_teams(
    context: &GraphqlContext,
    user_id: Option<String>,
) -> FieldResult<Vec<TeamSummary>> {
    let target = user_id.as_deref().map(local_user).transpose()?;
    let (page, _) = directory(
        context,
        DirectoryQuery {
            mine: true,
            ..Default::default()
        },
        None,
        100,
        target,
    )?;
    Ok(page.teams.into_iter().map(|t| summary(t, None)).collect())
}
pub(super) fn team_eligible_people(
    context: &GraphqlContext,
    team_id: Uuid,
    search: Option<String>,
    take: i32,
) -> FieldResult<Vec<GqlDevelopmentPerson>> {
    let search = search.unwrap_or_default();
    let (page, _) = directory(
        context,
        DirectoryQuery {
            team: Some(team_id),
            search: search.clone(),
            ..Default::default()
        },
        None,
        take,
        None,
    )?;
    let detail = page.detail.ok_or_else(|| error("UNAVAILABLE", MISSING))?;
    if !manager(&page.role, &detail.team) {
        return Err(error(
            "ACCESS",
            "Only a team owner or the development Owner can manage this team.",
        ));
    }
    let existing: std::collections::HashSet<_> = detail.members.iter().map(|p| p.id).collect();
    let search = search.trim().to_lowercase();
    Ok(page
        .people
        .into_iter()
        .filter(|p| !existing.contains(&p.id) && p.name.to_lowercase().contains(&search))
        .take(take as usize)
        .map(|p| {
            let can_edit_board = matches!(p.role.as_str(), "member" | "owner");
            GqlDevelopmentPerson {
                id: p.id.to_string(),
                name: p.name,
                role: role(&p.role),
                can_assign: can_edit_board,
                can_mention: p.role != "guest",
                can_edit_board,
                profile_label: (!p.title.is_empty()).then_some(p.title),
                avatar_data_url: p.avatar,
            }
        })
        .collect())
}
fn write(context: &GraphqlContext, id: Uuid, action: DirectoryAction) -> FieldResult<TeamDetail> {
    let (page, meta) = directory(
        context,
        DirectoryQuery {
            team: Some(id),
            ..Default::default()
        },
        Some(action),
        50,
        None,
    )?;
    detail(page, meta)
}
fn change(
    context: &GraphqlContext,
    id: Uuid,
    revision: i32,
    change: TeamChange,
) -> FieldResult<TeamDetail> {
    if !(1..i32::MAX).contains(&revision) {
        return Err(validation("Use a valid team revision."));
    }
    write(
        context,
        id,
        DirectoryAction::ChangeTeam {
            id,
            revision,
            change,
        },
    )
}
pub(super) fn create_team(
    context: &GraphqlContext,
    input: CreateTeamInput,
) -> FieldResult<TeamDetail> {
    let members = input
        .member_ids
        .unwrap_or_default()
        .iter()
        .map(|id| local_user(id))
        .collect::<FieldResult<_>>()?;
    write(
        context,
        input.id,
        DirectoryAction::CreateTeam {
            id: input.id,
            name: input.name,
            avatar: input.avatar_data_url,
            members,
        },
    )
}
pub(super) fn save_team(context: &GraphqlContext, input: SaveTeamInput) -> FieldResult<TeamDetail> {
    change(
        context,
        input.team_id,
        input.expected_revision,
        TeamChange::Edit {
            name: input.name,
            avatar: input.avatar_data_url,
        },
    )
}
pub(super) fn change_team_member(
    context: &GraphqlContext,
    input: ChangeTeamMemberInput,
) -> FieldResult<TeamDetail> {
    let user = local_user(&input.user_id)?;
    let action = match input.action {
        TeamMemberAction::Add => TeamChange::Add(user),
        TeamMemberAction::Remove => TeamChange::Remove(user),
        TeamMemberAction::Promote => TeamChange::Promote(user),
        TeamMemberAction::Demote => TeamChange::Demote(user),
        TeamMemberAction::ClaimOwnership if user == context.account.id => TeamChange::Claim,
        TeamMemberAction::ClaimOwnership => {
            return Err(error(
                "ACCESS",
                "Only a team owner can claim ownership for themselves.",
            ));
        }
    };
    change(context, input.team_id, input.expected_revision, action)
}
pub(super) fn request_team_membership(
    context: &GraphqlContext,
    input: RequestTeamMembershipInput,
) -> FieldResult<TeamDetail> {
    write(
        context,
        input.team_id,
        DirectoryAction::RequestJoin {
            team: input.team_id,
            request: input.request_id,
        },
    )
}
pub(super) fn resolve_team_membership(
    context: &GraphqlContext,
    input: ResolveTeamMembershipInput,
) -> FieldResult<TeamDetail> {
    let decision = match input.action {
        TeamJoinRequestAction::Approve => JoinDecision::Approve,
        TeamJoinRequestAction::Reject => JoinDecision::Reject,
        TeamJoinRequestAction::Cancel => JoinDecision::Cancel,
    };
    write(
        context,
        input.team_id,
        DirectoryAction::ResolveJoin {
            team: input.team_id,
            revision: input.expected_revision,
            request: input.request_id,
            decision,
        },
    )
}
pub(super) fn set_team_board_subscription(
    context: &GraphqlContext,
    input: SetTeamBoardSubscriptionInput,
) -> FieldResult<TeamDetail> {
    change(
        context,
        input.team_id,
        input.expected_revision,
        TeamChange::Subscribe {
            board: input.board_id,
            subscribed: input.subscribed,
        },
    )
}
pub(super) fn delete_team(
    context: &GraphqlContext,
    input: TeamLifecycleInput,
) -> FieldResult<TeamDetail> {
    change(
        context,
        input.team_id,
        input.expected_revision,
        TeamChange::Delete,
    )
}
pub(super) fn restore_team(
    context: &GraphqlContext,
    input: TeamLifecycleInput,
) -> FieldResult<TeamDetail> {
    change(
        context,
        input.team_id,
        input.expected_revision,
        TeamChange::Restore,
    )
}
