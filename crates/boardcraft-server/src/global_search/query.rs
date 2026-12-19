use super::unavailable;
use crate::{access, my_work};
use boardcraft_client::*;
use postgres::{Row, Transaction};
use uuid::Uuid;

pub(super) fn visibility() -> String {
    visibility_for(false, false)
}

fn visibility_for(archived: bool, only_archived: bool) -> String {
    let state = if only_archived {
        "b.state='archived'"
    } else if archived {
        "b.state IN ('active','archived')"
    } else {
        "b.active"
    };
    format!(
        "WITH visible_workspaces AS (
             SELECT w.id,w.name,w.creator_id FROM workspaces w WHERE {}
         ), visible_boards AS (
             SELECT b.board_id,b.workspace_id,b.name,b.creator_id,NOT b.active AS archived
             FROM board_policies b JOIN visible_workspaces w ON w.id=b.workspace_id WHERE {state} AND {}
         ), visible_people AS ({})",
        access::workspace_visible(""),
        access::board_allowed(""),
        my_work::visible_people(),
    )
}

pub(super) fn eligible_items() -> &'static str {
    "SELECT i.*,b.workspace_id,g.name AS group_name,
            (b.archived OR i.state=1 OR NOT g.active OR
             coalesce(parent.state=1 OR NOT parent_group.active,false)) AS archived
     FROM options CROSS JOIN board_items i JOIN scoped_boards b ON b.board_id=i.board_id
     JOIN board_groups g ON (g.board_id,g.id)=(i.board_id,i.group_id)
     LEFT JOIN board_items parent ON (parent.board_id,parent.id)=(i.board_id,i.parent_item_id)
     LEFT JOIN board_groups parent_group ON (parent_group.board_id,parent_group.id)=(parent.board_id,parent.group_id)
     WHERE (i.state=0 OR (options.archived AND i.state=1)) AND NOT g.deleted
       AND (g.active OR options.archived)
       AND (i.parent_item_id IS NULL OR (
            (parent.state=0 OR (options.archived AND parent.state=1))
            AND NOT parent_group.deleted AND (parent_group.active OR options.archived)))"
}

