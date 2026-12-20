use super::{
    BoardId, GROUPED_ROW_LIMIT, GroupReadError, ItemGroup, MAIN_TABLE_FILTER_MATCH,
    MAIN_TABLE_GROUP_LIMIT, MAIN_TABLE_SEARCH_MATCH, PRIMARY_MAIN_TABLE_STATUS, ReorderError,
    columns::PROGRESS_VALUE, reorder::lock_board,
};
use crate::views::ViewFilters;
use postgres::{GenericClient, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupColumnSummary {
    pub group_id: String,
    pub column_id: Uuid,
    pub label_id: Option<String>,
    pub count: i64,
    pub start: Option<String>,
    pub end: Option<String>,
    pub value: Option<String>,
}

/// The filtered group footer aggregates. One grouped row per label for Status
/// and one per column for the other aggregate kinds.
fn summary_rows() -> String {
    summary_rows_for(
        &format!("{MAIN_TABLE_SEARCH_MATCH} AND {MAIN_TABLE_FILTER_MATCH}"),
        "g.id",
        "",
    )
}

pub(crate) fn summary_rows_for(predicate: &str, group_key: &str, projection_join: &str) -> String {
    format!(
        "SELECT {group_key} AS group_id, c.id AS column_id,
                CASE WHEN c.kind='status' THEN v.value END AS label_id,
                CASE WHEN c.kind='vote' THEN count(voter.id) ELSE count(*) END AS count_value,
                to_char(min(v.date_value) FILTER (WHERE c.kind IN ('date','week')), 'YYYY-MM-DD') AS start_value,
                to_char(max(v.date_value) FILTER (WHERE c.kind='date'), 'YYYY-MM-DD') AS end_value,
                CASE c.kind
                    WHEN 'number' THEN coalesce(sum(v.number_value),0)::text
                    WHEN 'progress_tracking' THEN round(avg({PROGRESS_VALUE}))::text
                    WHEN 'vote' THEN count(DISTINCT voter.id)::text
                END AS value_text
         FROM board_groups g
         JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
         {projection_join}
         JOIN board_columns c ON c.board_id=g.board_id AND c.state=0
              AND c.kind IN ('status','number','date','week','progress_tracking','vote')
         LEFT JOIN item_cells v ON (v.column_id,v.item_id)=(c.id,i.id)
         LEFT JOIN LATERAL unnest(CASE WHEN c.kind='vote' THEN v.people END) voter(id) ON true
         WHERE g.board_id=$1 AND g.active AND i.state=0 AND i.parent_item_id IS NULL
               AND {predicate}
         GROUP BY 1,c.id,c.kind,label_id"
    )
}

/// Per-parent subitem totals for the parent rows a table window returns. The
/// The row carries `item.subitemCount`; this is the same count
/// read once per structure snapshot instead of a full scan per render.
pub fn load_subitem_counts(
    db: &mut impl GenericClient,
    board: BoardId,
) -> Result<Vec<(Uuid, String, i64)>, postgres::Error> {
    let rows = db.query(
        "SELECT parent_item_id, group_id, count(*)
         FROM board_items
         WHERE board_id=$1 AND state=0 AND parent_item_id IS NOT NULL
         GROUP BY parent_item_id, group_id
         ORDER BY parent_item_id",
        &[&board.as_uuid()],
    )?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect())
}

/// Aggregate matching roots in the caller's authorized board snapshot before paging.
pub fn load_main_table_summaries(
    db: &mut impl GenericClient,
    board: BoardId,
    search: &str,
    filters: &ViewFilters,
) -> Result<Vec<GroupColumnSummary>, postgres::Error> {
    let rows = db.query(
        &format!(
            "{PRIMARY_MAIN_TABLE_STATUS} {} ORDER BY 1,2,3",
            summary_rows()
        ),
        &[
            &board.as_uuid(),
            &search,
            &filters.status_values,
            &filters.include_empty_status,
            &filters.group_ids,
        ],
    )?;
    Ok(rows
        .into_iter()
        .map(|row| GroupColumnSummary {
            group_id: row.get(0),
            column_id: row.get(1),
            label_id: row.get(2),
            count: row.get(3),
            start: row.get(4),
            end: row.get(5),
            value: row.get(6),
        })
        .collect())
}

