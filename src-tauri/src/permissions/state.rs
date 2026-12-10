//! The permission state the running app keeps in memory: the outside-content
//! guard, the "Allow in this chat" answers and whether the Full access
//! confirmation is open. Lives in `ToolsState`.

use std::sync::atomic::{AtomicBool, Ordering};

use super::{BrowsingGuard, ChatAllows};

/// One Full access confirmation at a time: set while the native dialog is
/// open.
#[derive(Default)]
pub struct FullDialogGate(AtomicBool);

impl FullDialogGate {
    /// The right to open the dialog, or `None` while another one is open.
    /// The dialog counts as closed again when the ticket is dropped.
    pub(crate) fn enter(&self) -> Option<FullDialogTicket<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| FullDialogTicket(&self.0))
    }
}

/// Held while the Full access confirmation is open.
pub(crate) struct FullDialogTicket<'a>(&'a AtomicBool);

impl Drop for FullDialogTicket<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub struct PermissionsState {
    /// The outside-content guard of [`super::decide`]: conversations fed
    /// web pages or skill reads the user did not write.
    pub browsed: BrowsingGuard,
    /// "Allow in this chat" answers.
    pub chat_allows: ChatAllows,
    /// The Full access confirmation is open.
    pub full_dialog: FullDialogGate,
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
