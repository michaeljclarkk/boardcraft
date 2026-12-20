use crate::EditError;
use uuid::Uuid;

/// Authorization and revision metadata decoded from GraphQL response extensions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub editable: bool,
    pub manageable: bool,
    pub board_revision: Option<i64>,
    pub view_revision: Option<i64>,
    pub search_revision: Option<Uuid>,
}

impl Meta {
    pub fn board_revision(&self) -> Result<i64, EditError> {
        self.board_revision.ok_or(EditError::Transport)
    }

    pub fn view_revision(&self) -> Result<i64, EditError> {
        self.view_revision.ok_or(EditError::Transport)
    }
}

pub fn decode_segment(value: &str) -> Result<String, EditError> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or(EditError::Transport)?;
            out.push(hex);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| EditError::Transport)
}
