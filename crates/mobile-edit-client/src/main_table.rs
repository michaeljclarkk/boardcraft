use super::*;
use std::collections::HashSet;

/// Complete authorized snapshot, independent of whether a body is folded.
#[derive(Clone)]
pub struct MainTableRead {
    groups: Vec<MainTableGroup>,
    revision: i64,
    view_revision: i64,
    editable: bool,
    manageable: bool,
    name_only: bool,
}

impl MainTableRead {
    /// Validate a transport-neutral snapshot before it reaches a view.
    pub fn from_response(
        groups: Vec<MainTableGroup>,
        revision: i64,
        view_revision: i64,
        editable: bool,
        manageable: bool,
    ) -> Result<Self, EditError> {
        let mut ids = HashSet::new();
        let mut items = HashSet::new();
        if revision < 1
            || view_revision < 1
            || groups.iter().map(|g| g.items.len().max(1)).sum::<usize>() > 500
            || groups.iter().any(|g| {
                g.id.trim().is_empty()
                    || g.revision < 1
                    || !g
                        .colour
                        .strip_prefix('#')
                        .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    || !ids.insert(&g.id)
                    || g.items
                        .iter()
                        .any(|r| r.id.is_nil() || r.revision < 1 || !items.insert(r.id))
            })
        {
            return Err(EditError::Transport);
        }
        Ok(Self {
            groups,
            revision,
            view_revision,
            editable,
            manageable,
            name_only: false,
        })
    }

    /// Adapt a scoped host's authorized name rows to the shared board surface.
    pub fn from_flat_response(rows: Vec<SavedItem>, editable: bool) -> Result<Self, EditError> {
        let groups = serde_json::from_value(serde_json::json!([{
            "id": "main", "name": "Items", "colour": "#579bfc", "revision": 1,
            "collapsed": false, "items": rows
        }]))
        .map_err(|_| EditError::Transport)?;
        let mut read = Self::from_response(groups, 1, 1, editable, false)?;
        read.name_only = true;
        Ok(read)
    }

    pub fn is_name_only(&self) -> bool {
        self.name_only
    }
    pub fn groups(&self) -> &[MainTableGroup] {
        &self.groups
    }
    /// Accept only a newer name for an existing row. A realtime name event must
    /// not replace group/view state or reset unrelated drafts in the client.
    pub fn accept_item_name(&mut self, saved: &SavedItem) -> bool {
        let Some(current) = self
            .groups
            .iter_mut()
            .flat_map(|group| &mut group.items)
            .find(|item| item.id == saved.id)
        else {
            return false;
        };
        if saved.revision <= current.revision {
            return false;
        }
        *current = saved.clone();
        true
    }
    pub fn revision(&self) -> i64 {
        self.revision
    }
    pub fn view_revision(&self) -> i64 {
        self.view_revision
    }
    pub fn is_editable(&self) -> bool {
        self.editable
    }
    pub fn is_manageable(&self) -> bool {
        self.manageable
    }
}

#[cfg(not(target_family = "wasm"))]
fn revision(headers: &ureq::http::HeaderMap, key: &str) -> Result<i64, EditError> {
    let mut values = headers.get_all(key).iter();
    let value = values
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .ok_or(EditError::Transport)?;
    if values.next().is_some() {
        return Err(EditError::Transport);
    }
    Ok(value)
}

