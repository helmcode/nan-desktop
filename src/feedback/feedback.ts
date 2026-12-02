// "Send feedback" (FEEDBACK.md F3): the renderer half. The core sends the
// report to the active account's own backend with the account key (the key
// and the URL never reach this side); here live the modal's checks, the
// screenshot tray rules and the IPC calls. The core checks everything again.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Strings } from "../i18n";

export const FEEDBACK_TYPES = ["bug", "feature", "model_quality", "docs", "billing", "other"] as const;
export type FeedbackType = (typeof FEEDBACK_TYPES)[number];

export const MAX_MESSAGE_CHARS = 4000;
export const MAX_SHOTS = 5;
export const MAX_SHOT_BYTES = 5 * 1024 * 1024;
export const SHOT_TYPES = ["image/png", "image/jpeg", "image/webp"] as const;

/// Event the core emits with screenshots dropped on the window while the
/// modal is open (`feedback::DROPPED_EVENT`).
export const FEEDBACK_DROPPED_EVENT = "feedback://dropped";

/// One screenshot in the tray: bytes only, never a path.
export interface Shot {
  id: number;
  mime: string;
  base64: string;
  bytes: number;
}

/// Why a screenshot was not added (tray rules and core drop rejects).
export type ShotProblem = "too_many" | "too_large" | "unsupported" | "not_allowed" | "unreadable";

/// What the core returns for a failed send (`feedback::FeedbackError`).
export type FeedbackErrorKind =
  | "missing_key"
  | "unauthorized"
  | "invalid"
  | "too_many_attachments"
  | "too_large"
  | "unsupported_image"
  | "rate_limited"
  | "unavailable"
  | "server"
  | "network"
  | "protocol";

export interface FeedbackError {
  kind: FeedbackErrorKind;
  /// The server's own sentence (429 only).
  message?: string;
}

/// The draft the app keeps while the modal is closed (only a sent report
/// clears it).
export interface FeedbackDraft {
  type: FeedbackType | "";
  message: string;
  shots: Shot[];
}

export const EMPTY_DRAFT: FeedbackDraft = { type: "", message: "", shots: [] };

/// Message length in characters (the server counts characters, not UTF-16
/// units: an emoji is one).
export function messageLength(message: string): number {
  return Array.from(message.trim()).length;
}

export type MessageProblem = "empty" | "too_long";

export function messageProblem(message: string): MessageProblem | null {
  const length = messageLength(message);
  if (length === 0) return "empty";
  if (length > MAX_MESSAGE_CHARS) return "too_long";
  return null;
}

/// Add incoming screenshots to the tray: invalid ones are skipped, and
/// anything past the 5th is blocked. `problem` names the first reason a file
/// did not appear ("too_many" wins: it is what the user can act on).
export function addShots(
  current: readonly Shot[],
  incoming: readonly (Shot | ShotProblem)[],
): { shots: Shot[]; problem: ShotProblem | null } {
  const shots = [...current];
  let problem: ShotProblem | null = null;
  for (const item of incoming) {
    if (typeof item === "string") {
      problem ??= item;
      continue;
    }
    if (shots.length >= MAX_SHOTS) {
      problem = "too_many";
      break;
    }
    shots.push(item);
  }
  return { shots, problem };
}

let nextShotId = 1;

function blobBytes(file: Blob): Promise<ArrayBuffer> {
  if (typeof file.arrayBuffer === "function") return file.arrayBuffer();
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as ArrayBuffer);
    reader.onerror = () => reject(reader.error);
    reader.readAsArrayBuffer(file);
  });
}

function toBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/// A pasted or picked file as a tray item, or why it cannot be one.
export async function shotFromFile(file: File): Promise<Shot | ShotProblem> {
  if (!(SHOT_TYPES as readonly string[]).includes(file.type)) return "unsupported";
  if (file.size > MAX_SHOT_BYTES) return "too_large";
  try {
    const bytes = new Uint8Array(await blobBytes(file));
    return { id: nextShotId++, mime: file.type, base64: toBase64(bytes), bytes: bytes.length };
  } catch {
    return "unreadable";
  }
}

