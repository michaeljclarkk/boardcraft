//! Monday transport. Keys are admitted by the host; every resolver uses the
//! current account and the same board grants and transactional stores as the UI.
use crate::{ApiError, ApiResult, Mode, access, realtime, wire::WireRequest};
use boardcraft_account::{Account, Role};
use boardcraft_board::{BoardId, ItemId, automation, store};
use juniper::{
    DefaultScalarValue, EmptySubscription, FieldError, FieldResult, GraphQLInputObject,
    GraphQLObject, GraphQLScalar, ID, RootNode, graphql_object, graphql_value,
    http::GraphQLRequest,
};
use postgres::{Client, Config, NoTls, Transaction};
use serde_json::{Value, json};
use std::{sync::Mutex, time::SystemTime};
use tiny_http::Method;
use uuid::Uuid;
mod columns;
mod mutations;
mod upload;
use mutations::Mutation;

struct Context {
    db: Mutex<Client>,
    actor: access::Actor,
    origin: String,
    hub: realtime::Hub,
    file: Option<upload::Upload>,
}
impl juniper::Context for Context {}
fn error(code: &str, message: &str) -> FieldError {
    FieldError::new(message, graphql_value!({"code":code}))
}
fn invalid(message: &str) -> FieldError {
    error("VALIDATION", message)
}
fn missing() -> FieldError {
    error("NOT_FOUND", "Resource unavailable.")
}
fn db_error(_: impl std::fmt::Debug) -> FieldError {
    error("INTERNAL", "Could not complete the operation.")
}
fn denied() -> FieldError {
    error(
        "ACCESS",
        "You do not have permission to perform this action.",
    )
}
fn failed(status: u16) -> FieldError {
    match status {
        401 => error(
            "UNAUTHENTICATED",
            "Supply a valid API credential in Authorization.",
        ),
        403 => denied(),
        404 => missing(),
        409 => error("CONFLICT", "The item changed. Reload and retry."),
        400 | 422 => invalid("The supplied value is invalid."),
        _ => db_error(status),
    }
}
fn host_error(e: ApiError) -> FieldError {
    failed(e.wire().0)
}
fn bounds(limit: i32, page: i32, max: i32) -> FieldResult<i64> {
    let offset = (i64::from(page) - 1) * i64::from(limit);
    if !(1..=max).contains(&limit) || page < 1 || offset > 100000 {
        return Err(invalid(&format!(
            "Use a limit of 1–{max} and a valid one-based page."
        )));
    }
    Ok(offset)
}
fn numeric(id: &ID) -> FieldResult<i64> {
    id.parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| invalid("Supply positive numeric IDs."))
}
fn ids(input: Option<Vec<ID>>) -> FieldResult<Option<Vec<i64>>> {
    input
        .map(|list| {
            if list.len() > 100 {
                return Err(invalid("Request up to 100 IDs."));
            }
            list.iter().map(numeric).collect()
        })
        .transpose()
}
fn external(tx: &mut Transaction<'_>, kind: &str, id: Uuid) -> FieldResult<ID> {
    let args: &[&(dyn postgres::types::ToSql + Sync)] = &[&kind, &id];
    if matches!(kind, "item" | "board")
        && let Some(row) = tx
            .query_opt(
                "SELECT api_id FROM api_source_aliases WHERE kind=$1 AND resource_id=$2",
                args,
            )
            .map_err(db_error)?
    {
        return Ok(ID::new(row.get::<_, i64>(0).to_string()));
    }
    if let Some(row) = tx
        .query_opt(
            "SELECT api_id FROM api_identities WHERE kind=$1 AND resource_id=$2",
            args,
        )
        .map_err(db_error)?
    {
        return Ok(ID::new(row.get::<_, i64>(0).to_string()));
    }
    let row = tx.query_one("INSERT INTO api_identities(kind,resource_id) VALUES($1,$2) ON CONFLICT(kind,resource_id) DO UPDATE SET kind=EXCLUDED.kind RETURNING api_id", args).map_err(db_error)?;
    Ok(ID::new(row.get::<_, i64>(0).to_string()))
}
fn local(tx: &mut Transaction<'_>, kind: &str, id: &ID) -> FieldResult<Uuid> {
    tx.query_opt("SELECT resource_id FROM api_identities WHERE kind=$1 AND api_id=$2 UNION ALL SELECT resource_id FROM api_source_aliases WHERE kind=$1 AND api_id=$2", &[&kind, &numeric(id)?]).map_err(db_error)?.map(|r| r.get(0)).ok_or_else(missing)
}
fn authorize(
    tx: &mut Transaction<'_>,
    actor: &Account,
    board: Uuid,
    operation: access::Operation,
) -> FieldResult<BoardId> {
    let board = BoardId::new(board).ok_or_else(missing)?;
    access::authorize(tx, actor, board, operation).map_err(failed)?;
    Ok(board)
}
impl Context {
    fn transaction<T>(
        &self,
        f: impl FnOnce(&mut Transaction<'_>, &Account) -> FieldResult<T>,
    ) -> FieldResult<T> {
        let mut db = self.db.lock().map_err(|_| db_error(()))?;
        let mut tx = db.transaction().map_err(db_error)?;
        let actor = self.actor.resolve(&mut tx).map_err(failed)?;
        let result = f(&mut tx, &actor)?;
        tx.commit().map_err(db_error)?;
        Ok(result)
    }
}
#[derive(GraphQLObject)]
struct MondayAccount {
    id: ID,
    name: String,
}
#[derive(GraphQLObject)]
#[graphql(rename_all = "none")]
struct ApiUser {
    id: ID,
    name: String,
    title: Option<String>,
    email: Option<String>,
    created_at: String,
    account: MondayAccount,
}
fn user(tx: &mut Transaction<'_>, r: postgres::Row) -> FieldResult<ApiUser> {
    Ok(ApiUser {
        id: external(tx, "user", r.get(0))?,
        name: r.get(1),
        email: r.get(2),
        title: None,
        created_at: "1970-01-01T00:00:00Z".into(),
        account: MondayAccount {
            id: ID::new("1"),
            name: "Boardcraft".into(),
        },
    })
}
struct ApiBoard {
    native: Uuid,
    id: ID,
    name: String,
}
struct ApiGroup {
    board: Uuid,
    id: String,
    exposed: String,
    title: String,
}
#[derive(GraphQLObject)]
#[graphql(context=Context)]
struct MondayPage {
    cursor: Option<String>,
    items: Vec<ApiItem>,
}
#[derive(GraphQLInputObject)]
#[graphql(rename_all = "none")]
struct MondayRuleInput {
    column_id: String,
    compare_value: Vec<String>,
    operator: Option<String>,
}
#[derive(GraphQLInputObject)]
struct MondayQueryParametersInput {
    rules: Vec<MondayRuleInput>,
}
fn names(input: Option<MondayQueryParametersInput>) -> FieldResult<Vec<String>> {
    let Some(mut params) = input else {
        return Ok(Vec::new());
    };
    if let Some(rule) = params.rules.pop()
        && params.rules.is_empty()
        && rule.column_id == "name"
        && matches!(rule.operator.as_deref(), None | Some("any_of"))
        && (1..=50).contains(&rule.compare_value.len())
        && rule
            .compare_value
            .iter()
            .all(|n| n.encode_utf16().count() <= 255)
    {
        return Ok(rule.compare_value);
    }
    Err(invalid("Use one exact-name rule with 1–50 names."))
}
#[graphql_object(context=Context,rename_all="none")]
impl ApiBoard {
    fn id(&self) -> &ID {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn groups(&self, context: &Context, ids: Option<Vec<String>>) -> FieldResult<Vec<ApiGroup>> {
        if ids.as_ref().is_some_and(|i| i.len() > 500) {
            return Err(invalid("Request up to 500 groups."));
        }
        context.transaction(|tx, a| {
            authorize(tx, a, self.native, access::Operation::SelectedRead)?;
            Ok(tx.query("SELECT id,name,COALESCE(NULLIF(monday_source_key,''),id) FROM board_groups WHERE board_id=$1 AND active AND ($2::text[] IS NULL OR id=ANY($2) OR monday_source_key=ANY($2)) ORDER BY position,id LIMIT 500", &[&self.native, &ids]).map_err(db_error)?.into_iter().map(|r| ApiGroup { board: self.native, id: r.get(0), title: r.get(1), exposed: r.get(2) }).collect())
        })
    }
    fn subscribers(&self, context: &Context) -> FieldResult<Vec<ApiUser>> {
        context.transaction(|tx, a| {
            authorize(tx, a, self.native, access::Operation::SelectedRead)?;
            if a.role == Role::Guest {
                return Err(denied());
            }
            tx.query("SELECT a.id,a.username,NULLIF(a.email,'') FROM accounts a JOIN board_subscribers s ON a.id=s.account_id WHERE s.board_id=$1 AND a.active ORDER BY a.username,a.id LIMIT 100", &[&self.native]).map_err(db_error)?.into_iter().map(|r| user(tx, r)).collect()
        })
    }
    fn items_page(
        &self,
        context: &Context,
        #[graphql(default = 25)] limit: i32,
        cursor: Option<String>,
        query_params: Option<MondayQueryParametersInput>,
    ) -> FieldResult<MondayPage> {
        page(
            context,
            Some(self.native),
            None,
            limit,
            cursor,
            query_params,
        )
    }
}
#[graphql_object(context=Context,rename_all="none")]
impl ApiGroup {
    #[expect(
        clippy::misnamed_getters,
        reason = "GraphQL exposes the source alias as id while the native id remains the join key"
    )]
    fn id(&self) -> &str {
        &self.exposed
    }
    fn title(&self) -> &str {
        &self.title
    }
    fn items_count(&self, context: &Context) -> FieldResult<i32> {
        context.transaction(|tx, a| {
            authorize(tx, a, self.board, access::Operation::SelectedRead)?;
            Ok(tx.query_one("SELECT count(*)::int FROM board_items i JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id AND g.active WHERE i.board_id=$1 AND i.group_id=$2 AND i.state=0 AND i.parent_item_id IS NULL", &[&self.board, &self.id]).map_err(db_error)?.get(0))
        })
    }
    fn items_page(
        &self,
        context: &Context,
        #[graphql(default = 25)] limit: i32,
        cursor: Option<String>,
        query_params: Option<MondayQueryParametersInput>,
    ) -> FieldResult<MondayPage> {
        page(
            context,
            Some(self.board),
            Some(self.id.clone()),
            limit,
            cursor,
            query_params,
        )
    }
}
const ITEM: &str = "SELECT i.id,i.board_id,i.title,i.revision,COALESCE(i.created_at,'epoch'::timestamptz),to_char(COALESCE(i.created_at,'epoch'::timestamptz) AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') FROM board_items i JOIN board_groups g ON g.board_id=i.board_id AND g.id=i.group_id AND g.active";
struct ApiItem {
    native: Uuid,
    board: Uuid,
    id: ID,
    name: String,
    revision: i64,
    created_at: String,
    deleted: bool,
}
fn item(tx: &mut Transaction<'_>, r: postgres::Row) -> FieldResult<ApiItem> {
    Ok(ApiItem {
        native: r.get(0),
        board: r.get(1),
        id: external(tx, "item", r.get(0))?,
        name: r.get(2),
        revision: r.get(3),
        created_at: r.get(5),
        deleted: false,
    })
}
fn page(
    c: &Context,
    mut board: Option<Uuid>,
    mut group: Option<String>,
    limit: i32,
    cursor: Option<String>,
    params: Option<MondayQueryParametersInput>,
) -> FieldResult<MondayPage> {
    bounds(limit, 1, 500)?;
    if cursor.is_some() && params.is_some() {
        return Err(invalid("Use cursor or query_params, not both."));
    }
    c.transaction(|tx, a| {
        let mut filter = names(params)?;
        let mut created = None::<SystemTime>;
        let mut last = None::<Uuid>;
        let mut expiry = None::<SystemTime>;
        if let Some(token) = cursor {
            let bad = || error("INVALID_CURSOR", "The cursor is invalid or expired. Start a new items_page query.");
            let id = Uuid::parse_str(&token).map_err(|_| bad())?;
            let row = tx.query_opt("SELECT board_id,group_id,names,last_created,last_id,expires_at FROM api_item_cursors WHERE id=$1 AND expires_at>now()", &[&id]).map_err(db_error)?.ok_or_else(bad)?;
            if board.is_some() && (board != Some(row.get(0)) || group != row.get::<_, Option<String>>(1)) {
                return Err(bad());
            }
            board = Some(row.get(0));
            group = row.get(1);
            filter = row.get(2);
            created = Some(row.get(3));
            last = Some(row.get(4));
            expiry = Some(row.get(5));
        }
        let board = board.ok_or_else(missing)?;
        authorize(tx, a, board, access::Operation::SelectedRead)?;
        if let Some(group) = &group
            && tx.query_opt("SELECT 1 FROM board_groups WHERE board_id=$1 AND id=$2 AND active", &[&board, group]).map_err(db_error)?.is_none()
        {
            return Err(missing());
        }
        let mut rows = tx.query(&format!("{ITEM} WHERE i.board_id=$1 AND i.state=0 AND i.parent_item_id IS NULL AND ($2::text IS NULL OR i.group_id=$2) AND (cardinality($3::text[])=0 OR i.title=ANY($3)) AND ($4::timestamptz IS NULL OR (COALESCE(i.created_at,'epoch'::timestamptz),i.id)>($4,$5)) ORDER BY 5,i.id LIMIT $6"), &[&board, &group, &filter, &created, &last, &(i64::from(limit) + 1)]).map_err(db_error)?;
        let cursor = if rows.len() > limit as usize {
            rows.pop();
            let r = rows.last().ok_or_else(missing)?;
            let id = Uuid::new_v4();
            tx.execute("DELETE FROM api_item_cursors WHERE expires_at<=now()", &[]).map_err(db_error)?;
            tx.execute("INSERT INTO api_item_cursors VALUES($1,$2,$3,$4,$5,$6,COALESCE($7,now()+interval '60 minutes'))", &[&id, &board, &group, &filter, &r.get::<_, SystemTime>(4), &r.get::<_, Uuid>(0), &expiry]).map_err(db_error)?;
            Some(id.to_string())
        } else {
            None
        };
        Ok(MondayPage { cursor, items: rows.into_iter().map(|r| item(tx, r)).collect::<FieldResult<_>>()? })
    })
}
#[derive(GraphQLObject)]
struct MondayEmailStatus {
    address: String,
    enabled: bool,
    status: String,
}
#[derive(GraphQLObject)]
#[graphql(rename_all = "none")]
struct ApiUpdate {
    id: ID,
    created_at: String,
    body: String,
    creator: Option<ApiUser>,
}
fn updates(
    tx: &mut Transaction<'_>,
    a: &Account,
    item: &ApiItem,
    post: Option<Uuid>,
    limit: i32,
    offset: i64,
) -> FieldResult<Vec<ApiUpdate>> {
    let rows = tx.query("SELECT p.id,to_char(p.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),COALESCE(NULLIF(p.rendered_html,''),p.body),p.author_id FROM item_updates p WHERE item_id=$1 AND p.board_id=$5 AND NOT deleted AND (CASE WHEN $2::uuid IS NULL THEN parent_id IS NULL ELSE p.id=$2 END) ORDER BY p.created_at DESC,p.id DESC LIMIT $3 OFFSET $4", &[&item.native, &post, &i64::from(limit), &offset, &item.board]).map_err(db_error)?;
    rows.into_iter()
        .map(|r| {
            let creator = if a.role == Role::Guest {
                None
            } else {
                tx.query_opt(
                    "SELECT id,username,NULLIF(email,'') FROM accounts WHERE id=$1 AND active",
                    &[&r.get::<_, Uuid>(3)],
                )
                .map_err(db_error)?
                .map(|r| user(tx, r))
                .transpose()?
            };
            Ok(ApiUpdate {
                id: external(tx, "update", r.get(0))?,
                created_at: r.get(1),
                body: r.get(2),
                creator,
            })
        })
        .collect()
}
#[graphql_object(context=Context,rename_all="none")]
impl ApiItem {
    fn id(&self) -> &ID {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn state(&self) -> &str {
        if self.deleted { "deleted" } else { "active" }
    }
    fn created_at(&self) -> &str {
        &self.created_at
    }
    fn url(&self, context: &Context) -> String {
        format!(
            "{}/web/boards/{}/pulses/{}",
            context.origin, self.board, self.native
        )
    }
    fn email(&self) -> String {
        format!("boardcraft_pulse_{}@updates.boardcraft.invalid", self.id)
    }
    fn email_updates(&self) -> MondayEmailStatus {
        MondayEmailStatus {
            address: format!("boardcraft_pulse_{}@updates.boardcraft.invalid", self.id),
            enabled: false,
            status: "TODO".into(),
        }
    }
    fn updates(
        &self,
        context: &Context,
        #[graphql(default = 25)] limit: i32,
        #[graphql(default = 1)] page: i32,
    ) -> FieldResult<Vec<ApiUpdate>> {
        let offset = bounds(limit, page, 100)?;
        context.transaction(|tx, a| {
            authorize(tx, a, self.board, access::Operation::SelectedRead)?;
            updates(tx, a, self, None, limit, offset)
        })
    }
    fn column_values(
        &self,
        context: &Context,
        ids: Option<Vec<ID>>,
    ) -> FieldResult<Vec<columns::ColumnValueValue>> {
        columns::read(context, self, ids)
    }
}
struct Query;
#[graphql_object(context=Context,rename_all="none")]
impl Query {
    fn boards(
        context: &Context,
        ids: Option<Vec<ID>>,
        #[graphql(default = 25)] limit: i32,
        #[graphql(default = 1)] page: i32,
    ) -> FieldResult<Vec<ApiBoard>> {
        let filter = self::ids(ids)?;
        let offset = bounds(limit, page, 100)?;
        context.transaction(|tx, a| {
            let rows = tx
                .query(
                    &format!("SELECT b.board_id,b.name FROM board_policies b JOIN workspaces w ON w.id=b.workspace_id LEFT JOIN api_identities x ON x.kind='board' AND x.resource_id=b.board_id WHERE {} AND {} AND ($2::bigint[] IS NULL OR x.api_id=ANY($2) OR b.board_id IN (SELECT resource_id FROM api_source_aliases WHERE kind='board' AND api_id=ANY($2))) ORDER BY b.position,b.board_id LIMIT $3 OFFSET $4", access::workspace_visible(""), access::board_visible("")),
                    &[&a.id, &filter, &i64::from(limit), &offset],
                )
                .map_err(db_error)?;
            rows.into_iter().map(|r| Ok(ApiBoard { native: r.get(0), id: external(tx, "board", r.get(0))?, name: r.get(1) })).collect()
        })
    }
    fn users(
        context: &Context,
        ids: Option<Vec<ID>>,
        #[graphql(default = 100)] limit: i32,
        #[graphql(default = 1)] page: i32,
    ) -> FieldResult<Vec<ApiUser>> {
        let filter = self::ids(ids)?;
        let offset = bounds(limit, page, 100)?;
        context.transaction(|tx, a| {
            if a.role == Role::Guest {
                return Err(denied());
            }
            tx.query("SELECT a.id,a.username,NULLIF(a.email,'') FROM accounts a LEFT JOIN api_identities x ON x.kind='user' AND x.resource_id=a.id WHERE a.active AND ($1::bigint[] IS NULL OR x.api_id=ANY($1)) ORDER BY lower(a.username),a.id LIMIT $2 OFFSET $3", &[&filter, &i64::from(limit), &offset]).map_err(db_error)?.into_iter().map(|r| user(tx, r)).collect()
        })
    }
    fn items(
        context: &Context,
        ids: Vec<ID>,
        #[graphql(default = 100)] limit: i32,
        #[graphql(default = 1)] page: i32,
    ) -> FieldResult<Vec<ApiItem>> {
        let filter = self::ids(Some(ids))?;
        let offset = bounds(limit, page, 100)?;
        context.transaction(|tx, a| {
            let rows = tx
                .query(
                    &format!(
                        "{ITEM} JOIN board_policies b ON b.board_id=i.board_id JOIN workspaces w ON w.id=b.workspace_id LEFT JOIN api_identities x ON x.kind='item' AND x.resource_id=i.id WHERE {} AND {} AND (x.api_id=ANY($2) OR i.id IN (SELECT resource_id FROM api_source_aliases WHERE kind='item' AND api_id=ANY($2))) AND i.state=0 AND (i.parent_item_id IS NULL OR EXISTS(SELECT 1 FROM board_items parent WHERE parent.id=i.parent_item_id AND parent.state=0)) ORDER BY 5,i.id LIMIT $3 OFFSET $4",
                        access::workspace_visible(""),
                        access::board_visible("")
                    ),
                    &[&a.id, &filter, &i64::from(limit), &offset],
                )
                .map_err(db_error)?;
            rows.into_iter().map(|r| item(tx, r)).collect()
        })
    }
    fn next_items_page(
        context: &Context,
        cursor: String,
        #[graphql(default = 25)] limit: i32,
    ) -> FieldResult<MondayPage> {
        page(context, None, None, limit, Some(cursor), None)
    }
}
#[derive(GraphQLScalar)]
#[graphql(name = "JSON", transparent)]
struct Json(String);
#[derive(GraphQLScalar)]
#[graphql(name = "File", transparent)]
struct File(String);
// Monday numeric identities exceed GraphQL Int. Preserve their original decimal
// digits for ID coercion, without touching text, comments, or paging arguments.
fn normalize_ids(query: &str) -> Result<String, u16> {
    use juniper::parser::{Lexer, ScalarToken, Token};
    let mut normalized = String::new();
    let mut offset = 0;
    let mut identity = false;
    for token in Lexer::new(query) {
        let Ok(token) = token else { break };
        match token.item {
            Token::Name(key) => {
                identity = matches!(key, "ids" | "board_id" | "item_id" | "update_id")
            }
            Token::Scalar(ScalarToken::Int(value)) if identity && value.parse::<i32>().is_err() => {
                let start = token.span.start.index();
                let end = token.span.end.index();
                normalized.push_str(query.get(offset..start).ok_or(400u16)?);
                normalized.push('"');
                normalized.push_str(value);
                normalized.push('"');
                offset = end;
            }
            _ => (),
        }
    }
    normalized.push_str(query.get(offset..).ok_or(400u16)?);
    Ok(normalized)
}

pub(crate) fn route(
    config: &Config,
    req: &mut dyn WireRequest,
    scoped: BoardId,
    mode: Mode,
    actor: Result<access::Actor, u16>,
    hub: &realtime::Hub,
) -> ApiResult<ApiError> {
    let actor = actor?;
    if !matches!(actor, access::Actor::PersonalKey(_)) || mode == Mode::Scoped {
        return Err(401u16.into());
    }
    if req.method() != &Method::Post {
        return Err(405u16.into());
    }
    let mut db = config.connect(NoTls).map_err(|_| 503u16)?;
    let mut tx = db.transaction().map_err(|_| 503u16)?;
    crate::api_keys::admit(&mut tx, &actor)?;
    tx.commit().map_err(|_| 503u16)?;
    let origin = crate::web_session::one(req, "Host")?
        .map(|h| format!("http://{h}"))
        .unwrap_or_default();
    let (mut request, file) = upload::read(req)?;
    request.query = normalize_ids(&request.query)?;
    if file.is_none() && req.url() == "/v2" && !crate::graphql::monday_fields(&request) {
        return crate::graphql::compatible_request(config, scoped, mode, actor, hub, request);
    }
    let schema = RootNode::new(Query, Mutation, EmptySubscription::<Context>::new());
    let _guard = hub.mutations.lock().map_err(|_| 503u16)?;
    let context = Context {
        db: Mutex::new(db),
        actor,
        origin,
        hub: hub.clone(),
        file,
    };
    let response = request.execute_sync(&schema, &context);
    Ok((serde_json::to_vec(&response).map_err(|_| 500u16)?, None))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monday_id_literals_do_not_change_strings_or_paging_arguments() {
        assert_eq!(
            normalize_ids(r#"{items(ids:[100000000001,100000000002],limit:500){name}}"#).unwrap(),
            r#"{items(ids:["100000000001","100000000002"],limit:500){name}}"#
        );
        assert_eq!(
            normalize_ids(r#"{boards(ids:"100000000000",limit:9999999999){name}}"#).unwrap(),
            r#"{boards(ids:"100000000000",limit:9999999999){name}}"#
        );
    }
    #[test]
    fn paging_and_name_rules() {
        assert_eq!(bounds(100, 1001, 100).unwrap(), 100000);
        assert!(bounds(100, 1002, 100).is_err());
        assert!(bounds(0, 1, 100).is_err());
        assert!(bounds(500, 1, 500).is_ok());
        assert!(names(Some(MondayQueryParametersInput { rules: vec![] })).is_err());
        assert!(ids(Some(vec![ID::new("0")])).is_err());
    }
}
