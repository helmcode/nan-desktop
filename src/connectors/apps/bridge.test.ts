// The host side of the MCP Apps protocol: what a view may ask for, what is
// refused, and the messages the host sends back.
import { describe, expect, it } from "vitest";
import type { CallEvent } from "../callCards";
import {
  INVALID_PARAMS,
  MAX_MESSAGE_CHARS,
  METHOD_NOT_FOUND,
  PROTOCOL_VERSION,
  initializeResult,
  route,
  toolInput,
  toolResult,
} from "./bridge";

function request(method: string, params?: unknown, id: unknown = 1) {
  return { jsonrpc: "2.0", id, method, params };
}

function card(patch: Partial<CallEvent> = {}): CallEvent {
  return {
    conversationId: 4,
    callId: "call-1",
    connectorId: "c1",
    connector: "Charts",
    tool: "show_chart",
    status: "done",
    destructive: false,
    guarded: false,
    allowed: false,
    arguments: '{\n  "series": "sales"\n}',
    result: "3 points",
    truncated: false,
    app: true,
    ...patch,
  };
}

describe("what a view may ask for", () => {
  it("initializes, pings and calls its connector's tools", () => {
    expect(route(request("ui/initialize", { appInfo: { name: "x" } }))).toEqual({ type: "initialize", id: 1 });
    expect(route(request("ping", undefined, "p"))).toEqual({ type: "ping", id: "p" });
    expect(route(request("tools/call", { name: "refresh_chart", arguments: { days: 7 } }))).toEqual({
      type: "call",
      id: 1,
      name: "refresh_chart",
      arguments: { days: 7 },
    });
    expect(route(request("tools/call", { name: "refresh_chart" }))).toEqual({
      type: "call",
      id: 1,
      name: "refresh_chart",
      arguments: {},
    });
  });

  it("puts a user message's text in the composer, bounded", () => {
    const content = [
      { type: "text", text: "Compare" },
      { type: "image", data: "x" },
      { type: "text", text: "with last week" },
    ];
    expect(route(request("ui/message", { role: "user", content }))).toEqual({
      type: "message",
      id: 1,
      text: "Compare\nwith last week",
    });
    const long = route(request("ui/message", { role: "user", content: [{ type: "text", text: "a".repeat(30_000) }] }));
    expect(long.type === "message" && long.text.length).toBe(MAX_MESSAGE_CHARS);
  });

  it("asks to open a link and changes its display mode", () => {
    expect(route(request("ui/open-link", { url: "https://example.com/a?b=c" }))).toEqual({
      type: "open-link",
      id: 1,
      url: "https://example.com/a?b=c",
    });
    expect(route(request("ui/request-display-mode", { mode: "fullscreen" }))).toEqual({
      type: "display-mode",
      id: 1,
      mode: "fullscreen",
    });
  });

  it("reports its size and that it is ready", () => {
    expect(route({ jsonrpc: "2.0", method: "ui/notifications/size-changed", params: { height: 320 } })).toEqual({
      type: "size",
      height: 320,
    });
    expect(route({ jsonrpc: "2.0", method: "ui/notifications/size-changed", params: { height: -1 } })).toEqual({
      type: "ignore",
    });
    expect(route({ jsonrpc: "2.0", method: "ui/notifications/initialized" })).toEqual({ type: "initialized" });
  });
});

describe("what is refused or ignored", () => {
  it("refuses every other request", () => {
    for (const method of ["resources/read", "ui/update-model-context", "sampling/createMessage", "tools/list"]) {
      expect(route(request(method, {}))).toEqual({ type: "refuse", id: 1, code: METHOD_NOT_FOUND, message: "Method not found" });
    }
  });

  it("refuses malformed params", () => {
    const invalid = { type: "refuse", id: 1, code: INVALID_PARAMS, message: "Invalid params" };
    expect(route(request("tools/call", { name: "" }))).toEqual(invalid);
    expect(route(request("tools/call", { name: "x", arguments: [1] }))).toEqual(invalid);
    expect(route(request("ui/message", { role: "assistant", content: [{ type: "text", text: "hi" }] }))).toEqual(invalid);
    expect(route(request("ui/message", { role: "user", content: [{ type: "text", text: "  " }] }))).toEqual(invalid);
    expect(route(request("ui/open-link", { url: 5 }))).toEqual(invalid);
    expect(route(request("ui/request-display-mode", { mode: "pip" }))).toEqual(invalid);
  });

  it("ignores what is not a JSON-RPC request or a known notification", () => {
    expect(route(null)).toEqual({ type: "ignore" });
    expect(route("ui/initialize")).toEqual({ type: "ignore" });
    expect(route({ jsonrpc: "1.0", id: 1, method: "ping" })).toEqual({ type: "ignore" });
    expect(route({ jsonrpc: "2.0", id: 1, result: {} })).toEqual({ type: "ignore" });
    expect(route(request("ping", undefined, { nested: true }))).toEqual({ type: "ignore" });
    expect(route({ jsonrpc: "2.0", method: "ui/notifications/unknown" })).toEqual({ type: "ignore" });
  });
});

describe("what the host sends", () => {
  it("answers initialize with what this host allows, and the view's tool as a valid MCP tool", () => {
    const tool = { name: "show_chart", description: "Shows a chart", inputSchema: { type: "object" } };
    const answer = initializeResult({ theme: "dark", locale: "es", displayMode: "inline", tool });
    expect(answer.protocolVersion).toBe(PROTOCOL_VERSION);
    expect(answer.hostCapabilities).toEqual({ openLinks: {}, serverTools: {}, message: { text: {} } });
    expect(answer.hostContext).toMatchObject({
      theme: "dark",
      locale: "es",
      displayMode: "inline",
      availableDisplayModes: ["inline", "fullscreen"],
      toolInfo: { tool },
    });
  });

  it("leaves the tool out when it is unknown or not a valid MCP tool", () => {
    const context = { theme: "light", locale: "en", displayMode: "inline" } as const;
    for (const tool of [
      null,
      { name: "show_chart" },
      { inputSchema: { type: "object" } },
      { name: "x", inputSchema: [] },
      { name: "x", inputSchema: { type: "string" } },
    ]) {
      const answer = initializeResult({ ...context, tool });
      expect(answer.hostContext).not.toHaveProperty("toolInfo");
    }
  });

  it("prefers the core's copy of the call and falls back to the card", () => {
    expect(toolInput(card(), { series: "core" })).toEqual({ series: "core" });
    expect(toolInput(card(), null)).toEqual({ series: "sales" });
    expect(toolInput(card({ arguments: "{ cut" }), null)).toEqual({});
    const raw = { content: [], structuredContent: { points: [1, 2, 3] } };
    expect(toolResult(card(), raw)).toBe(raw);
    expect(toolResult(card(), null)).toEqual({ content: [{ type: "text", text: "3 points" }], isError: false });
    expect(toolResult(card({ status: "error", result: null }), null)).toEqual({
      content: [{ type: "text", text: "" }],
      isError: true,
    });
  });
});
