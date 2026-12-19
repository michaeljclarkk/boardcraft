//! The host's GraphQL surface.
//!
//! Operations follow the application's `Query`/`Mutation` names and arguments. Each
//! resolver builds the same operation the HTTP routes carry and runs it through
//! [`crate::dispatch`], so authorization, validation, store writes, history and
//! automation have one owner.

use std::{collections::HashMap, sync::Mutex};

use boardcraft_account::Account;
use boardcraft_board::{
    BoardId, ItemId, automation, columns as status_store, history, store, views::ViewFilters,
};
use boardcraft_client::{MainTableRead, SavedStatusLabel, StatusLabelRevisions, TableWindow};
use juniper::http::GraphQLRequest;
use juniper::{
    DefaultScalarValue, EmptySubscription, FieldError, FieldResult, RootNode, graphql_object,
    graphql_value,
};
use postgres::{Client, Config, NoTls, Transaction};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tiny_http::Method;
use uuid::Uuid;

use crate::item_import::{self, GqlItemImportRecord, GqlValidateItemImport};
use crate::pal;
use crate::wire::{BufferedRequest, WireRequest};
use crate::{
    ApiError, ApiResult, Mode, ReadMetadata, access, column_cells, columns, realtime, selection,
};

#[path = "graphql_types.rs"]
mod graphql_types;
use graphql_types::*;
#[path = "graphql_accounts.rs"]
pub(crate) mod accounts;
#[path = "graphql_activity.rs"]
mod activity_api;
#[path = "graphql_teams.rs"]
mod graphql_teams;
#[path = "graphql_notifications.rs"]
mod notices;
#[path = "graphql_pal_settings.rs"]
mod pal_settings;
#[path = "graphql_personal.rs"]
mod personal;
#[path = "graphql_relationships.rs"]
mod relationships;
#[path = "graphql_search.rs"]
mod search_api;
#[path = "graphql_search_items.rs"]
mod search_items;

#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlConversationReaction {
    people: Vec<String>,
    kind: String,
    count: i32,
    selected: bool,
}
#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlConversationPost {
    historical: bool,
    id: Uuid,
    parent_id: Option<Uuid>,
    author_id: Uuid,
    author_name: String,
    body: String,
    html: Option<String>,
    body_format: String,
    mention_ids: Vec<String>,
    files: Vec<GqlFileEntry>,
    created_at: String,
    edited: bool,
    pinned: bool,
    #[serde(default)]
    reply_count: i32,
    can_edit: bool,
    reactions: Vec<GqlConversationReaction>,
}
#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlConversationPage {
    board_id: Uuid,
    item_id: Uuid,
    item_revision: i32,
    total_count: i32,
    offset: i32,
    has_more: bool,
    can_write: bool,
    mention_targets: Vec<GqlPostMentionTarget>,
    posts: Vec<GqlConversationPost>,
}
#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlConversationReplies {
    board_id: Uuid,
    item_id: Uuid,
    item_revision: i32,
    root_id: Uuid,
    reply_count: i32,
    offset: i32,
    has_more: bool,
    posts: Vec<GqlConversationPost>,
}
#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlPostMentionTarget {
    id: String,
    label: String,
    kind: String,
    can_mention: bool,
}
#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlLinkedUpdate {
    board_id: Uuid,
    item_id: Uuid,
    item_revision: i32,
    target_post_id: Uuid,
    posts: Vec<GqlConversationPost>,
}

type Schema = RootNode<Query, Mutation, EmptySubscription<GraphqlContext>>;

pub(crate) struct GraphqlContext {
    db: Mutex<Client>,
    config: Config,
    actor: access::Actor,
    account: Account,
    board: BoardId,
    mode: Mode,
    hub: realtime::Hub,
    metadata: Mutex<Option<ReadMetadata>>,
    status_label_revisions: Mutex<Vec<StatusLabelRevisions>>,
}

impl juniper::Context for GraphqlContext {}

impl GraphqlContext {
    fn import_receipt(&self, id: Uuid) -> FieldResult<GqlItemImportRecord> {
        self.import_owner()?;
        let mut db = self.db.lock().map_err(|_| internal())?;
        item_import::import_records(&mut db, self.account.id, Some(id))
            .map_err(|s| status_error(s.into()))?
            .pop()
            .ok_or_else(|| status_error(404u16.into()))
    }

    fn import_owner(&self) -> FieldResult<()> {
        if self.mode == Mode::Scoped || self.account.role != boardcraft_account::Role::Owner {
            return Err(status_error(403u16.into()));
        }
        Ok(())
    }

    fn check_import_owner(&self, tx: &mut Transaction<'_>) -> FieldResult<()> {
        let actor = self.actor.resolve(tx).map_err(|s| status_error(s.into()))?;
        if actor.role != boardcraft_account::Role::Owner {
            return Err(status_error(403u16.into()));
        }
        Ok(())
    }
    /// Run one operation through the shared dispatcher.
    fn call(&self, method: Method, path: String, body: Option<&Value>) -> FieldResult<String> {
        let request = match body {
            Some(body) => match method {
                Method::Post => BufferedRequest::post(path).json(body),
                Method::Put => BufferedRequest::put(path).json(body),
                Method::Delete => BufferedRequest::delete(path).json(body),
                Method::Get => BufferedRequest::get(path).json(body),
                _ => return Err(internal()),
            },
            None => match method {
                Method::Get => Ok(BufferedRequest::get(path)),
                Method::Post => Ok(BufferedRequest::post(path)),
                Method::Put => Ok(BufferedRequest::put(path)),
                Method::Delete => Ok(BufferedRequest::delete(path)),
                _ => return Err(internal()),
            },
        }
        .map_err(|status| status_error(ApiError::from(status)))?;
        self.run(request)
    }

    /// Forward the caller's raw JSON draft. The operation parses the original
    /// bytes, so duplicate keys and unknown fields are rejected exactly as the
    /// shared DTO expects.
    fn call_text(&self, method: Method, path: String, input: &str) -> FieldResult<String> {
        let request = match method {
            Method::Post => BufferedRequest::post(path).json_text(input),
            Method::Put => BufferedRequest::put(path).json_text(input),
            Method::Delete => BufferedRequest::delete(path).json_text(input),
            Method::Get => BufferedRequest::get(path).json_text(input),
            _ => return Err(internal()),
        }
        .map_err(|status| status_error(ApiError::from(status)))?;
        self.run(request)
    }

    fn run(&self, mut request: BufferedRequest) -> FieldResult<String> {
        let mut db = self.db.lock().map_err(|_| internal())?;
        let (bytes, metadata) = crate::operation(
            &mut db,
            self.board,
            self.mode,
            &mut request,
            &self.hub,
            Some(self.actor.clone()),
        )
        .map_err(status_error)?;
        if let Some(metadata) = metadata
            && let Ok(mut slot) = self.metadata.lock()
        {
            *slot = Some(metadata);
        }
        String::from_utf8(bytes).map_err(|_| internal())
    }

    fn table_path(&self, board: Uuid, tail: &str) -> String {
        format!("/navigation/boards/{board}/main-table{tail}")
    }

