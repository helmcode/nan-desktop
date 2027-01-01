// The answers to an approval card. Allow or Deny answers this one
// request; "Allow in this chat" lets the core allow this action and decide
// what else it covers in the conversation. A question from an MCP server is
// answered with one of the server's own options.

import type { ApprovalEvent } from "../chat/approvals";
import { chooseApproval, rejectionKind, respondToApproval } from "../core";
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

export async function answerChoice(
  id: string,
  choice: { value: string; label: string },
  dispatch: (event: ApprovalEvent) => void,
): Promise<void> {
  dispatch({ type: "sending", id });
  try {
    await chooseApproval(id, choice.value);
    dispatch({ type: "chosen", id, label: choice.label });
  } catch (err) {
    const kind = rejectionKind(err);
    dispatch({ type: kind === "stale_approval" || kind === "unknown_approval" ? "gone" : "failed", id });
  }
}
