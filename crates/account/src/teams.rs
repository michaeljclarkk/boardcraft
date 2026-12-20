//! Persistent team organization and membership state in the caller's
//! transaction.
//!
//! Authorization (who may manage a team), request parsing, board access policy
//! and wire records stay with the server. These operations own the team rows,
//! revision advances, join requests and the directory projections over them.

use postgres::{GenericClient, Transaction};
use uuid::Uuid;

/// A team state rule rejected the change.
#[derive(Debug)]
pub enum TeamError {
    /// The team does not exist or is deleted.
    Missing,
    /// The team changed elsewhere or its revision is exhausted.
    Conflict,
    /// The chosen account is not an active local person.
    InvalidPerson,
    /// Removing or demoting the last owner.
    LastOwner,
    /// Changing ownership of an account that is not a team member.
    NotMember,
    /// Promoting a read-only account to team owner.
    ReadOnlyMember,
    /// A team can subscribe to at most 100 boards.
    BoardLimit,
    Database(postgres::Error),
}

impl From<postgres::Error> for TeamError {
    fn from(error: postgres::Error) -> Self {
        Self::Database(error)
    }
}

/// The locked team fields needed to authorize and validate a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeamRevision {
    pub revision: i32,
    pub deleted: bool,
}

/// One team row with the viewer's membership projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamSummaryRecord {
    pub id: Uuid,
    pub name: String,
    pub avatar: Option<String>,
    pub revision: i32,
    pub deleted: bool,
    pub count: usize,
    pub member: bool,
    pub owner: bool,
}

/// One active account offered in the team member picker, with its team
/// ownership when it belongs to the team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamMemberRecord {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: String,
    pub title: String,
    pub avatar: Option<String>,
    pub owner: Option<bool>,
    pub joined_at: Option<String>,
}

/// The team header returned with a team directory detail page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamDetailHead {
    pub team: TeamSummaryRecord,
    pub deleted_at: Option<String>,
}

/// One team membership request as the directory shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequestRecord {
    pub id: Uuid,
    pub user: Uuid,
    pub username: String,
    pub state: String,
    /// `created::text` as the ordinary directory rendered it.
    pub created_text: String,
    pub cancelled_by_deletion: bool,
    pub resolved_at: Option<String>,
    pub resolved_by: Option<Uuid>,
    /// The UTC ISO rendering used by the typed team page.
    pub created_iso: String,
}

/// The stored state of one team membership request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinRequestState {
    pub team_id: Uuid,
    pub account_id: Uuid,
    pub state: String,
    pub resolved_by: Option<Uuid>,
    pub cancelled_by_deletion: bool,
}

/// The accepted page of teams visible in the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamPageRecord {
    pub total: usize,
    pub teams: Vec<TeamSummaryRecord>,
}

/// The query for one team directory page.
pub struct TeamPageQuery<'a> {
    pub actor: Uuid,
    pub deleted: bool,
    pub target: Option<Uuid>,
    pub search: &'a str,
    pub offset: usize,
    pub take: i32,
}

/// One team membership listed on an account's access summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamMembershipRecord {
    pub name: String,
    pub is_owner: bool,
    pub board_count: i64,
}

/// The ownership change selected for a current team member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberRoleChange {
    Remove,
    Promote,
    Demote,
}

/// Lock a team row for an authorized change and return its current revision
/// and lifecycle state.
pub fn lock_team(
    db: &mut impl GenericClient,
    team: Uuid,
) -> Result<Option<TeamRevision>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT revision,deleted FROM teams WHERE id=$1 FOR UPDATE",
            &[&team],
        )?
        .map(|row| TeamRevision {
            revision: row.get(0),
            deleted: row.get(1),
        }))
}

/// Lock a live team for a membership request and return its revision.
pub fn lock_joinable_team(
    db: &mut impl GenericClient,
    team: Uuid,
) -> Result<Option<i32>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT revision FROM teams WHERE id=$1 AND NOT deleted FOR UPDATE",
            &[&team],
        )?
        .map(|row| row.get(0)))
}