pub(super) fn read(
    tx: &mut Transaction<'_>,
    account: Uuid,
    input: &GlobalSearchInput,
) -> Result<GlobalSearchPage, u16> {
    use SearchResultKind::*;

    let kinds = match input.relation {
        SearchRelation::AssignedToMe => &[Item][..],
        SearchRelation::MentionedMe => &[Update],
        SearchRelation::MyFiles => &[File],
        SearchRelation::ArchivedBoards => &[Board],
        SearchRelation::Any if !input.types.is_empty() => &input.types,
        SearchRelation::Any if input.mode == SearchMode::Quick => &[Board, Item, Document],
        SearchRelation::Any => &[Board, Item, Update, File, Person, Document],
    };
    let mut issues = scope_issues(tx, account, input)?;
    if input.types.contains(&Agent) {
        issues.push("Agents are not available in this local client.".into());
    }
    if input.types.contains(&Dashboard) {
        issues.push("Standalone dashboards are not available in this local client.".into());
    }
    if input.date_from.is_some() || input.date_to.is_some() {
        issues.push("Dates use Australia/Brisbane. Boards, workspaces and people have no stored creation date and are excluded by this filter; documents use their item's creation date.".into());
    }
    let include_archived =
        input.include_archived || input.post_filters.contains(&UpdateSearchFilter::Archived);
    let query = input
        .query
        .strip_prefix('"')
        .and_then(|query| query.strip_suffix('"'))
        .unwrap_or(&input.query);
    let branches = kinds
        .iter()
        .filter_map(|kind| branch(*kind, input))
        .collect::<Vec<_>>();
    if branches.is_empty() {
        return Ok(GlobalSearchPage {
            offset: input.offset,
            issues,
            ..GlobalSearchPage::default()
        });
    }
    let relevance = match input.sort {
        SearchSort::Relevance => "m.relevance,kind,created_at DESC NULLS LAST,title,target_key",
        SearchSort::Time => "created_at DESC NULLS LAST,kind,title,target_key",
    };
    let relevance_final = match input.sort {
        SearchSort::Relevance => {
            "m.relevance,m.kind,m.created_at DESC NULLS LAST,m.title,m.target_key"
        }
        SearchSort::Time => "m.created_at DESC NULLS LAST,m.kind,m.title,m.target_key",
    };
    let term = fold("$8::text");
    let title = fold("c.title");
    let text = fold("concat_ws(' ',c.title,c.body)");
    let body = fold("m.body");
    let item_sources =
        if kinds.contains(&Item) && input.mode == SearchMode::Classic && !input.query.is_empty() {
            CLASSIC_ITEM_SOURCES
        } else {
            ""
        };
    let sql = format!(
        "{}, options AS (
             SELECT $11::bool AS archived, {term} AS term,
                    ($6::text::date::timestamp AT TIME ZONE 'Australia/Brisbane') AS date_from,
                    (($7::text::date + 1)::timestamp AT TIME ZONE 'Australia/Brisbane') AS date_to
         ), scoped_boards AS (
             SELECT b.* FROM visible_boards b
             WHERE (cardinality($2::uuid[])=0 OR b.workspace_id=ANY($2))
               AND (cardinality($3::uuid[])=0 OR b.board_id=ANY($3))
         ), items AS ({}), {item_sources} candidates AS ({}),
         matched AS MATERIALIZED (
             SELECT DISTINCT ON (c.kind,c.target_key) c.*,
               CASE WHEN options.term<>'' AND {title}=options.term THEN 0
                    WHEN options.term<>'' AND starts_with({title},options.term) THEN 1
                    ELSE 2 END AS relevance
             FROM candidates c CROSS JOIN options
             WHERE (options.term='' OR strpos({text},options.term)>0)
               AND (cardinality($4::text[])=0 OR c.group_id=ANY($4))
               AND (cardinality($5::text[])=0 OR c.people && $5)
               AND (options.date_from IS NULL OR c.created_at>=options.date_from)
               AND (options.date_to IS NULL OR c.created_at<options.date_to)
             ORDER BY c.kind,c.target_key,c.archived,c.title,c.item_id
         ), result_page AS (
             SELECT * FROM matched m ORDER BY {relevance} OFFSET $9 LIMIT $10
         )
         SELECT m.kind,m.target_key,m.title,
                 COALESCE(substr(m.body,greatest(1,strpos({body},options.term)-120),600),'') AS snippet,
                 m.workspace_id,w.name AS workspace_name,m.board_id,b.name AS board_name,
                 m.item_id,i.title AS item_name,m.group_id,g.name AS group_name,m.document_column_id,
                 m.file_id,m.file_column_id,m.person_id,m.content_type,m.file_size,
                 to_char(m.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created,
                 m.parent_id IS NOT NULL AS subitem,m.archived,p.name AS author_name,
                 b.archived AS board_archived,p.role AS person_role, counts.total, m.post_id, m.parent_post_id
         FROM (SELECT count(*) AS total FROM matched) counts CROSS JOIN options
         LEFT JOIN result_page m ON true
         LEFT JOIN visible_workspaces w ON w.id=m.workspace_id
         LEFT JOIN visible_boards b ON b.board_id=m.board_id
         LEFT JOIN board_items i ON (i.board_id,i.id)=(m.board_id,m.item_id)
         LEFT JOIN board_groups g ON (g.board_id,g.id)=(m.board_id,m.group_id)
         LEFT JOIN visible_people p ON p.id::text=m.person_id
         ORDER BY {relevance_final}",
        visibility_for(include_archived,input.relation == SearchRelation::ArchivedBoards),
        eligible_items(),
        branches.join(" UNION ALL "),
    );
    let rows = tx
        .query(
            &sql,
            &[
                &account,
                &input.workspace_ids,
                &input.board_ids,
                &input.group_ids,
                &input.person_ids,
                &input.date_from,
                &input.date_to,
                &query,
                &(input.offset as i64),
                &(input.limit as i64),
                &include_archived,
            ],
        )
        .map_err(unavailable)?;
    let total_count = rows[0].get::<_, i64>("total") as usize;
    let mut results = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(kind) = row.get::<_, Option<i32>>("kind") else {
            continue;
        };
        let kind = match kind {
            0 => Board,
            1 => Item,
            2 => Update,
            3 => File,
            4 => Person,
            5 => Tag,
            6 => Document,
            7 => Workspace,
            _ => unreachable!("authored search kind"),
        };
        results.push(result(kind, &row));
    }
    attach_previews(tx, &mut results)?;
    Ok(GlobalSearchPage {
        has_more: input.offset + results.len() < total_count,
        results,
        total_count,
        offset: input.offset,
        issues,
        ..GlobalSearchPage::default()
    })
}