    fn item_import<T: serde::Serialize, R: DeserializeOwned>(
        &self,
        requested: Uuid,
        call: impl FnOnce(&mut Transaction<'_>, BoardId, Uuid) -> Result<T, ApiError>,
    ) -> FieldResult<R> {
        if self.mode == Mode::Scoped {
            return Err(status_error(ApiError::Status(404)));
        }
        let board = BoardId::new(requested).ok_or_else(|| status_error(ApiError::Status(404)))?;
        let mut db = self.db.lock().map_err(|_| internal())?;
        let result = item_import::with_owner(&mut db, board, &self.actor, |tx, actor| {
            call(tx, board, actor)
        })
        .map_err(status_error)?;
        serde_json::to_value(result)
            .and_then(serde_json::from_value)
            .map_err(|_| internal())
    }

    fn read_items<T>(
        &self,
        id: Uuid,
        read: impl FnOnce(&mut Transaction<'_>) -> FieldResult<T>,
    ) -> FieldResult<T> {
        if self.mode == Mode::Scoped {
            return Err(status_error(404u16.into()));
        }
        let board = BoardId::new(id).ok_or_else(bad_input)?;
        let mut db = self.db.lock().map_err(|_| internal())?;
        let mut tx = db
            .build_transaction()
            .isolation_level(postgres::IsolationLevel::RepeatableRead)
            .start()
            .map_err(|_| internal())?;
        access::authorize(
            &mut tx,
            &self.account,
            board,
            access::Operation::SelectedRead,
        )
        .map_err(|s| status_error(s.into()))?;
        let result = read(&mut tx)?;
        tx.commit().map_err(|_| internal())?;
        Ok(result)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "The read combines the explicit board scope, projection and saved-view inputs"
    )]
    fn read_board(
        &self,
        requested: Uuid,
        include_items: bool,
        include_column_summaries: bool,
        search: &str,
        filters: &ViewFilters,
        view_id: Option<Uuid>,
        view_settings: Option<String>,
    ) -> FieldResult<GqlBoardSnapshot> {
        let board = BoardId::new(requested).ok_or_else(|| status_error(ApiError::Status(404)))?;
        if self.mode == Mode::Scoped && (board != self.board || !include_items) {
            return Err(status_error(ApiError::Status(404)));
        }
        let operation = if self.mode == Mode::Scoped {
            access::Operation::ScopedRead
        } else {
            access::Operation::SelectedRead
        };
        let mut db = self.db.lock().map_err(|_| internal())?;
        let isolation = postgres::IsolationLevel::RepeatableRead;
        let mut tx = db
            .build_transaction()
            .isolation_level(isolation)
            .start()
            .map_err(|_| internal())?;
        let (can_edit, can_read_summaries) =
            match access::authorize(&mut tx, &self.account, board, operation) {
                Ok(can_edit) => (can_edit, self.mode != Mode::Scoped),
                Err(status)
                    if status == 403 && self.mode != Mode::Scoped && board == self.board =>
                {
                    // The host's own board stays readable even when it has no
                    // workspace (the developer/single-board host capability).
                    let can_edit = access::authorize(
                        &mut tx,
                        &self.account,
                        board,
                        access::Operation::ScopedRead,
                    )
                    .map_err(|status| status_error(ApiError::from(status)))?;
                    (can_edit, false)
                }
                Err(status) => return Err(status_error(ApiError::from(status))),
            };
        let input = table_query_input(
            &mut tx,
            board,
            self.account.id,
            view_id,
            view_settings,
            search,
            filters,
        )?;
        let accepted_table = self
            .hub
            .table_reads
            .lock()
            .map_err(|_| internal())?
            .read(&mut tx, board, self.account.id, &input)
            .map_err(table_error)?;
        let projection = accepted_table.structure();
        let board_revision = projection.board_revision;
        let view_revision = projection.saved_view.revision;
        let saved_view = Some(
            serde_json::from_value(
                serde_json::to_value(&projection.saved_view).map_err(|_| internal())?,
            )
            .map_err(|_| internal())?,
        );
        let view_groups = serde_json::from_value(
            serde_json::to_value(&projection.view_groups).map_err(|_| internal())?,
        )
        .map_err(|_| internal())?;
        let issues = projection.issues;
        let mut column_summaries = Vec::new();
        let mut summary_groups = HashMap::<String, Vec<GqlGroupColumnSummary>>::new();
        if include_column_summaries && can_read_summaries {
            for summary in projection.summaries {
                let value = GqlGroupColumnSummary {
                    group_id: Some(summary.group_id.clone()),
                    column_id: summary.column_id,
                    label_id: summary.label_id,
                    count: i32::try_from(summary.count).map_err(|_| internal())?,
                    start: summary.start,
                    end: summary.end,
                    value: summary.value,
                };
                summary_groups
                    .entry(summary.group_id)
                    .or_default()
                    .push(value.clone());
                column_summaries.push(value);
            }
        }
        let mut summaries =
            (include_column_summaries && can_read_summaries).then_some(summary_groups);
        let mut groups = projection.groups;
        let search_revision = Some(projection.search_revision);
        let mut group_ids = HashMap::new();
        let rows = if include_items {
            let page = accepted_table.window(0, 128, None).map_err(table_error)?;
            page.items
                .into_iter()
                .map(|item| {
                    group_ids.insert(item.id, item.group_id.clone());
                    store::StoredItem {
                        id: ItemId::new(item.id).expect("stored identity"),
                        title: item.title,
                        revision: item.revision,
                        parent_item_id: item.parent_item_id,
                        update_count: item.update_count,
                    }
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        // Physical definitions remain available for commands even when display buckets differ.
        for item in &rows {
            if let Some(group) = groups
                .iter_mut()
                .find(|group| group.id == group_ids[&item.id.as_uuid()])
            {
                group.items.push(store::StoredItem {
                    id: item.id,
                    title: item.title.clone(),
                    revision: item.revision,
                    parent_item_id: item.parent_item_id,
                    update_count: item.update_count,
                });
            }
        }
        let record = tx
            .query_one(
                "SELECT b.id, COALESCE(p.workspace_id, b.id), COALESCE(p.name, 'Board'),
                        COALESCE(p.position, 0), b.revision, COALESCE(p.state, 'active'),
                        COALESCE(p.kind, 'main'), p.folder, COALESCE(p.is_template, false),
                        EXISTS (SELECT 1 FROM board_favorites f
                                WHERE f.board_id=b.id AND f.account_id=$2),
                        coalesce(array(SELECT s.account_id FROM board_subscribers s
                                       WHERE s.board_id=b.id ORDER BY s.account_id),
                                 ARRAY[]::uuid[])
                 FROM boards b LEFT JOIN board_policies p ON p.board_id=b.id
                 WHERE b.id=$1",
                &[&requested, &self.account.id],
            )
            .map_err(|_| internal())?;
        let record_revision = i32_revision(record.get::<_, i64>(4))?;
        let board_record = GqlBoardRecord {
            id: record.get(0),
            workspace_id: record.get(1),
            name: record.get(2),
            position: record.get(3),
            revision: record_revision,
            state: board_state(record.get(5)),
            folder: record.get(7),
            access_type: record.get(6),
            is_template: record.get(8),
            favorite: record.get(9),
            subscriber_ids: record.get(10),
        };
        let mut subitem_counts = HashMap::<String, Vec<GqlSubitemCount>>::new();
        for (item_id, group_id, count) in
            store::load_subitem_counts(&mut tx, board).map_err(|_| internal())?
        {
            subitem_counts
                .entry(group_id)
                .or_default()
                .push(GqlSubitemCount {
                    item_id,
                    count: i32::try_from(count).map_err(|_| internal())?,
                });
        }
        let groups = groups
            .into_iter()
            .enumerate()
            .map(|(position, group)| {
                let summaries = summaries
                    .as_mut()
                    .map(|by_group| by_group.remove(&group.id).unwrap_or_default());
                let subitem_counts = subitem_counts.remove(&group.id).unwrap_or_default();
                Ok(GqlBoardGroup {
                    id: group.id,
                    board_id: requested,
                    revision: i32_revision(group.revision)?,
                    state: GqlResourceState::Active,
                    collapsed: group.collapsed,
                    name: group.name,
                    position: i32::try_from(position).map_err(|_| internal())?,
                    color: group.colour,
                    item_count: i32::try_from(group.item_count).map_err(|_| internal())?,
                    subitem_count: i32::try_from(group.subitem_count).map_err(|_| internal())?,
                    subitem_counts,
                    summaries,
                })
            })
            .collect::<FieldResult<Vec<_>>>()?;
        let items = rows
            .into_iter()
            .map(|item| {
                let id = item.id.as_uuid();
                Ok(GqlWorkItem {
                    fields: Default::default(),
                    id,
                    board_id: requested,
                    name: item.title,
                    group_id: group_ids.get(&id).cloned().unwrap_or_default(),
                    revision: i32_revision(item.revision)?,
                    parent_item_id: item.parent_item_id,
                    update_count: i32::try_from(item.update_count).map_err(|_| internal())?,
                })
            })
            .collect::<FieldResult<Vec<_>>>()?;
        // Prepaint only the name and tree geometry. Never put a partial
        // item in the command/edit cache or read its cells for this preview.
        let mut preview_titles = Vec::new();
        let mut preview_parents = Vec::new();
        if !include_items && can_read_summaries && include_column_summaries {
            let mut budget = 1024 * 1024_usize;
            for (ordinal, (title, parent)) in accepted_table.preview_rows().enumerate() {
                if let Some(parent) = parent {
                    preview_parents.push(GqlTablePreviewParent {
                        ordinal: i32::try_from(ordinal).map_err(|_| internal())?,
                        parent,
                    });
                }
                // Keep a dense prefix; exceeding the title budget must not
                // change the positions of children further down the board.
                if budget > 0 {
                    budget = budget.saturating_sub(title.len() + 3);
                    if budget > 0 {
                        preview_titles.push(title.to_owned());
                    }
                }
            }
        }
        tx.commit().map_err(|_| internal())?;
        self.hub
            .table_reads
            .lock()
            .map_err(|_| internal())?
            .accept(accepted_table);
        if let Ok(mut metadata) = self.metadata.lock() {
            *metadata = Some(ReadMetadata {
                can_edit,
                owner: self.account.role == boardcraft_account::Role::Owner,
                revision: Some((board_revision, view_revision)),
            });
        }
        Ok(GqlBoardSnapshot {
            preview_titles,
            preview_parents,
            board: board_record,
            groups,
            items,
            search_revision,
            saved_view,
            view_groups,
            issues,
            column_summaries,
        })
    }

    fn navigation(&self, _include_inactive: bool) -> FieldResult<GqlBoardNavigation> {
        if self.mode == Mode::Scoped {
            // A scoped host is a single-board view; it has no catalog.
            return Err(status_error(ApiError::Status(404)));
        }
        let mut db = self.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        let summaries = access::list_visible_boards(
            &mut tx,
            Account {
                id: self.account.id,
                role: self.account.role,
            },
        )
        .map_err(|status| status_error(ApiError::from(status)))?;
        let mut boards = Vec::with_capacity(summaries.len());
        for summary in summaries {
            let row = tx
                .query_one(
                    "SELECT b.revision, p.position, p.state, p.kind, p.folder, p.is_template,
                            EXISTS (SELECT 1 FROM board_favorites f
                                    WHERE f.board_id=b.id AND f.account_id=$2),
                            coalesce(array(SELECT s.account_id FROM board_subscribers s
                                           WHERE s.board_id=b.id ORDER BY s.account_id),
                                     ARRAY[]::uuid[])
                     FROM boards b
                     JOIN board_policies p ON p.board_id=b.id WHERE b.id=$1",
                    &[&summary.id, &self.account.id],
                )
                .map_err(|_| internal())?;
            boards.push(GqlBoardRecord {
                id: summary.id,
                workspace_id: summary.workspace_id,
                name: summary.name,
                position: row.get(1),
                revision: i32_revision(row.get(0))?,
                state: board_state(row.get(2)),
                folder: row.get(4),
                access_type: row.get(3),
                is_template: row.get(5),
                favorite: row.get(6),
                subscriber_ids: row.get(7),
            });
        }
        let account = self
            .actor
            .resolve(&mut tx)
            .map_err(|s| status_error(s.into()))?;
        let username = tx
            .query_one("SELECT username FROM accounts WHERE id=$1", &[&account.id])
            .map_err(|_| internal())?
            .get(0);
        let role = if matches!(self.actor, access::Actor::PersonalKey(_)) {
            format!("{:?}", account.role)
        } else {
            account.role.as_str().into()
        };
        let me = GqlDevelopmentPerson {
            id: account.id.to_string(),
            name: username,
            role,
            can_assign: !account.role.is_read_only(),
            can_mention: account.role != boardcraft_account::Role::Guest,
            can_edit_board: !account.role.is_read_only(),
            profile_label: None,
            avatar_data_url: None,
        };
        let workspaces=tx.query(&format!("SELECT w.id,w.name,w.position,w.access_revision,NOT w.is_open,w.creator_id,ARRAY(SELECT account_id::text FROM workspace_members m WHERE m.workspace_id=w.id ORDER BY account_id) FROM workspaces w WHERE {} ORDER BY w.position,w.name,w.id LIMIT 2000",access::workspace_visible("")),&[&account.id]).map_err(|_|internal())?.into_iter().map(|r|GqlWorkspaceRecord{
            id:r.get(0),name:r.get(1),position:r.get(2),revision:r.get(3),state:GqlResourceState::Active,is_closed:r.get(4),created_by:r.get::<_,Uuid>(5).to_string(),member_ids:if account.role==boardcraft_account::Role::Guest{vec![]}else{r.get(6)},folders:vec![]
        }).collect();
        tx.commit().map_err(|_| internal())?;
        Ok(GqlBoardNavigation {
            me: Some(me),
            people: Vec::new(),
            workspaces,
            boards,
            recent_workspace_ids: Vec::new(),
            favorite_board_ids: Vec::new(),
        })
    }

    fn rename_item(&self, requested: Uuid, item: Uuid, input: &str) -> FieldResult<GqlSavedItem> {
        let board = BoardId::new(requested).ok_or_else(|| status_error(ApiError::Status(404)))?;
        let item = ItemId::new(item).ok_or_else(|| status_error(ApiError::Status(404)))?;
        if self.mode == Mode::Scoped && board != self.board {
            return Err(status_error(ApiError::Status(404)));
        }
        let edit: boardcraft_client::NameEdit =
            serde_json::from_str(input).map_err(|_| bad_input())?;
        let operation = if self.mode == Mode::Scoped {
            access::Operation::ScopedRename
        } else {
            access::Operation::SelectedWrite
        };
        let mut db = self.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        match access::authorize(&mut tx, &self.account, board, operation) {
            Ok(_) => {}
            Err(status) if status == 403 && self.mode != Mode::Scoped && board == self.board => {
                access::authorize(
                    &mut tx,
                    &self.account,
                    board,
                    access::Operation::ScopedRename,
                )
                .map_err(|status| status_error(ApiError::from(status)))?;
            }
            Err(status) => return Err(status_error(ApiError::from(status))),
        };
        let actor_name: String = tx
            .query_one(
                "SELECT username FROM accounts WHERE id=$1",
                &[&self.account.id],
            )
            .map_err(|_| internal())?
            .get(0);
        let (mut saved, changed, before) = history::rename_item(
            &mut tx,
            board,
            item,
            edit.revision,
            &edit.title,
            self.account.id,
            &actor_name,
        )
        .map_err(|error| match error {
            store::SaveError::Rejected(boardcraft_board::RenameError::MissingItem(_)) => {
                status_error(ApiError::Status(404))
            }
            store::SaveError::Rejected(_) => status_error(ApiError::Status(422)),
            store::SaveError::Conflict { .. } => status_error(ApiError::Status(409)),
            store::SaveError::Database(_) => internal(),
        })?;
        if changed {
            automation::apply(
                &mut tx,
                board,
                item,
                automation::Event::renamed(self.account.id, &before, &saved.title),
            )
            .map_err(|_| internal())?;
            saved = store::current_item(&mut tx, board, item).map_err(|error| match error {
                store::SaveError::Rejected(_) => status_error(ApiError::Status(404)),
                store::SaveError::Conflict { .. } => status_error(ApiError::Status(409)),
                store::SaveError::Database(_) => internal(),
            })?;
        }
        let row = tx
            .query_one(
                "SELECT group_id,parent_item_id FROM board_items WHERE board_id=$1 AND id=$2",
                &[&requested, &item.as_uuid()],
            )
            .map_err(|_| internal())?;
        let group_id: String = row.get(0);
        let parent_item_id: Option<Uuid> = row.get(1);
        tx.commit().map_err(|_| internal())?;
        if changed {
            self.hub.publish_rename(&mut db, requested, item.as_uuid());
        }
        Ok(GqlSavedItem {
            id: saved.id.as_uuid(),
            title: saved.title,
            revision: i32_revision(saved.revision)?,
            group_id: Some(group_id),
            parent_item_id,
            update_count: i32::try_from(saved.update_count).map_err(|_| internal())?,
        })
    }
}

fn schema() -> Schema {
    RootNode::new(Query, Mutation, EmptySubscription::new())
}

#[derive(juniper::GraphQLObject)]
struct CsvPreviewRow {
    row: i32,
    values: Vec<String>,
    group: Option<String>,
    parent_row: Option<i32>,
}

#[derive(juniper::GraphQLObject)]
struct CsvPreviewColumn {
    index: i32,
    name: String,
    suggested_kind: String,
    examples: Vec<String>,
    distinct_values: Vec<String>,
}

#[derive(juniper::GraphQLObject)]
struct CsvImportPreview {
    id: Uuid,
    file_name: String,
    sheets: Vec<String>,
    sheet: Option<String>,
    delimiter: String,
    total_rows: i32,
    column_count: i32,
    headers: Vec<String>,
    rows: Vec<CsvPreviewRow>,
    suggested_monday_layout: bool,
    excluded_rows: i32,
    warnings: Vec<String>,
    columns: Vec<CsvPreviewColumn>,
}

impl GraphqlContext {
    fn csv_board(&self, id: Uuid) -> FieldResult<Uuid> {
        if self.mode == Mode::Scoped {
            return Err(status_error(404u16.into()));
        }
        let mut db = self.db.lock().map_err(|_| internal())?;
        db.query_opt(
            "SELECT board_id FROM board_item_imports WHERE owner_id=$1 AND id=$2 AND format=0",
            &[&self.account.id, &id],
        )
        .map_err(|_| internal())?
        .and_then(|row| row.get(0))
        .ok_or_else(|| status_error(404u16.into()))
    }
}

struct Query;

#[graphql_object(context = GraphqlContext)]
impl Query {
    fn sidekick_settings(
        context: &GraphqlContext,
        refresh_models: Option<bool>,
    ) -> FieldResult<pal_settings::SidekickSettings> {
        pal_settings::settings(
            context,
            pal_settings::Edit::Read(refresh_models.unwrap_or(false)),
        )
    }
    fn import_preview(
        context: &GraphqlContext,
        id: Uuid,
        #[graphql(default = "auto".to_owned())] delimiter: String,
        sheet: Option<String>,
        #[graphql(default = 1)] header_row: i32,
        #[graphql(default = false)] monday_layout: bool,
    ) -> FieldResult<CsvImportPreview> {
        let board = BoardId::new(context.csv_board(id)?).ok_or_else(bad_input)?;
        let header = header_row.try_into().map_err(|_| bad_input())?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let p = item_import::with_owner(&mut db, board, &context.actor, |tx, actor| {
            store::item_import::preview_delimited(
                tx,
                board,
                actor,
                id,
                header,
                &delimiter,
                monday_layout,
                sheet.as_deref(),
            )
            .map_err(item_import::import_error)
        })
        .map_err(status_error)?;
        Ok(CsvImportPreview {
            id,
            file_name: p.file_name,
            sheets: p.sheets,
            sheet: p.sheet,
            delimiter: p.delimiter.to_string(),
            total_rows: p.total_rows as i32,
            column_count: p.columns.len() as i32,
            headers: p.columns.iter().map(|c| c.0.clone()).collect(),
            rows: p
                .rows
                .into_iter()
                .map(|(row, values, group, parent)| CsvPreviewRow {
                    row: row as i32,
                    values,
                    group,
                    parent_row: parent.map(|v| v as i32),
                })
                .collect(),
            suggested_monday_layout: p.suggested_monday_layout,
            excluded_rows: p.excluded_rows as i32,
            warnings: p.warnings,
            columns: p
                .columns
                .into_iter()
                .enumerate()
                .map(|(index, (name, kind, distinct_values))| CsvPreviewColumn {
                    index: index as i32,
                    name,
                    suggested_kind: kind.to_owned(),
                    examples: distinct_values.iter().take(5).cloned().collect(),
                    distinct_values,
                })
                .collect(),
        })
    }
    fn api_key(context: &GraphqlContext) -> FieldResult<accounts::ApiKeyStatus> {
        accounts::personal_key(context, boardcraft_client::teams::KeyOperation::Status, 0)
            .map(|s| s.key)
    }
    fn board_ownership_accounts(
        context: &GraphqlContext,
        recipients: bool,
        search: Option<String>,
    ) -> FieldResult<Vec<accounts::BoardOwnershipAccount>> {
        accounts::owners(context, recipients, search)
    }
    fn board_ownership_preview(
        context: &GraphqlContext,
        current_owner_id: Option<String>,
        recipient_id: String,
        after: Option<Uuid>,
    ) -> FieldResult<accounts::BoardOwnershipPreview> {
        accounts::ownership(context, current_owner_id, recipient_id, after, None).map(|r| r.0)
    }
    fn account_permissions(
        context: &GraphqlContext,
    ) -> FieldResult<Vec<accounts::AccountPermissionGroup>> {
        accounts::permissions(context)
    }
    fn default_landing_page(context: &GraphqlContext) -> FieldResult<accounts::LandingPage> {
        Ok(accounts::defaults(context, false, None)?.landing_page)
    }
    fn account_user_defaults(
        context: &GraphqlContext,
    ) -> FieldResult<accounts::AccountUserDefaults> {
        accounts::defaults(context, true, None)
    }
    fn account_profile(context: &GraphqlContext) -> FieldResult<accounts::AccountName> {
        accounts::name(context, None)
    }
    fn person_profile(
        context: &GraphqlContext,
        id: String,
    ) -> FieldResult<Option<accounts::PersonProfile>> {
        accounts::person(context, id)
    }
    fn admin_usage(context: &GraphqlContext) -> FieldResult<accounts::AdminUsageSummary> {
        accounts::usage(context)
    }
    fn admin_cleanup_boards(
        context: &GraphqlContext,
        archived: bool,
        offset: i32,
    ) -> FieldResult<accounts::AdminCleanupBoardPage> {
        accounts::cleanup(context, archived, offset)
    }
    fn teams(
        context: &GraphqlContext,
        search: Option<String>,
        #[graphql(default = false)] mine_only: bool,
        #[graphql(default = 0)] skip: i32,
        #[graphql(default = 50)] take: i32,
    ) -> FieldResult<graphql_teams::TeamPage> {
        graphql_teams::teams(context, search, mine_only, skip, take)
    }
    fn team(
        context: &GraphqlContext,
        id: Uuid,
        #[graphql(default = false)] include_deleted: bool,
    ) -> FieldResult<Option<graphql_teams::TeamDetail>> {
        graphql_teams::team(context, id, include_deleted)
    }
    fn my_teams(
        context: &GraphqlContext,
        user_id: Option<String>,
    ) -> FieldResult<Vec<graphql_teams::TeamSummary>> {
        graphql_teams::my_teams(context, user_id)
    }
    fn team_eligible_people(
        context: &GraphqlContext,
        team_id: Uuid,
        search: Option<String>,
        #[graphql(default = 50)] take: i32,
    ) -> FieldResult<Vec<GqlDevelopmentPerson>> {
        graphql_teams::team_eligible_people(context, team_id, search, take)
    }
    fn account_recovery(
        context: &GraphqlContext,
        state: GqlResourceState,
        #[graphql(default = String::new())] search: String,
        kind: Option<accounts::RecoveryResource>,
        #[graphql(default = 0)] offset: i32,
    ) -> FieldResult<accounts::AccountRecoveryPage> {
        accounts::recovery(context, state, search, kind, offset)
    }
    fn managed_accounts(
        context: &GraphqlContext,
        search: Option<String>,
        offset: i32,
    ) -> FieldResult<Vec<accounts::ManagedAccount>> {
        Ok(accounts::directory(context, search, None, offset)?.users)
    }
    fn managed_account_directory(
        context: &GraphqlContext,
        search: Option<String>,
        role: Option<accounts::AccountRole>,
        offset: i32,
    ) -> FieldResult<accounts::ManagedAccountDirectory> {
        accounts::directory(context, search, role, offset)
    }
    fn admin_sessions(
        context: &GraphqlContext,
        search: Option<String>,
        offset: i32,
    ) -> FieldResult<accounts::AdminSessionPage> {
        accounts::sessions(context, search, offset)
    }
    fn mail_dns_setup(context: &GraphqlContext) -> FieldResult<accounts::MailDnsSetup> {
        accounts::mail(context)
    }
    fn reaction_types() -> Vec<String> {
        store::conversations::REACTIONS
            .iter()
            .map(|r| r.0.to_owned())
            .collect()
    }
    fn dont_miss(
        context: &GraphqlContext,
        #[graphql(default = 0)] offset: i32,
    ) -> FieldResult<notices::DontMissPage> {
        notices::dont_miss(context, offset)
    }
    fn dont_miss_thread(
        context: &GraphqlContext,
        post_id: Uuid,
        #[graphql(default = 0)] offset: i32,
    ) -> FieldResult<notices::DontMissThread> {
        notices::thread(context, post_id, offset)
    }
    fn notification_unread_count(context: &GraphqlContext) -> FieldResult<i32> {
        let inbox: GqlNotificationInbox = payload(context.call(
            Method::Get,
            "/navigation/notifications?unread=1".into(),
            None,
        )?)?;
        Ok(inbox.unread)
    }
    fn saved_views(context: &GraphqlContext, board_id: Uuid) -> FieldResult<GqlViewCatalog> {
        payload(context.call(
            Method::Get,
            format!("/navigation/boards/{board_id}/views/catalogue"),
            None,
        )?)
    }
    /// Version metadata for clients that gate optional fields.
    fn api_version() -> &'static str {
        "boardcraft-graphql-1"
    }

    /// The visible board catalog, in the same order as the navigation list.
    fn navigation(
        context: &GraphqlContext,
        #[graphql(default = false)] include_inactive: bool,
    ) -> FieldResult<GqlBoardNavigation> {
        context.navigation(include_inactive)
    }

    /// Read the visible assets and collaborators of one workspace.
    fn workspace_details(
        context: &GraphqlContext,
        workspace_id: Uuid,
    ) -> FieldResult<GqlWorkspaceDetails> {
        payload(context.call(
            Method::Get,
            format!("/navigation/workspaces/{workspace_id}/details"),
            None,
        )?)
    }

    /// The board plus its organization and revision metadata.
    fn board_record(context: &GraphqlContext, board_id: Uuid) -> FieldResult<GqlBoardRecord> {
        payload(context.call(
            Method::Get,
            format!("/navigation/boards/{board_id}/record"),
            None,
        )?)
    }

    /// Archived and deleted boards in one visible workspace.
    fn archived_boards(
        context: &GraphqlContext,
        workspace_id: Uuid,
    ) -> FieldResult<Vec<GqlBoardRecord>> {
        payload(context.call(
            Method::Get,
            format!("/navigation/workspaces/{workspace_id}/archived-boards"),
            None,
        )?)
    }

    /// The board's saved integrations, newest first (Owner only).
    fn board_integrations(
        context: &GraphqlContext,
        board_id: Uuid,
    ) -> FieldResult<Vec<GqlBoardIntegration>> {
        payload(context.call(
            Method::Get,
            format!("/navigation/boards/{board_id}/integrations"),
            None,
        )?)
    }

    /// The mobile application's Home read: person, unread, favorites, recents, workspaces.
    fn home(context: &GraphqlContext) -> FieldResult<GqlHome> {
        payload(context.call(Method::Get, "/navigation/home".into(), None)?)
    }

    /// Work matching the acting account's accepted personal filters.
    fn my_work(context: &GraphqlContext, input: Option<GqlMyWorkInput>) -> FieldResult<GqlMyWork> {
        let body = input
            .map(serde_json::to_value)
            .transpose()
            .map_err(|_| internal())?;
        payload(context.call(Method::Get, "/navigation/my-work".into(), body.as_ref())?)
    }

    fn my_work_create_groups(
        context: &GraphqlContext,
        board_id: Uuid,
    ) -> FieldResult<Vec<GqlMyWorkGroup>> {
        payload(context.call(
            Method::Get,
            format!("/navigation/my-work/boards/{board_id}/groups"),
            None,
        )?)
    }

    /// The account's appearance, resolved to one palette. `app` is the phone's
    /// surface; `web` keeps its own preference. `appearance` is the platform's
    /// current light/dark reading so a `system` preference follows the device.
    fn theme(
        context: &GraphqlContext,
        surface: Option<String>,
        appearance: Option<String>,
    ) -> FieldResult<GqlThemeState> {
        let surface = if surface.as_deref() == Some("web") {
            "web"
        } else {
            "app"
        };
        let appearance = if appearance.as_deref() == Some("light") {
            "light"
        } else {
            "dark"
        };
        payload(context.call(
            Method::Get,
            format!("/navigation/theme?surface={surface}&appearance={appearance}"),
            None,
        )?)
    }

    /// The reader's own profile and its accepted revision.
    fn personal_profile(context: &GraphqlContext) -> FieldResult<GqlPersonalProfile> {
        payload(context.call(Method::Get, "/navigation/profile".into(), None)?)
    }

    fn global_search(
        context: &GraphqlContext,
        input: search_api::GlobalSearchInput,
    ) -> FieldResult<search_api::GlobalSearchPage> {
        payload(context.call(
            Method::Post,
            "/navigation/search/typed".into(),
            Some(&serde_json::json!(input)),
        )?)
    }

    fn export_global_search(
        context: &GraphqlContext,
        input: search_api::GlobalSearchInput,
    ) -> FieldResult<activity_api::GlobalSearchExportFile> {
        use base64::Engine;
        let (bytes, rows) = search_api::export(context, &serde_json::json!(input))?;
        Ok(activity_api::GlobalSearchExportFile {
            file_name: "Boardcraft-search.xlsx".into(),
            content_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                .into(),
            content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            rows,
        })
    }

    fn export_global_search_json(context: &GraphqlContext, input: String) -> FieldResult<String> {
        let (bytes, _): (Vec<u8>, i32) = payload(context.call_text(
            Method::Post,
            "/navigation/search/export".into(),
            &input,
        )?)?;
        serde_json::to_string(&bytes).map_err(|_| internal())
    }

    fn search_home(context: &GraphqlContext) -> FieldResult<search_api::SearchHome> {
        payload(context.call(Method::Get, "/navigation/search/home".into(), None)?)
    }

    fn search_suggestions(context: &GraphqlContext, query: String) -> FieldResult<Vec<String>> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/search/suggestions?query={}",
                encode_segment(&query)
            ),
            None,
        )?)
    }

    fn search_workspace_choices(
        context: &GraphqlContext,
        query: String,
        #[graphql(default = 0)] offset: i32,
    ) -> FieldResult<search_api::SearchScopeChoicePage> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/search/workspaces?query={}&offset={offset}",
                encode_segment(&query)
            ),
            None,
        )?)
    }

    fn global_search_json(
        context: &GraphqlContext,
        input: String,
        #[graphql(default = false)] audit_stamps: bool,
    ) -> FieldResult<String> {
        let response = context.call_text(Method::Post, "/navigation/search".into(), &input)?;
        if audit_stamps {
            return Ok(response);
        }
        // This operation sends its tables as JSON rather than selectable GraphQL fields.
        let mut page: Value = serde_json::from_str(&response).map_err(|_| internal())?;
        if let Some(tables) = page.get_mut("board_tables").and_then(Value::as_array_mut) {
            for cell in tables
                .iter_mut()
                .filter_map(|table| table.get_mut("cells")?.as_array_mut())
                .flatten()
            {
                let value = &mut cell["value"];
                if matches!(
                    value["kind"].as_str(),
                    Some("creation_log" | "last_updated")
                ) {
                    let stamp: GqlItemAuditStamp =
                        serde_json::from_value(value["value"].take()).map_err(|_| internal())?;
                    value["value"] = Value::String(stamp.legacy_text());
                }
            }
        }
        serde_json::to_string(&page).map_err(|_| internal())
    }

    fn search_home_json(context: &GraphqlContext) -> FieldResult<String> {
        context.call(Method::Get, "/navigation/search/home".into(), None)
    }

    fn search_suggestions_json(context: &GraphqlContext, query: String) -> FieldResult<String> {
        context.call(
            Method::Get,
            format!(
                "/navigation/search/suggestions?query={}",
                encode_segment(&query)
            ),
            None,
        )
    }

    fn search_workspace_choices_json(
        context: &GraphqlContext,
        query: String,
        offset: i32,
    ) -> FieldResult<String> {
        context.call(
            Method::Get,
            format!(
                "/navigation/search/workspaces?query={}&offset={offset}",
                encode_segment(&query)
            ),
            None,
        )
    }

    fn quick_search(
        context: &GraphqlContext,
        query: String,
        offset: i32,
    ) -> FieldResult<GqlQuickSearchPage> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/quick-search?query={}&offset={offset}",
                encode_segment(&query)
            ),
            None,
        )?)
    }

    /// The reader's saved notification preferences.
    fn notification_settings(context: &GraphqlContext) -> FieldResult<GqlNotificationSettings> {
        payload(context.call(
            Method::Get,
            "/navigation/notification-settings".into(),
            None,
        )?)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GraphQL field arguments mirror the wire contract and are supplied by name"
    )]
    fn board(
        context: &GraphqlContext,
        board_id: Uuid,
        #[graphql(default = true)] include_items: bool,
        #[graphql(default = false)] include_column_summaries: bool,
        search: Option<String>,
        filters: Option<GqlViewFilters>,
        view_id: Option<Uuid>,
        view_settings: Option<String>,
    ) -> FieldResult<GqlBoardSnapshot> {
        let search = main_table_search(search.as_deref())?;
        let filters = main_table_filters(filters)?;
        if include_items && (!search.is_empty() || filters != ViewFilters::default()) {
            return Err(bad_input());
        }
        context.read_board(
            board_id,
            include_items,
            include_column_summaries,
            search,
            &filters,
            view_id,
            view_settings,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GraphQL field arguments mirror the wire contract and are supplied by name"
    )]
    fn group_items(
        context: &GraphqlContext,
        board_id: Uuid,
        group_id: String,
        offset: i32,
        view_id: Option<Uuid>,
        view_settings: Option<String>,
        search: Option<String>,
        include_inactive_items: bool,
        mine: bool,
        include_children: bool,
    ) -> FieldResult<GroupItemPage> {
        if offset < 0 {
            return Err(bad_input());
        }
        let board = BoardId::new(board_id).ok_or_else(bad_input)?;
        let search = main_table_search(search.as_deref())?;
        context.read_items(board_id,|tx|{
            let input=table_query_input(tx,board,context.account.id,view_id,view_settings,"",&ViewFilters::default())?;
            let (page,total_count,view_issues)=boardcraft_board::views::parent_item_page(tx,board,context.account.id,&input,mine,include_inactive_items,search,Some(&group_id),i64::from(offset),100).map_err(table_error)?;
            let mut items=page.items.into_iter().map(|i|Ok(GqlWorkItem{id:i.id,board_id,name:i.title,group_id:i.group_id,revision:i32_revision(i.revision)?,
                parent_item_id:None,update_count:i.update_count as i32,..Default::default()})).collect::<FieldResult<Vec<_>>>()?;
            let has_more=offset.saturating_add(items.len() as i32)<total_count;
            if include_children && !items.is_empty(){
                let parents:Vec<_>=items.iter().map(|i|i.id).collect();
                let rows=tx.query("SELECT id,group_id,title,revision,parent_item_id,(SELECT count(*)::int FROM item_updates u WHERE u.board_id=$1 AND u.item_id=c.id AND u.parent_id IS NULL AND NOT u.deleted)
                    FROM (SELECT id,group_id,title,revision,parent_item_id,row_number() OVER (PARTITION BY parent_item_id ORDER BY position,created_at,id) n
                    FROM board_items WHERE board_id=$1 AND parent_item_id=ANY($2) AND ($3 OR state=0)) c WHERE n<=100 ORDER BY array_position($2,parent_item_id),n",
                    &[&board_id,&parents,&include_inactive_items]).map_err(|_|internal())?;
                for r in rows{
                    items.push(GqlWorkItem{id:r.get(0),board_id,group_id:r.get(1),name:r.get(2),revision:i32_revision(r.get(3))?,parent_item_id:r.get(4),update_count:r.get(5),..Default::default()});
                }
            }
            Ok(GroupItemPage{board_id,group_id,offset,items,has_more,total_count,view_issues})
        })
    }

    fn selected_items(
        context: &GraphqlContext,
        board_id: Uuid,
        ids: Vec<Uuid>,
    ) -> FieldResult<Vec<ItemSelectionSummary>> {
        if ids.is_empty()
            || ids.len() > 10_000
            || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len()
        {
            return Err(FieldError::new(
                "Choose 1–10,000 distinct selected items.",
                graphql_value!({"code":"VALIDATION","http":422}),
            ));
        }
        context.read_items(board_id,|tx|{
            tx.query("SELECT i.id,i.group_id,i.parent_item_id,i.title,i.revision FROM board_items i
                JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id AND g.active AND NOT g.deleted
                LEFT JOIN board_items p ON p.board_id=i.board_id AND p.id=i.parent_item_id
                WHERE i.board_id=$1 AND i.id=ANY($2) AND i.state=0 AND (i.parent_item_id IS NULL OR p.state=0)
                ORDER BY g.position,g.id,coalesce(p.position,i.position),coalesce(p.created_at,i.created_at),coalesce(p.id,i.id),
                i.parent_item_id IS NOT NULL,i.position,i.created_at,i.id",&[&board_id,&ids]).map_err(|_|internal())?
                .into_iter().map(|r|Ok(ItemSelectionSummary{id:r.get(0),board_id,group_id:r.get(1),parent_item_id:r.get(2),
                name:r.get(3),revision:i32_revision(r.get(4))?,state:GqlResourceState::Active})).collect()
        })
    }

    fn subitems(
        context: &GraphqlContext,
        board_id: Uuid,
        parent_item_id: Uuid,
        offset: i32,
        include_inactive: bool,
    ) -> FieldResult<SubitemPage> {
        if offset < 0 {
            return Err(bad_input());
        }
        context.read_items(board_id,|tx|{
            if tx.query_opt("SELECT FROM board_items WHERE board_id=$1 AND id=$2 AND parent_item_id IS NULL AND ($3 OR state=0)",
                &[&board_id,&parent_item_id,&include_inactive]).map_err(|_|internal())?.is_none(){return Err(status_error(404u16.into()))}
            let rows=tx.query("SELECT id,group_id,title,revision,(SELECT count(*)::int FROM item_updates u WHERE u.board_id=$1 AND u.item_id=i.id AND u.parent_id IS NULL AND NOT u.deleted)
                FROM board_items i WHERE board_id=$1 AND parent_item_id=$2 AND ($3 OR state=0) ORDER BY position,created_at,id LIMIT 101 OFFSET $4",
                &[&board_id,&parent_item_id,&include_inactive,&i64::from(offset)]).map_err(|_|internal())?;
            let has_more=rows.len()>100;
            let items=rows.into_iter().take(100).map(|r|Ok(GqlWorkItem{id:r.get(0),board_id,group_id:r.get(1),name:r.get(2),revision:i32_revision(r.get(3))?,
                update_count:r.get(4),parent_item_id:Some(parent_item_id),..Default::default()})).collect::<FieldResult<Vec<_>>>()?;
            Ok(SubitemPage{items,has_more})
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GraphQL field arguments mirror the wire contract and are supplied by name"
    )]
    fn main_table_window(
        context: &GraphqlContext,
        board_id: Uuid,
        #[graphql(default = false)] parents_only: bool,
        #[graphql(default = false)] mine: bool,
        #[graphql(default = false)] include_inactive_items: bool,
        offset: i32,
        limit: i32,
        search: Option<String>,
        filters: Option<GqlViewFilters>,
        item_id: Option<Uuid>,
        view_id: Option<Uuid>,
        view_settings: Option<String>,
    ) -> FieldResult<GqlMainTableWindow> {
        if context.mode == Mode::Scoped {
            return Err(status_error(ApiError::Status(404)));
        }
        let board = BoardId::new(board_id).ok_or_else(|| status_error(ApiError::Status(404)))?;
        if !(0..=MainTableRead::MAX_WINDOWED_ROWS as i32).contains(&offset)
            || !(1..=TableWindow::MAX_ROWS as i32).contains(&limit)
            || item_id.is_some_and(|item| item.is_nil() || offset != 0 || limit != 1)
        {
            return Err(bad_input());
        }
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db
            .build_transaction()
            .isolation_level(postgres::IsolationLevel::RepeatableRead)
            .start()
            .map_err(|_| internal())?;
        access::authorize(
            &mut tx,
            &context.account,
            board,
            access::Operation::SelectedRead,
        )
        .map_err(|status| status_error(ApiError::from(status)))?;
        let search = main_table_search(search.as_deref())?;
        let filters = main_table_filters(filters)?;
        let input = table_query_input(
            &mut tx,
            board,
            context.account.id,
            view_id,
            view_settings,
            if parents_only { "" } else { search },
            &filters,
        )?;
        let (accepted_table, page, total_matches, view_issues) = if parents_only {
            if item_id.is_some() || limit > 100 {
                return Err(bad_input());
            }
            let (page, count, issues) = boardcraft_board::views::parent_item_page(
                &mut tx,
                board,
                context.account.id,
                &input,
                mine,
                include_inactive_items,
                search,
                None,
                i64::from(offset),
                i64::from(limit),
            )
            .map_err(table_error)?;
            (None, page, Some(count), issues)
        } else {
            if mine || include_inactive_items {
                return Err(bad_input());
            }
            let table = context
                .hub
                .table_reads
                .lock()
                .map_err(|_| internal())?
                .read(&mut tx, board, context.account.id, &input)
                .map_err(table_error)?;
            let page = table
                .window(i64::from(offset), i64::from(limit), item_id)
                .map_err(table_error)?;
            (Some(table), page, None, Vec::new())
        };
        let board_revision = page.board_revision;
        let view_revision = page.view_revision;
        let offset = page.offset;
        let items = page.items;
        let search_revision = Some(page.search_revision);
        let ids: Vec<_> = items.iter().map(|item| item.id).collect();
        let hidden_column_ids = accepted_table
            .as_ref()
            .map_or(&[][..], |t| t.hidden_column_ids());
        let projection = if include_inactive_items {
            store::read_inactive_column_window(&mut tx, board, &ids)
        } else {
            store::read_visible_column_window(&mut tx, board, &ids, hidden_column_ids)
        }
        .map_err(|error| status_error(column_cells::error(error)))?;
        // The compatibility Status table names the first active Status column,
        // ordered exactly like the store's status reader. Hiding it must not
        // hydrate its values or silently switch the compatibility identity.
        let status_visible = projection
            .columns
            .iter()
            .filter(|column| column.kind == store::ColumnKind::Status)
            .min_by_key(|column| (column.position, column.id))
            .is_some_and(|column| !hidden_column_ids.contains(&column.id.to_string()));
        let columns = column_cells::project_table(
            &mut tx,
            board,
            context.account.id,
            context.account.role == boardcraft_account::Role::Owner,
            projection,
            false,
        )
        .map_err(status_error)?;
        let status = if status_visible {
            match status_store::read_status_window(&mut tx, board, &ids) {
                Ok(status) => Some(columns::project_status(status)),
                Err(status_store::Error::Missing) => None,
                Err(error) => return Err(status_error(ApiError::from(columns::status(error)))),
            }
        } else {
            None
        };
        tx.commit().map_err(|_| internal())?;
        if let Some(accepted_table) = accepted_table {
            context
                .hub
                .table_reads
                .lock()
                .map_err(|_| internal())?
                .accept(accepted_table);
        }
        let items = items
            .into_iter()
            .map(|item| {
                Ok(GqlSavedItem {
                    id: item.id,
                    title: item.title,
                    revision: i32_revision(item.revision)?,
                    group_id: Some(item.group_id),
                    parent_item_id: item.parent_item_id,
                    update_count: i32::try_from(item.update_count).map_err(|_| internal())?,
                })
            })
            .collect::<FieldResult<_>>()?;
        Ok(GqlMainTableWindow {
            total_matches,
            view_issues,
            offset: i32::try_from(offset).map_err(|_| internal())?,
            board_revision: i32_revision(board_revision)?,
            view_revision: i32_revision(view_revision)?,
            search_revision,
            items,
            columns: serde_json::from_value(serde_json::to_value(columns).map_err(|_| internal())?)
                .map_err(|_| internal())?,
            status: serde_json::from_value(serde_json::to_value(status).map_err(|_| internal())?)
                .map_err(|_| internal())?,
        })
    }

    fn group_selection(
        context: &GraphqlContext,
        board_id: Uuid,
        group_id: String,
        search: Option<String>,
        view_id: Option<Uuid>,
        view_settings: Option<String>,
    ) -> FieldResult<GqlGroupSelection> {
        if context.mode == Mode::Scoped {
            return Err(status_error(ApiError::Status(404)));
        }
        let board = BoardId::new(board_id).ok_or_else(|| status_error(ApiError::Status(404)))?;
        let search = main_table_search(search.as_deref())?;
        if group_id.trim().is_empty() {
            return Err(bad_input());
        }
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db
            .build_transaction()
            .isolation_level(postgres::IsolationLevel::RepeatableRead)
            .start()
            .map_err(|_| internal())?;
        access::authorize(
            &mut tx,
            &context.account,
            board,
            access::Operation::SelectedRead,
        )
        .map_err(|status| status_error(ApiError::from(status)))?;
        let input = table_query_input(
            &mut tx,
            board,
            context.account.id,
            view_id,
            view_settings,
            search,
            &ViewFilters::default(),
        )?;
        let selected = boardcraft_board::views::table_group_selection(
            &mut tx,
            board,
            context.account.id,
            &input,
            &group_id,
        )
        .map_err(table_error)?;
        let board_revision = selected.board_revision;
        let view_revision = selected.view_revision;
        let items = selected.items;
        let search_revision = Some(selected.search_revision);
        tx.commit().map_err(|_| internal())?;
        let items = items
            .into_iter()
            .map(|item| {
                Ok(GqlSavedItem {
                    id: item.id,
                    title: item.title,
                    revision: i32_revision(item.revision)?,
                    group_id: Some(item.group_id),
                    parent_item_id: item.parent_item_id,
                    update_count: i32::try_from(item.update_count).map_err(|_| internal())?,
                })
            })
            .collect::<FieldResult<_>>()?;
        Ok(GqlGroupSelection {
            group_id,
            board_revision: i32_revision(board_revision)?,
            view_revision: i32_revision(view_revision)?,
            search_revision,
            items,
        })
    }

    fn range_selection(
        context: &GraphqlContext,
        board_id: Uuid,
        anchor_id: Uuid,
        target_id: Uuid,
        search: Option<String>,
        view_id: Option<Uuid>,
        view_settings: Option<String>,
    ) -> FieldResult<GqlRangeSelection> {
        if context.mode == Mode::Scoped {
            return Err(status_error(ApiError::Status(404)));
        }
        let board = BoardId::new(board_id).ok_or_else(|| status_error(ApiError::Status(404)))?;
        let anchor = ItemId::new(anchor_id).ok_or_else(bad_input)?;
        let target = ItemId::new(target_id).ok_or_else(bad_input)?;
        let search = main_table_search(search.as_deref())?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db
            .build_transaction()
            .isolation_level(postgres::IsolationLevel::RepeatableRead)
            .start()
            .map_err(|_| internal())?;
        access::authorize(
            &mut tx,
            &context.account,
            board,
            access::Operation::SelectedRead,
        )
        .map_err(|status| status_error(ApiError::from(status)))?;
        let input = table_query_input(
            &mut tx,
            board,
            context.account.id,
            view_id,
            view_settings,
            search,
            &ViewFilters::default(),
        )?;
        let range = boardcraft_board::views::table_range_selection(
            &mut tx,
            board,
            context.account.id,
            &input,
            anchor.as_uuid(),
            target.as_uuid(),
        )
        .map_err(table_error)?;
        let search_revision = Some(range.selection.search_revision);
        tx.commit().map_err(|_| internal())?;
        let items = range
            .selection
            .items
            .into_iter()
            .map(|item| {
                Ok(GqlSavedItem {
                    id: item.id,
                    title: item.title,
                    revision: i32_revision(item.revision)?,
                    group_id: Some(item.group_id),
                    parent_item_id: item.parent_item_id,
                    update_count: i32::try_from(item.update_count).map_err(|_| internal())?,
                })
            })
            .collect::<FieldResult<_>>()?;
        Ok(GqlRangeSelection {
            anchor_id,
            target_id,
            board_revision: i32_revision(range.selection.board_revision)?,
            view_revision: i32_revision(range.selection.view_revision)?,
            search_revision,
            items,
            groups: range
                .groups
                .into_iter()
                .map(|(group_id, item_ids)| GqlRangeSelectionGroup { group_id, item_ids })
                .collect(),
        })
    }

    /// One accepted row, refreshed after a realtime event.
    fn main_table_item(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
    ) -> FieldResult<GqlSavedItem> {
        let item = payload(context.call(
            Method::Get,
            format!("/navigation/events/items/{board_id}/{item_id}"),
            None,
        )?)?;
        if let Ok(mut metadata) = context.metadata.lock() {
            *metadata = Some(ReadMetadata {
                can_edit: !context.account.role.is_read_only(),
                owner: context.account.role == boardcraft_account::Role::Owner,
                revision: None,
            });
        }
        Ok(item)
    }

    fn view_catalog(context: &GraphqlContext, board_id: Uuid) -> FieldResult<GqlViewCatalog> {
        payload(context.call(
            Method::Get,
            format!("/navigation/boards/{board_id}/views/catalogue"),
            None,
        )?)
    }

    fn map_report(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<GqlMapReport> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/map"),
            &input,
        )?)
    }

    fn chart_report(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<GqlChartReport> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/charts"),
            &input,
        )?)
    }

    fn visual_report(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<GqlVisualReport> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/visual"),
            &input,
        )?)
    }

    fn item_conversation(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        offset: i32,
    ) -> FieldResult<GqlConversationPage> {
        payload(context.call(
            Method::Get,
            format!("/navigation/conversations/{board_id}/{item_id}?offset={offset}"),
            None,
        )?)
    }

    fn scheduled_posts(
        context: &GraphqlContext,
        item_id: Uuid,
        #[graphql(default = 0)] offset: i32,
    ) -> FieldResult<GqlScheduledPostPage> {
        if offset < 0 {
            return Err(bad_input());
        }
        let board = scheduled_item_board(context, item_id)?;
        payload(context.call(
            Method::Get,
            format!("/navigation/conversations/{board}/{item_id}/scheduled?offset={offset}"),
            None,
        )?)
    }

    fn conversation_replies(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        root_id: Uuid,
        offset: i32,
    ) -> FieldResult<GqlConversationReplies> {
        if offset < 0 {
            return Err(bad_input());
        }
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/conversations/{board_id}/{item_id}/replies?root_id={root_id}&offset={offset}"
            ),
            None,
        )?)
    }

    fn linked_update(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        post_id: Uuid,
    ) -> FieldResult<GqlLinkedUpdate> {
        payload(context.call(
            Method::Get,
            format!("/navigation/conversations/{board_id}/{item_id}/linked?post_id={post_id}"),
            None,
        )?)
    }

    fn item_files(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        offset: i32,
    ) -> FieldResult<GqlFilePage> {
        payload(context.call(
            Method::Get,
            format!("/navigation/item-files/{board_id}/{item_id}?offset={offset}"),
            None,
        )?)
    }

    fn view_facets(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlViewFacets> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/view-facets"),
            &input,
        )?)
    }

    fn view_principals(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<Vec<GqlViewPrincipal>> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/view-principals"),
            &input,
        )?)
    }

    fn columns(
        context: &GraphqlContext,
        board_id: Uuid,
        #[graphql(default = true)] include_cells: bool,
        #[graphql(default = false)] include_retained: bool,
    ) -> FieldResult<GqlColumnTable> {
        let path = if include_cells {
            format!("/navigation/columns/{board_id}")
        } else if include_retained {
            format!("/navigation/columns/{board_id}/structure/selection")
        } else {
            format!("/navigation/columns/{board_id}/structure")
        };
        payload(context.call(Method::Get, path, None)?)
    }

    fn status_table(context: &GraphqlContext, board_id: Uuid) -> FieldResult<GqlStatusTable> {
        payload(context.call(Method::Get, format!("/navigation/status/{board_id}"), None)?)
    }

    fn status_labels(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
    ) -> FieldResult<GqlStatusLabels> {
        payload(context.call(
            Method::Get,
            format!("/navigation/status/{board_id}/{column_id}/labels"),
            None,
        )?)
    }

    fn account_status_defaults(context: &GraphqlContext) -> FieldResult<GqlStatusDefaults> {
        payload(context.call(Method::Get, "/navigation/status-defaults".to_owned(), None)?)
    }

    fn board_tag_suggestions(
        context: &GraphqlContext,
        board_id: Uuid,
        search: Option<String>,
    ) -> FieldResult<Vec<String>> {
        let query = boardcraft_client::encode_query(search.as_deref().unwrap_or(""));
        payload(context.call(
            Method::Get,
            format!("/navigation/tags/{board_id}?q={query}"),
            None,
        )?)
    }

    fn users(
        context: &GraphqlContext,
        search: Option<String>,
    ) -> FieldResult<Vec<GqlDirectoryUser>> {
        let path = match search.as_deref().filter(|search| !search.is_empty()) {
            Some(search) => format!(
                "/navigation/users?q={}",
                boardcraft_client::encode_query(search)
            ),
            None => "/navigation/users".into(),
        };
        payload(context.call(Method::Get, path, None)?)
    }

    fn board_file_column(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        offset: Option<i32>,
    ) -> FieldResult<GqlFilePage> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/files/{board_id}/{column_id}/{item_id}?offset={}",
                offset.unwrap_or(0)
            ),
            None,
        )?)
    }

    fn automation_catalog(
        context: &GraphqlContext,
        board_id: Uuid,
    ) -> FieldResult<GqlAutomationCatalog> {
        payload(context.call(
            Method::Get,
            format!("/navigation/boards/{board_id}/automation/catalog"),
            None,
        )?)
    }

    fn automation_rules(
        context: &GraphqlContext,
        board_id: Uuid,
        archived: Option<bool>,
        offset: Option<i32>,
    ) -> FieldResult<Vec<GqlAutomationRule>> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/boards/{board_id}/automation/rules?archived={}&offset={}",
                archived.unwrap_or(false),
                offset.unwrap_or(0)
            ),
            None,
        )?)
    }

    fn automation_history(
        context: &GraphqlContext,
        board_id: Uuid,
        rule_id: Option<String>,
        offset: Option<i32>,
    ) -> FieldResult<GqlAutomationHistory> {
        let history_body = serde_json::json!({
            "rule_id": rule_id,
            "offset": offset.unwrap_or(0),
        });
        payload(context.call(
            Method::Post,
            format!("/navigation/boards/{board_id}/automation/history"),
            Some(&history_body),
        )?)
    }

    fn current_user(context: &GraphqlContext) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, None)
    }
    fn current_notification_user(context: &GraphqlContext) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, None)
    }
    fn notification_deliveries(
        context: &GraphqlContext,
        state: Option<notices::NotificationDeliveryState>,
        item_id: Option<Uuid>,
        #[graphql(default = false)] failed_only: bool,
        #[graphql(default = 0)] offset: i32,
    ) -> FieldResult<notices::NotificationDeliveryPage> {
        notices::read(context, state, item_id, failed_only, offset, None)
    }
    fn notification_email_settings(
        context: &GraphqlContext,
    ) -> FieldResult<notices::NotificationEmailSettings> {
        if context.mode == Mode::Scoped {
            return Err(status_error(403u16.into()));
        }
        Ok(notices::email_settings())
    }
    fn notification_inbox(
        context: &GraphqlContext,
        unread_only: Option<bool>,
        before: Option<Uuid>,
    ) -> FieldResult<GqlNotificationInbox> {
        let mut params = Vec::new();
        if unread_only.unwrap_or(false) {
            params.push("unread=1".to_string());
        }
        if let Some(id) = before {
            params.push(format!("before={id}"));
        }
        let suffix = if params.is_empty() {
            String::new()
        } else {
            format!("?{}", params.join("&"))
        };
        payload(context.call(
            Method::Get,
            format!("/navigation/notifications{suffix}"),
            None,
        )?)
    }

    fn captured_item_activity(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        offset: i32,
        search: String,
    ) -> FieldResult<GqlCapturedActivityPage> {
        if offset < 0 {
            return Err(FieldError::new(
                "Choose a valid activity page.",
                graphql_value!({"code":"VALIDATION"}),
            ));
        }
        payload(context.call(
            Method::Get,
            boardcraft_client::captured_activity_path(board_id, item_id, offset as u32, &search),
            None,
        )?)
    }

    fn item_activity(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        offset: Option<i32>,
        search: Option<String>,
    ) -> FieldResult<activity_api::ItemActivityPage> {
        activity_api::item(context, board_id, item_id, offset, search)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GraphQL field arguments mirror the wire contract and are supplied by name"
    )]
    fn board_activity(
        context: &GraphqlContext,
        offset: Option<i32>,
        board_id: Option<Uuid>,
        chat_id: Option<Uuid>,
        turn_id: Option<Uuid>,
        actor_id: Option<String>,
        since: Option<notices::DateTime>,
        column_name: Option<String>,
        group_id: Option<String>,
        ai_only: Option<bool>,
        search: Option<String>,
    ) -> FieldResult<activity_api::BoardActivityPage> {
        activity_api::activity(
            context,
            activity_api::Filters {
                board: board_id,
                chat: chat_id,
                turn: turn_id,
                actor: actor_id,
                since,
                column: column_name,
                group: group_id,
                ai: ai_only,
                search,
            },
            offset,
            false,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GraphQL field arguments mirror the wire contract and are supplied by name"
    )]
    fn export_board_activity(
        context: &GraphqlContext,
        board_id: Option<Uuid>,
        chat_id: Option<Uuid>,
        turn_id: Option<Uuid>,
        actor_id: Option<String>,
        since: Option<notices::DateTime>,
        column_name: Option<String>,
        group_id: Option<String>,
        ai_only: Option<bool>,
        search: Option<String>,
    ) -> FieldResult<activity_api::GlobalSearchExportFile> {
        activity_api::export(
            context,
            activity_api::Filters {
                board: board_id,
                chat: chat_id,
                turn: turn_id,
                actor: actor_id,
                since,
                column: column_name,
                group: group_id,
                ai: ai_only,
                search,
            },
        )
    }

    fn board_last_viewed(
        context: &GraphqlContext,
        board_id: Uuid,
        offset: Option<i32>,
    ) -> FieldResult<activity_api::BoardViewerPage> {
        activity_api::viewers(context, board_id, offset)
    }

    fn board_activity_updates(
        context: &GraphqlContext,
        board_id: Uuid,
        offset: Option<i32>,
    ) -> FieldResult<activity_api::BoardActivityUpdatePage> {
        activity_api::updates(context, board_id, offset)
    }

    fn item_revision_entries(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
    ) -> FieldResult<Vec<GqlActivityEntry>> {
        payload(context.call(
            Method::Get,
            format!("/navigation/activity/{board_id}/{item_id}"),
            None,
        )?)
    }

    fn board_log(
        context: &GraphqlContext,
        board_id: Uuid,
        filters: String,
        export: bool,
    ) -> FieldResult<String> {
        context.call(
            Method::Get,
            format!(
                "/navigation/board-log/{board_id}?filters={}&export={export}",
                encode_segment(&filters)
            ),
            None,
        )
    }

    fn board_revision_entries(
        context: &GraphqlContext,
        board_id: Uuid,
        offset: Option<i32>,
        limit: Option<i32>,
    ) -> FieldResult<Vec<GqlActivityEntry>> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/activity/{board_id}?offset={}&limit={}",
                offset.unwrap_or(0).max(0),
                limit.unwrap_or(200).clamp(1, 500),
            ),
            None,
        )?)
    }

    fn connection_preview(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
    ) -> FieldResult<GqlConnectionPreview> {
        payload(context.call(
            Method::Get,
            format!("/navigation/connections/{board_id}/preview/{item_id}"),
            None,
        )?)
    }

    fn connection_boards(
        context: &GraphqlContext,
        board_id: Uuid,
        search: Option<String>,
        offset: Option<i32>,
    ) -> FieldResult<GqlConnectionBoardPage> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/connections/{board_id}/boards?search={}&offset={}",
                boardcraft_client::encode_query(search.as_deref().unwrap_or("")),
                offset.unwrap_or(0)
            ),
            None,
        )?)
    }

    fn mirror_choices(
        context: &GraphqlContext,
        board_id: Uuid,
        connection_column_id: Uuid,
    ) -> FieldResult<Vec<GqlMirrorBoardChoice>> {
        payload(context.call(
            Method::Get,
            format!("/navigation/columns/{board_id}/{connection_column_id}/mirror-choices"),
            None,
        )?)
    }

    fn time_tracking_history(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        column_id: Uuid,
        offset: Option<i32>,
    ) -> FieldResult<GqlTrackedHistory> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/columns/{board_id}/{column_id}/{item_id}/time-sessions?offset={}",
                offset.unwrap_or(0)
            ),
            None,
        )?)
    }

    fn extraction_availability(context: &GraphqlContext) -> FieldResult<GqlExtractionAvailability> {
        payload(context.call(
            Method::Get,
            "/navigation/columns/extraction-availability".into(),
            None,
        )?)
    }

    fn csv_import(
        context: &GraphqlContext,
        board_id: Option<Uuid>,
        id: Uuid,
        #[graphql(default = 1)] header_row: i32,
        sheet: Option<String>,
    ) -> FieldResult<GqlItemImportRecord> {
        let Some(board_id) = board_id else {
            return context.import_receipt(id);
        };
        let header_row = u32::try_from(header_row).map_err(|_| bad_input())?;
        context.item_import(board_id, |tx, board, actor| {
            store::item_import::read_sheet(tx, board, actor, id, header_row, sheet.as_deref())
                .map_err(item_import::import_error)
        })
    }

    fn monday_account_file(
        context: &GraphqlContext,
        run_id: String,
        path: String,
    ) -> FieldResult<String> {
        use base64::Engine;
        context.import_owner()?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let digest = item_import::completed_digest(&mut db, context.account.id, &run_id)
            .map_err(status_error)?;
        drop(db);
        let bytes = store::monday::account::AccountArchive::download(
            &item_import::archive_path(&digest),
            &path,
        )
        .map_err(|e| status_error(item_import::import_error(e)))?;
        Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    fn monday_account_details(
        context: &GraphqlContext,
        run_id: String,
        team: bool,
        search: String,
        offset: i32,
    ) -> FieldResult<item_import::MondayAccountDetails> {
        context.import_owner()?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        item_import::account_details(&mut db, context.account.id, &run_id, team, &search, offset)
            .map_err(status_error)
    }

    fn monday_account_catalog(
        context: &GraphqlContext,
    ) -> FieldResult<item_import::MondayAccountCatalog> {
        context.import_owner()?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        item_import::account_catalog(&mut db, context.account.id).map_err(status_error)
    }

    fn csv_imports(
        context: &GraphqlContext,
        board_id: Option<Uuid>,
    ) -> FieldResult<Vec<GqlItemImportRecord>> {
        let Some(board_id) = board_id else {
            context.import_owner()?;
            let mut db = context.db.lock().map_err(|_| internal())?;
            return item_import::import_records(&mut db, context.account.id, None)
                .map_err(|s| status_error(s.into()));
        };
        context.item_import(board_id, |tx, board, actor| {
            store::item_import::recent(tx, board, actor).map_err(item_import::import_error)
        })
    }

    fn imported_relationship_summary(
        context: &GraphqlContext,
        board_id: Uuid,
    ) -> FieldResult<relationships::ImportedRelationshipSummary> {
        context.read_items(board_id, |tx| relationships::summary(tx, board_id))
    }
    fn imported_item_relationships(
        context: &GraphqlContext,
        item_id: Uuid,
        #[graphql(default = 0)] offset: i32,
        #[graphql(default = 50)] limit: i32,
    ) -> FieldResult<relationships::ImportedRelationshipPage> {
        relationships::page(context, item_id, offset, limit)
    }

    fn workspace_chats(
        context: &GraphqlContext,
        #[graphql(default = 0)] skip: i32,
        #[graphql(default = 50)] take: i32,
        search: Option<String>,
    ) -> FieldResult<ChatPage> {
        context.with_chat(false, |tx, account| {
            let mut channels = chat_channels(
                tx,
                account,
                None,
                skip,
                take,
                search.as_deref().unwrap_or(""),
            )?;
            let has_more = channels.len() > take as usize;
            channels.truncate(take as usize);
            Ok(ChatPage {
                channels,
                has_more,
                next_skip: has_more.then_some(skip + take),
            })
        })
    }
    fn workspace_chat(
        context: &GraphqlContext,
        workspace_id: Uuid,
        before_sequence: Option<i32>,
        #[graphql(default = 50)] take: i32,
    ) -> FieldResult<Option<ChatDetail>> {
        if !(1..=100).contains(&take) || before_sequence.is_some_and(|s| s <= 0) {
            return Err(bad_input());
        }
        context.with_chat(false,|tx,account|{
            let Some(channel)=chat_channels(tx,account,Some(workspace_id),0,1,"")?.pop() else {return Ok(None)};
            let sql=format!("SELECT {CHAT_FIELDS} FROM workspace_chat_messages WHERE workspace_id=$1 AND ($2::int IS NULL OR sequence<$2) ORDER BY sequence DESC LIMIT $3");
            let mut messages:Vec<_>=tx.query(&sql,&[&workspace_id,&before_sequence,&i64::from(take+1)]).map_err(|_|internal())?.into_iter().map(|row|chat_message(row,account)).collect();
            let has_more=messages.len()>take as usize;
            messages.truncate(take as usize);
            messages.reverse();
            Ok(Some(ChatDetail{channel,next_before_sequence:has_more.then(||messages[0].sequence),messages,has_more}))
        })
    }
    fn pal_chat(context: &GraphqlContext, chat_id: Uuid) -> FieldResult<GqlPalChat> {
        let mut db = context.db.lock().map_err(|_| internal())?;
        let chat = pal::read_chat(&mut *db, context.account.id, chat_id).map_err(pal_error)?;
        Ok(GqlPalChat::from(chat))
    }

    fn pal_turn(context: &GraphqlContext, turn_id: Uuid) -> FieldResult<GqlPalTurn> {
        let mut db = context.db.lock().map_err(|_| internal())?;
        let turn = pal::read_turn(&mut *db, context.account.id, turn_id).map_err(pal_error)?;
        Ok(GqlPalTurn::from(turn))
    }

    fn connection_items(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        target_board_id: Uuid,
        search: Option<String>,
        offset: Option<i32>,
    ) -> FieldResult<GqlConnectionItemPage> {
        payload(context.call(
            Method::Get,
            format!(
                "/navigation/connections/{board_id}/{column_id}/items?target_board={target_board_id}&search={}&offset={}",
                boardcraft_client::encode_query(search.as_deref().unwrap_or("")),
                offset.unwrap_or(0)
            ),
            None,
        )?)
    }

    fn connection_cell(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
    ) -> FieldResult<GqlConnectionCell> {
        payload(context.call(
            Method::Get,
            format!("/navigation/connections/{board_id}/{column_id}/{item_id}"),
            None,
        )?)
    }

    /// Archived and deleted items, optionally continuing the archived-groups page.
    fn board_lifecycle_items(
        context: &GraphqlContext,
        board_id: Uuid,
        state: String,
        group_revision: Option<i32>,
        group_offset: Option<i32>,
        item_offset: Option<i32>,
        search: Option<String>,
    ) -> FieldResult<GqlArchiveRead> {
        let kind = if state.eq_ignore_ascii_case("deleted") || state.eq_ignore_ascii_case("TRASH") {
            "trash"
        } else {
            "archive"
        };
        if item_offset.is_some() || search.is_some() {
            return read_recovery_dialog(
                context,
                board_id,
                &state,
                item_offset.unwrap_or_default(),
                search.as_deref().unwrap_or_default(),
                group_revision,
                group_offset,
            );
        }
        let mut tail = format!("/{kind}");
        if kind == "archive"
            && let (Some(revision), Some(offset)) = (group_revision, group_offset)
        {
            tail.push_str(&format!("/groups/{revision}/{offset}"));
        }
        payload(context.call(Method::Get, context.table_path(board_id, &tail), None)?)
    }
}