/// Whether the account belongs to the team and, if so, whether it is an owner.
pub fn member_owner(
    db: &mut impl GenericClient,
    team: Uuid,
    account: Uuid,
) -> Result<Option<bool>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT is_owner FROM team_members WHERE team_id=$1 AND account_id=$2",
            &[&team, &account],
        )?
        .map(|row| row.get(0)))
}

/// The role of an active local account, locked for the enclosing transaction.
pub fn person_role(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<Option<String>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT role FROM accounts WHERE id=$1 AND active FOR SHARE",
            &[&account],
        )?
        .map(|row| row.get(0)))
}

/// Create a team for a creator, or accept a retry of the same creation.
///
/// A retry must present the same creator and fingerprint; a later edit or a
/// different creator is a conflict. The fingerprint is computed by the caller
/// from the validated name, avatar and member list.
pub fn create_team(
    tx: &mut Transaction<'_>,
    id: Uuid,
    creator: Uuid,
    name: &str,
    avatar: Option<&str>,
    fingerprint: &[u8],
    members: &[Uuid],
) -> Result<(), TeamError> {
    if let Some(row) = tx.query_opt(
        "SELECT created_by,fingerprint,deleted FROM teams WHERE id=$1",
        &[&id],
    )? {
        if row.get::<_, bool>(2) {
            return Err(TeamError::Missing);
        }
        if row.get::<_, Option<Uuid>>(0) != Some(creator)
            || row.get::<_, Option<Vec<u8>>>(1).as_deref() != Some(fingerprint)
        {
            return Err(TeamError::Conflict);
        }
    } else {
        tx.execute(
            "INSERT INTO teams(id,name,avatar,created_by,fingerprint) VALUES ($1,$2,$3,$4,$5)",
            &[&id, &name, &avatar, &creator, &&fingerprint],
        )?;
        for member in members {
            if person_role(tx, *member)?.is_none() {
                return Err(TeamError::InvalidPerson);
            }
            tx.execute(
                "INSERT INTO team_members(team_id,account_id,is_owner) VALUES ($1,$2,$3)",
                &[&id, &member, &(member == &creator)],
            )?;
        }
    }
    Ok(())
}

/// Update the team's name and avatar when either actually changed.
pub fn edit_team(
    db: &mut impl GenericClient,
    team: Uuid,
    name: &str,
    avatar: Option<&str>,
) -> Result<u64, postgres::Error> {
    db.execute(
        "UPDATE teams SET name=$2,avatar=$3 WHERE id=$1 AND (name<>$2 OR avatar IS DISTINCT FROM $3)",
        &[&team, &name, &avatar],
    )
}

/// Add an active local person to the team and approve their pending request.
///
/// Returns whether the membership row was inserted.
pub fn add_team_member(
    tx: &mut Transaction<'_>,
    team: Uuid,
    account: Uuid,
    resolver: Uuid,
) -> Result<u64, TeamError> {
    if person_role(tx, account)?.is_none() {
        return Err(TeamError::InvalidPerson);
    }
    let count = tx.execute(
        "INSERT INTO team_members(team_id,account_id) VALUES($1,$2) ON CONFLICT DO NOTHING",
        &[&team, &account],
    )?;
    tx.execute(
        "UPDATE team_requests SET state='approved',resolved_by=$3,resolved_at=now() WHERE team_id=$1 AND account_id=$2 AND state='pending'",
        &[&team, &account, &resolver],
    )?;
    Ok(count)
}

