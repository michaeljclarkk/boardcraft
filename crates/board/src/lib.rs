pub mod automation;
pub mod columns;
pub mod development;
pub mod history;
pub mod notifications;
pub mod organization;
pub mod pal;
pub mod preferences;
pub mod scheduled_updates;
pub mod store;
pub mod views;
pub mod workspace_chat;
pub mod workspaces;

pub use boardcraft_core::{
    BoardId, ItemId, REACTIONS, RenameError, can_add_reaction, can_remove_reaction,
    interactive_title,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: ItemId,
    pub title: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateItem(pub ItemId);

#[derive(Debug, PartialEq, Eq)]
pub struct Board {
    id: BoardId,
    items: Vec<Item>,
}

impl Board {
    pub fn new(id: BoardId) -> Self {
        Self { id, items: vec![] }
    }

    pub fn id(&self) -> BoardId {
        self.id
    }

    /// Items in board order.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn add_item(&mut self, id: ItemId, title: impl Into<String>) -> Result<(), DuplicateItem> {
        if self.items.iter().any(|item| item.id == id) {
            return Err(DuplicateItem(id));
        }
        self.items.push(Item {
            id,
            title: title.into(),
        });
        Ok(())
    }

    pub fn rename_item(&mut self, id: ItemId, draft: &str) -> Result<(), RenameError> {
        let title = interactive_title(draft)?;
        let item = self
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or(RenameError::MissingItem(id))?;
        item.title = title.into();
        Ok(())
    }
}
