use super::{
    BoardId, GROUPED_ROW_LIMIT, MAIN_TABLE_FILTER_MATCH, MAIN_TABLE_SEARCH_MATCH,
    PRIMARY_MAIN_TABLE_STATUS, ReorderError, columns::PROGRESS_VALUE, reorder::lock_board,
};
use crate::views::ViewFilters;
use postgres::{GenericClient, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub struct GroupColumnSummary {
    pub group_id: String,
    pub column_id: Uuid,
    pub label_id: Option<String>,
    pub count: i64,
    pub start: Option<String>,
    pub end: Option<String>,
    pub value: Option<String>,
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
            "{PRIMARY_MAIN_TABLE_STATUS}
             SELECT g.id,c.id,CASE WHEN c.kind='status' THEN v.value END AS label,
                    CASE WHEN c.kind='vote' THEN count(voter.id) ELSE count(*) END,
                    to_char(min(v.date_value) FILTER (WHERE c.kind IN ('date','week')), 'YYYY-MM-DD'),
                    to_char(max(v.date_value) FILTER (WHERE c.kind='date'), 'YYYY-MM-DD'),
                    CASE c.kind
                        WHEN 'number' THEN coalesce(sum(v.number_value),0)::text
                        WHEN 'progress_tracking' THEN round(avg({PROGRESS_VALUE}))::text
                        WHEN 'vote' THEN count(DISTINCT voter.id)::text
                    END
             FROM board_groups g
             JOIN board_items i ON (i.board_id,i.group_id)=(g.board_id,g.id)
             JOIN board_columns c ON c.board_id=g.board_id AND c.state=0
                  AND c.kind IN ('status','number','date','week','progress_tracking','vote')
             LEFT JOIN item_cells v ON (v.column_id,v.item_id)=(c.id,i.id)
             LEFT JOIN LATERAL unnest(CASE WHEN c.kind='vote' THEN v.people END) voter(id) ON true
             WHERE g.board_id=$1 AND g.active AND i.state=0 AND i.parent_item_id IS NULL
                   AND {MAIN_TABLE_SEARCH_MATCH} AND {MAIN_TABLE_FILTER_MATCH}
             GROUP BY g.id,c.id,c.kind,label
             ORDER BY g.id,c.id,label"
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
            &[&board.0],
        )?
        .map_or(1i64, |r| r.get(0));
    if current != baseline {
        return Err(ReorderError::Conflict);
    }
    let targets = tx.query("SELECT id FROM board_groups WHERE board_id=$1 AND active AND NOT deleted AND id=ANY($2) ORDER BY id FOR SHARE", &[&board.0, &ids])?;
    if targets.len() != ids.len() {
        return Err(ReorderError::Missing);
    }
    let revision = tx
        .query_one(
            "INSERT INTO main_tables(board_id,revision) VALUES($1,2)
         ON CONFLICT(board_id) DO UPDATE SET revision=main_tables.revision+1 RETURNING revision",
            &[&board.0],
        )?
        .get(0);
    if collapsed {
        tx.execute(
            "INSERT INTO main_table_folds(board_id,group_id) SELECT $1,unnest($2::text[]) ON CONFLICT DO NOTHING",
            &[&board.0, &ids],
        )?;
    } else {
        tx.execute(
            "DELETE FROM main_table_folds WHERE board_id=$1 AND group_id=ANY($2)",
            &[&board.0, &ids],
        )?;
    }
    tx.execute(
        "UPDATE boards SET revision=revision+1 WHERE id=$1",
        &[&board.0],
    )?;
    Ok(revision)
}
