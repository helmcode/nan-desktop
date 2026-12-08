// The renderer side of the core's connectors_* commands
// (src-tauri/src/connectors/commands.rs), its change event and the chat's
// call and notice events (src-tauri/src/connectors/chat.rs), the stored
// calls of a conversation (src-tauri/src/connectors/history.rs) and the
// chat's end-of-reply events.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  endedConversation,
  normalizeCall,
  normalizeHistory,
  normalizeNotice,
  type CallEvent,
  type HistoryEntry,
} from "./callCards";
import type { AuthorizeOutcome, Change, SaveOutcome, SaveRequest, Snapshot } from "./types";

/** Emitted by the core whenever a connector's status, tools or settings change. */
export const CONNECTORS_CHANGED_EVENT = "connectors://changed";
/** Emitted for every state of a connector tool call in a chat. */
export const CONNECTOR_CALL_EVENT = "connectors://call";
/** Emitted when a reply went without connector tools. */
export const CONNECTOR_NOTICE_EVENT = "connectors://notice";
/** The chat events that end a reply. */
export const CHAT_END_EVENTS = ["chat://done", "chat://stopped", "chat://error"] as const;
/** The core's answer when the user declined a change's confirmation. */
export const CHANGE_DECLINED = "declined";

export function listConnectors(): Promise<Snapshot> {
  return invoke<Snapshot>("connectors_list");
}

export function saveConnector(request: SaveRequest): Promise<SaveOutcome> {
  return invoke<SaveOutcome>("connectors_save", { request });
}

/** Rejects with `CHANGE_DECLINED` when the user declined its confirmation. */
export function changeConnectors(change: Change): Promise<Snapshot> {
  return invoke<Snapshot>("connectors_change", { change });
}

/** Opens the connector's authorization page in the browser and resolves
 *  once the user finishes there, cancels, or the time runs out. */
export function authorizeConnector(id: string): Promise<AuthorizeOutcome> {
  return invoke<AuthorizeOutcome>("connectors_authorize", { request: { id } });
}

/** Stops waiting for the browser; `authorizeConnector` then resolves as cancelled. */
export function cancelAuthorization(id: string): Promise<void> {
  return invoke<void>("connectors_authorize_cancel", { request: { id } });
}

export function isDeclined(error: unknown): boolean {
  return error === CHANGE_DECLINED;
}

/** The stored connector calls of a conversation's replies. */
export async function connectorCallHistory(conversationId: number): Promise<HistoryEntry[]> {
  const entries = await invoke<unknown>("connectors_call_history", { request: { conversation_id: conversationId } });
  return normalizeHistory(entries);
}

export function onConnectorsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen(CONNECTORS_CHANGED_EVENT, () => handler());
}

export function onConnectorCall(handler: (event: CallEvent) => void): Promise<UnlistenFn> {
  return listen<unknown>(CONNECTOR_CALL_EVENT, (event) => {
    const call = normalizeCall(event.payload);
    if (call) handler(call);
  });
}

/** `handler` gets the conversation whose request went without connector
 *  tools. */
export function onConnectorNotice(handler: (conversationId: number) => void): Promise<UnlistenFn> {
  return listen<unknown>(CONNECTOR_NOTICE_EVENT, (event) => {
    const conversationId = normalizeNotice(event.payload);
    if (conversationId !== null) handler(conversationId);
  });
}

/** `handler` gets the conversation whose reply ended (done, stopped or failed). */
export async function onChatEnded(handler: (conversationId: number) => void): Promise<UnlistenFn> {
  const stops = await Promise.all(
    CHAT_END_EVENTS.map((name) =>
      listen<unknown>(name, (event) => {
        const conversationId = endedConversation(event.payload);
        if (conversationId !== null) handler(conversationId);
      }),
    ),
  );
  return () => stops.forEach((stop) => stop());
}