/// The ordered groups and their filtered footer aggregates under one snapshot.
/// One statement so the counts, aggregates and groups describe the same
/// matching roots. Groups without summaries still appear.
pub fn load_main_table_structure_summaries(
    db: &mut impl GenericClient,
    board: BoardId,
    search: &str,
    filters: &ViewFilters,
) -> Result<(i64, i64, Vec<ItemGroup>, Vec<GroupColumnSummary>), GroupReadError> {
    let query = format!(
        "{PRIMARY_MAIN_TABLE_STATUS},
         structure AS (
            SELECT g.id AS id, g.name AS name, g.colour AS colour,
                   g.revision AS group_revision, f.group_id IS NOT NULL AS collapsed,
                   b.revision AS board_revision, coalesce(v.revision,1) AS view_revision,
                   count(i.id) AS item_count,
                   count(i.id) FILTER (WHERE i.parent_item_id IS NOT NULL) AS subitem_count,
                   g.position AS position
            FROM boards b
            LEFT JOIN main_tables v ON v.board_id=b.id
            LEFT JOIN board_groups g ON g.board_id=b.id AND g.active
            LEFT JOIN main_table_folds f ON (f.board_id,f.group_id)=(g.board_id,g.id)
            LEFT JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id) AND i.state=0
                 AND {MAIN_TABLE_SEARCH_MATCH} AND {MAIN_TABLE_FILTER_MATCH}
            WHERE b.id=$1
            GROUP BY g.id,g.name,g.colour,g.revision,g.position,f.group_id,b.revision,v.revision
            ORDER BY g.position,g.id LIMIT $6
         ),
         summaries AS (
            SELECT * FROM ({}) s
            WHERE s.group_id IN (SELECT id FROM structure)
         )
         SELECT s.id,s.name,s.colour,s.group_revision,s.collapsed,
                s.board_revision,s.view_revision,s.item_count,s.subitem_count,
                m.group_id,m.column_id,m.label_id,m.count_value,m.start_value,
                m.end_value,m.value_text
         FROM structure s
         LEFT JOIN summaries m ON m.group_id=s.id
         ORDER BY s.position,s.id,m.column_id,m.label_id",
        summary_rows()
    );
    let rows = db
        .query(
            &query,
            &[
                &board.as_uuid(),
                &search,
                &filters.status_values,
                &filters.include_empty_status,
                &filters.group_ids,
                &(MAIN_TABLE_GROUP_LIMIT + 1),
            ],
        )
        .map_err(GroupReadError::Database)?;
    if rows.is_empty() {
        return Err(GroupReadError::Missing);
    }
    let board_revision = rows[0].get(5);
    let view_revision = rows[0].get(6);
    let mut groups: Vec<ItemGroup> = Vec::new();
    let mut summaries = Vec::new();
    for row in rows {
        let Some(id) = row.get::<_, Option<String>>(0) else {
            continue;
        };
        if groups.last().map(|group| group.id.as_str()) != Some(id.as_str()) {
            groups.push(ItemGroup {
                id: id.clone(),
                name: row.get(1),
                colour: row.get(2),
                revision: row.get(3),
                collapsed: row.get(4),
                item_count: row.get::<_, i64>(7) as usize,
                subitem_count: row.get::<_, i64>(8) as usize,
                items: Vec::new(),
            });
        }
        if let Some(column_id) = row.get::<_, Option<Uuid>>(10) {
            summaries.push(GroupColumnSummary {
                group_id: row.get(9),
                column_id,
                label_id: row.get(11),
                count: row.get(12),
                start: row.get(13),
                end: row.get(14),
                value: row.get(15),
            });
        }
    }
    if groups.len() > MAIN_TABLE_GROUP_LIMIT as usize {
        return Err(GroupReadError::TooLarge);
    }
    Ok((board_revision, view_revision, groups, summaries))
}

/// Caller holds selected-board write authorization until commit. The board
/// lock serializes both the implicit first revision and changes to membership.
pub fn set_main_table_fold(
    tx: &mut Transaction<'_>,
    board: BoardId,
    baseline: i64,
    ids: &[String],
    collapsed: bool,
) -> Result<i64, ReorderError> {
    if ids.len() > GROUPED_ROW_LIMIT as usize {
        return Err(ReorderError::TooLarge);
    }
    let mut unique = HashSet::new();
    if baseline < 1
        || ids.is_empty()
        || ids
            .iter()
            .any(|id| id.trim().is_empty() || id.contains('\0') || !unique.insert(id))
    {
        return Err(ReorderError::Invalid);
    }
    lock_board(tx, board)?;
    let current = tx
        .query_opt(
            "SELECT revision FROM main_tables WHERE board_id=$1 FOR UPDATE",
            &[&board.as_uuid()],
        )?
        .map_or(1i64, |r| r.get(0));
    if current != baseline {
        return Err(ReorderError::Conflict);
    }
    let targets = tx.query("SELECT id FROM board_groups WHERE board_id=$1 AND active AND NOT deleted AND id=ANY($2) ORDER BY id FOR SHARE", &[&board.as_uuid(), &ids])?;
    if targets.len() != ids.len() {
        return Err(ReorderError::Missing);
    }
    let revision = tx
        .query_one(
            "INSERT INTO main_tables(board_id,revision) VALUES($1,2)
         ON CONFLICT(board_id) DO UPDATE SET revision=main_tables.revision+1 RETURNING revision",
            &[&board.as_uuid()],
        )?
        .get(0);
    if collapsed {
        tx.execute(
            "INSERT INTO main_table_folds(board_id,group_id) SELECT $1,unnest($2::text[]) ON CONFLICT DO NOTHING",
            &[&board.as_uuid(), &ids],
        )?;
    } else {
        tx.execute(
            "DELETE FROM main_table_folds WHERE board_id=$1 AND group_id=ANY($2)",
            &[&board.as_uuid(), &ids],
        )?;
    }
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.as_uuid()],
    )?;
    Ok(revision)
}
