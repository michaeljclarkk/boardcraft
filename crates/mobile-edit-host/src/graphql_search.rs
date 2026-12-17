//! Tuesday search operations share the application's authorized search and profile reads.
use super::*;

#[derive(Clone, Debug, juniper::GraphQLScalar, Deserialize, Serialize)]
#[graphql(transparent)]
pub(super) struct LocalDate(pub(super) String);
use juniper::{GraphQLEnum, GraphQLInputObject, GraphQLObject};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize, GraphQLEnum)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchMode {
    Classic,
    Quick,
}

#[derive(Clone, Copy, Serialize, Deserialize, GraphQLEnum)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchResultKind {
    Board,
    Item,
    Update,
    File,
    Person,
    Tag,
    Document,
    Workspace,
    Dashboard,
    Agent,
}

#[derive(Clone, Copy, Serialize, Deserialize, GraphQLEnum)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchRelation {
    Any,
    AssignedToMe,
    MentionedMe,
    MyFiles,
    ArchivedBoards,
}

#[derive(Clone, Copy, Serialize, Deserialize, GraphQLEnum)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchSort {
    Relevance,
    Time,
}

#[derive(Clone, Copy, Serialize, Deserialize, GraphQLEnum)]
#[serde(rename_all = "snake_case")]
pub(super) enum UpdateSearchFilter {
    #[graphql(name = "I_MENTIONED")]
    IMentioned,
    #[graphql(name = "I_WROTE")]
    IWrote,
    HasAttachments,
    HasLinks,
    IsReply,
    #[graphql(name = "I_DID_NOT_REPLY")]
    IDidNotReply,
    Archived,
}

#[derive(Clone, Copy, Serialize, Deserialize, GraphQLEnum)]
#[serde(rename_all = "snake_case")]
pub(super) enum SearchFileType {
    Image,
    Word,
    PowerPoint,
    Excel,
    Pdf,
    Zip,
    Music,
    Video,
    Plain,
}