fn read_recovery_dialog(
    context: &GraphqlContext,
    requested: Uuid,
    state: &str,
    item_offset: i32,
    search: &str,
    group_revision: Option<i32>,
    group_offset: Option<i32>,
) -> FieldResult<GqlArchiveRead> {
    if context.mode == Mode::Scoped {
        return Err(status_error(ApiError::Status(404)));
    }
    let board = BoardId::new(requested).ok_or_else(|| status_error(ApiError::Status(404)))?;
    let mut db = context.db.lock().map_err(|_| internal())?;
    let mut tx = db
        .build_transaction()
        .isolation_level(postgres::IsolationLevel::RepeatableRead)
        .start()
        .map_err(|_| internal())?;
    access::authorize(
        &mut tx,
        &context.account,
        board,
        access::Operation::SelectedRead,
    )
    .map_err(|status| status_error(ApiError::from(status)))?;

    let trash = if state.eq_ignore_ascii_case("ARCHIVED") || state.eq_ignore_ascii_case("ARCHIVE") {
        false
    } else if state.eq_ignore_ascii_case("DELETED") || state.eq_ignore_ascii_case("TRASH") {
        true
    } else {
        return Err(bad_input());
    };
    let cursor = match (group_revision, group_offset) {
        (None, None) => None,
        (Some(revision), Some(offset)) => Some((i64::from(revision), i64::from(offset))),
        _ => return Err(bad_input()),
    };
    let recovery_error = |error| {
        status_error(ApiError::from(crate::order_error(
            error,
            requested,
            "read_recovery_dialog",
        )))
    };
    let groups = store::recovery_groups(&mut tx, board, cursor).map_err(recovery_error)?;
    let page = store::search_recovery_items(&mut tx, board, trash, item_offset, search)
        .map_err(recovery_error)?;
    let columns = store::recovery_columns(&mut tx, board).map_err(recovery_error)?;
    tx.commit().map_err(|_| internal())?;

    let can_manage = context.account.role == boardcraft_account::Role::Owner;
    let effective_state = if trash { 2 } else { 1 };
    let has_more = page.total > i64::from(item_offset) + page.items.len() as i64;
    let items = page.items.into_iter().map(|item| {
        let restore_block_reason = if !can_manage {
            Some("Only the development Owner can restore items.")
        } else if !item.group_active {
            Some("Restore this item's group first.")
        } else if !item.parent_active {
            Some("Restore this item's parent first.")
        } else if item.state != effective_state {
            Some("This item inherits its inactive ancestor's visibility. Restore the ancestor first.")
        } else {
            None
        };
        Ok(GqlArchivedItem { id: item.id, title: item.title, group_name: item.group_name,
            revision: i32_revision(item.revision)?, state: item.state, effective_state,
            restorable: restore_block_reason.is_none(), group_active: item.group_active,
            parent_name: item.parent_name, restore_block_reason: restore_block_reason.map(str::to_owned),
            source_id: item.source_id,
        })
    }).collect::<FieldResult<_>>()?;
    let groups_out = groups
        .groups
        .into_iter()
        .map(|group| {
            Ok(GqlArchivedGroup {
                id: group.id,
                name: group.name,
                revision: i32_revision(group.revision)?,
                deleted: group.deleted,
            })
        })
        .collect::<FieldResult<_>>()?;
    Ok(GqlArchiveRead {
        board_revision: i32_revision(page.revision)?,
        can_manage,
        total: i32::try_from(page.total).map_err(|_| internal())?,
        has_more,
        items,
        groups: groups_out,
        next_group_offset: groups.next_offset.map(i32_revision).transpose()?,
        item_offset,
        columns: columns
            .into_iter()
            .map(|column| GqlRecoveryColumn {
                id: column.id,
                title: column.title,
                kind: column.kind,
                state: column.state,
            })
            .collect(),
    })
}

