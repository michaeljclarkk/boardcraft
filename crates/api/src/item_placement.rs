use super::*;

/// One deliberate relative drop, captured from the accepted table snapshot.
#[derive(Clone, Serialize)]
pub struct ItemReorder {
    operation_id: Uuid,
    group_id: String,
    anchor_id: Uuid,
    side: Side,
    board_revision: i64,
    item_revision: i64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    Before,
    After,
}

impl ItemReorder {
    pub fn new(
        operation: Uuid,
        group: impl Into<String>,
        anchor: Uuid,
        after: bool,
        board_revision: i64,
        item_revision: i64,
    ) -> Self {
        Self {
            operation_id: operation,
            group_id: group.into(),
            anchor_id: anchor,
            side: if after { Side::After } else { Side::Before },
            board_revision,
            item_revision,
        }
    }

    pub fn placement(&self) -> (&str, Uuid, bool) {
        (
            &self.group_id,
            self.anchor_id,
            matches!(self.side, Side::After),
        )
    }
}