#[cfg(not(target_family = "wasm"))]
impl EditClient {
    /// Append roots in request order using the shared batch operation. Submit once;
    /// an uncertain acknowledgment requires an authorized read before another write.
    pub fn move_main_table_selection(
        &self,
        board: Uuid,
        operation: Uuid,
        group: &str,
        board_revision: i64,
        items: &[(Uuid, i64)],
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Selection {
                operation,
                board_revision,
                items: items.to_vec(),
                action: SelectionAction::Move(group.into()),
            },
        )
    }

    /// Native selected-board create. Never replay automatically after a failed acknowledgment.
    pub fn create_main_table_item(
        &self,
        board: Uuid,
        group: &str,
        id: Uuid,
        title: &str,
    ) -> Result<SavedItem, EditError> {
        #[derive(Deserialize)]
        struct Created {
            group_id: String,
            #[serde(flatten)]
            item: SavedItem,
        }
        let url = format!(
            "http://127.0.0.1:{}/navigation/boards/{board}/main-table/items",
            self.port
        );
        let command = TableCommand::Create {
            id,
            group: group.into(),
            title: title.into(),
        };
        let saved: Created = decode(
            self.authorize(self.http.post(url))
                .send_json(command.body()),
        )?;
        if saved.group_id != group || saved.item.id != id || saved.item.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved.item)
    }

    pub fn rename_main_table_item(
        &self,
        board: Uuid,
        item: Uuid,
        edit: &NameEdit,
    ) -> Result<SavedItem, EditError> {
        let url = format!(
            "http://127.0.0.1:{}/navigation/boards/{board}/main-table/items/{item}/name",
            self.port
        );
        let saved: SavedItem = decode(self.authorize(self.http.put(url)).send_json(edit))?;
        if saved.id != item || saved.revision < edit.revision || saved.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    /// Read one accepted row through the ordinary authorized route. The realtime
    /// feed names the row; it never carries the row's content itself.
    pub fn read_main_table_item(&self, board: Uuid, item: Uuid) -> Result<SavedItem, EditError> {
        let url = format!(
            "http://127.0.0.1:{}/navigation/events/items/{board}/{item}",
            self.port
        );
        let saved: SavedItem = decode(self.authorize(self.http.get(url)).call())?;
        if saved.id != item || saved.revision < 1 {
            return Err(EditError::Transport);
        }
        Ok(saved)
    }

    pub fn read_main_table(&self, board: Uuid) -> Result<MainTableRead, EditError> {
        let url = format!(
            "http://127.0.0.1:{}/navigation/boards/{board}/main-table",
            self.port
        );
        let mut response = self
            .authorize(self.http.get(url))
            .call()
            .map_err(request_error)?;
        let board_revision = revision(response.headers(), "boardcraft-board-revision")?;
        let view_revision = revision(response.headers(), "boardcraft-view-revision")?;
        let editable = edit_hint(response.headers());
        let mut lifecycle = response
            .headers()
            .get_all("boardcraft-root-lifecycle")
            .iter();
        let manageable =
            lifecycle.next().is_some_and(|v| v == "owner") && lifecycle.next().is_none();
        let groups: Vec<MainTableGroup> = response
            .body_mut()
            .read_json()
            .map_err(|_| EditError::Transport)?;
        MainTableRead::from_response(groups, board_revision, view_revision, editable, manageable)
    }

    /// Submit once. A lost acknowledgment must be recovered by reading, not replaying.
    pub fn set_main_table_fold(
        &self,
        board: Uuid,
        view_revision: i64,
        ids: &[String],
        collapsed: bool,
    ) -> Result<(), EditError> {
        self.submit_table(
            board,
            TableCommand::Fold {
                view_revision,
                ids: ids.to_vec(),
                collapsed,
            },
        )
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn scoped_name_snapshot_keeps_duplicate_titles_order_and_revisions() {
        let rows = vec![
            SavedItem {
                id: Uuid::from_u128(59),
                title: "Review".into(),
                revision: 3,
            },
            SavedItem {
                id: Uuid::from_u128(61),
                title: "Review".into(),
                revision: 7,
            },
        ];
        let read = MainTableRead::from_flat_response(rows.clone(), true).unwrap();
        assert_eq!(read.groups()[0].items(), rows.as_slice());
        assert!(read.is_editable());
        assert!(read.is_name_only());
        assert!(!read.is_manageable());
    }

    #[test]
    fn revision_requires_one_positive_header() {
        use ureq::http::{HeaderMap, HeaderValue};
        let key = "boardcraft-view-revision";
        let mut headers = HeaderMap::new();
        assert_eq!(revision(&headers, key), Err(EditError::Transport));
        for value in ["0", "-1", "unknown"] {
            headers.insert(key, HeaderValue::from_static(value));
            assert_eq!(revision(&headers, key), Err(EditError::Transport));
        }
        headers.insert(key, HeaderValue::from_static("2"));
        assert_eq!(revision(&headers, key), Ok(2));
        headers.append(key, HeaderValue::from_static("2"));
        assert_eq!(revision(&headers, key), Err(EditError::Transport));
    }
}
