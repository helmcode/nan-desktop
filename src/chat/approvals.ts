// S14: state of the inline approval cards shown in the chat stream.
//
// A card is created when the core asks for a decision and is anchored by
// position: it renders after the first `anchorIndex` messages of its
// conversation (the messages present when it arrived), so it stays where it
// happened even after the optimistic rows are replaced by persisted ones.
// Resolved cards collapse to a one-line outcome. The core remains the
// authority; the card only forwards the user's answer.

import type { ApprovalRequest, ShareAsk } from "../core";
import type { ServerQuestion } from "../permissions/serverQuestion";

export type ApprovalStatus = "pending" | "sending" | "granted" | "denied";

export interface ApprovalCardState {
  /// The core's `approval_id`.
  id: string;
  /// Null when the core did not tie the request to a conversation.
  conversationId: number | null;
  action: string;
  /// What the card names: the command line for run_command, else the path,
  /// else the core's summary.
  target: string;
  destination: string | null;
  /// run_command working folder (shown under the command).
  cwd: string | null;
  diffPreview: string | null;
  permanent: boolean;
  /// Messages before the card; null when unknown (renders at the end).
  anchorIndex: number | null;
  status: ApprovalStatus;
  failed: boolean;
  /// Asked only because the assistant browsed the web in this task.
  afterBrowsing?: true;
  /// The core offers "Allow in this chat" on this card.
  allowInChat?: true;
  /// Answered with "Allow in this chat": the resolved line names that scope.
  allowedInChat?: true;
  /// The last "Allow in this chat" was refused because the core does not
  /// offer it for this request: the error line says to choose Allow or Deny.
  chatNotOffered?: true;
  /// Denied because the request was no longer waiting when "Allow in this
  /// chat" reached the core: the resolved line says it expired.
  expired?: true;
  /// An informational line, not a question (the level let the assistant
  /// open a new site: "Using <host>"). Always rendered resolved, never
  /// answerable.
  notice?: true;
  /// share_artifact: the file, who gets it, the expiry and the risk.
  share?: ShareAsk;
  /// connector_confirm: the MCP server's question.
  confirm?: ServerQuestion;
  /// The label of the option picked, when the answer was one. Any option
  /// counts as an answer, a "no" too, so the resolved line names it instead
  /// of "Allowed".
  chosen?: string;
  /// The user told the server no.
  declined?: true;
  /// Chrome extension browser cards: what the assistant says the action
  /// does (D23), shown quoted next to the host.
  actionSummary?: string;
  /// The request comes from the user's Chrome: the detail line points at
  /// the Chrome tab, not at the app's browser window.
  inChrome?: true;
}

export type ApprovalEvent =
  | { type: "request"; request: ApprovalRequest; anchorIndex: number | null }
  | { type: "sending"; id: string }
  | { type: "resolved"; id: string; granted: boolean }
  | { type: "failed"; id: string }
  | { type: "allowedInChat"; id: string }
  | { type: "answered"; id: string; label?: string; declined?: true }
  | { type: "notOffered"; id: string }
  | { type: "gone"; id: string }
  | { type: "clearConversation"; conversationId: number }
  | { type: "notice"; id: string; conversationId: number; action: string; target: string; anchorIndex: number | null };

/// Card state from the core's `tools://approval-request` payload.
export function cardFromRequest(request: ApprovalRequest, anchorIndex: number | null): ApprovalCardState {
  const isCommand = request.command !== null && request.command !== undefined;
  const share = request.share ?? undefined;
  // The core already normalizes it; a blank one is dropped as a cheap guard.
  const actionSummary = request.action_summary?.trim();
  return {
    id: request.approval_id,
    conversationId: request.conversation_id ?? null,
    action: request.action,
    target: share ? share.location : ((isCommand ? request.command : request.path) ?? request.summary),
    destination: request.dest_path ?? null,
    cwd: isCommand ? (request.path ?? null) : null,
    diffPreview: request.diff_preview ?? null,
    permanent: request.permanent === true,
    anchorIndex,
    status: "pending",
    failed: false,
    ...(request.after_browsing === true ? { afterBrowsing: true as const } : {}),
    ...(request.allow_in_chat === true ? { allowInChat: true as const } : {}),
    ...(share ? { share } : {}),
    ...(request.confirm ? { confirm: request.confirm } : {}),
    ...(actionSummary ? { actionSummary } : {}),
    ...(request.in_chrome === true ? { inChrome: true as const } : {}),
  };
}