#[derive(juniper::GraphQLInputObject)]
struct SaveBoardInput {
    id: Uuid,
    workspace_id: Uuid,
    expected_revision: i32,
    name: String,
    position: Option<i32>,
}

#[derive(juniper::GraphQLInputObject)]
struct SaveWorkspaceInput {
    id: Uuid,
    expected_revision: i32,
    name: String,
    position: Option<i32>,
}

fn change_workspace(
    context: &GraphqlContext,
    id: Uuid,
    change: boardcraft_client::teams::WorkspaceChange,
) -> FieldResult<GqlWorkspaceRecord> {
    use boardcraft_client::teams::{DirectoryAction, DirectoryPage, DirectoryRequest};
    let request = DirectoryRequest {
        query: Default::default(),
        action: Some(DirectoryAction::WorkspaceAccess { id, change }),
    };
    let page: DirectoryPage = payload(context.call(
        Method::Post,
        "/navigation/directory".into(),
        Some(&serde_json::to_value(request).map_err(|_| internal())?),
    )?)?;
    if let Some(error) = page.error {
        return Err(FieldError::new(
            error,
            graphql_value!({"code":"WORKSPACE_CHANGE"}),
        ));
    }
    let saved = page.workspaces.first().ok_or_else(internal)?;
    let mut db = context.db.lock().map_err(|_| internal())?;
    let row = db.query_one(
        "SELECT position,creator_id,ARRAY(SELECT account_id::text FROM workspace_members WHERE workspace_id=$1 ORDER BY account_id) FROM workspaces WHERE id=$1",
        &[&id],
    ).map_err(|_|internal())?;
    Ok(GqlWorkspaceRecord {
        id,
        name: saved.name.clone(),
        position: row.get(0),
        revision: saved.revision,
        state: if saved.active {
            GqlResourceState::Active
        } else if saved.archived {
            GqlResourceState::Archived
        } else {
            GqlResourceState::Deleted
        },
        is_closed: !saved.open,
        created_by: row.get::<_, Uuid>(1).to_string(),
        member_ids: row.get(2),
        folders: vec![],
    })
}

struct Mutation;

