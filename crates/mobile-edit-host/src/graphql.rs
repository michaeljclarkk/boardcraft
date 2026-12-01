//! The first typed GraphQL surface for the host.
//!
//! The field names follow the reference app's `Query.board(boardId:)` contract.  This
//! baseline intentionally implements only the protected board snapshot data
//! that this host can serve today; mutation and subscription roots remain
//! empty until their corresponding host operations are ported.

use std::sync::Mutex;

use boardcraft_account::Account;
use boardcraft_board::{BoardId, store};
use juniper::http::GraphQLRequest;
use juniper::{
    DefaultScalarValue, EmptyMutation, EmptySubscription, FieldError, FieldResult, GraphQLObject,
    RootNode, graphql_object, graphql_value,
};
use postgres::{Client, Config, NoTls};
use tiny_http::{Method, Request};
use uuid::Uuid;

use crate::{ApiResult, Mode, ReadMetadata, access};

type Schema = RootNode<Query, EmptyMutation<GraphqlContext>, EmptySubscription<GraphqlContext>>;

/// Per-request context. The connection is owned here so each resolver can use
/// the existing synchronous store without introducing a second server or an
/// unsafe borrowed connection into Juniper's concrete context type.
pub(crate) struct GraphqlContext {
    db: Mutex<Client>,
    account: Account,
    scoped_board: BoardId,
    mode: Mode,
}

impl juniper::Context for GraphqlContext {}

#[derive(GraphQLObject)]
#[graphql(description = "The board identity and current revision.")]
struct BoardRecord {
    id: Uuid,
    revision: i32,
}

#[derive(GraphQLObject)]
#[graphql(description = "A readable board item.")]
struct WorkItem {
    id: Uuid,
    board_id: Uuid,
    group_id: String,
    name: String,
    revision: i32,
}

#[derive(GraphQLObject)]
#[graphql(description = "The currently readable board snapshot.")]
struct BoardSnapshot {
    board: BoardRecord,
    items: Vec<WorkItem>,
}

struct Query;

#[graphql_object(context = GraphqlContext)]
impl Query {
    /// Version metadata for clients that need to gate optional fields.
    fn api_version() -> &'static str {
        "boardcraft-graphql-baseline"
    }

    /// The reference app's board read entry point, limited to the host's typed snapshot.
    fn board(context: &GraphqlContext, board_id: Option<Uuid>) -> FieldResult<BoardSnapshot> {
        let requested = board_id.unwrap_or_else(|| context.scoped_board.as_uuid());
        context.read_board(requested)
    }
}

fn schema() -> Schema {
    RootNode::new(Query, EmptyMutation::new(), EmptySubscription::new())
}

impl GraphqlContext {
    fn read_board(&self, requested: Uuid) -> FieldResult<BoardSnapshot> {
        let board = BoardId::new(requested).ok_or_else(|| gql_error("NOT_FOUND"))?;
        let operation = if self.mode == Mode::Scoped {
            if board != self.scoped_board {
                // Keep scoped hosts from turning this endpoint into a catalogue.
                return Err(gql_error("NOT_FOUND"));
            }
            access::Operation::ScopedRead
        } else {
            access::Operation::SelectedRead
        };

        let mut db = self.db.lock().map_err(|_| gql_error("INTERNAL"))?;
        let mut tx = db
            .transaction()
            .map_err(|error| database_error("begin board GraphQL read", error))?;
        access::authorize(&mut tx, &self.account, board, operation).map_err(status_error)?;

        let (revision, _, groups) =
            store::load_main_table(&mut tx, board).map_err(|error| match error {
                store::GroupReadError::Missing => gql_error("NOT_FOUND"),
                store::GroupReadError::TooLarge => gql_error("INTERNAL"),
                store::GroupReadError::Database(error) => {
                    database_error("load board GraphQL read", error)
                }
            })?;

        let mut items = Vec::new();
        for group in groups {
            for item in group.items {
                items.push(WorkItem {
                    id: item.id.as_uuid(),
                    board_id: requested,
                    group_id: group.id.clone(),
                    name: item.title,
                    revision: revision_value(item.revision)?,
                });
            }
        }
        tx.commit()
            .map_err(|error| database_error("commit board GraphQL read", error))?;

        Ok(BoardSnapshot {
            board: BoardRecord {
                id: requested,
                revision: revision_value(revision)?,
            },
            items,
        })
    }
}

fn revision_value(value: i64) -> FieldResult<i32> {
    value.try_into().map_err(|_| gql_error("INTERNAL"))
}

fn gql_error(code: &'static str) -> FieldError<DefaultScalarValue> {
    let message = match code {
        "NOT_FOUND" => "This board is unavailable.",
        "INTERNAL" => "We couldn't complete that request. Please try again.",
        _ => "The request could not be authorized.",
    };
    FieldError::new(message, graphql_value!({ "code": code }))
}

fn status_error(status: u16) -> FieldError<DefaultScalarValue> {
    match status {
        403 => gql_error("NOT_FOUND"),
        503 => gql_error("INTERNAL"),
        _ => gql_error("UNAUTHENTICATED"),
    }
}

fn database_error(
    operation: &'static str,
    error: postgres::Error,
) -> FieldError<DefaultScalarValue> {
    log::error!("{operation}: sqlstate={:?}", error.code());
    gql_error("INTERNAL")
}

/// Serve a standard POST GraphQL request through the existing tiny_http host.
/// Authentication is resolved before Juniper executes, so malformed tokens
/// retain the host's normal 401 response instead of becoming field data.
pub(crate) fn route(
    config: &Config,
    req: &mut Request,
    scoped_board: BoardId,
    mode: Mode,
    actor: Result<access::Actor, u16>,
) -> ApiResult<u16> {
    if req.method() != &Method::Post {
        return Err(405);
    }
    let request: GraphQLRequest<DefaultScalarValue> = crate::read_json_limit(req, 256 * 1024)?;

    let mut db = config.connect(NoTls).map_err(|error| {
        log::error!("connect for GraphQL request: {error}");
        503u16
    })?;
    let actor = actor?;
    let mut tx = db.transaction().map_err(|error| {
        log::error!("begin GraphQL authentication: {error}");
        503u16
    })?;
    let account = actor.resolve(&mut tx)?;
    tx.commit().map_err(|error| {
        log::error!("commit GraphQL authentication: {error}");
        503u16
    })?;

    let context = GraphqlContext {
        db: Mutex::new(db),
        account,
        scoped_board,
        mode,
    };
    let response = request.execute_sync(&schema(), &context);
    Ok((
        serde_json::to_vec(&response).expect("serializable GraphQL response"),
        None::<ReadMetadata>,
    ))
}
