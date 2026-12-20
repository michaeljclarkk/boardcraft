use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn my_work(&self, input: &MyWorkInput) -> Result<MyWorkData, super::EditError> {
        self.send_op_value(ops::my_work::read(input)?)
    }

    pub fn save_my_work_preferences(
        &self,
        input: &SaveMyWorkPreferences,
    ) -> Result<MyWorkPreferences, super::EditError> {
        self.send_op_value(ops::my_work::save_preferences(input)?)
    }

    pub fn my_work_create_groups(&self, board: Uuid) -> Result<Vec<MyWorkGroup>, super::EditError> {
        self.send_op_value(ops::my_work::create_groups(board)?)
    }

    pub fn create_my_work_item(
        &self,
        input: &CreateMyWorkItem,
    ) -> Result<CreatedMyWorkItem, super::EditError> {
        self.send_op_value(ops::my_work::create_item(input)?)
    }
}