#[graphql_object(context = GraphqlContext)]
impl Mutation {
    fn undo_board_log(context: &GraphqlContext, board_id: Uuid, id: Uuid) -> FieldResult<bool> {
        let board = BoardId::new(board_id).ok_or_else(bad_input)?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        access::authorize(
            &mut tx,
            &context.account,
            board,
            access::Operation::SelectedWrite,
        )
        .map_err(|s| status_error(ApiError::from(s)))?;
        let row=tx.query_opt("SELECT a.item_id,a.revision,a.before_value,a.after_value,r.undone_by,u.username,t.state,r.tool_receipt_id
            FROM pal_activity_receipts r JOIN item_activity a ON a.id=r.activity_id
            JOIN pal_turns t ON t.id=r.turn_id AND t.owner_id=r.owner_id
            JOIN pal_chats c ON c.id=t.chat_id AND c.owner_id=r.owner_id
            JOIN accounts u ON u.id=r.owner_id
            WHERE r.activity_id=$1 AND r.owner_id=$2 AND a.board_id=$3 AND a.field='name' AND a.column_id IS NULL FOR UPDATE OF r FOR SHARE OF t",
            &[&id,&context.account.id,&board_id]).map_err(|_|internal())?.ok_or_else(||status_error(ApiError::Status(404)))?;
        if row.get::<_, Option<Uuid>>(4).is_some() {
            return Ok(true);
        }
        tx.query_one("SELECT id FROM boards WHERE id=$1 FOR UPDATE", &[&board_id])
            .map_err(|_| internal())?;
        let tool: Uuid = row.get(7);
        if matches!(row.get::<_,&str>(6),"queued"|"running") ||
            tx.query_one("SELECT EXISTS(SELECT 1 FROM automations WHERE board_id=$1 AND enabled AND NOT archived)
                OR EXISTS(SELECT 1 FROM pal_activity_receipts WHERE tool_receipt_id=$2 AND activity_id<>$3)",&[&board_id,&tool,&id])
                .map_err(|_|internal())?.get::<_,bool>(0) {return Err(status_error(ApiError::Status(409)))}
        let item = ItemId::new(row.get(0)).ok_or_else(bad_input)?;
        let revision: i64 = row.get(1);
        let before: String = row.get(2);
        let after: String = row.get(3);
        let (saved, changed, current) = history::rename_item(
            &mut tx,
            board,
            item,
            revision,
            &before,
            context.account.id,
            &row.get::<_, String>(5),
        )
        .map_err(|e| match e {
            store::SaveError::Database(_) => internal(),
            _ => status_error(ApiError::Status(409)),
        })?;
        if !changed || current != after {
            return Err(status_error(ApiError::Status(409)));
        }
        automation::apply(
            &mut tx,
            board,
            item,
            automation::Event::renamed(context.account.id, &current, &saved.title),
        )
        .map_err(|_| internal())?;
        tx.execute("UPDATE pal_activity_receipts SET undone_by=(SELECT id FROM item_activity WHERE board_id=$2 AND item_id=$3 AND revision=$4 AND field='name' AND column_id IS NULL) WHERE activity_id=$1",
            &[&id,&board_id,&item.as_uuid(),&saved.revision]).map_err(|_|internal())?;
        tx.commit().map_err(|_| internal())?;
        context
            .hub
            .publish_rename(&mut db, board_id, item.as_uuid());
        Ok(true)
    }
    fn save_personal_sidekick(
        context: &GraphqlContext,
        input: pal_settings::SavePersonalSidekickInput,
    ) -> FieldResult<pal_settings::SidekickSettings> {
        pal_settings::settings(context, pal_settings::Edit::Personal(input))
    }
    fn save_sidekick_provider(
        context: &GraphqlContext,
        provider: pal_settings::SidekickProvider,
        model: String,
        expected_revision: pal_settings::Long,
        api_key: Option<String>,
    ) -> FieldResult<pal_settings::SidekickSettings> {
        pal_settings::settings(
            context,
            pal_settings::Edit::Provider(provider, expected_revision.0, Some(model), api_key),
        )
    }
    fn remove_sidekick_provider(
        context: &GraphqlContext,
        provider: pal_settings::SidekickProvider,
        expected_revision: pal_settings::Long,
    ) -> FieldResult<pal_settings::SidekickSettings> {
        pal_settings::settings(
            context,
            pal_settings::Edit::Provider(provider, expected_revision.0, None, None),
        )
    }
    fn create_api_key(
        context: &GraphqlContext,
        expected_revision: i32,
    ) -> FieldResult<accounts::ApiKeySecret> {
        accounts::personal_key(
            context,
            boardcraft_client::teams::KeyOperation::Create,
            expected_revision,
        )
    }
    fn reveal_api_key(
        context: &GraphqlContext,
        expected_revision: i32,
    ) -> FieldResult<accounts::ApiKeySecret> {
        accounts::personal_key(
            context,
            boardcraft_client::teams::KeyOperation::Reveal,
            expected_revision,
        )
    }
    fn regenerate_api_key(
        context: &GraphqlContext,
        expected_revision: i32,
    ) -> FieldResult<accounts::ApiKeySecret> {
        accounts::personal_key(
            context,
            boardcraft_client::teams::KeyOperation::Regenerate,
            expected_revision,
        )
    }
    fn revoke_api_key(
        context: &GraphqlContext,
        expected_revision: i32,
    ) -> FieldResult<accounts::ApiKeyStatus> {
        accounts::personal_key(
            context,
            boardcraft_client::teams::KeyOperation::Revoke,
            expected_revision,
        )
        .map(|s| s.key)
    }
    fn add_board_owner(
        context: &GraphqlContext,
        current_owner_id: Option<String>,
        recipient_id: String,
        selection: Vec<accounts::BoardOwnershipSelectionInput>,
    ) -> FieldResult<accounts::BoardOwnershipResult> {
        accounts::ownership(
            context,
            current_owner_id,
            recipient_id,
            None,
            Some(selection),
        )
        .map(|r| r.1)
    }
    fn save_account_user_defaults(
        context: &GraphqlContext,
        expected_revision: i32,
        landing_page: accounts::LandingPage,
        inbox: accounts::InboxDefaultsInput,
    ) -> FieldResult<accounts::AccountUserDefaults> {
        accounts::defaults(
            context,
            true,
            Some((expected_revision, landing_page, inbox)),
        )
    }
    fn save_account_display_name(
        context: &GraphqlContext,
        display_name: String,
        expected_revision: i32,
    ) -> FieldResult<accounts::AccountName> {
        accounts::name(context, Some((expected_revision, display_name)))
    }
    fn set_admin_board_archived(
        context: &GraphqlContext,
        board_id: Uuid,
        expected_revision: i32,
        archived: bool,
    ) -> FieldResult<i32> {
        accounts::set_archived(context, board_id, expected_revision, archived)
    }
    fn create_team(
        context: &GraphqlContext,
        input: graphql_teams::CreateTeamInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::create_team(context, input)
    }
    fn save_team(
        context: &GraphqlContext,
        input: graphql_teams::SaveTeamInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::save_team(context, input)
    }
    fn change_team_member(
        context: &GraphqlContext,
        input: graphql_teams::ChangeTeamMemberInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::change_team_member(context, input)
    }
    fn request_team_membership(
        context: &GraphqlContext,
        input: graphql_teams::RequestTeamMembershipInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::request_team_membership(context, input)
    }
    fn resolve_team_membership(
        context: &GraphqlContext,
        input: graphql_teams::ResolveTeamMembershipInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::resolve_team_membership(context, input)
    }
    fn set_team_board_subscription(
        context: &GraphqlContext,
        input: graphql_teams::SetTeamBoardSubscriptionInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::set_team_board_subscription(context, input)
    }
    fn delete_team(
        context: &GraphqlContext,
        input: graphql_teams::TeamLifecycleInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::delete_team(context, input)
    }
    fn restore_team(
        context: &GraphqlContext,
        input: graphql_teams::TeamLifecycleInput,
    ) -> FieldResult<graphql_teams::TeamDetail> {
        graphql_teams::restore_team(context, input)
    }
    fn save_account(
        context: &GraphqlContext,
        input: accounts::SaveAccountInput,
    ) -> FieldResult<accounts::ManagedAccount> {
        accounts::save(context, input)
    }
    fn delete_account(context: &GraphqlContext, id: String, revision: i32) -> FieldResult<bool> {
        accounts::delete(context, id, revision)
    }
    fn revoke_account_sessions(
        context: &GraphqlContext,
        account_id: String,
        revision: i32,
        confirmed: bool,
    ) -> FieldResult<i32> {
        accounts::revoke(context, account_id, revision, confirmed)
    }
    fn save_workspace(
        context: &GraphqlContext,
        input: SaveWorkspaceInput,
    ) -> FieldResult<GqlWorkspaceRecord> {
        change_workspace(
            context,
            input.id,
            boardcraft_client::teams::WorkspaceChange::Save {
                name: input.name,
                revision: input.expected_revision,
                position: input.position.unwrap_or_default(),
            },
        )
    }
    fn change_workspace_state(
        context: &GraphqlContext,
        id: Uuid,
        expected_revision: i32,
        state: GqlResourceState,
    ) -> FieldResult<GqlWorkspaceRecord> {
        use boardcraft_client::teams::WorkspaceChange;
        let revision = expected_revision;
        change_workspace(
            context,
            id,
            match state {
                GqlResourceState::Active => WorkspaceChange::Restore { revision },
                GqlResourceState::Archived => WorkspaceChange::Archive { revision },
                GqlResourceState::Deleted => WorkspaceChange::Delete { revision },
                GqlResourceState::Staging => return Err(bad_input()),
            },
        )
    }
    fn set_workspace_closed(
        context: &GraphqlContext,
        workspace_id: Uuid,
        expected_revision: i32,
        closed: bool,
    ) -> FieldResult<GqlWorkspaceRecord> {
        change_workspace(
            context,
            workspace_id,
            boardcraft_client::teams::WorkspaceChange::SetOpen {
                open: !closed,
                revision: expected_revision,
            },
        )
    }
    fn set_workspace_member(
        context: &GraphqlContext,
        workspace_id: Uuid,
        person_id: String,
        joined: bool,
    ) -> FieldResult<GqlWorkspaceRecord> {
        change_workspace(
            context,
            workspace_id,
            boardcraft_client::teams::WorkspaceChange::Member {
                account: person_id.parse().map_err(|_| bad_input())?,
                joined,
            },
        )
    }
    fn select_view(
        context: &GraphqlContext,
        board_id: Uuid,
        id: Uuid,
    ) -> FieldResult<GqlViewCatalog> {
        payload(context.call(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{id}/select"),
            None,
        )?)
    }
    fn set_dont_miss_read(
        context: &GraphqlContext,
        post_id: Uuid,
        ids: Vec<Uuid>,
        undo_read_at: Option<notices::DateTime>,
    ) -> FieldResult<notices::NotificationReadBatch> {
        notices::set_read(context, post_id, ids, undo_read_at)
    }
    fn set_notification_read(
        context: &GraphqlContext,
        id: Uuid,
        read: bool,
    ) -> FieldResult<GqlInboxNotification> {
        payload(context.call(
            Method::Post,
            format!("/navigation/notifications/{id}/read"),
            Some(&serde_json::json!({"read":read})),
        )?)
    }
    fn account_directory(context: &GraphqlContext, input: String) -> FieldResult<String> {
        context.call_text(Method::Post, "/navigation/directory".into(), &input)
    }

    // A personal receipt does not edit the item or require edit access.
    fn post_seen(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        post_id: Uuid,
        offset: i32,
        mark: bool,
    ) -> FieldResult<PostSeenPage> {
        let board = BoardId::new(board_id).ok_or_else(bad_input)?;
        if !(0..=100000).contains(&offset) {
            return Err(bad_input());
        }
        context.with_chat(false, |tx,account|{
            access::authorize(tx,account,board,access::Operation::SelectedRead)
                .map_err(|s|status_error(s.into()))?;
            tx.query_opt("SELECT u.id FROM item_updates u
                JOIN board_items i ON (i.board_id,i.id)=(u.board_id,u.item_id)
                JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
                WHERE u.board_id=$1 AND u.item_id=$2 AND u.id=$3 AND NOT u.deleted AND i.state=0 AND g.active
                AND (i.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items p
                JOIN board_groups pg ON (pg.board_id,pg.id)=(p.board_id,p.group_id)
                WHERE p.board_id=i.board_id AND p.id=i.parent_item_id AND p.state=0 AND pg.active FOR SHARE))
                FOR SHARE OF u,i,g",&[&board_id,&item_id,&post_id])
                .map_err(|_|internal())?.ok_or_else(||status_error(ApiError::Status(404)))?;
            if mark {
                tx.execute("INSERT INTO item_update_seen(post_id,person_id) VALUES ($1,$2) ON CONFLICT DO NOTHING",
                    &[&post_id,&account.id]).map_err(|_|internal())?;
            }
            let count=tx.query_one("SELECT count(*)::int FROM item_update_seen WHERE post_id=$1",&[&post_id]).map_err(|_|internal())?.get(0);
            let readers=tx.query("SELECT person_id,a.username,to_char(seen_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
                FROM item_update_seen s JOIN accounts a ON a.id=s.person_id
                WHERE post_id=$1 ORDER BY seen_at,person_id LIMIT 50 OFFSET $2",&[&post_id,&i64::from(offset)])
                .map_err(|_|internal())?.into_iter().map(|row|PostReader{person_id:row.get(0),display_name:row.get(1),seen_at:row.get(2)}).collect();
            Ok(PostSeenPage{count,readers,has_more:offset+50<count})
        })
    }
    fn send_workspace_chat_message(
        context: &GraphqlContext,
        input: ChatSend,
    ) -> FieldResult<ChatMessage> {
        use sha2::{Digest, Sha256};
        let ChatSend {
            workspace_id,
            client_message_id: id,
            text,
        } = input;
        if workspace_id.is_nil()
            || id.is_nil()
            || text.trim().is_empty()
            || text.contains('\0')
            || text.encode_utf16().count() > 10000
        {
            return Err(bad_input());
        }
        context.with_chat(true,|tx,account|{
            let key=format!("workspace-chat-message:{}",id.simple());
            tx.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1,0))",&[&key]).map_err(|_|internal())?;
            lock_chat(tx,account,workspace_id)?;
            let hash=Sha256::digest(text.as_bytes()).to_vec();
            let lookup=format!("SELECT {CHAT_FIELDS},content_hash FROM workspace_chat_messages WHERE id=$1");
            if let Some(row)=tx.query_opt(&lookup,&[&id]).map_err(|_|internal())?{
                if row.get::<_,Uuid>(1)!=workspace_id || row.get::<_,Uuid>(3)!=account.id || row.get::<_,Vec<u8>>(8)!=hash{return Err(status_error(ApiError::Status(409)))}
                return Ok(chat_message(row,account))
            }
            let sql=format!("INSERT INTO workspace_chat_messages(id,workspace_id,sequence,author_id,author_name,body,content_hash)
                VALUES($1,$2,(SELECT COALESCE(max(sequence),0)+1 FROM workspace_chat_messages WHERE workspace_id=$2),
                    $3,(SELECT username FROM accounts WHERE id=$3),$4,$5) RETURNING {CHAT_FIELDS}");
            Ok(chat_message(tx.query_one(&sql,&[&id,&workspace_id,&account.id,&text,&hash]).map_err(|_|internal())?,account))
        })
    }
    fn delete_workspace_chat_message(
        context: &GraphqlContext,
        workspace_id: Uuid,
        message_id: Uuid,
    ) -> FieldResult<ChatMessage> {
        context.with_chat(true,|tx,account|{
            lock_chat(tx,account,workspace_id)?;
            let author:Uuid=tx.query_opt("SELECT author_id FROM workspace_chat_messages WHERE id=$1 AND workspace_id=$2",&[&message_id,&workspace_id]).map_err(|_|internal())?.ok_or_else(||status_error(ApiError::Status(404)))?.get(0);
            if author!=account.id && account.role!=boardcraft_account::Role::Owner{return Err(status_error(ApiError::Status(403)))}
            let sql=format!("UPDATE workspace_chat_messages SET body='',deleted_at=coalesce(deleted_at,clock_timestamp()) WHERE id=$1 AND workspace_id=$2 RETURNING {CHAT_FIELDS}");
            Ok(chat_message(tx.query_one(&sql,&[&message_id,&workspace_id]).map_err(|_|internal())?,account))
        })
    }
    fn save_board(context: &GraphqlContext, input: SaveBoardInput) -> FieldResult<GqlBoardRecord> {
        let mut body = serde_json::json!({
            "workspace_id": input.workspace_id, "name": input.name, "position": input.position.unwrap_or_default()
        });
        if input.expected_revision == 0 {
            body["id"] = serde_json::json!(input.id);
            let path = format!("/navigation/workspaces/{}/boards", input.workspace_id);
            context.call(Method::Post, path, Some(&body))?;
            payload(context.call(
                Method::Get,
                format!("/navigation/boards/{}/record", input.id),
                None,
            )?)
        } else {
            body["revision"] = serde_json::json!(input.expected_revision);
            payload(context.call(
                Method::Put,
                format!("/navigation/boards/{}/name", input.id),
                Some(&body),
            )?)
        }
    }

    fn create_board(
        context: &GraphqlContext,
        input: GqlCreateBoard,
    ) -> FieldResult<GqlCreatedBoard> {
        let path = format!("/navigation/workspaces/{}/boards", input.workspace_id);
        let body = serde_json::to_value(input).map_err(|_| internal())?;
        payload(context.call(Method::Post, path, Some(&body))?)
    }

    /// Create (`itemId` omitted) or rename one item.
    fn save_item(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Option<Uuid>,
        input: String,
    ) -> FieldResult<GqlSavedItem> {
        match item_id {
            Some(item_id) => context.rename_item(board_id, item_id, &input),
            None => payload(context.call_text(
                Method::Post,
                context.table_path(board_id, "/items"),
                &input,
            )?),
        }
    }

    /// Move one item to another group, preserving position and creation order.
    fn move_item(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlSavedItem> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/main-table/items/{item_id}/group"),
            &input,
        )?)
    }

    /// One deliberate relative drop within a group.
    fn reorder_item(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlReorderReceipt> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/main-table/items/{item_id}/reorder"),
            &input,
        )?)
    }

    /// Archive, restore or restore-deleted one item.
    fn change_item_state(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        state: String,
        input: String,
    ) -> FieldResult<GqlLifecycleReceipt> {
        let action = match state.to_ascii_uppercase().replace('-', "_").as_str() {
            "ARCHIVE" => "archive",
            "RESTORE" => "restore",
            "RESTORE_DELETED" => "restore-deleted",
            _ => return Err(bad_input()),
        };
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/main-table/items/{item_id}/{action}"),
            &input,
        )?)
    }

    /// Change the current selection with one reviewed board and item baseline.
    fn change_items(
        context: &GraphqlContext,
        board_id: Uuid,
        action: String,
        input: String,
    ) -> FieldResult<GqlSelectionReceipt> {
        let tail = match action.to_ascii_uppercase().as_str() {
            "MOVE" => "/items/move-selection",
            "DELETE" => "/items/delete-selection",
            "ARCHIVE" => "/items/archive-selection",
            "DUPLICATE" => "/items/duplicate-selection",
            "CONVERT_TO_ITEMS" => "/items/convert-to-items",
            "CONVERT_TO_SUBITEMS" => "/items/convert-to-subitems",
            _ => return Err(bad_input()),
        };
        payload(context.call_text(Method::Post, context.table_path(board_id, tail), &input)?)
    }

    /// Create (`groupId` omitted) or edit one group.
    fn save_group(
        context: &GraphqlContext,
        board_id: Uuid,
        group_id: Option<String>,
        input: String,
    ) -> FieldResult<GqlGroupReceipt> {
        let response = match group_id {
            Some(group_id) => context.call_text(
                Method::Put,
                context.table_path(board_id, &format!("/groups/{}", encode_segment(&group_id))),
                &input,
            ),
            None => context.call_text(
                Method::Post,
                context.table_path(board_id, "/groups"),
                &input,
            ),
        }?;
        payload(response)
    }

    /// Archive or restore one group.
    fn change_group_state(
        context: &GraphqlContext,
        board_id: Uuid,
        group_id: String,
        state: String,
        input: String,
    ) -> FieldResult<GqlGroupReceipt> {
        let action = if state.eq_ignore_ascii_case("ARCHIVED")
            || state.eq_ignore_ascii_case("ARCHIVE")
        {
            "archive"
        } else if state.eq_ignore_ascii_case("DELETED") || state.eq_ignore_ascii_case("DELETE") {
            "delete"
        } else {
            "restore"
        };
        payload(context.call_text(
            Method::Post,
            context.table_path(
                board_id,
                &format!("/groups/{}/{action}", encode_segment(&group_id)),
            ),
            &input,
        )?)
    }

    /// One complete physical group order at the accepted board revision.
    fn reorder_groups(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlGroupOrderReceipt> {
        payload(context.call_text(
            Method::Post,
            context.table_path(board_id, "/group-order"),
            &input,
        )?)
    }

    /// Collapse/expand groups at the accepted view revision.
    fn set_main_table_fold(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlFoldReceipt> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/main-table-fold"),
            &input,
        )?)
    }

    fn save_board_view(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlSavedView> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/views"),
            &input,
        )?)
    }
    fn duplicate_view(
        context: &GraphqlContext,
        board_id: Uuid,
        id: Uuid,
        expected_revision: i32,
        new_id: Uuid,
        name: String,
    ) -> FieldResult<GqlSavedView> {
        Self::duplicate_board_view(
            context,
            board_id,
            id,
            serde_json::json!({"expected_revision":expected_revision,"new_id":new_id,"name":name})
                .to_string(),
        )
    }

    fn delete_view(
        context: &GraphqlContext,
        board_id: Uuid,
        id: Uuid,
        expected_revision: i32,
    ) -> FieldResult<bool> {
        Self::delete_board_view(
            context,
            board_id,
            id,
            serde_json::json!({"expected_revision":expected_revision}).to_string(),
        )
    }

    fn reorder_views(
        context: &GraphqlContext,
        board_id: Uuid,
        expected_board_revision: i32,
        ids: Vec<Uuid>,
        expected_selection_revision: Option<i32>,
    ) -> FieldResult<GqlViewCatalog> {
        Self::reorder_board_views(context,board_id,serde_json::json!({"expected_board_revision":expected_board_revision,"expected_selection_revision":expected_selection_revision,"ids":ids}).to_string())
    }

    fn duplicate_board_view(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<GqlSavedView> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/duplicate"),
            &input,
        )?)
    }
    fn delete_board_view(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<bool> {
        payload(context.call_text(
            Method::Delete,
            format!("/navigation/boards/{board_id}/views/{view_id}"),
            &input,
        )?)
    }
    fn select_board_view(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
    ) -> FieldResult<GqlViewCatalog> {
        payload(context.call(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/select"),
            None,
        )?)
    }
    fn reorder_board_views(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlViewCatalog> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/reorder"),
            &input,
        )?)
    }

    fn save_map_view(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlSavedView> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/map-views"),
            &input,
        )?)
    }

    fn save_visual_view(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlSavedView> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/visual-views"),
            &input,
        )?)
    }

    fn submit_board_form(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardFormResult> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/form-submissions"),
            &input,
        )?)
    }

    fn create_kanban_item(
        context: &GraphqlContext,
        board_id: Uuid,
        view_id: Uuid,
        input: String,
    ) -> FieldResult<GqlSavedItem> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/views/{view_id}/kanban/items"),
            &input,
        )?)
    }

    /// Create a column (`saveColumn`) from the existing typed draft.
    fn save_column(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlColumnTable> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/columns/{board_id}"),
            &input,
        )?)
    }

    /// Replace a dropdown column's options.
    fn save_column_options(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        input: String,
    ) -> FieldResult<GqlColumnTable> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/columns/{board_id}/{column_id}/options"),
            &input,
        )?)
    }

    /// Hide, restore or delete one column.
    fn change_column_state(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        input: String,
    ) -> FieldResult<GqlColumnTable> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/columns/{board_id}/{column_id}/state"),
            &input,
        )?)
    }

    /// One complete visible column order at the accepted board revision.
    fn reorder_board_resources(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlColumnTable> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/columns/{board_id}/order"),
            &input,
        )?)
    }

    /// Run a Button column's automations for one item.
    fn press_column_button(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        click_id: Uuid,
    ) -> FieldResult<GqlAutomationOutcome> {
        payload(context.call(
            Method::Post,
            format!("/navigation/columns/{board_id}/{column_id}/{item_id}/run"),
            Some(&serde_json::json!({"click_id": click_id})),
        )?)
    }

    /// The accepted typed cell value, including automatic effects.
    fn save_cell(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlTypedCell> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/columns/{board_id}/{column_id}/{item_id}"),
            &input,
        )?)
    }

    fn change_time_session(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        column_id: Uuid,
        input: String,
    ) -> FieldResult<GqlTypedCell> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/columns/{board_id}/{column_id}/{item_id}/time-sessions"),
            &input,
        )?)
    }

    fn run_column_extraction(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        column_id: Uuid,
        input: String,
    ) -> FieldResult<GqlExtractionResult> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/columns/{board_id}/{column_id}/{item_id}/run-extraction"),
            &input,
        )?)
    }

    fn validate_item_import(
        context: &GraphqlContext,
        mut input: GqlValidateItemImport,
        new_board_name: Option<String>,
    ) -> FieldResult<GqlItemImportRecord> {
        let board_id = input
            .board_id
            .or(input.configuration.board_id)
            .ok_or_else(bad_input)?;
        if input
            .configuration
            .board_id
            .is_some_and(|id| id != board_id)
        {
            return Err(bad_input());
        }
        let delimiter = input.configuration.delimiter.take();
        input.configuration.apply_defaults();
        let config = serde_json::to_value(input.configuration)
            .and_then(serde_json::from_value)
            .map_err(|_| bad_input())?;
        context.item_import(board_id, |tx, board, actor| {
            if let Some(separator) = delimiter {
                tx.execute(
                    "UPDATE board_item_imports SET csv_delimiter=$1 WHERE id=$2 AND owner_id=$3
                    AND board_id=$4 AND revision=$5 AND format=0 AND receipt IS NULL",
                    &[
                        &separator,
                        &input.id,
                        &actor,
                        &board_id,
                        &i64::from(input.revision),
                    ],
                )
                .map_err(|_| ApiError::Status(503))?;
            }
            store::item_import::validate_destination(
                tx,
                board,
                actor,
                input.id,
                i64::from(input.revision),
                config,
                new_board_name.as_deref(),
            )
            .map_err(item_import::import_error)
        })
    }

    fn import_spreadsheet_items(
        context: &GraphqlContext,
        board_id: Option<Uuid>,
        id: Uuid,
        revision: i32,
    ) -> FieldResult<GqlItemImportRecord> {
        let board_id = match board_id {
            Some(id) => id,
            None => context.csv_board(id)?,
        };
        let _: GqlItemImportRecord = context.item_import(board_id, |tx, board, actor| {
            store::item_import::queue(tx, board, actor, id, i64::from(revision))
                .map_err(item_import::import_error)
        })?;
        // The queue is accepted and committed. Nudge the same claim/process path;
        // a failed nudge leaves the queued receipt for the recurring worker and
        // must not reject the accepted import.
        if let Ok(mut db) = context.db.lock() {
            match store::item_import::process_one(&mut db, id) {
                Ok(true) => context.hub.publish_board(
                    &mut db,
                    boardcraft_client::ChangeKind::BoardChanged,
                    board_id,
                    Uuid::nil(),
                ),
                Ok(false) => (),
                Err(error) => log::error!("board import nudge failed: {error:?}"),
            }
        }
        context.item_import(board_id, |tx, board, actor| {
            store::item_import::read(tx, board, actor, id, 1).map_err(item_import::import_error)
        })
    }

    fn start_pal_turn(context: &GraphqlContext, input: GqlStartPalTurn) -> FieldResult<GqlPalTurn> {
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        let turn = pal::start_turn(
            &mut tx,
            context.account.id,
            input.chat_id,
            input.turn_id,
            &input.title,
            &input.prompt,
        )
        .map_err(pal_error)?;
        crate::job_workers::queue_pal_turn(&mut tx, turn.id).map_err(|_| internal())?;
        tx.commit().map_err(|_| internal())?;
        Ok(GqlPalTurn::from(turn))
    }

    fn schedule_item_update(
        context: &GraphqlContext,
        input: GqlScheduleItemUpdate,
    ) -> FieldResult<GqlScheduledUpdate> {
        let board = BoardId::new(input.board_id).ok_or_else(bad_input)?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        access::authorize(
            &mut tx,
            &context.account,
            board,
            access::Operation::SelectedWrite,
        )
        .map_err(|status| status_error(ApiError::from(status)))?;
        let active: bool = tx
            .query_one(
                "SELECT EXISTS(SELECT 1 FROM board_items
                 WHERE board_id=$1 AND id=$2 AND state=0)",
                &[&input.board_id, &input.item_id],
            )
            .map_err(|_| internal())?
            .get(0);
        if !active {
            return Err(bad_input());
        }
        crate::scheduled_updates::schedule(
            &mut tx,
            input.id,
            input.board_id,
            input.item_id,
            context.account.id,
            &input.body,
            input.delay_seconds.unwrap_or(0),
        )
        .map_err(|_| internal())?;
        tx.commit().map_err(|_| internal())?;
        Ok(GqlScheduledUpdate {
            id: input.id,
            state: "pending".into(),
        })
    }

    fn schedule_post(
        context: &GraphqlContext,
        input: GqlSchedulePostInput,
    ) -> FieldResult<GqlScheduledPost> {
        if input.id.is_nil() || input.item_id.is_nil() {
            return Err(bad_input());
        }
        let board = scheduled_item_board(context, input.item_id)?;
        let attachments = input
            .attachments
            .iter()
            .map(|file| {
                let content = file
                    .content
                    .iter()
                    .map(|byte| u8::try_from(*byte).map_err(|_| bad_input()))
                    .collect::<FieldResult<Vec<_>>>()?;
                Ok(serde_json::json!({
                    "id": file.id,
                    "name": file.name,
                    "content": content,
                }))
            })
            .collect::<FieldResult<Vec<_>>>()?;
        let body = serde_json::json!({
            "id": input.id,
            "parent_id": input.parent_id,
            "expected_revision": input.expected_revision,
            "html": input.html,
            "format": input.format.unwrap_or_else(|| "html".into()),
            "scheduled_at": input.scheduled_at,
            "attachments": attachments,
        });
        payload(context.call(
            Method::Post,
            format!(
                "/navigation/conversations/{board}/{}/scheduled",
                input.item_id
            ),
            Some(&body),
        )?)
    }

    fn cancel_scheduled_post(
        context: &GraphqlContext,
        id: Uuid,
        revision: i32,
    ) -> FieldResult<GqlScheduledPost> {
        let (board, item) = scheduled_location(context, id)?;
        let body = serde_json::json!({"id": id, "revision": revision});
        payload(context.call(
            Method::Post,
            format!("/navigation/conversations/{board}/{item}/scheduled/cancel"),
            Some(&body),
        )?)
    }

    fn retry_scheduled_post(
        context: &GraphqlContext,
        id: Uuid,
        revision: i32,
        scheduled_at: String,
    ) -> FieldResult<GqlScheduledPost> {
        let (board, item) = scheduled_location(context, id)?;
        let body = serde_json::json!({
            "id": id, "revision": revision, "scheduled_at": scheduled_at
        });
        payload(context.call(
            Method::Post,
            format!("/navigation/conversations/{board}/{item}/scheduled/retry"),
            Some(&body),
        )?)
    }

    fn edit_scheduled_post(
        context: &GraphqlContext,
        input: GqlEditScheduledPostInput,
    ) -> FieldResult<GqlScheduledPost> {
        let (board, item) = scheduled_location(context, input.id)?;
        let body = serde_json::json!({
            "id": input.id,
            "expected_revision": input.expected_revision,
            "html": input.html,
            "format": input.format.unwrap_or_else(|| "html".into()),
        });
        payload(context.call(
            Method::Post,
            format!("/navigation/conversations/{board}/{item}/scheduled/edit"),
            Some(&body),
        )?)
    }

    fn publish_scheduled_post(
        context: &GraphqlContext,
        id: Uuid,
        revision: i32,
    ) -> FieldResult<GqlScheduledPost> {
        let (board, item) = scheduled_location(context, id)?;
        let body = serde_json::json!({"id": id, "revision": revision});
        payload(context.call(
            Method::Post,
            format!("/navigation/conversations/{board}/{item}/scheduled/publish"),
            Some(&body),
        )?)
    }

    fn upload_monday_account_chunk(
        context: &GraphqlContext,
        upload_id: String,
        file_name: String,
        offset: String,
        total: String,
        content_base64: String,
        cancel: bool,
    ) -> FieldResult<String> {
        context.import_owner()?;
        item_import::upload_zip_chunk(
            context.account.id,
            upload_id.parse().map_err(|_| bad_input())?,
            &file_name,
            offset.parse().map_err(|_| bad_input())?,
            total.parse().map_err(|_| bad_input())?,
            &content_base64,
            cancel,
        )
        .map_err(status_error)
    }

    fn monday_account_progress(
        context: &GraphqlContext,
        cancel: bool,
        paused: Option<bool>,
    ) -> FieldResult<String> {
        context.import_owner()?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let row = if cancel || paused.is_some() {
            db.query_opt("UPDATE account_import_progress SET cancelled=cancelled OR $2,paused=COALESCE($3,paused)
                WHERE owner_id=$1 RETURNING stage,cancelled,paused",&[&context.account.id,&cancel,&paused])
        } else {
            db.query_opt(
                "SELECT stage,cancelled,paused FROM account_import_progress WHERE owner_id=$1",
                &[&context.account.id],
            )
        };
        Ok(row
            .map_err(|_| internal())?
            .map(|r| {
                if r.get::<_, bool>(1) {
                    "Cancelling import…".to_owned()
                } else if r.get::<_, bool>(2) {
                    format!("Paused · {}", r.get::<_, String>(0))
                } else {
                    r.get(0)
                }
            })
            .unwrap_or_default())
    }
    fn import_monday_account(
        context: &GraphqlContext,
        file_name: String,
        subdomain: String,
        skip_existing: bool,
    ) -> FieldResult<String> {
        context.import_owner()?;
        let source = subdomain.trim().to_ascii_lowercase();
        if source.is_empty()
            || source.len() > 63
            || source.starts_with('-')
            || source.ends_with('-')
            || !source
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err(status_error(ApiError::ItemImportRejected(
                422,
                "Enter the account subdomain without .monday.com.".into(),
            )));
        }
        item_import::check_zip_name(&file_name).map_err(status_error)?;
        let mut progress = item_import::AccountProgress::start(
            &context.config,
            context.account.id,
            &file_name,
            &source,
        )
        .map_err(status_error)?;
        let (path, digest) = item_import::preserve_account_zip(&file_name, &mut progress)
            .map_err(|error| status_error(progress.rejected(error)))?;
        let mut archive = store::monday::account::AccountArchive::open(&path, |i, n| {
            progress.report("Checking ZIP entries", i, n)
        })
        .map_err(|e| status_error(progress.rejected(item_import::import_error(e))))?;
        let mut db = context.db.lock().map_err(|_| internal())?;
        let mut tx = db.transaction().map_err(|_| internal())?;
        context.check_import_owner(&mut tx)?;
        let message = archive
            .publish_account(
                &mut tx,
                context.account.id,
                &source,
                &path,
                &digest,
                skip_existing,
                |stage, i, n| progress.report(stage, i, n),
            )
            .map_err(|e| status_error(progress.rejected(item_import::import_error(e))))?;
        while tx.execute("DELETE FROM account_import_progress WHERE owner_id=$1 AND NOT paused AND NOT cancelled",
            &[&context.account.id]).map_err(|_|internal())? == 0 {
            if !progress.report("Finishing import",1,1) {
                return Err(status_error(ApiError::ItemImportRejected(422,"Account import cancelled.".into())));
            }
        }
        tx.execute("UPDATE account_import_runs SET state='Completed',message=$2,archive_digest=$3 WHERE id=$1",
            &[&progress.run,&progress.history_message(&message),&digest]).map_err(|_|internal())?;
        tx.commit().map_err(|_| internal())?;
        Ok(message)
    }
    fn resolve_imported_board_relationships(
        context: &GraphqlContext,
        source_board_id: Uuid,
        target_board_id: Uuid,
    ) -> FieldResult<relationships::ImportedRelationshipSummary> {
        relationships::resolve(context, source_board_id, target_board_id, None)?;
        context.read_items(source_board_id, |tx| {
            relationships::summary(tx, source_board_id)
        })
    }
    fn resolve_imported_column_relationships(
        context: &GraphqlContext,
        source_board_id: Uuid,
        target_board_id: Uuid,
        column_id: String,
        expected_column_revision: i32,
        restore_original_selections: bool,
    ) -> FieldResult<relationships::ImportedColumnResolution> {
        relationships::resolve(
            context,
            source_board_id,
            target_board_id,
            Some((
                column_id,
                expected_column_revision,
                restore_original_selections,
            )),
        )
    }
    fn save_extracted_value(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        column_id: Uuid,
        input: String,
    ) -> FieldResult<GqlTypedCell> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/columns/{board_id}/{column_id}/{item_id}/extracted-value"),
            &input,
        )?)
    }

    /// The accepted Status cell value.
    fn save_status_cell(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlStatusCell> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/status/{board_id}/{column_id}/{item_id}"),
            &input,
        )?)
    }

    fn save_status_label(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        key: String,
        input: String,
    ) -> FieldResult<GqlStatusChoice> {
        let saved: SavedStatusLabel = payload(context.call_text(
            Method::Put,
            format!("/navigation/status/{board_id}/{column_id}/labels/{key}"),
            &input,
        )?)?;
        if let Some(revisions) = saved.revisions
            && let Ok(mut receipts) = context.status_label_revisions.lock()
        {
            receipts.push(revisions);
        }
        Ok(GqlStatusChoice {
            key: saved.choice.key,
            label: saved.choice.label,
            color: saved.choice.color,
            state: i32::from(saved.choice.state),
        })
    }

    fn save_account_status_defaults(
        context: &GraphqlContext,
        input: String,
    ) -> FieldResult<GqlStatusDefaults> {
        payload(context.call_text(
            Method::Put,
            "/navigation/status-defaults".to_owned(),
            &input,
        )?)
    }

    fn save_board_connections(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlConnectionCell> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/connections/{board_id}/{column_id}/{item_id}"),
            &input,
        )?)
    }

    fn issue_item_update_email_address(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
    ) -> FieldResult<String> {
        payload(context.call(
            Method::Post,
            format!("/navigation/conversations/{board_id}/{item_id}/email"),
            None,
        )?)
    }

    fn save_item_post(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlConversationPage> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/conversations/{board_id}/{item_id}"),
            &input,
        )?)
    }
    fn change_item_post(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        input: String,
    ) -> FieldResult<GqlConversationPage> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/conversations/{board_id}/{item_id}/change"),
            &input,
        )?)
    }

    fn remove_item_file(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Uuid,
        file_id: Uuid,
        input: String,
    ) -> FieldResult<bool> {
        payload(context.call_text(
            Method::Delete,
            format!("/navigation/item-files/{board_id}/{item_id}/{file_id}"),
            &input,
        )?)
    }

    fn remove_board_column_file(
        context: &GraphqlContext,
        board_id: Uuid,
        column_id: Uuid,
        item_id: Uuid,
        file_id: Uuid,
        input: String,
    ) -> FieldResult<bool> {
        payload(context.call_text(
            Method::Delete,
            format!("/navigation/files/{board_id}/{column_id}/{item_id}/{file_id}"),
            &input,
        )?)
    }

    fn save_automation_rule(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlAutomationRule> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/automation/rules"),
            &input,
        )?)
    }

    fn set_automation_rule_enabled(
        context: &GraphqlContext,
        board_id: Uuid,
        id: String,
        input: String,
    ) -> FieldResult<GqlAutomationRule> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/automation/rules/{id}/enabled"),
            &input,
        )?)
    }

    fn resolve_automation_rule(
        context: &GraphqlContext,
        board_id: Uuid,
        id: String,
        input: String,
    ) -> FieldResult<GqlAutomationRule> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/automation/rules/{id}/resolve"),
            &input,
        )?)
    }

    fn archive_automation_rule(
        context: &GraphqlContext,
        board_id: Uuid,
        id: String,
        input: String,
    ) -> FieldResult<GqlAutomationRule> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/automation/rules/{id}/archived"),
            &input,
        )?)
    }

    fn save_user_profile(
        context: &GraphqlContext,
        input: personal::SaveUserProfileInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Profile(input)))
    }
    fn save_user_regional_preferences(
        context: &GraphqlContext,
        input: personal::SaveUserRegionalPreferencesInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Regional(input)))
    }
    fn save_user_working_status(
        context: &GraphqlContext,
        input: personal::SaveUserWorkingStatusInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Status(input)))
    }
    fn add_user_time_off(
        context: &GraphqlContext,
        input: personal::AddUserTimeOffInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Add(input)))
    }
    fn remove_user_time_off(
        context: &GraphqlContext,
        input: personal::RemoveUserTimeOffInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Remove(input)))
    }
    fn save_user_notification_channels(
        context: &GraphqlContext,
        input: personal::SaveUserNotificationChannelsInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Channels(input)))
    }
    fn save_notification_preferences(
        context: &GraphqlContext,
        input: personal::SaveNotificationPreferencesInput,
    ) -> FieldResult<personal::ProfileUser> {
        personal::personal(context, Some(personal::Edit::Preferences(input)))
    }
    fn retry_notification(
        context: &GraphqlContext,
        id: Uuid,
    ) -> FieldResult<notices::NotificationDelivery> {
        notices::read(context, None, None, false, 0, Some(id))?
            .deliveries
            .pop()
            .ok_or_else(|| status_error(404u16.into()))
    }
    fn mark_notification_read(
        context: &GraphqlContext,
        id: Uuid,
        input: String,
    ) -> FieldResult<GqlInboxNotification> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/notifications/{id}/read"),
            &input,
        )?)
    }

    fn read_notification_batch(
        context: &GraphqlContext,
        ids: Vec<Uuid>,
        undo: Option<String>,
    ) -> FieldResult<String> {
        payload(context.call(
            Method::Post,
            "/navigation/notifications/read-batch".into(),
            Some(&serde_json::json!({"ids":ids,"undo":undo})),
        )?)
    }

    fn mark_notifications_seen(context: &GraphqlContext, ids: Vec<Uuid>) -> FieldResult<bool> {
        let seen_body = serde_json::json!({ "ids": ids });
        payload(context.call(
            Method::Post,
            "/navigation/notifications/seen".into(),
            Some(&seen_body),
        )?)
    }

    fn mark_all_notifications_read(context: &GraphqlContext) -> FieldResult<bool> {
        payload(context.call(
            Method::Post,
            "/navigation/notifications/read-all".into(),
            Some(&Value::Null),
        )?)
    }

    fn set_board_favorite(
        context: &GraphqlContext,
        board_id: Uuid,
        favorite: bool,
    ) -> FieldResult<bool> {
        let body = serde_json::json!({ "favorite": favorite });
        payload(context.call(
            Method::Put,
            format!("/navigation/boards/{board_id}/favorite"),
            Some(&body),
        )?)
    }

    fn rename_board(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/name"),
            &input,
        )?)
    }

    fn change_board_state(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/state"),
            &input,
        )?)
    }

    fn move_board(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/workspace"),
            &input,
        )?)
    }

    fn set_board_folder(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/folder"),
            &input,
        )?)
    }

    fn set_board_template(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/template"),
            &input,
        )?)
    }

    fn set_board_access(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/type"),
            &input,
        )?)
    }

    /// Create or update one saved integration at the accepted revision. The
    /// resolver keeps the raw draft so host validation owns every field.
    fn save_board_integration(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardIntegration> {
        payload(context.call_text(
            Method::Put,
            format!("/navigation/boards/{board_id}/integrations"),
            &input,
        )?)
    }

    fn copy_board_structure(
        context: &GraphqlContext,
        board_id: Uuid,
        input: String,
    ) -> FieldResult<GqlBoardRecord> {
        payload(context.call_text(
            Method::Post,
            format!("/navigation/boards/{board_id}/duplicate"),
            &input,
        )?)
    }

    fn record_board_visit(context: &GraphqlContext, board_id: Uuid) -> FieldResult<bool> {
        payload(context.call(
            Method::Put,
            format!("/navigation/boards/{board_id}/visit"),
            Some(&serde_json::json!({})),
        )?)
    }

    /// Store one surface's appearance. The app and web preferences are separate.
    fn set_theme_preference(
        context: &GraphqlContext,
        surface: String,
        preference: String,
        appearance: Option<String>,
    ) -> FieldResult<GqlThemeState> {
        let appearance = appearance.unwrap_or_else(|| "dark".into());
        let body = serde_json::json!({
            "surface": surface,
            "preference": preference,
            "appearance": appearance,
        });
        payload(context.call(Method::Put, "/navigation/theme".into(), Some(&body))?)
    }

    /// Save notification preferences at the accepted revision. A stale revision
    /// is a conflict and leaves the stored preferences unchanged.
    fn save_notification_settings(
        context: &GraphqlContext,
        input: String,
    ) -> FieldResult<GqlNotificationSettings> {
        payload(context.call_text(
            Method::Put,
            "/navigation/notification-settings".into(),
            &input,
        )?)
    }

    fn save_profile_title(
        context: &GraphqlContext,
        input: String,
    ) -> FieldResult<GqlPersonalProfile> {
        payload(context.call_text(Method::Put, "/navigation/profile/title".into(), &input)?)
    }

    fn save_my_work_preferences(
        context: &GraphqlContext,
        input: GqlSaveMyWorkPreferences,
    ) -> FieldResult<GqlMyWorkPreferences> {
        let body = serde_json::to_value(input).map_err(|_| internal())?;
        payload(context.call(
            Method::Put,
            "/navigation/my-work/preferences".into(),
            Some(&body),
        )?)
    }

    fn create_my_work_item(
        context: &GraphqlContext,
        input: GqlCreateMyWorkItem,
    ) -> FieldResult<GqlCreatedMyWorkItem> {
        let body = serde_json::to_value(input).map_err(|_| internal())?;
        payload(context.call(
            Method::Post,
            "/navigation/my-work/items".into(),
            Some(&body),
        )?)
    }

    fn save_global_search(
        context: &GraphqlContext,
        id: Uuid,
        name: String,
        input: search_api::GlobalSearchInput,
    ) -> FieldResult<search_api::SavedGlobalSearch> {
        payload(context.call(
            Method::Put,
            "/navigation/search/saved".into(),
            Some(&serde_json::json!({ "id": id, "name": name, "input": input })),
        )?)
    }

    fn remember_global_search(
        context: &GraphqlContext,
        input: search_api::GlobalSearchInput,
    ) -> FieldResult<bool> {
        payload(context.call(
            Method::Put,
            "/navigation/search/recent".into(),
            Some(&serde_json::json!(input)),
        )?)
    }

    fn set_quick_search_for_toolbar(context: &GraphqlContext, value: bool) -> FieldResult<bool> {
        payload(context.call(
            Method::Put,
            "/navigation/search/preference".into(),
            Some(&Value::Bool(value)),
        )?)
    }

    fn record_search_visit(
        context: &GraphqlContext,
        board_id: Uuid,
        item_id: Option<Uuid>,
    ) -> FieldResult<bool> {
        if let Some(id) = item_id {
            payload(context.call(
                Method::Put,
                "/navigation/quick-search/visit".into(),
                Some(&serde_json::json!({"kind":"item","board_id":board_id,"id":id,"query":""})),
            )?)
        } else {
            payload(context.call(
                Method::Put,
                format!("/navigation/boards/{board_id}/visit"),
                Some(&serde_json::json!({})),
            )?)
        }
    }

    fn record_search_workspace_visit(
        context: &GraphqlContext,
        workspace_id: Uuid,
    ) -> FieldResult<bool> {
        payload(context.call(
            Method::Put,
            "/navigation/quick-search/visit".into(),
            Some(&serde_json::json!({"kind":"workspace","id":workspace_id,"query":""})),
        )?)
    }

    fn save_global_search_json(context: &GraphqlContext, input: String) -> FieldResult<String> {
        context.call_text(Method::Put, "/navigation/search/saved".into(), &input)
    }

    fn delete_global_search(context: &GraphqlContext, id: Uuid) -> FieldResult<bool> {
        payload(context.call(
            Method::Delete,
            format!("/navigation/search/saved/{id}"),
            None,
        )?)
    }

    fn remember_global_search_json(context: &GraphqlContext, input: String) -> FieldResult<bool> {
        payload(context.call_text(Method::Put, "/navigation/search/recent".into(), &input)?)
    }

    fn clear_recent_searches(context: &GraphqlContext) -> FieldResult<bool> {
        payload(context.call(Method::Delete, "/navigation/search/recent".into(), None)?)
    }

    fn set_quick_search_for_toolbar_json(
        context: &GraphqlContext,
        input: String,
    ) -> FieldResult<bool> {
        payload(context.call_text(Method::Put, "/navigation/search/preference".into(), &input)?)
    }

    fn record_quick_search_visit(context: &GraphqlContext, input: String) -> FieldResult<bool> {
        payload(context.call_text(Method::Put, "/navigation/quick-search/visit".into(), &input)?)
    }

    fn delete_notification(context: &GraphqlContext, id: Uuid) -> FieldResult<bool> {
        payload(context.call(
            Method::Delete,
            format!("/navigation/notifications/{id}"),
            None,
        )?)
    }
}

