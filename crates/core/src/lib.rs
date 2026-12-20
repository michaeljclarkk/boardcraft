//! Pure Boardcraft values, limits and validation shared by every target.

pub mod limits;
pub mod reactions;
pub mod title;

use uuid::Uuid;

pub use limits::{
    FILE_PAGE_SIZE, MAX_POST_ATTACHMENTS, MAXIMUM_FILE_BYTES, MAXIMUM_FORM_FILES,
    MAXIMUM_FORM_UPLOAD_BYTES, MAXIMUM_ITEM_IMPORT_BYTES, MAXIMUM_STORED_FILE_BYTES,
    POST_ATTACHMENTS_LIMIT, POST_BODY_LIMIT, POST_PAGE_SIZE, POST_RENDER_LIMIT,
};
pub use reactions::{REACTIONS, can_add_reaction, can_remove_reaction};
pub use title::{RenameError, interactive_title};

macro_rules! record_id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name(Uuid);

        impl $name {
            pub const fn new(id: Uuid) -> Option<Self> {
                if id.is_nil() { None } else { Some(Self(id)) }
            }

            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }
    };
}

record_id!(BoardId);
record_id!(ItemId);