fn scope_issues(
    tx: &mut Transaction<'_>,
    account: Uuid,
    input: &GlobalSearchInput,
) -> Result<Vec<String>, u16> {
    if input.workspace_ids.is_empty() && input.board_ids.is_empty() && input.group_ids.is_empty() {
        return Ok(Vec::new());
    }
    let row = tx.query_one(&format!(
        "{} SELECT
          (SELECT count(*) FROM visible_workspaces WHERE id=ANY($2)),
          (SELECT count(*) FROM visible_boards WHERE board_id=ANY($3)),
          (SELECT count(DISTINCT g.id) FROM board_groups g JOIN visible_boards b ON b.board_id=g.board_id
           WHERE g.id=ANY($4) AND g.active)", visibility_for(input.include_archived || input.post_filters.contains(&UpdateSearchFilter::Archived), input.relation == SearchRelation::ArchivedBoards)),
        &[&account, &input.workspace_ids, &input.board_ids, &input.group_ids],
    ).map_err(unavailable)?;
    let boards = row.get::<_, i64>(1) as usize;
    let mut issues = Vec::new();
    for (name, selected, available) in [
        (
            "workspaces",
            input.workspace_ids.len(),
            row.get::<_, i64>(0) as usize,
        ),
        ("boards", input.board_ids.len(), boards),
        (
            "groups",
            input.group_ids.len(),
            row.get::<_, i64>(2) as usize,
        ),
    ] {
        if selected != available {
            issues.push(format!("Some selected {name} are unavailable. They remain selected and cannot widen this search."));
        }
    }
    Ok(issues)
}

fn fold(expression: &str) -> String {
    // Normalizing long imported updates repeatedly dominates a full search.
    // Keep canonical equivalence for decomposed text without rewriting NFC input.
    format!(
        "lower((CASE WHEN ({expression}) IS NFC NORMALIZED THEN {expression} ELSE normalize({expression},NFC) END) COLLATE \"und-x-icu\")"
    )
}

struct Candidate<'a> {
    key: &'a str,
    title: &'a str,
    body: &'a str,
    source: &'a str,
    workspace: &'a str,
    board: &'a str,
    item: &'a str,
    group: &'a str,
    created: &'a str,
    parent: &'a str,
    people: &'a str,
    archived: &'a str,
    document: &'a str,
    post: &'a str,
    reply_to: &'a str,
    file: &'a str,
    file_column: &'a str,
    person: &'a str,
    content_type: &'a str,
    file_size: &'a str,
    predicate: &'a str,
}

impl Default for Candidate<'_> {
    fn default() -> Self {
        Self {
            key: "''",
            title: "''",
            body: "''",
            source: "items i",
            workspace: "NULL::uuid",
            board: "NULL::uuid",
            item: "NULL::uuid",
            group: "NULL::text",
            created: "NULL::timestamptz",
            parent: "NULL::uuid",
            people: "ARRAY[]::text[]",
            archived: "FALSE",
            document: "NULL::text",
            post: "NULL::uuid",
            reply_to: "NULL::uuid",
            file: "NULL::uuid",
            file_column: "NULL::uuid",
            person: "NULL::text",
            content_type: "NULL::text",
            file_size: "NULL::bigint",
            predicate: "TRUE",
        }
    }
}