#[derive(serde::Serialize, juniper::GraphQLInputObject)]
#[graphql(name = "ScheduleItemUpdateInput")]
struct GqlScheduleItemUpdate {
    id: Uuid,
    board_id: Uuid,
    item_id: Uuid,
    body: String,
    delay_seconds: Option<i32>,
}

#[derive(juniper::GraphQLObject)]
struct GqlScheduledUpdate {
    id: Uuid,
    state: String,
}

#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlScheduledPost {
    id: Uuid,
    item_id: Uuid,
    parent_id: Option<Uuid>,
    author_id: Uuid,
    html: String,
    body_source: String,
    body_format: String,
    scheduled_at: String,
    state: String,
    revision: i32,
    created_at: String,
    published_at: Option<String>,
    next_attempt_at: Option<String>,
    attempts: i32,
    automatic_attempts: i32,
    error: Option<String>,
    #[serde(default)]
    files: Vec<GqlFileEntry>,
}

#[derive(Clone, Debug, serde::Deserialize, juniper::GraphQLObject)]
struct GqlScheduledPostPage {
    posts: Vec<GqlScheduledPost>,
    has_more: bool,
}

#[derive(serde::Serialize, serde::Deserialize, juniper::GraphQLInputObject)]
#[graphql(name = "SchedulePostInput")]
struct GqlSchedulePostInput {
    id: Uuid,
    item_id: Uuid,
    parent_id: Option<Uuid>,
    expected_revision: i32,
    html: String,
    format: Option<String>,
    scheduled_at: String,
    #[serde(default)]
    attachments: Vec<GqlScheduledAttachment>,
}

