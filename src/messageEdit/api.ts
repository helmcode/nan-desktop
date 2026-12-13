// Editing a sent message, the core's side (src-tauri/src/message_edit).
// `chat_send` carries the edit itself (ChatSendArgs.edit); this module
// asks whether the edited message is still there.

import { invoke } from "@tauri-apps/api/core";

/// The `edit` argument of `chat_send`: the user message it replaces and the
/// ids of that message's attachments that stay.
export interface EditPayload {
  messageId: number;
  revision: number;
  keepAttachments: string[];
}

/// The core's refusals (`message_edit::{BUSY, NOT_FOUND, SAVE_FAILED}`).
export const EDIT_BUSY = "msgedit:busy";
export const EDIT_NOT_FOUND = "msgedit:not_found";
export const EDIT_SAVE_FAILED = "msgedit:save";

/// Rejects with `EDIT_NOT_FOUND` when the message is no longer a user
/// message of the conversation.
export function messageEditCheck(conversationId: number, messageId: number): Promise<void> {
  return invoke<void>("message_edit_check", { conversationId, messageId });
}