impl<'a> Candidate<'a> {
    fn item() -> Self {
        Self {
            key: "i.id::text",
            title: "i.title",
            workspace: "i.workspace_id",
            board: "i.board_id",
            item: "i.id",
            group: "i.group_id",
            created: "i.created_at",
            parent: "i.parent_item_id",
            archived: "i.archived",
            ..Self::default()
        }
    }

    fn sql(self, kind: i32) -> String {
        let Self {
            key,
            title,
            body,
            source,
            workspace,
            board,
            item,
            group,
            created,
            parent,
            people,
            archived,
            document,
            post,
            reply_to,
            file,
            file_column,
            person,
            content_type,
            file_size,
            predicate,
        } = self;
        format!(
            "SELECT {kind} AS kind,{key} AS target_key,{title} AS title,{body} AS body,
            {workspace} AS workspace_id,{board} AS board_id,{item} AS item_id,{group} AS group_id,
            {created} AS created_at,{parent} AS parent_id,{people} AS people,{archived} AS archived,
            {document} AS document_column_id,{file} AS file_id,{file_column} AS file_column_id,
            {person} AS person_id,{content_type} AS content_type,{file_size} AS file_size,{post} AS post_id,{reply_to} AS parent_post_id
            FROM {source} WHERE {predicate}"
        )
    }
}

const ASSIGNEES: &str = "ARRAY(SELECT DISTINCT unnest(c.people) FROM item_cells c
    JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id)
    WHERE (c.board_id,c.item_id)=(i.board_id,i.id) AND col.state=0 AND c.kind='people')";

// Aggregate each source once for the eligible items. In particular, avoid
// resolving the whole visible directory separately for every row on a board.
const CLASSIC_ITEM_SOURCES: &str = "
   search_items AS MATERIALIZED (
    SELECT i.* FROM items i CROSS JOIN options
    WHERE (cardinality($4::text[])=0 OR i.group_id=ANY($4))
      AND (options.date_from IS NULL OR i.created_at>=options.date_from)
      AND (options.date_to IS NULL OR i.created_at<options.date_to)
   ), cell_text AS (
    SELECT i.id,string_agg(concat_ws(' ',
    CASE WHEN c.kind IN ('doc','connect_boards') THEN NULL ELSE c.text_value END, c.number_value::text,
    CASE WHEN c.checked_value THEN 'Yes' WHEN NOT c.checked_value THEN 'No' END,
    c.date_value::text,c.time_value::text,c.link_url,c.link_text,c.location_address,c.location_latitude,c.location_longitude,
    c.timeline_start::text,c.timeline_end::text,s.label,
    CASE WHEN c.kind='tags' AND cardinality(c.label_ids)>0 THEN '#' || array_to_string(c.label_ids,' #') END,
    CASE WHEN cardinality(c.label_ids)>0 THEN
      (SELECT string_agg(d.name,' ' ORDER BY d.position,d.id) FROM dropdown_options d
        WHERE d.column_id=c.column_id AND d.id=ANY(c.label_ids)) END), ' ' ORDER BY col.position,col.id) AS body
    FROM search_items i JOIN item_cells c ON (c.board_id,c.item_id)=(i.board_id,i.id)
    JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id)
    LEFT JOIN status_labels s ON (s.column_id,s.key)=(c.column_id,c.value)
    WHERE col.state=0 GROUP BY i.id
   ), default_text AS (
    SELECT i.id,string_agg(label.label,' ' ORDER BY col.position,col.id) AS body
    FROM search_items i JOIN board_columns col ON col.board_id=i.board_id
    JOIN status_labels label ON label.column_id=col.id AND label.key='empty'
    LEFT JOIN item_cells c ON (c.board_id,c.column_id,c.item_id)=(col.board_id,col.id,i.id)
    WHERE col.kind='status' AND col.state=0 AND label.label<>'' AND c.value IS NULL GROUP BY i.id
   ), directory AS (
    SELECT id::text AS person,name FROM visible_people
    UNION ALL SELECT id::text,name FROM teams WHERE NOT deleted
    UNION ALL SELECT 'team:'||id::text,name FROM teams WHERE NOT deleted
   ), person_text AS (
    SELECT chosen.id,string_agg(DISTINCT d.name,' ' ORDER BY d.name) AS body
    FROM (
        SELECT id,created_by::text AS person FROM search_items
        UNION ALL SELECT i.id,unnest(c.people) FROM search_items i
        JOIN item_cells c ON (c.board_id,c.item_id)=(i.board_id,i.id)
        JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id)
        WHERE col.state=0 AND c.kind='people'
    ) chosen JOIN directory d ON d.person=chosen.person GROUP BY chosen.id
   ), link_text AS (
    SELECT i.id,string_agg(t.title,' ' ORDER BY t.title,t.id) AS body
    FROM search_items i JOIN item_connections e ON (e.board_id,e.item_id)=(i.board_id,i.id)
    JOIN board_columns col ON (col.board_id,col.id)=(e.board_id,e.column_id) AND col.state=0
    JOIN board_items t ON t.id=e.target_item_id
    JOIN visible_boards b ON b.board_id=t.board_id
    JOIN board_groups g ON (g.board_id,g.id)=(t.board_id,t.group_id)
    WHERE t.state=0 AND g.active AND NOT g.deleted AND NOT b.archived
      AND (t.parent_item_id IS NULL OR EXISTS (
        SELECT FROM board_items parent JOIN board_groups pg ON (pg.board_id,pg.id)=(parent.board_id,parent.group_id)
        WHERE (parent.board_id,parent.id)=(t.board_id,t.parent_item_id) AND parent.state=0 AND pg.active AND NOT pg.deleted))
    GROUP BY i.id
   ),";