#[derive(serde::Serialize, serde::Deserialize, juniper::GraphQLInputObject)]
struct GqlScheduledAttachment {
    id: Uuid,
    name: String,
    content: Vec<i32>,
}

#[derive(serde::Serialize, serde::Deserialize, juniper::GraphQLInputObject)]
#[graphql(name = "EditScheduledPostInput")]
struct GqlEditScheduledPostInput {
    id: Uuid,
    expected_revision: i32,
    html: String,
    format: Option<String>,
}

#[derive(serde::Serialize, juniper::GraphQLInputObject)]
#[graphql(name = "StartPalTurnInput")]
struct GqlStartPalTurn {
    chat_id: Uuid,
    turn_id: Uuid,
    title: String,
    prompt: String,
}

#[derive(juniper::GraphQLObject)]
struct GqlPalTurn {
    id: Uuid,
    chat_id: Uuid,
    state: String,
    error_code: Option<String>,
    error_message: Option<String>,
}

impl From<pal::PalTurn> for GqlPalTurn {
    fn from(turn: pal::PalTurn) -> Self {
        Self {
            id: turn.id,
            chat_id: turn.chat_id,
            state: turn.state,
            error_code: turn.error_code,
            error_message: turn.error_message,
        }
    }
}

#[derive(juniper::GraphQLObject)]
struct GqlPalMessage {
    id: Uuid,
    role: String,
    body: String,
}

#[derive(juniper::GraphQLObject)]
struct GqlPalChat {
    id: Uuid,
    title: String,
    messages: Vec<GqlPalMessage>,
    turns: Vec<GqlPalTurn>,
}

impl From<pal::PalChat> for GqlPalChat {
    fn from(chat: pal::PalChat) -> Self {
        Self {
            id: chat.id,
            title: chat.title,
            messages: chat
                .messages
                .into_iter()
                .map(|message| GqlPalMessage {
                    id: message.id,
                    role: message.role,
                    body: message.body,
                })
                .collect(),
            turns: chat.turns.into_iter().map(GqlPalTurn::from).collect(),
        }
    }
}

fn pal_error(error: pal::PalError) -> FieldError<DefaultScalarValue> {
    match error {
        pal::PalError::Database(error) => {
            log::error!("pal store failed sqlstate={:?}", error.code());
            internal()
        }
        pal::PalError::Jobs(error) => {
            log::error!("pal job queue failed: {error}");
            internal()
        }
        pal::PalError::Rejected(message) => {
            FieldError::new(message, graphql_value!({ "http": 422 }))
        }
        pal::PalError::Provider(code, message) => FieldError::new(
            format!("{code}: {message}"),
            graphql_value!({ "http": 502 }),
        ),
    }
}

fn payload<T: DeserializeOwned>(text: String) -> FieldResult<T> {
    serde_json::from_str(&text).map_err(|_| internal())
}

fn i32_revision(value: i64) -> FieldResult<i32> {
    i32::try_from(value).map_err(|_| internal())
}

fn board_state(value: String) -> GqlResourceState {
    match value.as_str() {
        "archived" => GqlResourceState::Archived,
        "deleted" => GqlResourceState::Deleted,
        "staging" => GqlResourceState::Staging,
        _ => GqlResourceState::Active,
    }
}

fn encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn internal() -> FieldError<DefaultScalarValue> {
    FieldError::new(
        "We couldn't complete that request. Please try again.",
        graphql_value!({ "http": 500 }),
    )
}

fn scheduled_item_board(context: &GraphqlContext, item: Uuid) -> FieldResult<Uuid> {
    let mut db = context.db.lock().map_err(|_| internal())?;
    db.query_opt("SELECT board_id FROM board_items WHERE id=$1", &[&item])
        .map_err(|_| internal())?
        .map(|row| row.get(0))
        .ok_or_else(|| status_error(ApiError::Status(404)))
}

fn scheduled_location(context: &GraphqlContext, id: Uuid) -> FieldResult<(Uuid, Uuid)> {
    let mut db = context.db.lock().map_err(|_| internal())?;
    db.query_opt(
        "SELECT board_id,item_id FROM scheduled_updates WHERE id=$1",
        &[&id],
    )
    .map_err(|_| internal())?
    .map(|row| (row.get(0), row.get(1)))
    .ok_or_else(|| status_error(ApiError::Status(404)))
}

fn table_error(error: boardcraft_board::views::ViewError) -> FieldError {
    use boardcraft_board::views::ViewError;
    match error {
        ViewError::Validation(code) => {
            FieldError::new(code, graphql_value!({"http":422,"code":code}))
        }
        ViewError::Database(error) => {
            log::error!("table projection sqlstate={:?}", error.code());
            internal()
        }
        error => status_error(ApiError::Status(crate::view_error(error))),
    }
}
fn table_query_input(
    tx: &mut postgres::Transaction<'_>,
    board: BoardId,
    actor: Uuid,
    view_id: Option<Uuid>,
    settings: Option<String>,
    search: &str,
    filters: &ViewFilters,
) -> FieldResult<boardcraft_board::views::TableViewQuery> {
    use boardcraft_board::views::*;
    let mut input = TableViewQuery {
        view_id,
        settings: settings
            .map(|raw| serde_json::from_str(&raw).map_err(|_| bad_input()))
            .transpose()?,
    };
    if !search.is_empty() || *filters != ViewFilters::default() {
        let catalog = read_catalog(tx, board, actor).map_err(table_error)?;
        let saved = catalog
            .views
            .iter()
            .find(|view| view.id == view_id.unwrap_or(catalog.selected_view_id))
            .ok_or_else(|| status_error(ApiError::Status(404)))?;
        let mut effective = input
            .settings
            .take()
            .or_else(|| saved.settings.clone())
            .ok_or_else(|| table_error(ViewError::Validation("view_legacy_settings")))?;
        if !search.is_empty() {
            effective.search = search.into();
        }
        if filters.include_empty_status {
            return Err(table_error(ViewError::Validation("view_legacy_settings")));
        }
        if !filters.group_ids.is_empty() {
            effective.group_ids = filters.group_ids.clone();
        }
        if !filters.status_values.is_empty() {
            let id:Uuid=tx.query_opt("SELECT id FROM board_columns WHERE board_id=$1 AND kind='status' AND state=0 ORDER BY position,id LIMIT 1",&[&board.as_uuid()]).map_err(|_|internal())?.ok_or_else(bad_input)?.get(0);
            let mut filter = ViewFilter::new(id.to_string(), ViewFilterOperator::Equals);
            filter.values = filters.status_values.clone();
            effective.filters.push(filter);
        }
        input.settings = Some(effective);
    }
    Ok(input)
}

fn main_table_search(search: Option<&str>) -> FieldResult<&str> {
    let search = search.unwrap_or_default();
    if search.encode_utf16().count() > 240 {
        return Err(bad_input());
    }
    Ok(search.trim())
}

#[derive(juniper::GraphQLInputObject)]
struct GqlViewFilters {
    status_values: Vec<String>,
    include_empty_status: bool,
    group_ids: Vec<String>,
}

fn main_table_filters(input: Option<GqlViewFilters>) -> FieldResult<ViewFilters> {
    let Some(input) = input else {
        return Ok(ViewFilters::default());
    };
    if input.status_values.len() > 256
        || input.group_ids.len() > 256
        || input
            .status_values
            .iter()
            .chain(&input.group_ids)
            .any(|key| key.contains('\0'))
    {
        return Err(bad_input());
    }
    Ok(ViewFilters {
        status_values: input.status_values,
        include_empty_status: input.include_empty_status,
        group_ids: input.group_ids,
    })
}

fn bad_input() -> FieldError<DefaultScalarValue> {
    FieldError::new(
        "The request could not be read.",
        graphql_value!({ "http": 400 }),
    )
}

/// Report the same status and typed validation code the HTTP routes use.
fn status_error(error: ApiError) -> FieldError<DefaultScalarValue> {
    let (status, code) = error.wire();
    let message = match (&error, status) {
        (
            ApiError::FormulaInvalid(message)
            | ApiError::MirrorInvalid(message)
            | ApiError::ItemImportRejected(_, message)
            | ApiError::FormRejected(_, _, message),
            _,
        ) => message.as_str(),
        (
            ApiError::TimeTrackingRejected(_, message)
            | ApiError::ExtractionInvalid(message)
            | ApiError::ExtractionRejected(_, message)
            | ApiError::ExtractionUnavailable(message),
            _,
        ) => message,
        (ApiError::DependencyCycle, _) => {
            "This dependency would create a cycle. Choose another item."
        }
        (ApiError::DependencyExists, _) => "This board already has an active Dependency column.",
        (ApiError::SelectionRejected(code), _) => selection::message(code),
        (ApiError::ViewRejected(code), _) => boardcraft_client::ViewValidation::from_code(code)
            .map_or("The view settings were rejected.", |reason| {
                reason.message()
            }),
        (_, 401) => "Sign in to continue.",
        (_, 403) => "This action is not available.",
        (_, 404) => "This record is unavailable.",
        (_, 409) => "This record changed. Reload and try again.",
        (_, 413) => "The request is too large.",
        (_, 422) => "The draft was rejected.",
        _ => "We couldn't complete that request. Please try again.",
    };
    match code {
        Some(code) => FieldError::new(
            message,
            graphql_value!({ "http": status as i32, "code": code }),
        ),
        None => FieldError::new(message, graphql_value!({ "http": status as i32 })),
    }
}

/// Serve a standard POST GraphQL request through the existing tiny_http host.
/// Authentication is resolved before Juniper executes, so malformed tokens
/// retain the host's normal 401 response instead of becoming field data.
pub(crate) fn route(
    config: &Config,
    req: &mut dyn WireRequest,
    scoped_board: BoardId,
    mode: Mode,
    actor: Result<access::Actor, u16>,
    hub: &realtime::Hub,
) -> ApiResult<ApiError> {
    if req.method() != &Method::Post {
        return Err(ApiError::Status(405));
    }
    let schema = schema();
    let request = read_request(req, &schema).map_err(ApiError::Status)?;
    if req.url().ends_with("/api/imports/graphql")
        && (mode == Mode::Scoped
            || !root_fields_allowed(&request, &schema, |name| {
                matches!(
                    name,
                    "__typename"
                        | "importedItemRelationships"
                        | "importedRelationshipSummary"
                        | "csvImport"
                        | "csvImports"
                        | "importPreview"
                        | "validateItemImport"
                        | "importSpreadsheetItems"
                        | "resolveImportedBoardRelationships"
                        | "resolveImportedColumnRelationships"
                        | "importMondayAccount"
                        | "mondayAccountProgress"
                        | "mondayAccountCatalog"
                        | "mondayAccountDetails"
                        | "mondayAccountFile"
                        | "uploadMondayAccountChunk"
                )
            }))
    {
        return Err(ApiError::Status(403));
    }
    execute(config, scoped_board, mode, actor, hub, request, schema)
}