/// Remove a member or change their team ownership.
///
/// The last owner cannot be removed or demoted. Ownership can only be changed
/// for an existing member, and a read-only account cannot be promoted.
pub fn change_team_member(
    tx: &mut Transaction<'_>,
    team: Uuid,
    account: Uuid,
    change: MemberRoleChange,
) -> Result<u64, TeamError> {
    let role = person_role(tx, account)?.ok_or(TeamError::InvalidPerson)?;
    let was = member_owner(tx, team, account)?;
    if was == Some(true)
        && change != MemberRoleChange::Promote
        && tx
            .query_opt(
                "SELECT 1 FROM team_members WHERE team_id=$1 AND is_owner AND account_id<>$2 LIMIT 1",
                &[&team, &account],
            )?
            .is_none()
    {
        return Err(TeamError::LastOwner);
    }
    match change {
        MemberRoleChange::Remove => Ok(tx.execute(
            "DELETE FROM team_members WHERE team_id=$1 AND account_id=$2",
            &[&team, &account],
        )?),
        MemberRoleChange::Promote | MemberRoleChange::Demote => {
            if was.is_none() {
                return Err(TeamError::NotMember);
            }
            let promote = change == MemberRoleChange::Promote;
            if promote && matches!(role.as_str(), "viewer" | "guest") {
                return Err(TeamError::ReadOnlyMember);
            }
            Ok(tx.execute(
                "UPDATE team_members SET is_owner=$3 WHERE team_id=$1 AND account_id=$2 AND is_owner<>$3",
                &[&team, &account, &promote],
            )?)
        }
    }
}

/// Claim team ownership by making every other member a non-owner.
pub fn claim_team(
    db: &mut impl GenericClient,
    team: Uuid,
    actor: Uuid,
) -> Result<u64, postgres::Error> {
    db.execute(
        "UPDATE team_members SET is_owner=false WHERE team_id=$1 AND account_id<>$2 AND is_owner",
        &[&team, &actor],
    )
}

/// Cancel pending requests and mark the team as deleted.
///
/// Returns whether the team row changed.
pub fn delete_team(
    db: &mut impl GenericClient,
    team: Uuid,
    actor: Uuid,
) -> Result<u64, postgres::Error> {
    db.execute(
        "UPDATE team_requests SET state='cancelled',cancelled_by_deletion=true,resolved_at=now(),resolved_by=$2 WHERE team_id=$1 AND state='pending'",
        &[&team, &actor],
    )?;
    db.execute(
        "UPDATE teams SET deleted=true,deleted_at=now() WHERE id=$1",
        &[&team],
    )
}

/// Clear a team's deleted lifecycle state.
pub fn restore_team(db: &mut impl GenericClient, team: Uuid) -> Result<u64, postgres::Error> {
    db.execute(
        "UPDATE teams SET deleted=false,deleted_at=NULL WHERE id=$1 AND deleted",
        &[&team],
    )
}

/// Subscribe a team to a board.
///
/// Repeating the subscription is a no-op. Returns whether the subscription was
/// inserted, and rejects a subscription beyond the hundred-board bound.
pub fn add_team_board(
    db: &mut impl GenericClient,
    team: Uuid,
    board: Uuid,
) -> Result<u64, TeamError> {
    let count = db.execute(
        "INSERT INTO team_boards(team_id,board_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
        &[&team, &board],
    )?;
    if db
        .query_one(
            "SELECT count(*) FROM team_boards WHERE team_id=$1",
            &[&team],
        )?
        .get::<_, i64>(0)
        > 100
    {
        return Err(TeamError::BoardLimit);
    }
    Ok(count)
}

/// Remove a team's board subscription, returning whether it existed.
pub fn remove_team_board(
    db: &mut impl GenericClient,
    team: Uuid,
    board: Uuid,
) -> Result<u64, postgres::Error> {
    db.execute(
        "DELETE FROM team_boards WHERE team_id=$1 AND board_id=$2",
        &[&team, &board],
    )
}

/// Advance a team's accepted revision.
///
/// Returns Conflict when the revision cannot be advanced further.
pub fn bump_team(db: &mut impl GenericClient, team: Uuid) -> Result<(), TeamError> {
    if db.execute(
        "UPDATE teams SET revision=revision+1 WHERE id=$1 AND revision<2147483647",
        &[&team],
    )? != 1
    {
        return Err(TeamError::Conflict);
    }
    Ok(())
}