fn branch(kind: SearchResultKind, input: &GlobalSearchInput) -> Option<String> {
    use SearchResultKind::*;
    let classic = input.mode == SearchMode::Classic;
    let people = format!("{ASSIGNEES} || ARRAY[i.created_by::text]");
    let predicate = format!(
        "{ASSIGNEES} && ARRAY(
        SELECT $1::uuid::text
        UNION SELECT team_id::text FROM team_members m JOIN teams t ON t.id=m.team_id WHERE NOT t.deleted AND account_id=$1
        UNION SELECT 'team:'||team_id::text FROM team_members m JOIN teams t ON t.id=m.team_id WHERE NOT t.deleted AND account_id=$1
    )"
    );
    let file_filter = file_types(&input.file_types);
    let file_predicate = format!(
        "NOT f.deleted AND (f.column_id IS NULL OR col.state=0)
         AND (f.post_id IS NULL OR EXISTS (SELECT 1 FROM item_updates u WHERE u.id=f.post_id
           AND (u.board_id,u.item_id)=(i.board_id,i.id) AND NOT u.deleted AND (u.parent_id IS NULL OR EXISTS
           (SELECT 1 FROM item_updates root WHERE root.id=u.parent_id AND root.item_id=i.id AND NOT root.deleted)))) AND {file_filter}{}",
        if input.relation == SearchRelation::MyFiles {
            " AND f.owner_id=$1"
        } else {
            ""
        }
    );
    let mut post_filter = String::from(
        "NOT u.deleted AND (u.parent_id IS NULL OR EXISTS (SELECT 1 FROM item_updates root WHERE root.id=u.parent_id AND root.item_id=i.id AND NOT root.deleted))",
    );
    for filter in input.post_filters.iter().copied().chain(
        (input.relation == SearchRelation::MentionedMe).then_some(UpdateSearchFilter::IMentioned),
    ) {
        use UpdateSearchFilter::*;
        post_filter.push_str(match filter {
            IMentioned => " AND u.mention_ids && ARRAY(SELECT $1::uuid::text UNION SELECT 'team:'||m.team_id::text FROM team_members m JOIN teams t ON t.id=m.team_id WHERE NOT t.deleted AND m.account_id=$1 UNION SELECT m.team_id::text FROM team_members m JOIN teams t ON t.id=m.team_id WHERE NOT t.deleted AND m.account_id=$1)",
            IWrote => " AND u.author_id=$1",
            HasAttachments => " AND EXISTS(SELECT 1 FROM column_files a WHERE a.post_id=u.id AND a.item_id=i.id AND NOT a.deleted)",
            HasLinks => " AND coalesce(u.rendered_html,u.body) ~* '(<a[[:space:]][^>]*href[[:space:]]*=|https?://)'",
            IsReply => " AND u.parent_id IS NOT NULL",
            IDidNotReply => " AND NOT EXISTS(SELECT 1 FROM item_updates r WHERE r.parent_id=coalesce(u.parent_id,u.id) AND r.author_id=$1 AND NOT r.deleted)",
            Archived => " AND i.archived",
        });
    }
    let (order, candidate) = match kind {
        Board => (0, Candidate {
            key: "b.board_id::text", title: "b.name", source: "scoped_boards b", archived: "b.archived",
            workspace: "b.workspace_id", board: "b.board_id", people: "ARRAY[b.creator_id::text]",
            ..Candidate::default()
        }),
        Item => (1, Candidate {
            source: if classic && !input.query.is_empty() {
                "search_items i LEFT JOIN cell_text ct ON ct.id=i.id LEFT JOIN default_text dt ON dt.id=i.id
                 LEFT JOIN person_text pt ON pt.id=i.id LEFT JOIN link_text lt ON lt.id=i.id"
            } else { "items i" },
            body: if classic && !input.query.is_empty() { "concat_ws(' ',ct.body,dt.body,pt.body,lt.body)" } else { "''" },
            people: if input.person_ids.is_empty() { "ARRAY[]::text[]" } else { &people },
            predicate: if input.relation == SearchRelation::AssignedToMe { &predicate } else { "TRUE" },
            ..Candidate::item()
        }),
        Update => (2, Candidate {
            key: "u.id::text", post: "u.id", reply_to: "u.parent_id", created: "u.created_at",
            source: "items i JOIN item_updates u ON (u.board_id,u.item_id)=(i.board_id,i.id)",
            body: "CASE WHEN u.body_format='markdown' AND strpos(u.body,'<')=0 THEN u.body ELSE regexp_replace(coalesce(u.rendered_html,u.body),'<[^>]*>',' ','g') END",
            people: "ARRAY[u.author_id::text]", person: "u.author_id::text", predicate: &post_filter,
            ..Candidate::item()
        }),
        File => (3, Candidate { post: "f.post_id",
            key: "f.id::text", title: "f.name", body: "i.title", created: "f.created_at",
            source: "items i JOIN column_files f ON (f.board_id,f.item_id)=(i.board_id,i.id)
                LEFT JOIN board_columns col ON (col.board_id,col.id)=(f.board_id,f.column_id)",
            people: "ARRAY[f.owner_id::text]", person: "f.owner_id::text", file: "f.id",
            file_column: "f.column_id", content_type: "f.content_type", file_size: "f.size", predicate: &file_predicate,
            ..Candidate::item()
        }),
        Person => (4, Candidate {
            key: "p.id::text", title: "p.name", source: "visible_people p",
            person: "p.id::text", people: "ARRAY[p.id::text]",
            predicate: "cardinality($2::uuid[])=0 AND cardinality($3::uuid[])=0",
            ..Candidate::default()
        }),
        Tag => (5, Candidate {
            key: "lower(tag)", title: "'#' || tag", people: ASSIGNEES,
            source: "items i JOIN item_cells c ON (c.board_id,c.item_id)=(i.board_id,i.id)
                JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id) AND col.state=0
                CROSS JOIN LATERAL unnest(c.label_ids) tag", predicate: "c.kind='tags'",
            ..Candidate::item()
        }),
        Document => (6, Candidate {
            key: "i.id::text || ':' || c.column_id::text", title: "COALESCE(NULLIF(c.link_text,''),i.title)",
            body: if classic { "regexp_replace(regexp_replace(coalesce(c.text_value,''),'<[^>]*>',' ','g'),'[[:space:]]+',' ','g')" } else { "''" },
            source: "items i JOIN item_cells c ON (c.board_id,c.item_id)=(i.board_id,i.id)
                JOIN board_columns col ON (col.board_id,col.id)=(c.board_id,c.column_id) AND col.state=0",
            people: "ARRAY[i.created_by::text]", document: "c.column_id::text",
            predicate: "c.kind='doc' AND (coalesce(c.link_text,'')<>'' OR coalesce(c.text_value,'')<>'')",
            ..Candidate::item()
        }),
        Workspace => (7, Candidate {
            key: "w.id::text", title: "w.name", source: "visible_workspaces w", workspace: "w.id",
            people: "ARRAY[w.creator_id::text]",
            predicate: "(cardinality($2::uuid[])=0 OR w.id=ANY($2)) AND
                 (cardinality($3::uuid[])=0 OR EXISTS(SELECT 1 FROM scoped_boards b WHERE b.workspace_id=w.id))",
            ..Candidate::default()
        }),
        Dashboard | Agent => return None,
    };
    Some(candidate.sql(order))
}