export function approvalsReducer(state: ApprovalCardState[], event: ApprovalEvent): ApprovalCardState[] {
  switch (event.type) {
    case "request": {
      if (state.some((card) => card.id === event.request.approval_id)) return state;
      return [...state, cardFromRequest(event.request, event.anchorIndex)];
    }
    case "sending":
      return state.map((card) => {
        if (card.id !== event.id || card.status !== "pending") return card;
        const next: ApprovalCardState = { ...card, status: "sending", failed: false };
        delete next.chatNotOffered;
        return next;
      });
    case "resolved":
      // The core also reports a card answered with "Allow in this chat" as
      // granted; the card keeps saying it was allowed in this chat.
      return state.map((card) => {
        if (card.id !== event.id) return card;
        const next: ApprovalCardState = { ...card, status: event.granted ? "granted" : "denied", failed: false };
        if (!event.granted) delete next.allowedInChat;
        return next;
      });
    case "allowedInChat":
      // Only the answer on its way, or the grant the core already reported
      // for it, takes the label: a card the core closed as denied stays denied.
      return state.map((card) =>
        card.id === event.id && (card.status === "sending" || card.status === "granted")
          ? { ...card, status: "granted", failed: false, allowedInChat: true as const }
          : card,
      );
    case "answered":
      return state.map((card) =>
        card.id === event.id && (card.status === "sending" || card.status === "granted")
          ? { ...card, status: "granted", failed: false,
              ...(event.label ? { chosen: event.label } : {}),
              ...(event.declined ? { declined: true as const } : {}),
            }
          : card,
      );
    case "notOffered":
      return state.map((card) => {
        if (card.id !== event.id || card.status !== "sending") return card;
        const next: ApprovalCardState = { ...card, status: "pending", failed: true, chatNotOffered: true };
        delete next.allowInChat;
        return next;
      });
    case "gone":
      return state.map((card) =>
        card.id === event.id && card.status === "sending"
          ? { ...card, status: "denied", failed: false, expired: true as const }
          : card,
      );
    case "failed":
      return state.map((card) =>
        card.id === event.id && card.status === "sending" ? { ...card, status: "pending", failed: true } : card,
      );
    case "notice": {
      if (state.some((card) => card.id === event.id)) return state;
      return [
        ...state,
        {
          id: event.id,
          conversationId: event.conversationId,
          action: event.action,
          target: event.target,
          destination: null,
          cwd: null,
          diffPreview: null,
          permanent: false,
          anchorIndex: event.anchorIndex,
          status: "granted",
          failed: false,
          notice: true,
        },
      ];
    }
    case "clearConversation":
      return state.filter((card) => card.conversationId !== event.conversationId);
    default:
      return state;
  }
}

export function isOpen(card: ApprovalCardState): boolean {
  return card.status === "pending" || card.status === "sending";
}

/// The conversations with an approval waiting for the user (the sidebar
/// dot). A card leaves the set when it is answered, expires or is
/// withdrawn: the core resolves it in every case.
export function pendingConversationIds(cards: ApprovalCardState[]): Set<number> {
  const ids = new Set<number>();
  for (const card of cards) {
    if (card.conversationId !== null && !card.notice && isOpen(card)) ids.add(card.conversationId);
  }
  return ids;
}

export interface PlacedCards {
  /// Cards to render after the first N messages, keyed by N (0 = before all).
  after: Map<number, ApprovalCardState[]>;
  /// Cards with no usable anchor: rendered after the last message.
  tail: ApprovalCardState[];
}

/// Where each card of one conversation goes, preserving arrival order.
export function placeCards(
  cards: ApprovalCardState[],
  conversationId: number | null,
  messageCount: number,
): PlacedCards {
  const placed: PlacedCards = { after: new Map(), tail: [] };
  if (conversationId === null) return placed;
  for (const card of cards) {
    if (card.conversationId !== conversationId) continue;
    if (card.anchorIndex === null || card.anchorIndex >= messageCount) {
      placed.tail.push(card);
      continue;
    }
    const list = placed.after.get(card.anchorIndex) ?? [];
    list.push(card);
    placed.after.set(card.anchorIndex, list);
  }
  return placed;
}
