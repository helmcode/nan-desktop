// Connector calls in the chat: one card per tool call, built from the
// core's `connectors://call` events (src-tauri/src/connectors/chat.rs), the
// notice that a request went without connector tools, and the suggestion
// to stop asking for a connector. The calls of earlier replies come from the
// core's history (src-tauri/src/connectors/history.rs), placed before the
// reply they belong to; a live card of the same call wins over its record.
// When a reply ends, its calls still waiting or running end as interrupted.
// A view's own call keeps its card only while it runs.
//
// Suggestion rules: a call that showed an approval card and then ran
// counts towards its conversation and connector; destructive calls never
// count (they always ask), nor calls that asked only because of the
// untrusted-content guard or of a connector that already runs without
// asking; a denial in the conversation clears its counts.
// At NUDGE_THRESHOLD approvals one suggestion shows, once per conversation
// and connector. Counts and suggestions live in memory only.

/** Approvals of one connector in one conversation before its suggestion. */
export const NUDGE_THRESHOLD = 3;

/** What the suggestion allows: from now on, or until the app quits. */
export type NudgeScope = "always" | "session";

export type CallStatus = "approval" | "running" | "done" | "error" | "denied" | "interrupted";

const STATUSES: readonly CallStatus[] = ["approval", "running", "done", "error", "denied", "interrupted"];

/** A call in one of these states has not ended. */
function isOpen(status: CallStatus): boolean {
  return status === "approval" || status === "running";
}

/** Whether a call is one an MCP App view made on its own. */
function isViewCall(callId: string): boolean {
  return callId.startsWith("app-");
}

export interface CallEvent {
  conversationId: number;
  callId: string;
  connectorId: string;
  connector: string;
  tool: string;
  status: CallStatus;
  destructive: boolean;
  /** The card asked only because the task read web pages or another
   * connector's results. */
  guarded: boolean;
  /** The connector runs without asking (stored or for this session). */
  allowed: boolean;
  /** Pretty-printed and bounded by the core. */
  arguments: string;
  /** Result or error text, bounded by the core (done and error only). */
  result: string | null;
  /** The model got a truncated result. */
  truncated: boolean;
  /** The tool has an MCP App view the card can open. */
  app: boolean;
}

/** Placed after `anchorIndex` messages; null: at the end. */
interface Anchored {
  conversationId: number;
  anchorIndex: number | null;
}

export interface CallCard extends CallEvent, Anchored {}

/** The stored calls of one reply. */
export interface HistoryEntry {
  messageId: number;
  calls: CallEvent[];
}

/** A stored call, shown before the reply `messageId`. */
export interface HistoryCard extends CallEvent {
  messageId: number;
}

export interface ConnectorNudge extends Anchored {
  connectorId: string;
  connector: string;
  /** What the user allowed from the suggestion, once they did. */
  allowed: NudgeScope | null;
}

export type NoToolsNotice = Anchored;

export interface CallsState {
  cards: CallCard[];
  history: HistoryCard[];
  notices: NoToolsNotice[];
  /** `<conversation>:<connector>` -> approved calls in a row. */
  counts: Record<string, number>;
  /** `<conversation>:<connector>` keys that already showed a suggestion. */
  shown: string[];
  nudges: ConnectorNudge[];
}

export type CallsAction =
  | { type: "call"; event: CallEvent; anchorIndex: number | null }
  | { type: "ended"; conversationId: number }
  | { type: "history"; conversationId: number; entries: HistoryEntry[] }
  | { type: "notice"; conversationId: number; anchorIndex: number | null }
  | { type: "dismissNotice"; conversationId: number }
  | { type: "allowed"; conversationId: number; connectorId: string; scope: NudgeScope }
  | { type: "dismissNudge"; conversationId: number; connectorId: string };

export const INITIAL_CALLS: CallsState = { cards: [], history: [], notices: [], counts: {}, shown: [], nudges: [] };

function nudgeKey(conversationId: number, connectorId: string): string {
  return `${conversationId}:${connectorId}`;
}

function sameNudge(nudge: ConnectorNudge, conversationId: number, connectorId: string): boolean {
  return nudge.conversationId === conversationId && nudge.connectorId === connectorId;
}

function count(state: CallsState, event: CallEvent, anchorIndex: number | null): CallsState {
  const key = nudgeKey(event.conversationId, event.connectorId);
  if (state.shown.includes(key)) return state;
  const next = (state.counts[key] ?? 0) + 1;
  if (next < NUDGE_THRESHOLD) return { ...state, counts: { ...state.counts, [key]: next } };
  const counts = { ...state.counts };
  delete counts[key];
  const nudge: ConnectorNudge = {
    conversationId: event.conversationId,
    connectorId: event.connectorId,
    connector: event.connector,
    anchorIndex,
    allowed: null,
  };
  return { ...state, counts, shown: [...state.shown, key], nudges: [...state.nudges, nudge] };
}

function clearCounts(state: CallsState, conversationId: number): CallsState {
  const prefix = `${conversationId}:`;
  const counts = Object.fromEntries(Object.entries(state.counts).filter(([key]) => !key.startsWith(prefix)));
  return { ...state, counts };
}

