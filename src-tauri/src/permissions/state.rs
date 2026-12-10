//! The permission state the running app keeps in memory: the outside-content
//! guard and the "Allow in this chat" answers. Lives in `ToolsState`.

use super::{BrowsingGuard, ChatAllows};

#[derive(Default)]
pub struct PermissionsState {
    /// The outside-content guard of [`super::decide`].
    pub browsed: BrowsingGuard,
    /// "Allow in this chat" answers.
    pub chat_allows: ChatAllows,
}

impl PermissionsState {
    /// Another user signs in: they decide for themselves.
    pub fn clear(&self) {
        self.browsed.clear_all();
        self.chat_allows.clear();
    }

    /// The conversation was deleted: forget what it allowed and browsed.
    pub fn forget_conversation(&self, conversation_id: i64) {
        self.chat_allows.forget_conversation(conversation_id);
        self.browsed.clear(conversation_id);
    }
}
