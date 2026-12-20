use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn my_work(&self, input: &MyWorkInput) -> Result<MyWorkData, super::EditError> {
        let (work, _) = self.gql_as(
            "GET",
            "/navigation/my-work",
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(work)
    }

    pub fn save_my_work_preferences(
        &self,
        input: &SaveMyWorkPreferences,
    ) -> Result<MyWorkPreferences, super::EditError> {
        let (preferences, _) = self.gql_as(
            "PUT",
            "/navigation/my-work/preferences",
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(preferences)
    }

    pub fn my_work_create_groups(&self, board: Uuid) -> Result<Vec<MyWorkGroup>, super::EditError> {
        let (groups, _) = self.gql_as(
            "GET",
            &format!("/navigation/my-work/boards/{board}/groups"),
            None,
        )?;
        Ok(groups)
    }

    pub fn create_my_work_item(
        &self,
        input: &CreateMyWorkItem,
    ) -> Result<CreatedMyWorkItem, super::EditError> {
        let (item, _) = self.gql_as(
            "POST",
            "/navigation/my-work/items",
            Some(serde_json::to_value(input).map_err(|_| super::EditError::InvalidDraft)?),
        )?;
        Ok(item)
    }
}
