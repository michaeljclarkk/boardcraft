use crate::*;

#[cfg(not(target_family = "wasm"))]
impl super::EditClient {
    pub fn list_notifications(
        &self,
        unread_only: bool,
    ) -> Result<NotificationInbox, super::EditError> {
        self.list_notifications_before(unread_only, None)
    }

    pub fn list_notifications_before(
        &self,
        unread_only: bool,
        before: Option<Uuid>,
    ) -> Result<NotificationInbox, super::EditError> {
        self.send_op_value(ops::notifications::list(unread_only, before)?)
    }

    pub fn set_notification_read(
        &self,
        id: Uuid,
        read: bool,
    ) -> Result<InboxNotification, super::EditError> {
        self.send_op_value(ops::notifications::set_read(id, read)?)
    }

    pub fn read_notification_batch(
        &self,
        ids: Vec<Uuid>,
        undo: Option<String>,
    ) -> Result<String, super::EditError> {
        self.send_op_value(ops::notifications::read_batch(ids, undo)?)
    }

    pub fn mark_notifications_seen(&self, ids: &[Uuid]) -> Result<bool, super::EditError> {
        self.send_op_value(ops::notifications::seen(ids)?)
    }

    pub fn mark_all_notifications_read(&self) -> Result<bool, super::EditError> {
        self.send_op_value(ops::notifications::mark_all_read()?)
    }

    pub fn delete_notification(&self, id: Uuid) -> Result<bool, super::EditError> {
        self.send_op_value(ops::notifications::delete(id)?)
    }
}
