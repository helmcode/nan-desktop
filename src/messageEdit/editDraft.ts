// The state of an in-place edit of a sent message, as pure functions: what
// the box starts with, whether it can be sent, which new files fit, the
// rows around the edited message and how the core's refusals read.

import { MAX_ATTACHMENTS, MAX_TOTAL_BYTES, attachRefusal, type PendingAttachment } from "../chat/attachments";
import type { ChatMessageRow, MessageAttachment } from "../types";
import { EDIT_BUSY, EDIT_NOT_FOUND, EDIT_SAVE_FAILED } from "./api";

export interface EditDraft {
  messageId: number;
  revision: number;
  conversationId: number;
  /// The stored text, to tell whether anything changed.
  original: string;
  text: string;
  /// The stored attachments, and those of them the user keeps.
  originalAttachments: MessageAttachment[];
  kept: MessageAttachment[];
  /// Files added in this edit (staged in the core).
  added: PendingAttachment[];
}

/// Why an edit did not go out. `gone`: another device removed or revised
/// the original message. `unsure`: the send failed
/// and whether the edit was saved could not be read. `skill`: the selected skill was deleted.
export type EditProblem =
  | { kind: "attach"; reason: string; name: string }
  | { kind: "busy" }
  | { kind: "save" }
  | { kind: "gone" }
  | { kind: "unsure" }
  | { kind: "skill" };

/// Only stored user messages can be edited (an optimistic bubble has a
/// negative id until the conversation reloads).
export function canEditRow(row: ChatMessageRow): boolean {
  return row.role === "user" && row.id > 0;
}

export function startDraft(row: ChatMessageRow, conversationId: number): EditDraft {
  const attachments = row.attachments ?? [];
  return {
    messageId: row.id,
    revision: row.sync_revision ?? 0,
    conversationId,
    original: row.content,
    text: row.content,
    originalAttachments: attachments,
    kept: attachments,
    added: [],
  };
}

/// Whether the box differs from what is stored (its text, the files it
/// added, or the attachments of the message it dropped).
export function editChanged(draft: EditDraft): boolean {
  return (
    draft.text.trim() !== draft.original.trim() ||
    draft.added.length > 0 ||
    draft.kept.length !== draft.originalAttachments.length
  );
}

/// Send needs some text, a change, and every added document read.
export function canSendDraft(draft: EditDraft): boolean {
  return draft.text.trim().length > 0 && editChanged(draft) && draft.added.every((file) => file.status === "ready");
}

/// The rows before the message `messageId` (all of them when it is gone).
export function rowsBefore(rows: readonly ChatMessageRow[], messageId: number): ChatMessageRow[] {
  const at = rows.findIndex((row) => row.id === messageId);
  return at === -1 ? [...rows] : rows.slice(0, at);
}

/// The chips of the box: kept attachments first, then the added files.
export function shownAsPending(draft: EditDraft): PendingAttachment[] {
  const kept = draft.kept.map(
    (file): PendingAttachment => ({
      id: file.id,
      kind: file.kind,
      name: file.name,
      size: file.size,
      previewPath: file.path,
      status: "ready",
      truncated: file.truncated,
    }),
  );
  return [...kept, ...draft.added];
}

/// How many of `incoming`, in order, fit beside the draft's files within
/// the composer's limits (file count and total size), and which limit
/// stops the rest.
export function filesThatFit(
  draft: EditDraft,
  incoming: readonly { size: number }[],
): { fit: number; reason: "too_many" | "total_too_large" | null } {
  let count = draft.kept.length + draft.added.length;
  let bytes = [...draft.kept, ...draft.added].reduce((sum, file) => sum + file.size, 0);
  for (let index = 0; index < incoming.length; index += 1) {
    if (count + 1 > MAX_ATTACHMENTS) return { fit: index, reason: "too_many" };
    if (bytes + incoming[index].size > MAX_TOTAL_BYTES) return { fit: index, reason: "total_too_large" };
    count += 1;
    bytes += incoming[index].size;
  }
  return { fit: incoming.length, reason: null };
}

/// The plain reason for a failed edit, or null for a failure the core does
/// not explain (it may come after the edit was saved).
export function editProblem(err: unknown): EditProblem | null {
  const reason = attachRefusal(err);
  if (reason !== null) return { kind: "attach", reason, name: "" };
  const text = String(err);
  if (text.startsWith("skill:")) return { kind: "skill" };
  if (text === EDIT_BUSY) return { kind: "busy" };
  if (text === EDIT_NOT_FOUND) return { kind: "gone" };
  if (text === EDIT_SAVE_FAILED || text === "message is empty") return { kind: "save" };
  return null;
}

/// A refusal the edit handles by itself: the core saved nothing and the
/// edit box explains it. A removed skill also goes through the app's skill
/// recovery, and an unexplained failure through the normal send error.
export function isEditRefusal(err: unknown): boolean {
  const problem = editProblem(err);
  return problem !== null && problem.kind !== "skill";
}