function onCall(state: CallsState, event: CallEvent, anchorIndex: number | null): CallsState {
  const current = state.cards.find(
    (card) => card.conversationId === event.conversationId && card.callId === event.callId,
  );
  const updated = current
    ? state.cards.map((card) => (card === current ? { ...event, anchorIndex: card.anchorIndex } : card))
    : [...state.cards, { ...event, anchorIndex }];
  const ended = isViewCall(event.callId) && !isOpen(event.status);
  const cards = ended
    ? updated.filter((card) => card.conversationId !== event.conversationId || card.callId !== event.callId)
    : updated;
  const next = { ...state, cards };
  if (event.status === "denied") return clearCounts(next, event.conversationId);
  const approvedNow = event.status === "running" && current?.status === "approval";
  const counts = approvedNow && !event.destructive && !event.guarded && !event.allowed;
  return counts ? count(next, event, anchorIndex) : next;
}

export function callsReducer(state: CallsState, action: CallsAction): CallsState {
  switch (action.type) {
    case "call":
      return onCall(state, action.event, action.anchorIndex);
    case "ended":
      return {
        ...state,
        cards: state.cards
          .filter((card) => card.conversationId !== action.conversationId || !isViewCall(card.callId))
          .map((card) =>
            card.conversationId === action.conversationId && isOpen(card.status)
              ? { ...card, status: "interrupted" }
              : card,
          ),
      };
    case "history":
      return {
        ...state,
        history: [
          ...state.history.filter((card) => card.conversationId !== action.conversationId),
          ...action.entries.flatMap((entry) =>
            entry.calls
              .filter((call) => call.conversationId === action.conversationId)
              .map((call) => ({ ...call, messageId: entry.messageId })),
          ),
        ],
      };
    case "notice":
      if (state.notices.some((notice) => notice.conversationId === action.conversationId)) return state;
      return {
        ...state,
        notices: [...state.notices, { conversationId: action.conversationId, anchorIndex: action.anchorIndex }],
      };
    case "dismissNotice":
      return { ...state, notices: state.notices.filter((notice) => notice.conversationId !== action.conversationId) };
    case "allowed":
      return {
        ...state,
        nudges: state.nudges.map((nudge) =>
          sameNudge(nudge, action.conversationId, action.connectorId) ? { ...nudge, allowed: action.scope } : nudge,
        ),
      };
    case "dismissNudge":
      return {
        ...state,
        nudges: state.nudges.filter((nudge) => !sameNudge(nudge, action.conversationId, action.connectorId)),
      };
  }
}

/** The stored calls shown before reply `messageId`: those without a live
 *  card, an unended one as interrupted. */
export function historyAt(state: CallsState, conversationId: number | null, messageId: number | null): HistoryCard[] {
  if (messageId === null) return [];
  const live = new Set(
    state.cards.filter((card) => card.conversationId === conversationId).map((card) => card.callId),
  );
  return state.history
    .filter((card) => card.conversationId === conversationId && card.messageId === messageId)
    .filter((card) => !live.has(card.callId))
    .map((card) => (isOpen(card.status) ? { ...card, status: "interrupted" } : card));
}

function isStatus(value: unknown): value is CallStatus {
  return typeof value === "string" && STATUSES.some((status) => status === value);
}

/** The `connectors://call` payload, or null when it is malformed. */
export function normalizeCall(value: unknown): CallEvent | null {
  if (typeof value !== "object" || value === null) return null;
  const raw = value as Record<string, unknown>;
  const text = (key: string): string | null => {
    const field = raw[key];
    return typeof field === "string" ? field : null;
  };
  const conversationId = raw.conversation_id;
  const callId = text("call_id");
  const connectorId = text("connector_id");
  const connector = text("connector");
  const tool = text("tool");
  if (typeof conversationId !== "number" || !isStatus(raw.status)) return null;
  if (callId === null || connectorId === null || connector === null || tool === null) return null;
  return {
    conversationId,
    callId,
    connectorId,
    connector,
    tool,
    status: raw.status,
    destructive: raw.destructive === true,
    guarded: raw.guarded === true,
    allowed: raw.allowed === true,
    arguments: text("arguments") ?? "",
    result: text("result"),
    truncated: raw.truncated === true,
    app: raw.app === true,
  };
}

/** The conversation of a `connectors://notice` "no_tools" payload, or null. */
export function normalizeNotice(value: unknown): number | null {
  if (typeof value !== "object" || value === null) return null;
  const raw = value as Record<string, unknown>;
  return raw.kind === "no_tools" && typeof raw.conversation_id === "number" ? raw.conversation_id : null;
}

/** The `connectors_call_history` answer; malformed entries and calls are
 *  dropped. */
export function normalizeHistory(value: unknown): HistoryEntry[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((item: unknown): HistoryEntry[] => {
    if (typeof item !== "object" || item === null) return [];
    const raw = item as Record<string, unknown>;
    const messageId = raw.message_id;
    if (typeof messageId !== "number" || !Array.isArray(raw.calls)) return [];
    const calls = raw.calls.flatMap((call: unknown) => normalizeCall(call) ?? []);
    return [{ messageId, calls }];
  });
}

/** The conversation of a `chat://done`, `chat://stopped` or `chat://error`
 *  payload, or null. */
export function endedConversation(value: unknown): number | null {
  if (typeof value !== "object" || value === null) return null;
  const id = (value as Record<string, unknown>).conversation_id;
  return typeof id === "number" ? id : null;
}
