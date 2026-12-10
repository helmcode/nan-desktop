// The two answers to an approval card. Allow or Deny answers this one
// request; "Allow in this chat" lets the core allow this action and decide
// what else it covers in the conversation.

import type { ApprovalEvent } from "../chat/approvals";
import { rejectionKind, respondToApproval } from "../core";
import { allowInChat } from "./api";

export async function answerApproval(
  id: string,
  granted: boolean,
  dispatch: (event: ApprovalEvent) => void,
): Promise<void> {
  dispatch({ type: "sending", id });
  try {
    await respondToApproval(id, granted);
    dispatch({ type: "resolved", id, granted });
  } catch {
    dispatch({ type: "failed", id });
  }
}

export async function answerAllowInChat(id: string, dispatch: (event: ApprovalEvent) => void): Promise<void> {
  dispatch({ type: "sending", id });
  try {
    await allowInChat(id);
    dispatch({ type: "allowedInChat", id });
  } catch (err) {
    const kind = rejectionKind(err);
    if (kind === "not_offered") dispatch({ type: "notOffered", id });
    else if (kind === "stale_approval" || kind === "unknown_approval") dispatch({ type: "gone", id });
    else dispatch({ type: "failed", id });
  }
}
