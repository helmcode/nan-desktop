// The host side of the MCP Apps protocol (the io.modelcontextprotocol/ui
// extension), as pure functions: what a view's JSON-RPC message asks for,
// and the messages the host sends back. A view may initialize, call tools
// of its own connector, put text in the composer, ask to open a link, and
// change its height or display mode inside the panel. Every other request
// is refused; unknown notifications and stray responses are ignored.

import type { Theme } from "../../theme/theme";
import type { CallEvent } from "../callCards";

/** The protocol version this host speaks. */
export const PROTOCOL_VERSION = "2026-01-26";

export type DisplayMode = "inline" | "fullscreen";

const DISPLAY_MODES: readonly DisplayMode[] = ["inline", "fullscreen"];

/** Longest text a view may put in the composer, in characters. */
export const MAX_MESSAGE_CHARS = 20_000;

type Id = string | number;

/** A JSON object. */
export type JsonObject = { [key: string]: unknown };

/** What a view's message asks the host to do. */
export type AppAction =
  | { type: "initialize"; id: Id }
  | { type: "initialized" }
  | { type: "call"; id: Id; name: string; arguments: JsonObject }
  | { type: "message"; id: Id; text: string }
  | { type: "open-link"; id: Id; url: string }
  | { type: "size"; height: number }
  | { type: "display-mode"; id: Id; mode: DisplayMode }
  | { type: "ping"; id: Id }
  | { type: "refuse"; id: Id; code: number; message: string }
  | { type: "ignore" };

export const METHOD_NOT_FOUND = -32601;
export const INVALID_PARAMS = -32602;
/** A request the host understood but will not do now (an inactive tab,
 *  a link already waiting, too many calls). */
export const REFUSED = -32000;

function isObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isId(value: unknown): value is Id {
  return typeof value === "string" || (typeof value === "number" && Number.isFinite(value));
}

/** The text of a `ui/message`: its text blocks joined, or null. */
function messageText(params: JsonObject): string | null {
  if (params.role !== "user" || !Array.isArray(params.content)) return null;
  const parts = params.content.flatMap((block: unknown) =>
    isObject(block) && block.type === "text" && typeof block.text === "string" ? [block.text] : [],
  );
  const text = parts.join("\n").trim();
  return text ? text.slice(0, MAX_MESSAGE_CHARS) : null;
}

/** What `data` (a message from the view's frame) asks for. */
export function route(data: unknown): AppAction {
  if (!isObject(data) || data.jsonrpc !== "2.0" || typeof data.method !== "string") {
    return { type: "ignore" };
  }
  const method = data.method;
  const params = isObject(data.params) ? data.params : {};
  if (!("id" in data)) {
    if (method === "ui/notifications/initialized") return { type: "initialized" };
    if (method === "ui/notifications/size-changed") {
      const height = params.height;
      return typeof height === "number" && Number.isFinite(height) && height >= 0
        ? { type: "size", height }
        : { type: "ignore" };
    }
    return { type: "ignore" };
  }
  const id = data.id;
  if (!isId(id)) return { type: "ignore" };
  const invalid = (): AppAction => ({ type: "refuse", id, code: INVALID_PARAMS, message: "Invalid params" });
  switch (method) {
    case "ui/initialize":
      return { type: "initialize", id };
    case "ping":
      return { type: "ping", id };
    case "tools/call": {
      const name = params.name;
      const args = params.arguments ?? {};
      if (typeof name !== "string" || !name || !isObject(args)) return invalid();
      return { type: "call", id, name, arguments: args };
    }
    case "ui/message": {
      const text = messageText(params);
      return text === null ? invalid() : { type: "message", id, text };
    }
    case "ui/open-link": {
      const url = params.url;
      return typeof url === "string" && url ? { type: "open-link", id, url } : invalid();
    }
    case "ui/request-display-mode": {
      const mode = DISPLAY_MODES.find((known) => known === params.mode);
      return mode ? { type: "display-mode", id, mode } : invalid();
    }
    default:
      return { type: "refuse", id, code: METHOD_NOT_FOUND, message: "Method not found" };
  }
}

export function result(id: Id, value: JsonObject): JsonObject {
  return { jsonrpc: "2.0", id, result: value };
}

export function failure(id: Id, code: number, message: string): JsonObject {
  return { jsonrpc: "2.0", id, error: { code, message } };
}

export function notification(method: string, params: JsonObject): JsonObject {
  return { jsonrpc: "2.0", method, params };
}

/** What the host tells a view about where it runs. */
interface HostContext {
  theme: Theme;
  locale: string;
  displayMode: DisplayMode;
  /** The call's tool as a valid MCP `Tool` (name, description,
   *  inputSchema), or null when the core did not give it. */
  tool: JsonObject | null;
}

/** The `ui/initialize` result. `toolInfo` is sent only with a whole
 *  tool: the SDK rejects a tool without an object input schema. */
export function initializeResult(context: HostContext): JsonObject {
  const hostContext: JsonObject = {
    theme: context.theme,
    locale: context.locale,
    displayMode: context.displayMode,
    availableDisplayModes: DISPLAY_MODES,
    platform: "desktop",
  };
  const schema = context.tool?.inputSchema;
  if (context.tool && isObject(schema) && schema.type === "object" && typeof context.tool.name === "string") {
    hostContext.toolInfo = { tool: context.tool };
  }
  return {
    protocolVersion: PROTOCOL_VERSION,
    hostInfo: { name: "helmcode-desktop", version: "1" },
    hostCapabilities: {
      openLinks: {},
      serverTools: {},
      message: { text: {} },
    },
    hostContext,
  };
}

/** The call's arguments: the core's copy, else the card's when it is
 *  whole JSON, else none. */
export function toolInput(card: CallEvent, kept: unknown): JsonObject {
  if (isObject(kept)) return kept;
  try {
    const parsed: unknown = JSON.parse(card.arguments);
    return isObject(parsed) ? parsed : {};
  } catch {
    return {};
  }
}

/** The call's result: the core's raw copy, else the card's text. */
export function toolResult(card: CallEvent, kept: unknown): JsonObject {
  if (isObject(kept)) return kept;
  return {
    content: [{ type: "text", text: card.result ?? "" }],
    isError: card.status === "error",
  };
}
