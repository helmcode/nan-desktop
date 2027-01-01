// The answers to an approval card. Allow or Deny answers this one
// request; "Allow in this chat" lets the core allow this action and decide
// what else it covers in the conversation. A question from an MCP server is
// answered with what it asked for, or with a no.

import type { ApprovalEvent } from "../chat/approvals";
import { rejectionKind, respondToApproval } from "../core";
import { allowInChat, answerQuestion } from "./api";
import type { ServerAnswer } from "./serverQuestion";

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

/// `label`: what the card says was answered, for a question with options.
export async function answerServer(
  id: string,
  answer: ServerAnswer,
  label: string | undefined,
  dispatch: (event: ApprovalEvent) => void,
): Promise<void> {
  dispatch({ type: "sending", id });
  try {
    await answerQuestion(id, answer);
    dispatch({
      type: "answered",
      id,
      ...(label ? { label } : {}),
      ...(answer.action === "decline" ? { declined: true as const } : {}),
    });
  } catch (err) {
    const kind = rejectionKind(err);
    dispatch({ type: kind === "stale_approval" || kind === "unknown_approval" ? "gone" : "failed", id });
  }
}
