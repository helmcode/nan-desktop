import { describe, expect, it } from "vitest";
import {
  callsReducer,
  endedConversation,
  historyAt,
  INITIAL_CALLS,
  normalizeCall,
  normalizeHistory,
  normalizeNotice,
  type CallEvent,
  type CallsState,
} from "./callCards";

function call(patch: Partial<CallEvent> = {}): CallEvent {
  return {
    conversationId: 4,
    callId: "call-1",
    connectorId: "c1",
    connector: "Docs",
    tool: "search",
    status: "running",
    destructive: false,
    guarded: false,
    allowed: false,
    arguments: '{\n  "q": "x"\n}',
    result: null,
    truncated: false,
    app: false,
    ...patch,
  };
}

function run(events: CallEvent[], start: CallsState = INITIAL_CALLS, anchorIndex: number | null = 2): CallsState {
  return events.reduce((state, event) => callsReducer(state, { type: "call", event, anchorIndex }), start);
}

/** A call that asked first and then ran. */
function approved(callId: string, patch: Partial<CallEvent> = {}): CallEvent[] {
  return [call({ callId, status: "approval" }), call({ callId, status: "running", ...patch })];
}

describe("connector call cards", () => {
  it("keeps one card per call, at the place where it started, with its latest state", () => {
    const state = run([call(), call({ status: "done", result: "found 3" })]);
    expect(state.cards).toHaveLength(1);
    expect(state.cards[0]).toMatchObject({ status: "done", result: "found 3", anchorIndex: 2 });
    const later = callsReducer(state, { type: "call", event: call({ callId: "call-2" }), anchorIndex: 5 });
    expect(later.cards.map((card) => card.anchorIndex)).toEqual([2, 5]);
  });

  it("ends the open cards of a reply that ended as interrupted", () => {
    let state = run([
      call({ callId: "a", status: "approval" }),
      call({ callId: "b", status: "running" }),
      call({ callId: "c", status: "done" }),
      call({ callId: "d", status: "running", conversationId: 5 }),
    ]);
    state = callsReducer(state, { type: "ended", conversationId: 4 });
    expect(state.cards.map((card) => card.status)).toEqual(["interrupted", "interrupted", "done", "running"]);
  });

  it("keeps a view's own call only while it runs", () => {
    let state = run([
      call({ callId: "app-1" }),
      call({ callId: "app-2" }),
      call({ callId: "app-3", conversationId: 5 }),
      call({ callId: "call-1" }),
    ]);
    state = run([call({ callId: "app-1", status: "done", result: "ok" })], state);
    expect(state.cards.map((card) => card.callId)).toEqual(["app-2", "app-3", "call-1"]);
    state = callsReducer(state, { type: "ended", conversationId: 4 });
    expect(state.cards.map((card) => [card.callId, card.status])).toEqual([
      ["app-3", "running"],
      ["call-1", "interrupted"],
    ]);
  });

  it("places stored calls before their reply, unended ones as interrupted, live cards first", () => {
    let state = callsReducer(INITIAL_CALLS, {
      type: "history",
      conversationId: 4,
      entries: [
        { messageId: 11, calls: [call({ callId: "a", status: "done" }), call({ callId: "b", status: "running" })] },
        { messageId: 13, calls: [call({ callId: "c", status: "error" })] },
      ],
    });
    expect(historyAt(state, 4, 11).map((card) => [card.callId, card.status])).toEqual([
      ["a", "done"],
      ["b", "interrupted"],
    ]);
    expect(historyAt(state, 4, 13)).toHaveLength(1);
    expect(historyAt(state, 4, 12)).toEqual([]);
    expect(historyAt(state, 4, null)).toEqual([]);
    expect(historyAt(state, 5, 11)).toEqual([]);
    state = run([call({ callId: "a", status: "running" })], state);
    expect(historyAt(state, 4, 11).map((card) => card.callId)).toEqual(["b"]);
    state = callsReducer(state, { type: "history", conversationId: 4, entries: [] });
    expect(state.history).toEqual([]);
  });

  it("shows the no-tools notice once per conversation until dismissed", () => {
    let state = callsReducer(INITIAL_CALLS, { type: "notice", conversationId: 4, anchorIndex: 1 });
    state = callsReducer(state, { type: "notice", conversationId: 4, anchorIndex: 3 });
    expect(state.notices).toEqual([{ conversationId: 4, anchorIndex: 1 }]);
    state = callsReducer(state, { type: "dismissNotice", conversationId: 4 });
    expect(state.notices).toEqual([]);
  });
});

