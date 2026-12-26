// Centralized notifications: the renderer side of the core's
// notify_* commands (src-tauri/src/notifications.rs). The core holds the
// session token and downloads item images; the renderer only sees the
// notification content and LOCAL image paths, which it shows through the
// asset protocol.

import { invoke } from "@tauri-apps/api/core";

/** The profiles whose platform sends notifications. */
export type NotifyProfile = "nan" | "helmcode";

/**
 * The active profile when it has notifications; null mounts nothing. MUST
 * match `assets_host` in `src-tauri/src/notifications.rs` (and `assets_host`
 * there matches this type): mounting a bell the core refuses would only show
 * an empty feature, so both lists change together.
 */
export function notifyProfile(activeProfile: string | null): NotifyProfile | null {
  return activeProfile === "nan" || activeProfile === "helmcode" ? activeProfile : null;
}

export type NotifyKind = "changelog" | "announcement" | "event" | "campaign";
export type NotifyPriority = "info" | "important" | "critical";
export type NotifyLayout = "single" | "featured" | "flat";

export interface NotifyImage {
  /** Absolute local path written by the core (never a remote URL). */
  url: string;
  alt: string;
  width: number;
  height: number;
}

export interface NotifyCta {
  label: string;
  kind: "route" | "url";
  route?: string;
  url?: string;
}

export interface NotifyItem {
  title: string;
  body_md: string;
  image: NotifyImage | null;
  cta: NotifyCta | null;
}

export interface Notification {
  id: string;
  kind: NotifyKind;
  priority: NotifyPriority;
  layout: NotifyLayout;
  dismissible: boolean;
  published_at: string;
  items: NotifyItem[];
  /** Only a reopened notification (`notify_get`) carries it. */
  seen_at?: string | null;
}

export interface UnseenReply {
  notification: Notification | null;
  pending: number;
}

export interface HistoryRow {
  id: string;
  kind: NotifyKind;
  priority: NotifyPriority;
  published_at: string;
  title: string;
  extra: number;
  seen_at: string | null;
}

export interface HistoryPage {
  items: HistoryRow[];
  next_cursor: string | null;
}

/** The core's error codes (`{ code }`). */
export type NotifyErrorCode =
  | "unavailable"
  | "not_found"
  | "no_session"
  | "offline"
  | "invalid_request"
  | "server";

export function notifyErrorCode(err: unknown): NotifyErrorCode | null {
  if (err && typeof err === "object" && "code" in err) {
    const code = (err as { code: unknown }).code;
    return typeof code === "string" ? (code as NotifyErrorCode) : null;
  }
  return null;
}

/** The module is off or this session has no in-app channel: show nothing. */
export function isNotifyUnavailable(err: unknown): boolean {
  return notifyErrorCode(err) === "unavailable";
}

export function isNotifyNotFound(err: unknown): boolean {
  return notifyErrorCode(err) === "not_found";
}

export const HISTORY_PAGE_SIZE = 20;

export function getUnseen(profileId: NotifyProfile): Promise<UnseenReply> {
  return invoke<UnseenReply>("notify_unseen", { profileId });
}

export function listHistory(profileId: NotifyProfile, cursor: string | null): Promise<HistoryPage> {
  return invoke<HistoryPage>("notify_history", {
    profileId,
    cursor,
    limit: HISTORY_PAGE_SIZE,
  });
}

export function getNotification(profileId: NotifyProfile, id: string): Promise<Notification> {
  return invoke<Notification>("notify_get", { profileId, id });
}

export function markSeen(profileId: NotifyProfile, id: string): Promise<void> {
  return invoke<void>("notify_seen", { profileId, id });
}

export function recordClick(profileId: NotifyProfile, id: string, item: number): Promise<void> {
  return invoke<void>("notify_click", { profileId, id, item });
}

// A notification was marked seen (by the session cycle or the history):
// whoever shows the unseen state (the bell dot) refreshes it.
export const NOTIFY_SEEN_EVENT = "nan:notify-seen";

export function announceNotifySeen(): void {
  window.dispatchEvent(new Event(NOTIFY_SEEN_EVENT));
}

export function onNotifySeen(listener: () => void): () => void {
  window.addEventListener(NOTIFY_SEEN_EVENT, listener);
  return () => window.removeEventListener(NOTIFY_SEEN_EVENT, listener);
}
