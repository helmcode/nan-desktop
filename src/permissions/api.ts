// The core's permission level and "Allow in this chat". The level is one
// setting for the whole app: Ask, Automatic (the default) or Full access.

import { invoke } from "@tauri-apps/api/core";
import type { ServerAnswer } from "./serverQuestion";

export const PERMISSION_LEVELS = ["ask", "automatic", "full"] as const;

export type PermissionLevel = (typeof PERMISSION_LEVELS)[number];

/// The level a new install starts on (tagged "Default" in the UI).
export const DEFAULT_PERMISSION_LEVEL: PermissionLevel = "automatic";

/// A level from the core. Anything unknown reads as Ask, the strictest
/// level, which is also what the core falls back to.
export function normalizePermissionLevel(value: unknown): PermissionLevel {
  return PERMISSION_LEVELS.find((level) => level === value) ?? "ask";
}

/// The stored level.
export async function getPermissionLevel(): Promise<PermissionLevel> {
  return normalizePermissionLevel(await invoke<unknown>("permissions_get_level"));
}

/// Stores a level and returns the one the core kept. Full access asks for a
/// native confirmation first; when the user cancels it, the core returns the
/// level that stays.
export async function setPermissionLevel(level: PermissionLevel): Promise<PermissionLevel> {
  return normalizePermissionLevel(await invoke<unknown>("permissions_set_level", { level }));
}

/// Answers a pending approval with "Allow in this chat". Rejects with the
/// core's typed `{ kind, message }`.
export function allowInChat(approvalId: string): Promise<void> {
  return invoke<void>("permissions_allow_in_chat", { approvalId });
}

/// Answer a card that carries `confirm`.
export function answerQuestion(approvalId: string, answer: ServerAnswer): Promise<void> {
  return invoke("tools_approval_answer", { approvalId, answer });
}