fn attach_previews(
    tx: &mut Transaction<'_>,
    results: &mut [GlobalSearchResult],
) -> Result<(), u16> {
    let posts: Vec<_> = results
        .iter()
        .filter(|r| r.kind == SearchResultKind::Update)
        .filter_map(|r| r.post_id)
        .collect();
    if posts.is_empty() {
        return Ok(());
    }
    for row in tx.query("SELECT * FROM (SELECT f.id,f.post_id,f.board_id,f.item_id,f.name,f.content_type,f.size,f.content_purged_at IS NULL AS available,
      count(*) OVER(PARTITION BY f.post_id) AS total,row_number() OVER(PARTITION BY f.post_id ORDER BY f.created_at,f.id) AS pos
      FROM column_files f LEFT JOIN board_columns c ON (c.board_id,c.id)=(f.board_id,f.column_id)
      WHERE f.post_id=ANY($1) AND NOT f.deleted AND (f.column_id IS NULL OR c.state=0)) a WHERE pos<=6 ORDER BY pos",&[&posts]).map_err(unavailable)? {
        let (board,item,post,id):(Uuid,Uuid,Uuid,Uuid)=(row.get("board_id"),row.get("item_id"),row.get("post_id"),row.get("id"));
        if let Some(r)=results.iter_mut().find(|r|r.kind==SearchResultKind::Update && r.post_id==Some(post)&&r.board_id==Some(board)&&r.item_id==Some(item)){
            r.attachment_count=row.get::<_,i64>("total") as usize;
            r.has_more_attachments=r.attachment_count>6;
            r.attachments.push(SearchAttachmentPreview{id,name:row.get("name"),content_type:row.get("content_type"),size:row.get("size"),href:format!("/navigation/item-files/{board}/{item}/{id}"),available:!r.archived && row.get("available")});
        }
    }
    Ok(())
}

