// The renderer side of the core's MCP Apps commands
// (src-tauri/src/connectors/apps.rs): open a call's view, call a tool for
// a view, and open a link a view asked for.

import { invoke } from "@tauri-apps/api/core";
import type { JsonObject } from "./bridge";

/** A view ready to show: its sandboxed page, the call's arguments and
 *  raw result when the core still keeps them, and the tool. */
interface OpenedApp {
  url: string;
  input: unknown;
  result: unknown;
  tool: JsonObject | null;
}

interface AppTarget {
  conversationId: number;
  connectorId: string;
  tool: string;
}

/** Rejects with a short reason (`unavailable`, `not_an_app`, `timeout`,
 *  `server`, `not_found`, `not_html`, `too_large`). */
export async function openApp(target: AppTarget & { callId: string }): Promise<OpenedApp> {
  const opened = await invoke<OpenedApp>("connectors_app_open", {
    request: {
      conversation_id: target.conversationId,
      call_id: target.callId,
      connector_id: target.connectorId,
      tool: target.tool,
    },
  });
  return { url: opened.url, input: opened.input ?? null, result: opened.result ?? null, tool: opened.tool ?? null };
}

/** Calls `name` of the view's own connector through its permission;
 *  resolves with the raw MCP `CallToolResult`. */
export function callAppTool(target: AppTarget, name: string, args: JsonObject): Promise<JsonObject> {
  return invoke<JsonObject>("connectors_app_call", {
    request: {
      conversation_id: target.conversationId,
      connector_id: target.connectorId,
      tool: name,
      arguments: args,
    },
  });
}

/** Asks the user to confirm in a native dialog; resolves with whether the
 *  link was opened. */
export function openAppLink(connectorId: string, url: string): Promise<boolean> {
  return invoke<boolean>("connectors_app_open_link", { request: { connector_id: connectorId, url } });
}
