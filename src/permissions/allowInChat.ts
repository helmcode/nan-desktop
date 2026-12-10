// "Allow in this chat" on an approval card: the core allows this action and
// decides what else it covers in the conversation.

import type { ApprovalEvent } from "../chat/approvals";
import { rejectionKind } from "../core";
import { allowInChat } from "./api";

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