fn file_types(types: &[SearchFileType]) -> String {
    use SearchFileType::*;

    const TYPED_FILES: [(SearchFileType, &str, &str); 8] = [
        (
            Image,
            "png|jpe?g|gif|webp|bmp|svg|heic|avif|tiff?",
            " OR starts_with(lower(f.content_type),'image/')",
        ),
        (Word, "docx?|odt|rtf", ""),
        (PowerPoint, "pptx?|ppsx?|odp", ""),
        (Excel, "xlsx?|xlsm|csv|ods", ""),
        (Pdf, "pdf", " OR lower(f.content_type)='application/pdf'"),
        (Zip, "zip|7z|rar|tar|gz|bz2", ""),
        (
            Music,
            "mp3|wav|ogg|m4a|flac|aac|wma",
            " OR starts_with(lower(f.content_type),'audio/')",
        ),
        (
            Video,
            "mp4|mov|avi|mkv|webm|m4v|wmv",
            " OR starts_with(lower(f.content_type),'video/')",
        ),
    ];
    if types.is_empty() {
        return "true".into();
    }
    let predicate =
        |suffix: &str, media: &str| format!("(lower(f.name) ~ '\\.({suffix})$'{media})");
    let mut selected: Vec<String> = TYPED_FILES
        .iter()
        .filter(|(kind, ..)| types.contains(kind))
        .map(|(_, suffix, media)| predicate(suffix, media))
        .collect();
    if types.contains(&Plain) {
        let all = TYPED_FILES
            .iter()
            .map(|(_, suffix, media)| predicate(suffix, media))
            .collect::<Vec<_>>();
        selected.push(format!("NOT ({})", all.join(" OR ")));
    }
    format!("({})", selected.join(" OR "))
}