#[derive(GraphQLInputObject, Serialize)]
pub(super) struct GlobalSearchInput {
    #[graphql(default)]
    query: String,
    #[graphql(default = SearchMode::Classic)]
    mode: SearchMode,
    #[graphql(default)]
    types: Vec<SearchResultKind>,
    #[graphql(default)]
    workspace_ids: Vec<Uuid>,
    #[graphql(default)]
    board_ids: Vec<Uuid>,
    #[graphql(default)]
    group_ids: Vec<String>,
    #[graphql(default)]
    person_ids: Vec<String>,
    #[graphql(default = SearchRelation::Any)]
    relation: SearchRelation,
    #[graphql(default = SearchSort::Relevance)]
    sort: SearchSort,
    #[graphql(default)]
    include_archived: bool,
    #[graphql(default)]
    post_filters: Vec<UpdateSearchFilter>,
    #[graphql(default)]
    file_types: Vec<SearchFileType>,
    date_from: Option<LocalDate>,
    date_to: Option<LocalDate>,
    #[graphql(default)]
    offset: i32,
    #[graphql(default = 30)]
    limit: i32,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct GlobalSearchCriteria {
    query: String,
    mode: SearchMode,
    types: Vec<SearchResultKind>,
    workspace_ids: Vec<Uuid>,
    board_ids: Vec<Uuid>,
    group_ids: Vec<String>,
    person_ids: Vec<String>,
    relation: SearchRelation,
    sort: SearchSort,
    include_archived: bool,
    post_filters: Vec<UpdateSearchFilter>,
    file_types: Vec<SearchFileType>,
    date_from: Option<LocalDate>,
    date_to: Option<LocalDate>,
    offset: i32,
    limit: i32,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct GlobalSearchResult {
    key: String,
    kind: SearchResultKind,
    title: String,
    snippet: String,
    href: String,
    workspace_id: Option<Uuid>,
    workspace_name: Option<String>,
    board_id: Option<Uuid>,
    board_name: Option<String>,
    item_id: Option<Uuid>,
    item_name: Option<String>,
    group_id: Option<String>,
    group_name: Option<String>,
    post_id: Option<Uuid>,
    file_id: Option<Uuid>,
    document_column_id: Option<String>,
    person_id: Option<String>,
    created_at: Option<notices::DateTime>,
    is_subitem: bool,
    archived: bool,
    content_type: Option<String>,
    file_size: Option<pal_settings::Long>,
    author_id: Option<String>,
    author_name: Option<String>,
    person_kind: Option<String>,
    person_role: Option<String>,
    person_source: Option<String>,
    post_is_reply: bool,
    parent_post_id: Option<Uuid>,
    attachments: Vec<SearchAttachmentPreview>,
    attachment_count: i32,
    has_more_attachments: bool,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct SearchAttachmentPreview {
    id: Uuid,
    name: String,
    content_type: String,
    size: pal_settings::Long,
    href: String,
    available: bool,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct GlobalSearchPage {
    results: Vec<GlobalSearchResult>,
    total_count: i32,
    has_more: bool,
    offset: i32,
    issues: Vec<String>,
    board_tables: Vec<SearchBoardTable>,
}

#[derive(GraphQLObject, Deserialize)]
#[serde(from = "Table")]
pub(super) struct SearchBoardTable {
    board_id: Uuid,
    board_name: String,
    groups: Vec<GqlBoardGroup>,
    columns: Vec<GqlBoardColumn>,
    items: Vec<GqlWorkItem>,
    cells: Vec<GqlTypedCell>,
    people: Vec<GqlDevelopmentPerson>,
    labels: Vec<BoardLabel>,
    product_columns: Vec<ProductColumn>,
}

#[derive(Deserialize)]
struct Table {
    board_id: Uuid,
    board_name: String,
    groups: Vec<Group>,
    columns: Vec<GqlBoardColumn>,
    items: Vec<search_items::SearchItem>,
    cells: Vec<GqlTypedCell>,
    people: Vec<Person>,
}
#[derive(Deserialize)]
struct Group {
    id: String,
    name: String,
    color: String,
    revision: i32,
    position: i32,
    active: bool,
}
#[derive(Deserialize)]
struct Person {
    id: String,
    name: String,
    role: String,
    can_assign: bool,
}

#[derive(GraphQLObject)]
struct BoardLabel {
    id: i32,
    kind: String,
    name: String,
    color: String,
    position: i32,
}
#[derive(GraphQLObject)]
struct ProductColumn {
    id: String,
    name: String,
    position: i32,
    labels: Vec<ProductStatusLabel>,
}
#[derive(GraphQLObject)]
struct ProductStatusLabel {
    value: ProductStatus,
    label_id: i32,
    name: String,
    color: String,
    position: i32,
}
#[derive(GraphQLEnum, Clone, Copy, Debug)]
pub(super) enum ProductStatus {
    Done,
    NotRequired,
    Required,
    Stuck,
    WaitingForOthers,
    WorkingOnIt,
}

impl From<Table> for SearchBoardTable {
    fn from(t: Table) -> Self {
        let board_id = t.board_id;
        let items = search_items::search_items(board_id, t.items, &t.cells, &t.columns);
        let groups = t
            .groups
            .into_iter()
            .map(|g| {
                let count = |sub| {
                    items
                        .iter()
                        .filter(|i| i.group_id == g.id && i.parent_item_id.is_some() == sub)
                        .count() as i32
                };
                GqlBoardGroup {
                    item_count: count(false),
                    subitem_count: count(true),
                    board_id,
                    id: g.id,
                    name: g.name,
                    color: g.color,
                    revision: g.revision,
                    position: g.position,
                    state: if g.active {
                        GqlResourceState::Active
                    } else {
                        GqlResourceState::Archived
                    },
                    collapsed: false,
                    subitem_counts: Vec::new(),
                    summaries: None,
                }
            })
            .collect();
        let people = t
            .people
            .into_iter()
            .map(|p| GqlDevelopmentPerson {
                id: p.id,
                name: p.name,
                role: p.role,
                can_assign: p.can_assign,
                can_mention: true,
                can_edit_board: false,
                profile_label: None,
                avatar_data_url: None,
            })
            .collect();
        let mut labels = Vec::new();
        let mut product_columns = Vec::new();
        for c in &t.columns {
            let Some(kind) = c.legacy_field.as_deref() else {
                continue;
            };
            if let Some(id) = kind.strip_prefix("product:") {
                let labels = c
                    .labels
                    .iter()
                    .filter_map(|l| {
                        let value = match l.id.as_str() {
                            "done" => ProductStatus::Done,
                            "not_required" => ProductStatus::NotRequired,
                            "required" => ProductStatus::Required,
                            "stuck" => ProductStatus::Stuck,
                            "waiting_for_others" => ProductStatus::WaitingForOthers,
                            "working_on_it" => ProductStatus::WorkingOnIt,
                            _ => return None,
                        };
                        Some(ProductStatusLabel {
                            value,
                            label_id: l.position,
                            name: l.name.clone(),
                            color: l.color.clone(),
                            position: l.position,
                        })
                    })
                    .collect();
                product_columns.push(ProductColumn {
                    id: id.to_owned(),
                    name: c.title.clone(),
                    position: c.position,
                    labels,
                });
            } else {
                labels.extend(c.labels.iter().map(|l| BoardLabel {
                    id: l.id.parse().unwrap_or(l.position),
                    kind: kind.to_owned(),
                    name: l.name.clone(),
                    color: l.color.clone(),
                    position: l.position,
                }));
            }
        }
        Self {
            board_id,
            board_name: t.board_name,
            groups,
            columns: t.columns,
            items,
            cells: t.cells,
            people,
            labels,
            product_columns,
        }
    }
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct SavedGlobalSearch {
    id: Uuid,
    name: String,
    input: GlobalSearchCriteria,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct RecentGlobalSearch {
    id: Uuid,
    query: String,
    input: GlobalSearchCriteria,
    last_used_at: notices::DateTime,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct SearchPersonChoice {
    id: String,
    name: String,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct SearchScopeChoice {
    id: String,
    name: String,
    workspace_id: Option<Uuid>,
    board_id: Option<Uuid>,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct SearchScopeChoicePage {
    choices: Vec<SearchScopeChoice>,
    total_count: i32,
    has_more: bool,
    offset: i32,
}

#[derive(GraphQLObject, Deserialize)]
pub(super) struct SearchHome {
    use_quick_search_for_toolbar: bool,
    saved_searches: Vec<SavedGlobalSearch>,
    recent_searches: Vec<RecentGlobalSearch>,
    recently_visited: Vec<GlobalSearchResult>,
    people: Vec<SearchPersonChoice>,
    workspaces: Vec<SearchScopeChoice>,
    boards: Vec<SearchScopeChoice>,
    groups: Vec<SearchScopeChoice>,
    has_more_people: bool,
    has_more_workspaces: bool,
    has_more_boards: bool,
    has_more_groups: bool,
    favorites: Vec<GlobalSearchResult>,
}

pub(super) fn export(context: &GraphqlContext, input: &Value) -> FieldResult<(Vec<u8>, i32)> {
    payload(context.call(
        Method::Post,
        "/navigation/search/export".into(),
        Some(input),
    )?)
}