/// Advance the revision of every team an account belongs to or has a pending
/// request with, because deleting the account changes what their editors saw.
pub fn bump_account_teams(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<u64, postgres::Error> {
    db.execute(
        "UPDATE teams SET revision=revision+1 WHERE id IN (SELECT team_id FROM team_members WHERE account_id=$1 UNION SELECT team_id FROM team_requests WHERE account_id=$1 AND state='pending')",
        &[&account],
    )
}

/// Add the requester as a member when a join request is approved.
pub fn add_join_member(
    tx: &mut Transaction<'_>,
    team: Uuid,
    account: Uuid,
) -> Result<(), TeamError> {
    if person_role(tx, account)?.is_none() {
        return Err(TeamError::InvalidPerson);
    }
    tx.execute(
        "INSERT INTO team_members(team_id,account_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
        &[&team, &account],
    )?;
    Ok(())
}

/// Store the decision and resolution stamp for a pending join request.
pub fn resolve_join_request(
    db: &mut impl GenericClient,
    request: Uuid,
    state: &str,
    resolver: Uuid,
) -> Result<(), postgres::Error> {
    db.execute(
        "UPDATE team_requests SET state=$2,resolved_by=$3,resolved_at=now() WHERE id=$1",
        &[&request, &state, &resolver],
    )?;
    Ok(())
}

/// Create a pending join request.
///
/// Returns false when a request conflicts with an already-pending request or
/// the same identity.
pub fn create_join_request(
    db: &mut impl GenericClient,
    request: Uuid,
    team: Uuid,
    account: Uuid,
) -> Result<bool, postgres::Error> {
    Ok(db.execute(
        "INSERT INTO team_requests(id,team_id,account_id,state) VALUES ($1,$2,$3,'pending') ON CONFLICT DO NOTHING",
        &[&request, &team, &account],
    )? != 0)
}

/// Read one join request's stored state.
pub fn join_request(
    db: &mut impl GenericClient,
    request: Uuid,
) -> Result<Option<JoinRequestState>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT team_id,account_id,state,resolved_by,cancelled_by_deletion FROM team_requests WHERE id=$1",
            &[&request],
        )?
        .map(|row| JoinRequestState {
            team_id: row.get(0),
            account_id: row.get(1),
            state: row.get(2),
            resolved_by: row.get(3),
            cancelled_by_deletion: row.get(4),
        }))
}

const TEAM_FIELDS: &str = "t.id,t.name,t.avatar,t.revision,t.deleted,(SELECT count(*) FROM team_members x WHERE x.team_id=t.id),m.account_id IS NOT NULL,coalesce(m.is_owner,false)";

fn team_summary(row: &postgres::Row) -> TeamSummaryRecord {
    TeamSummaryRecord {
        id: row.get(0),
        name: row.get(1),
        avatar: row.get(2),
        revision: row.get(3),
        deleted: row.get(4),
        count: row.get::<_, i64>(5) as usize,
        member: row.get(6),
        owner: row.get(7),
    }
}

/// Count and read one page of the directory team list.
pub fn team_page(
    db: &mut impl GenericClient,
    query: &TeamPageQuery<'_>,
) -> Result<TeamPageRecord, postgres::Error> {
    let text = query.search.trim();
    let base = "FROM teams t LEFT JOIN team_members m ON t.id=m.team_id AND m.account_id=$1";
    let filter = format!(
        "{base} WHERE t.deleted=$2 AND ($3::uuid IS NULL OR EXISTS (SELECT 1 FROM team_members mt WHERE mt.team_id=t.id AND mt.account_id=$3)) AND strpos(lower(t.name),lower($4))>0"
    );
    let total = db
        .query_one(
            &format!("SELECT count(*) {filter}"),
            &[&query.actor, &query.deleted, &query.target, &text],
        )?
        .get::<_, i64>(0) as usize;
    let teams = db
        .query(
            &format!("SELECT {TEAM_FIELDS} {filter} ORDER BY t.name,t.id LIMIT $6 OFFSET $5"),
            &[
                &query.actor,
                &query.deleted,
                &query.target,
                &text,
                &(query.offset as i64),
                &i64::from(query.take),
            ],
        )?
        .iter()
        .map(team_summary)
        .collect();
    Ok(TeamPageRecord { total, teams })
}