/// A screenshot the core read from a drop.
export function shotFromCore(image: { mime: string; data_base64: string }): Shot {
  const bytes = Math.floor((image.data_base64.length * 3) / 4);
  return { id: nextShotId++, mime: image.mime, base64: image.data_base64, bytes };
}

/// Files on the clipboard (a copied screenshot). Text is left alone.
export function clipboardFiles(data: DataTransfer | null | undefined): File[] {
  if (!data) return [];
  const fromItems = Array.from(data.items ?? [])
    .filter((item) => item.kind === "file")
    .map((item) => item.getAsFile())
    .filter((file): file is File => file !== null);
  return fromItems.length > 0 ? fromItems : Array.from(data.files ?? []);
}

/// Decoded bytes of a tray item (thumbnails are drawn from them).
export function shotBlob(shot: Shot): Blob {
  const binary = atob(shot.base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return new Blob([bytes], { type: shot.mime });
}

/// The coarse app view the report is about (never a path or an id).
export function pageFor(view: "chat" | "settings" | "videos", section: string | null): string {
  if (view === "settings") return `/settings/${section ?? "account"}`;
  return `/${view}`;
}

/// Cmd+Shift+F (macOS) / Ctrl+Shift+F (Windows, Linux) opens the modal.
export function isFeedbackShortcut(e: {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
}): boolean {
  return e.key.toLowerCase() === "f" && e.shiftKey && (e.metaKey || e.ctrlKey) && !e.altKey;
}

export function isMacPlatform(): boolean {
  return typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);
}

/// Send the report. Resolves with the server's thank-you (or null when the
/// reply had none), rejects with a [`FeedbackError`].
export async function sendFeedback(args: {
  type: FeedbackType;
  message: string;
  page: string;
  shots: readonly Shot[];
}): Promise<string | null> {
  const sent = await invoke<{ message?: string | null }>("feedback_send", {
    draft: {
      type: args.type,
      message: args.message.trim(),
      page: args.page,
      attachments: args.shots.map((shot) => shot.base64),
    },
  });
  return sent?.message ?? null;
}

/// Tell the core the modal takes window drops (true) or not.
export function setFeedbackAccepting(accepting: boolean): Promise<void> {
  return invoke("feedback_set_accepting", { accepting });
}

export interface DropOutcome {
  images: { mime: string; data_base64: string }[];
  rejected: ("too_large" | "unsupported_image" | "not_allowed" | "unreadable")[];
}

export function onFeedbackDropped(handler: (outcome: DropOutcome) => void): Promise<UnlistenFn> {
  return listen<DropOutcome>(FEEDBACK_DROPPED_EVENT, (event) => handler(event.payload));
}

/// Core drop rejects in tray terms.
export function dropProblem(reject: DropOutcome["rejected"][number]): ShotProblem {
  return reject === "unsupported_image" ? "unsupported" : reject;
}

/// Normalize whatever the IPC rejected with.
export function asFeedbackError(err: unknown): FeedbackError {
  if (err && typeof err === "object" && "kind" in err && typeof (err as FeedbackError).kind === "string") {
    const { kind, message } = err as FeedbackError;
    return { kind, message: typeof message === "string" && message.trim() ? message : undefined };
  }
  return { kind: "protocol" };
}

/// The text shown for a failed send. 429 shows the server's own sentence.
export function feedbackErrorText(t: Strings, error: FeedbackError): string {
  const e = t.feedback.errors;
  if (error.kind === "rate_limited") return error.message ?? e.rate_limited;
  return e[error.kind] ?? e.protocol;
}

export function shotProblemText(t: Strings, problem: ShotProblem): string {
  return t.feedback.shotProblems[problem];
}
