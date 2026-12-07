// The core's side of the Chrome extension UI: the event a browser action
// sends when the extension cannot act (src-tauri/src/browser/extension_missing.rs)
// and the extension's Chrome Web Store page, which only the core knows.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { normalizeExtensionStatus } from "../core";
import type { ExtensionMissing } from "./extensionMissing";

export const EXTENSION_MISSING_EVENT = "browser://extension-missing";

/// The event's payload, or null when it is malformed or the extension is
/// connected after all.
export function normalizeMissing(value: unknown): ExtensionMissing | null {
  const raw = (value ?? {}) as Record<string, unknown>;
  if (typeof raw.conversation_id !== "number") return null;
  const status = normalizeExtensionStatus(raw);
  if (status.state === "connected") return null;
  return { conversationId: raw.conversation_id, status };
}

/// The store address from the core, or null when it is not an https one.
export function normalizeStoreUrl(value: unknown): string | null {
  return typeof value === "string" && value.startsWith("https://") ? value : null;
}

export async function getExtensionStoreUrl(): Promise<string | null> {
  return normalizeStoreUrl(await invoke<unknown>("extension_store_url"));
}

export function onExtensionMissing(handler: (missing: ExtensionMissing) => void): Promise<UnlistenFn> {
  return listen<unknown>(EXTENSION_MISSING_EVENT, (event) => {
    const missing = normalizeMissing(event.payload);
    if (missing) handler(missing);
  });
}