describe("the connector suggestion", () => {
  it("appears after three approved calls of one connector, once", () => {
    let state = run([...approved("a"), ...approved("b")]);
    expect(state.nudges).toEqual([]);
    state = run(approved("c"), state, 6);
    expect(state.nudges).toEqual([
      { conversationId: 4, connectorId: "c1", connector: "Docs", anchorIndex: 6, allowed: null },
    ]);
    state = callsReducer(state, { type: "dismissNudge", conversationId: 4, connectorId: "c1" });
    state = run([...approved("d"), ...approved("e"), ...approved("f")], state);
    expect(state.nudges).toEqual([]);
  });

  it("counts each connector and conversation on its own", () => {
    const state = run([
      ...approved("a"),
      ...approved("b"),
      ...approved("c", { connectorId: "c2", connector: "Mail" }),
      ...approved("d", { conversationId: 5 }),
    ]);
    expect(state.nudges).toEqual([]);
  });

  it("never counts calls that ran without a card or destructive ones", () => {
    const state = run([
      call({ callId: "a" }),
      call({ callId: "b" }),
      ...approved("c", { destructive: true }),
      ...approved("d", { destructive: true }),
      ...approved("e", { destructive: true }),
    ]);
    expect(state.nudges).toEqual([]);
  });

  it("never counts approvals the guard asked for, nor calls of an allowed connector", () => {
    const state = run([
      ...approved("a", { guarded: true, allowed: true }),
      ...approved("b", { guarded: true, allowed: true }),
      ...approved("c", { guarded: true, allowed: true }),
      ...approved("d", { allowed: true }),
      ...approved("e", { allowed: true }),
      ...approved("f", { allowed: true }),
    ]);
    expect(state.nudges).toEqual([]);
  });

  it("starts again after a denial in the conversation", () => {
    let state = run([...approved("a"), ...approved("b")]);
    state = run([call({ callId: "x", status: "approval" }), call({ callId: "x", status: "denied" })], state);
    state = run(approved("c"), state);
    expect(state.nudges).toEqual([]);
    state = run([...approved("d"), ...approved("e")], state);
    expect(state.nudges).toHaveLength(1);
  });

  it("records what the user allowed", () => {
    let state = run([...approved("a"), ...approved("b"), ...approved("c")]);
    state = callsReducer(state, { type: "allowed", conversationId: 4, connectorId: "c1", scope: "session" });
    expect(state.nudges[0].allowed).toBe("session");
  });
});

describe("the core's events", () => {
  it("reads a call event and rejects a malformed one", () => {
    expect(
      normalizeCall({
        conversation_id: 4,
        call_id: "call-1",
        connector_id: "c1",
        connector: "Docs",
        tool: "search",
        status: "done",
        destructive: false,
        guarded: true,
        allowed: true,
        arguments: "{}",
        result: "ok",
        truncated: true,
      }),
    ).toEqual(call({ status: "done", guarded: true, allowed: true, arguments: "{}", result: "ok", truncated: true }));
    expect(
      normalizeCall({ conversation_id: 4, call_id: "call-1", connector_id: "c1", connector: "Docs", tool: "search", status: "done", app: true }),
    ).toEqual(call({ status: "done", arguments: "", app: true }));
    expect(normalizeCall({ conversation_id: 4, call_id: "x", status: "exploded" })).toBeNull();
    expect(normalizeCall(null)).toBeNull();
  });

  it("reads the no-tools notice only", () => {
    expect(normalizeNotice({ conversation_id: 4, kind: "no_tools" })).toBe(4);
    expect(normalizeNotice({ conversation_id: 4, kind: "other" })).toBeNull();
    expect(normalizeNotice({ kind: "no_tools" })).toBeNull();
  });
});

describe("the stored calls and the chat's end events", () => {
  it("reads the history and drops malformed entries and calls", () => {
    const stored = {
      conversation_id: 4,
      call_id: "call-1",
      connector_id: "c1",
      connector: "Docs",
      tool: "search",
      status: "interrupted",
      destructive: false,
      arguments: "{}",
      result: null,
      truncated: false,
    };
    expect(
      normalizeHistory([
        { message_id: 11, calls: [stored, { status: "exploded" }] },
        { message_id: "x", calls: [] },
        null,
      ]),
    ).toEqual([{ messageId: 11, calls: [call({ status: "interrupted", arguments: "{}" })] }]);
    expect(normalizeHistory({})).toEqual([]);
  });

  it("reads the conversation of an end event", () => {
    expect(endedConversation({ conversation_id: 4, reason: "user_stop" })).toBe(4);
    expect(endedConversation({ kind: "network" })).toBeNull();
    expect(endedConversation(null)).toBeNull();
  });
});