pub(super) fn compatible_request(
    config: &Config,
    board: BoardId,
    mode: Mode,
    actor: access::Actor,
    hub: &realtime::Hub,
    request: GraphQLRequest<DefaultScalarValue>,
) -> ApiResult<ApiError> {
    execute(config, board, mode, Ok(actor), hub, request, schema())
}

pub(super) fn monday_fields(request: &GraphQLRequest<DefaultScalarValue>) -> bool {
    root_fields_allowed(request, &schema(), |name| {
        matches!(
            name,
            "boards"
                | "users"
                | "items"
                | "next_items_page"
                | "create_item"
                | "change_simple_column_value"
                | "change_multiple_column_values"
                | "delete_item"
                | "create_update"
                | "add_file_to_update"
                | "__schema"
                | "__type"
                | "__typename"
        )
    })
}

fn execute(
    config: &Config,
    scoped_board: BoardId,
    mode: Mode,
    actor: Result<access::Actor, u16>,
    hub: &realtime::Hub,
    request: GraphQLRequest<DefaultScalarValue>,
    schema: Schema,
) -> ApiResult<ApiError> {
    // GraphQL uses POST for both reads and writes. Inspect the selected operation,
    // so page queries can overlap while mutations retain serialized execution.
    // Account publication uses a private transaction and per-owner advisory
    // lock. Its progress and cancellation must remain reachable while it runs.
    // A mixed operation still serializes all of its ordinary writes.
    let _mutation =
        if is_mutation_request(&request, &schema) && !account_import_only(&request, &schema) {
            Some(hub.mutations.lock().map_err(|_| ApiError::Status(503))?)
        } else {
            None
        };

    let mut db = config.connect(NoTls).map_err(|error| {
        log::error!("connect for GraphQL request: {error}");
        ApiError::Status(503)
    })?;
    let actor = actor.map_err(ApiError::Status)?;
    let mut tx = db.transaction().map_err(|error| {
        log::error!("begin GraphQL authentication: {error}");
        ApiError::Status(503)
    })?;
    let account = crate::api_keys::admit(&mut tx, &actor).map_err(ApiError::Status)?;
    if account.role == boardcraft_account::Role::Guest && !guest_request(&request, &schema) {
        return Err(ApiError::Status(403));
    }
    tx.commit().map_err(|error| {
        log::error!("commit GraphQL authentication: {error}");
        ApiError::Status(503)
    })?;
    let context = GraphqlContext {
        db: Mutex::new(db),
        config: config.clone(),
        actor,
        account,
        board: scoped_board,
        mode,
        hub: hub.clone(),
        metadata: Mutex::new(None),
        status_label_revisions: Mutex::new(Vec::new()),
    };
    let response = request.execute_sync(&schema, &context);
    let mut body = serde_json::to_value(&response).unwrap_or(Value::Null);
    if let Value::Object(ref mut map) = body {
        let mut boardcraft = serde_json::Map::new();
        if let Some(metadata) = context
            .metadata
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        {
            boardcraft.insert("editable".into(), Value::Bool(metadata.can_edit));
            boardcraft.insert("manageable".into(), Value::Bool(metadata.owner));
            if let Some((board_revision, view_revision)) = metadata.revision {
                boardcraft.insert("boardRevision".into(), Value::from(board_revision));
                boardcraft.insert("viewRevision".into(), Value::from(view_revision));
            }
        }
        // With aliased writes, a single response receipt would be ambiguous.
        if let Ok(receipts) = context.status_label_revisions.lock()
            && let [revisions] = receipts.as_slice()
        {
            boardcraft.insert("statusLabelRevisions".into(), serde_json::json!(revisions));
        }
        if !boardcraft.is_empty() {
            map.insert(
                "extensions".into(),
                serde_json::json!({"boardcraft": boardcraft}),
            );
        }
    }
    Ok((
        serde_json::to_vec(&body).expect("serializable GraphQL response"),
        None,
    ))
}

fn read_request(
    req: &mut dyn WireRequest,
    schema: &Schema,
) -> Result<GraphQLRequest<DefaultScalarValue>, u16> {
    if crate::web_session::one(req, "Content-Type")?.and_then(|value| value.split(';').next())
        != Some("application/json")
    {
        return Err(415);
    }
    let body = crate::read_body(
        req,
        boardcraft_client::POST_ATTACHMENTS_LIMIT as u64 * 4 + 24 * 1024 * 1024,
    )?;
    let request: GraphQLRequest<DefaultScalarValue> =
        serde_json::from_slice(&body).map_err(|_| {
            if body.len() > 1024 * 1024 {
                413u16
            } else {
                400u16
            }
        })?;
    let composer_request = is_composer_request(&request, schema);
    let zip_chunk = body.len() <= 2 * 1024 * 1024
        && root_fields_allowed(&request, schema, |field| {
            field == "uploadMondayAccountChunk"
        });
    if (body.len() > crate::MAP_SETTINGS_REQUEST_LIMIT as usize && !composer_request)
        || (body.len() > 1024 * 1024
            && !composer_request
            && !zip_chunk
            && !is_large_map_request(&request, schema))
    {
        return Err(413);
    }
    Ok(request)
}

fn account_import_only(request: &GraphQLRequest<DefaultScalarValue>, schema: &Schema) -> bool {
    root_fields_allowed(request, schema, |field| {
        matches!(field, "importMondayAccount" | "mondayAccountProgress")
    })
}

fn is_mutation_request(request: &GraphQLRequest<DefaultScalarValue>, schema: &Schema) -> bool {
    use juniper::{Definition, OperationType};
    let Ok(document) = juniper::parser::parse_document_source(&request.query, &schema.schema)
    else {
        return false; // Juniper rejects malformed documents without executing them.
    };
    document.iter().any(|definition| {
        let Definition::Operation(operation) = definition else {
            return false;
        };
        request
            .operation_name
            .as_deref()
            .is_none_or(|name| operation.item.name.as_ref().map(|name| name.item) == Some(name))
            && operation.item.operation_type == OperationType::Mutation
    })
}

fn is_composer_request(request: &GraphQLRequest<DefaultScalarValue>, schema: &Schema) -> bool {
    use juniper::{Definition, OperationType, Selection};
    let Ok(document) = juniper::parser::parse_document_source(&request.query, &schema.schema)
    else {
        return false;
    };
    let [Definition::Operation(operation)] = document.as_slice() else {
        return false;
    };
    let [Selection::Field(field)] = operation.item.selection_set.as_slice() else {
        return false;
    };
    operation.item.operation_type == OperationType::Mutation
        && matches!(field.item.name.item, "saveItemPost" | "schedulePost")
}

fn is_large_map_request(request: &GraphQLRequest<DefaultScalarValue>, schema: &Schema) -> bool {
    use juniper::{Definition, OperationType, Selection};

    let Ok(document) = juniper::parser::parse_document_source(&request.query, &schema.schema)
    else {
        return false;
    };
    // A larger envelope is only for one operation carrying canonical view settings.
    // additional aliased fields, other operations and root fragments cannot admit an
    // unrelated large write under a view settings allowance.
    let [Definition::Operation(operation)] = document.as_slice() else {
        return false;
    };
    let [Selection::Field(field)] = operation.item.selection_set.as_slice() else {
        return false;
    };
    matches!(
        (operation.item.operation_type, field.item.name.item),
        (
            OperationType::Mutation,
            "saveMapView" | "saveVisualView" | "saveBoardView"
        ) | (
            OperationType::Query,
            "mapReport"
                | "visualReport"
                | "chartReport"
                | "viewFacets"
                | "board"
                | "mainTableWindow"
                | "groupSelection"
                | "rangeSelection"
        )
    )
}

impl GraphqlContext {
    fn with_chat<T>(
        &self,
        write: bool,
        operation: impl FnOnce(&mut Transaction<'_>, &Account) -> FieldResult<T>,
    ) -> FieldResult<T> {
        if self.mode == Mode::Scoped {
            return Err(status_error(ApiError::Status(404)));
        }
        let mut db = self.db.lock().map_err(|_| internal())?;
        let mut tx = db
            .build_transaction()
            .isolation_level(if write {
                postgres::IsolationLevel::ReadCommitted
            } else {
                postgres::IsolationLevel::RepeatableRead
            })
            .start()
            .map_err(|_| internal())?;
        let account = self
            .actor
            .resolve(&mut tx)
            .map_err(|s| status_error(s.into()))?;
        if write && account.role.is_read_only() {
            return Err(status_error(ApiError::Status(403)));
        }
        let result = operation(&mut tx, &account)?;
        tx.commit().map_err(|_| internal())?;
        Ok(result)
    }
}

fn chat_channels(
    tx: &mut Transaction<'_>,
    account: &Account,
    workspace: Option<Uuid>,
    skip: i32,
    take: i32,
    search: &str,
) -> FieldResult<Vec<ChatChannel>> {
    if !(1..=100).contains(&take)
        || !(0..=100000).contains(&skip)
        || search.encode_utf16().count() > 160
        || search.contains('\0')
    {
        return Err(bad_input());
    }
    let sql=format!("SELECT w.id,w.name,left(m.body,160),to_char(m.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
        FROM workspaces w LEFT JOIN LATERAL (
            SELECT body,created_at FROM workspace_chat_messages WHERE workspace_id=w.id AND deleted_at IS NULL ORDER BY sequence DESC LIMIT 1
        ) m ON true WHERE {} AND ($2::uuid IS NULL OR w.id=$2) AND strpos(lower(w.name),lower($3))>0
        ORDER BY w.position,w.id LIMIT $4 OFFSET $5", access::workspace_visible(""));
    Ok(tx
        .query(
            &sql,
            &[
                &account.id,
                &workspace,
                &search.trim(),
                &i64::from(take + 1),
                &i64::from(skip),
            ],
        )
        .map_err(|_| internal())?
        .into_iter()
        .map(|r| ChatChannel {
            workspace_id: r.get(0),
            name: r.get(1),
            can_send: !account.role.is_read_only(),
            latest_message_text: r.get(2),
            latest_message_at: r.get(3),
        })
        .collect())
}

const CHAT_FIELDS: &str = "id,workspace_id,sequence,author_id,author_name,body,
    to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
    to_char(deleted_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')";
fn chat_message(r: postgres::Row, account: &Account) -> ChatMessage {
    let author: Uuid = r.get(3);
    let deleted_at: Option<String> = r.get(7);
    ChatMessage {
        id: r.get(0),
        workspace_id: r.get(1),
        sequence: r.get(2),
        author_id: author.to_string(),
        author_name: r.get(4),
        text: r.get(5),
        created_at: r.get(6),
        can_delete: deleted_at.is_none()
            && !account.role.is_read_only()
            && (account.role == boardcraft_account::Role::Owner || author == account.id),
        deleted_at,
    }
}
fn lock_chat(tx: &mut Transaction<'_>, account: &Account, workspace: Uuid) -> FieldResult<()> {
    let sql = format!(
        "SELECT w.id FROM workspaces w WHERE w.id=$2 AND {} FOR UPDATE OF w",
        access::workspace_visible("FOR SHARE")
    );
    tx.query_opt(&sql, &[&account.id, &workspace])
        .map_err(|_| internal())?
        .ok_or_else(|| status_error(ApiError::Status(404)))?;
    Ok(())
}

// Authorize the selected root fields, including aliases and named/inline fragments.
// Nested fields use the selected resource's existing authorization.
fn root_fields_allowed(
    request: &GraphQLRequest<DefaultScalarValue>,
    schema: &Schema,
    allowed: impl Fn(&str) -> bool,
) -> bool {
    use juniper::{Definition, Selection};
    let Ok(doc) = juniper::parser::parse_document_source(&request.query, &schema.schema) else {
        return false;
    };
    let mut pending = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in &doc {
        if let Definition::Operation(op) = d
            && request
                .operation_name
                .as_deref()
                .is_none_or(|n| op.item.name.as_ref().is_some_and(|s| s.item == n))
        {
            pending.extend(op.item.selection_set.iter());
        }
    }
    while let Some(selection) = pending.pop() {
        match selection {
            Selection::InlineFragment(f) => pending.extend(f.item.selection_set.iter()),
            Selection::FragmentSpread(f) => {
                if seen.insert(f.item.name.item) {
                    for d in &doc {
                        if let Definition::Fragment(def) = d
                            && def.item.name.item == f.item.name.item
                        {
                            pending.extend(def.item.selection_set.iter())
                        }
                    }
                }
            }
            Selection::Field(f) => {
                if !allowed(f.item.name.item) {
                    return false;
                }
            }
        }
    }
    true
}

fn guest_request(request: &GraphQLRequest<DefaultScalarValue>, schema: &Schema) -> bool {
    root_fields_allowed(request, schema, |name| {
        matches!(
            name,
            // accountDirectory returns an explicit Guest denial for every action.
            "__typename"
                | "accountDirectory"
                | "apiVersion"
                | "navigation"
                | "workspaceDetails"
                | "home"
                | "personalProfile"
                | "theme"
                | "currentUser"
                | "accountProfile"
                | "groupItems"
                | "selectedItems"
                | "subitems"
                | "board"
                | "boardRecord"
                | "mainTableWindow"
                | "mainTableItem"
                | "groupSelection"
                | "rangeSelection"
                | "savedViews"
                | "selectView"
                | "notificationUnreadCount"
                | "viewCatalog"
                | "chartReport"
                | "mapReport"
                | "visualReport"
                | "viewFacets"
                | "columns"
                | "statusTable"
                | "statusLabels"
                | "itemConversation"
                | "conversationReplies"
                | "linkedUpdate"
                | "itemFiles"
                | "scheduledPosts"
                | "boardFileColumn"
                | "boardLog"
                | "boardRevisionEntries"
                | "itemRevisionEntries"
                | "boardLastViewed"
                | "boardActivityUpdates"
                | "exportBoardActivity"
                | "boardActivity"
                | "itemActivity"
                | "capturedItemActivity"
                | "connectionCell"
                | "connectionPreview"
                | "postSeen"
                | "notificationInbox"
                | "reactionTypes"
                | "dontMiss"
                | "dontMissThread"
                | "setDontMissRead"
                | "searchHomeJson"
                | "globalSearchJson"
                | "searchSuggestionsJson"
                | "searchWorkspaceChoicesJson"
                | "exportGlobalSearchJson"
                | "recordSearchVisit"
                | "recordSearchWorkspaceVisit"
                | "exportGlobalSearch"
                | "searchHome"
                | "globalSearch"
                | "searchSuggestions"
                | "quickSearch"
                | "searchWorkspaceChoices"
                | "recordQuickSearchVisit"
                | "recordBoardVisit"
                | "setBoardFavorite"
                | "markNotificationsSeen"
                | "selectBoardView"
        )
    })
}

pub(super) fn matches_operation(query: &str, name: Option<&str>, write: bool) -> bool {
    use juniper::{Definition, OperationType};
    let schema = schema();
    let Ok(doc) = juniper::parser::parse_document_source(query, &schema.schema) else {
        return false;
    };
    let mut operations = doc.iter().filter_map(|d| match d {
        Definition::Operation(op)
            if name.is_none_or(|n| op.item.name.as_ref().is_some_and(|s| s.item == n)) =>
        {
            Some(op.item.operation_type)
        }
        _ => None,
    });
    operations.next()
        == Some(if write {
            OperationType::Mutation
        } else {
            OperationType::Query
        })
        && operations.next().is_none()
}

#[cfg(test)]
mod map_admission_tests {
    use super::*;

    #[test]
    fn account_import_progress_can_run_during_publication_but_mixed_writes_serialize() {
        let schema = schema();
        for (query, expected) in [
            (
                "mutation { importMondayAccount(fileName:\"export.zip\",subdomain:\"demo\",skipExisting:false) }",
                true,
            ),
            (
                "mutation { status:mondayAccountProgress(cancel:true) }",
                true,
            ),
            (
                "mutation { mondayAccountProgress(cancel:false) ...Changes } fragment Changes on Mutation { setBoardFavorite }",
                false,
            ),
        ] {
            let request = GraphQLRequest::new(query.into(), None, None);
            assert!(is_mutation_request(&request, &schema));
            assert_eq!(account_import_only(&request, &schema), expected);
        }
    }

    #[test]
    fn mutation_lane_uses_the_selected_operation_and_ignores_query_text() {
        let schema = schema();
        let document = "query Read { __typename } mutation Write { __typename }";
        for (query, operation, expected) in [
            ("{ __typename }", None, false),
            ("query { __typename } # mutation", None, false),
            ("mutation { __typename }", None, true),
            (document, Some("Read"), false),
            (document, Some("Write"), true),
            (document, None, true),
            (document, Some("Missing"), false),
            (
                "mutation { ...Write } fragment Write on Mutation { __typename }",
                None,
                true,
            ),
            ("mutation {", None, false),
        ] {
            let request = GraphQLRequest::new(query.into(), operation.map(str::to_owned), None);
            assert_eq!(is_mutation_request(&request, &schema), expected, "{query}");
        }
    }

    #[test]
    fn composer_attachment_envelopes_only_admit_one_post_save() {
        let schema = schema();
        let save = "saveItemPost(boardId: \"00000000-0000-4000-8000-000000000001\", itemId: \"00000000-0000-4000-8000-000000000002\", input: \"{}\") { itemId }";
        assert!(is_composer_request(
            &GraphQLRequest::new(format!("mutation {{ {save} }}"), None, None),
            &schema
        ));
        for document in [
            format!("mutation {{ {save} other: {save} }}"),
            format!("query {{ {save} }}"),
            format!("mutation {{ ...Write }} fragment Write on Mutation {{ {save} }}"),
        ] {
            assert!(!is_composer_request(
                &GraphQLRequest::new(document, None, None),
                &schema
            ));
        }
    }

    #[test]
    fn larger_graphql_envelopes_only_admit_a_single_view_settings_operation() {
        let schema = schema();
        for document in [
            "mutation { saveBoardView(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } }",
            "query { board(boardId: \"00000000-0000-4000-8000-000000000001\", viewSettings: \"{}\") { issues } }",
            "query { mainTableWindow(boardId: \"00000000-0000-4000-8000-000000000001\", offset:0, limit:1, viewSettings: \"{}\") { offset } }",
            "query { groupSelection(boardId: \"00000000-0000-4000-8000-000000000001\", groupId: \"main\", viewSettings: \"{}\") { groupId } }",
            "query { rangeSelection(boardId: \"00000000-0000-4000-8000-000000000001\", anchorId: \"00000000-0000-4000-8000-000000000002\", targetId: \"00000000-0000-4000-8000-000000000003\", viewSettings: \"{}\") { anchorId } }",
            "query { chartReport(boardId: \"00000000-0000-4000-8000-000000000001\", viewId: \"00000000-0000-4000-8000-000000000002\", input: \"{}\") { viewId } }",
            "mutation { saveMapView(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } }",
            "query { mapReport(boardId: \"00000000-0000-4000-8000-000000000001\", viewId: \"00000000-0000-4000-8000-000000000002\", input: \"{}\") { matchedItems } }",
            "query { viewFacets(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { matchedItems } }",
        ] {
            assert!(is_large_map_request(
                &GraphQLRequest::new(document.into(), None, None),
                &schema
            ));
        }
        for document in [
            "query { viewPrincipals(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } }",
            "mutation { renameItem(boardId: \"00000000-0000-4000-8000-000000000001\", itemId: \"00000000-0000-4000-8000-000000000002\", input: \"{}\") { id } }",
            "mutation { saveMapView(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } other: saveBoardView(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } }",
            "mutation { ...Write } fragment Write on Mutation { saveMapView(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } }",
            "mutation A { saveMapView(boardId: \"00000000-0000-4000-8000-000000000001\", input: \"{}\") { id } } query B { __typename }",
        ] {
            assert!(!is_large_map_request(
                &GraphQLRequest::new(document.into(), None, None),
                &schema
            ));
        }

        for (field, expected) in [("mapReport", true), ("viewPrincipals", false)] {
            let document = format!(
                "query($input:String!) {{ {field}(boardId: \"00000000-0000-4000-8000-000000000001\", {}input: $input) {{ {} }} }}",
                if field == "mapReport" {
                    "viewId: \"00000000-0000-4000-8000-000000000002\", "
                } else {
                    ""
                },
                if field == "mapReport" {
                    "matchedItems"
                } else {
                    "id"
                }
            );
            let envelope = serde_json::json!({"query": document, "variables": {"input": "x".repeat(1024 * 1024)}});
            let mut request = BufferedRequest::post("/graphql").json(&envelope).unwrap();
            let result = read_request(&mut request, &schema);
            if expected {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err(), 413);
            }
        }
    }
}