/// The active accounts offered in a team's member picker, including their
/// ownership when they belong to the chosen team.
pub fn team_members(
    db: &mut impl GenericClient,
    team: Option<Uuid>,
) -> Result<Vec<TeamMemberRecord>, postgres::Error> {
    Ok(db
        .query(
            "SELECT a.id,a.username,a.email,a.role,coalesce(p.title,''),p.avatar_data_url,m.is_owner,to_char(m.joined_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') FROM accounts a LEFT JOIN personal_profiles p ON p.account_id=a.id LEFT JOIN team_members m ON m.account_id=a.id AND m.team_id=$1 WHERE a.active ORDER BY lower(a.username),a.id",
            &[&team],
        )?
        .into_iter()
        .map(|row| TeamMemberRecord {
            id: row.get(0),
            username: row.get(1),
            email: row.get(2),
            role: row.get(3),
            title: row.get(4),
            avatar: row.get(5),
            owner: row.get(6),
            joined_at: row.get(7),
        })
        .collect())
}

/// The team header shown on a team's detail page.
pub fn team_detail_head(
    db: &mut impl GenericClient,
    actor: Uuid,
    team: Uuid,
    allow_deleted: bool,
) -> Result<Option<TeamDetailHead>, postgres::Error> {
    Ok(db
        .query_opt(
            &format!(
                "SELECT {TEAM_FIELDS},to_char(t.deleted_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') FROM teams t LEFT JOIN team_members m ON t.id=m.team_id AND m.account_id=$1 WHERE t.id=$2 AND (NOT t.deleted OR $3)"
            ),
            &[&actor, &team, &allow_deleted],
        )?
        .map(|row| TeamDetailHead {
            team: team_summary(&row),
            deleted_at: row.get(8),
        }))
}

/// The join requests shown on a team's detail page.
pub fn team_requests(
    db: &mut impl GenericClient,
    team: Uuid,
    manager: bool,
    actor: Uuid,
) -> Result<Vec<JoinRequestRecord>, postgres::Error> {
    Ok(db
        .query(
            "SELECT r.id,r.account_id,a.username,r.state,r.created::text,r.cancelled_by_deletion,
             to_char(r.resolved_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),r.resolved_by,
             to_char(r.created AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
             FROM team_requests r JOIN accounts a ON a.id=r.account_id WHERE r.team_id=$1 AND ($2 OR r.account_id=$3) ORDER BY (r.state='pending') DESC,r.created DESC,r.id DESC LIMIT 100",
            &[&team, &manager, &actor],
        )?
        .into_iter()
        .map(|row| JoinRequestRecord {
            id: row.get(0),
            user: row.get(1),
            username: row.get(2),
            state: row.get(3),
            created_text: row.get(4),
            cancelled_by_deletion: row.get(5),
            resolved_at: row.get(6),
            resolved_by: row.get(7),
            created_iso: row.get(8),
        })
        .collect())
}

/// The requester's most recent membership request state for a team.
pub fn team_request_status(
    db: &mut impl GenericClient,
    team: Uuid,
    account: Uuid,
) -> Result<Option<String>, postgres::Error> {
    Ok(db
        .query_opt(
            "SELECT state FROM team_requests WHERE team_id=$1 AND account_id=$2 ORDER BY (state='pending') DESC,created DESC,id DESC LIMIT 1",
            &[&team, &account],
        )?
        .map(|row| row.get(0)))
}

/// The boards a team subscribes to.
pub fn team_board_ids(
    db: &mut impl GenericClient,
    team: Uuid,
) -> Result<Vec<Uuid>, postgres::Error> {
    Ok(db
        .query(
            "SELECT board_id FROM team_boards WHERE team_id=$1",
            &[&team],
        )?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

/// The live teams an account belongs to, with their board subscription count.
pub fn account_team_memberships(
    db: &mut impl GenericClient,
    account: Uuid,
) -> Result<Vec<TeamMembershipRecord>, postgres::Error> {
    Ok(db
        .query(
            "SELECT t.name,m.is_owner,(SELECT count(*) FROM team_boards b WHERE b.team_id=t.id) FROM teams t JOIN team_members m ON t.id=m.team_id WHERE NOT t.deleted AND m.account_id=$1 ORDER BY t.name",
            &[&account],
        )?
        .into_iter()
        .map(|row| TeamMembershipRecord {
            name: row.get(0),
            is_owner: row.get(1),
            board_count: row.get(2),
        })
        .collect())
}