fn result(kind: SearchResultKind, row: &Row) -> GlobalSearchResult {
    let workspace_id: Option<Uuid> = row.get("workspace_id");
    let board_id: Option<Uuid> = row.get("board_id");
    let item_id: Option<Uuid> = row.get("item_id");
    let file_id: Option<Uuid> = row.get("file_id");
    let document_column_id = row.get::<_, Option<String>>("document_column_id");
    let person_id = row.get::<_, Option<String>>("person_id");
    let archived = row.get("archived");
    let post_id: Option<Uuid> = row.get("post_id");
    let parent_post_id: Option<Uuid> = row.get("parent_post_id");
    let href = match (kind, board_id, item_id) {
        (SearchResultKind::Workspace, _, _) => format!(
            "/workspaces/{}/home",
            workspace_id.expect("workspace identity")
        ),
        (SearchResultKind::Person, _, _) => format!(
            "/search?people={}",
            person_id.as_deref().expect("person identity")
        ),
        (_, Some(board), _) if row.get::<_, Option<bool>>("board_archived") == Some(true) => {
            let workspace = workspace_id.expect("board workspace");
            let suffix = item_id.map(|id| format!("&item={id}")).unwrap_or_default();
            format!("/workspaces/{workspace}/archive?board={board}{suffix}")
        }
        (_, Some(board), Some(item)) if archived => format!("/boards/{board}/archive?item={item}"),
        (SearchResultKind::Update, Some(board), Some(item)) => {
            format!("/boards/{board}/items/{item}/updates/{}", post_id.unwrap())
        }
        (SearchResultKind::File, Some(board), Some(item))
            if row.get::<_, Option<Uuid>>("file_column_id").is_none() =>
        {
            format!("/navigation/item-files/{board}/{item}/{}", file_id.unwrap())
        }
        (SearchResultKind::File, Some(board), Some(item)) => format!(
            "/navigation/files/{board}/{}/{item}/{}",
            row.get::<_, Uuid>("file_column_id"),
            file_id.expect("file identity")
        ),
        (SearchResultKind::Document, Some(board), Some(item)) => format!(
            "/boards/{board}/items/{item}/documents/{}",
            document_column_id.as_deref().expect("document column")
        ),
        (_, Some(board), Some(item)) => format!("/boards/{board}/items/{item}"),
        (_, Some(board), _) if archived => format!("/boards/{board}/archive"),
        (_, Some(board), _) => format!("/boards/{board}"),
        _ => unreachable!("destination for authored search kind"),
    };
    let id: &str = row.get("target_key");
    let snippet: &str = row.get("snippet");
    let author = matches!(kind, SearchResultKind::File | SearchResultKind::Update);
    let person = kind == SearchResultKind::Person;
    GlobalSearchResult {
        key: format!("{kind:?}:{id}"),
        kind,
        title: row.get("title"),
        snippet: snippet.trim().into(),
        href,
        workspace_id,
        workspace_name: row.get("workspace_name"),
        board_id,
        board_name: row.get("board_name"),
        item_id,
        item_name: row.get("item_name"),
        group_id: row.get("group_id"),
        group_name: row.get("group_name"),
        file_id,
        post_id,
        parent_post_id,
        post_is_reply: parent_post_id.is_some(),
        document_column_id,
        author_id: author.then(|| person_id.clone()).flatten(),
        person_id,
        created_at: row.get("created"),
        is_subitem: row.get("subitem"),
        archived,
        content_type: row.get("content_type"),
        file_size: row.get("file_size"),
        author_name: if author { row.get("author_name") } else { None },
        person_kind: person.then(|| "account".into()),
        person_role: if person { row.get("person_role") } else { None },
        person_source: person.then(|| "Account".into()),
        ..GlobalSearchResult::default()
    }
}
