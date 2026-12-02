use super::{accepted_input, accepted_query, query, unavailable};
use boardcraft_mobile_edit_client::*;
use postgres::{Row, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Profile {
    pub use_quick_search_for_toolbar: bool,
    pub saved_searches: Vec<SavedGlobalSearch>,
    pub recent_searches: Vec<RecentGlobalSearch>,
}

fn read(tx: &mut Transaction<'_>, account: Uuid, lock: bool) -> Result<Profile, u16> {
    let statement = if lock {
        "SELECT data::text FROM global_search_profiles WHERE account_id=$1 FOR UPDATE"
    } else {
        "SELECT data::text FROM global_search_profiles WHERE account_id=$1"
    };
    tx.query_opt(statement, &[&account])
        .map_err(unavailable)?
        .map_or_else(
            || Ok(Profile::default()),
            |row| serde_json::from_str(row.get::<_, &str>(0)).map_err(|_| 503),
        )
}

pub(super) fn change(
    tx: &mut Transaction<'_>,
    account: Uuid,
    edit: impl FnOnce(&mut Transaction<'_>, &mut Profile) -> Result<(), u16>,
) -> Result<(), u16> {
    tx.execute(
        "INSERT INTO global_search_profiles(account_id) VALUES ($1) ON CONFLICT DO NOTHING",
        &[&account],
    )
    .map_err(unavailable)?;
    let mut profile = read(tx, account, true)?;
    edit(tx, &mut profile)?;
    let data = serde_json::to_string(&profile).map_err(|_| 503u16)?;
    tx.execute(
        "UPDATE global_search_profiles SET data=$2::text::jsonb WHERE account_id=$1",
        &[&account, &data],
    )
    .map_err(unavailable)?;
    Ok(())
}

pub(super) fn save(
    tx: &mut Transaction<'_>,
    account: Uuid,
    mut saved: SavedGlobalSearch,
) -> Result<SavedGlobalSearch, u16> {
    saved.name = saved.name.trim().to_owned();
    if saved.id.is_nil()
        || saved.name.is_empty()
        || saved.name.contains('\0')
        || saved.name.encode_utf16().count() > 160
    {
        return Err(422);
    }
    saved.input = accepted_input(tx, saved.input)?;
    saved.input.offset = 0;
    change(tx, account, |_, profile| {
        if let Some(existing) = profile
            .saved_searches
            .iter_mut()
            .find(|value| value.id == saved.id)
        {
            *existing = saved.clone();
        } else if profile.saved_searches.len() >= 50 {
            return Err(422);
        } else {
            profile.saved_searches.push(saved.clone());
        }
        Ok(())
    })?;
    Ok(saved)
}

pub(super) fn remember(
    tx: &mut Transaction<'_>,
    account: Uuid,
    mut input: GlobalSearchInput,
) -> Result<(), u16> {
    if input.query.encode_utf16().count() <= 2 {
        return Ok(());
    }
    input.offset = 0;
    change(tx, account, move |tx, profile| {
        let last_used_at = tx.query_one(
            "SELECT to_char(clock_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')", &[]
        ).map_err(unavailable)?.get(0);
        let id = profile
            .recent_searches
            .iter()
            .position(|recent| recent.input == input)
            .map_or_else(Uuid::new_v4, |position| {
                profile.recent_searches.remove(position).id
            });
        profile.recent_searches.insert(
            0,
            RecentGlobalSearch {
                id,
                query: input.query.clone(),
                input,
                last_used_at,
            },
        );
        profile.recent_searches.truncate(20);
        Ok(())
    })
}

pub(super) fn home(tx: &mut Transaction<'_>, account: Uuid) -> Result<SearchHome, u16> {
    const CHOICE_LIMIT: usize = 2_000;
    let profile = read(tx, account, false)?;
    let mut home = SearchHome {
        use_quick_search_for_toolbar: profile.use_quick_search_for_toolbar,
        saved_searches: profile.saved_searches,
        recent_searches: profile.recent_searches,
        favorites: visit_results(tx, account, true)?,
        recently_visited: visit_results(tx, account, false)?,
        ..SearchHome::default()
    };
    let visibility = query::visibility();
    for (choices, more, sql) in [
        (&mut home.workspaces, &mut home.has_more_workspaces,
            "SELECT id::text,name,id AS workspace_id,NULL::uuid AS board_id FROM visible_workspaces ORDER BY name,id"),
        (&mut home.boards, &mut home.has_more_boards,
            "SELECT board_id::text AS id,name,workspace_id,board_id FROM visible_boards ORDER BY name,board_id"),
        (&mut home.groups, &mut home.has_more_groups,
            "SELECT g.id,g.name,b.workspace_id,b.board_id FROM visible_boards b
             JOIN board_groups g ON g.board_id=b.board_id WHERE g.active ORDER BY b.name,g.position,g.id,b.board_id"),
    ] {
        let rows = tx.query(&format!("{visibility} {sql} LIMIT $2"), &[&account, &((CHOICE_LIMIT + 1) as i64)])
            .map_err(unavailable)?;
        *more = rows.len() > CHOICE_LIMIT;
        *choices = rows.into_iter().take(CHOICE_LIMIT).map(|row| SearchScopeChoice {
            id: row.get(0), name: row.get(1), workspace_id: row.get(2), board_id: row.get(3),
        }).collect();
    }
    let rows = tx
        .query(
            &format!(
                "{visibility} SELECT id::text,name FROM visible_people ORDER BY name,id LIMIT $2"
            ),
            &[&account, &((CHOICE_LIMIT + 1) as i64)],
        )
        .map_err(unavailable)?;
    home.has_more_people = rows.len() > CHOICE_LIMIT;
    home.people = rows
        .into_iter()
        .take(CHOICE_LIMIT)
        .map(|row| SearchPersonChoice {
            id: row.get(0),
            name: row.get(1),
        })
        .collect();
    Ok(home)
}

fn visit_results(
    tx: &mut Transaction<'_>,
    account: Uuid,
    favorites: bool,
) -> Result<Vec<GlobalSearchResult>, u16> {
    let sql = if favorites {
        format!("{} SELECT 'board',b.board_id,b.name,w.id,w.name,b.board_id,b.name,
            NULL::text,NULL::text,NULL::text,false FROM board_favorites f
            JOIN visible_boards b ON b.board_id=f.board_id JOIN visible_workspaces w ON w.id=b.workspace_id
            WHERE f.account_id=$1 ORDER BY f.created_at,b.board_id LIMIT 100",query::visibility())
    } else {
        format!("{}, scoped_boards AS (SELECT * FROM visible_boards), options AS (SELECT false AS archived),
            items AS ({}), visits AS (
                SELECT 'board' AS kind,b.board_id AS id,b.name AS title,w.id AS workspace_id,w.name AS workspace,
                    b.board_id,b.name AS board,NULL::text AS group_id,NULL::text AS group_name,NULL::text AS created,
                    false AS subitem,v.visited_at
                FROM board_visits v JOIN visible_boards b ON b.board_id=v.board_id
                JOIN visible_workspaces w ON w.id=b.workspace_id WHERE v.account_id=$1
                UNION ALL
                SELECT 'workspace',w.id,w.name,w.id,w.name,NULL,NULL,NULL,NULL,NULL,false,v.visited_at
                FROM quick_search_visits v JOIN visible_workspaces w ON v.target_id=w.id
                WHERE v.account_id=$1 AND v.kind='workspace'
                UNION ALL
                SELECT 'item',i.id,i.title,w.id,w.name,b.board_id,b.name,i.group_id,i.group_name,
                    to_char(i.created_at AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'),
                    i.parent_item_id IS NOT NULL,v.visited_at
                FROM quick_search_visits v JOIN items i ON v.target_id=i.id
                JOIN visible_boards b ON b.board_id=i.board_id JOIN visible_workspaces w ON w.id=b.workspace_id
                WHERE v.account_id=$1 AND v.kind='item'
            ) SELECT * FROM visits ORDER BY visited_at DESC,kind,id LIMIT 30",query::visibility(),query::eligible_items())
    };
    Ok(tx
        .query(&sql, &[&account])
        .map_err(unavailable)?
        .into_iter()
        .map(destination)
        .collect())
}

fn destination(row: Row) -> GlobalSearchResult {
    use SearchResultKind::*;
    let kind = match row.get::<_, &str>(0) {
        "board" => Board,
        "item" => Item,
        "workspace" => Workspace,
        _ => unreachable!("visited destination kind"),
    };
    let id: Uuid = row.get(1);
    let title: String = row.get(2);
    let board_id: Option<Uuid> = row.get(5);
    let href = match kind {
        Board => format!("/boards/{id}"),
        Item => format!("/boards/{}/items/{id}", board_id.expect("item board")),
        Workspace => format!("/workspaces/{id}/home"),
        _ => unreachable!("visited destination kind"),
    };
    GlobalSearchResult {
        key: format!("{kind:?}:{id}"),
        kind,
        title: title.clone(),
        href,
        workspace_id: row.get(3),
        workspace_name: row.get(4),
        board_id,
        board_name: row.get(6),
        item_id: (kind == Item).then_some(id),
        item_name: (kind == Item).then_some(title),
        group_id: row.get(7),
        group_name: row.get(8),
        created_at: row.get(9),
        is_subitem: row.get(10),
        ..GlobalSearchResult::default()
    }
}

pub(super) fn suggestions(
    tx: &mut Transaction<'_>,
    account: Uuid,
    text: &str,
) -> Result<Vec<String>, u16> {
    let text = accepted_query(text)?;
    if text.is_empty() || text.contains('#') {
        return Ok(Vec::new());
    }
    let mut values: Vec<_> = read(tx, account, false)?
        .recent_searches
        .into_iter()
        .map(|recent| recent.query)
        .collect();
    let recent = matching_suggestions(tx, text, &values)?;
    if recent.len() == 5 {
        return Ok(recent);
    }
    let page = query::read(
        tx,
        account,
        &GlobalSearchInput {
            query: text.to_owned(),
            mode: SearchMode::Quick,
            limit: 20,
            ..GlobalSearchInput::default()
        },
    )?;
    values.extend(page.results.into_iter().map(|result| result.title));
    matching_suggestions(tx, text, &values)
}

fn matching_suggestions(
    tx: &mut Transaction<'_>,
    text: &str,
    values: &[String],
) -> Result<Vec<String>, u16> {
    Ok(tx.query("WITH prefix AS (SELECT lower(normalize($1::text,NFC) COLLATE \"und-x-icu\") AS term),
        folded AS (SELECT value,position,lower(normalize(value,NFC) COLLATE \"und-x-icu\") AS normalized
            FROM unnest($2::text[]) WITH ORDINALITY s(value,position)),
        matched AS (SELECT DISTINCT ON (normalized) value,position FROM folded CROSS JOIN prefix
            WHERE starts_with(normalized,term) AND char_length(normalized)>char_length(term) ORDER BY normalized,position)
        SELECT value FROM matched ORDER BY position LIMIT 5", &[&text, &values],
    ).map_err(unavailable)?.into_iter().map(|row| row.get(0)).collect())
}
