use super::*;

/// Raw fields and the accepted board baseline for one deliberate group command.
#[derive(Serialize)]
pub struct GroupFields<'a> {
    board_revision: i64,
    name: &'a str,
    colour: &'a str,
}
impl<'a> GroupFields<'a> {
    pub fn new(board_revision: i64, name: &'a str, colour: &'a str) -> Self {
        Self {
            board_revision,
            name,
            colour,
        }
    }
    pub fn board_revision(&self) -> i64 {
        self.board_revision
    }
    pub fn name(&self) -> &str {
        self.name
    }
    pub fn colour(&self) -> &str {
        self.colour
    }
}
