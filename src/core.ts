// Round-2 IPC contract with the Rust core, in ONE typed module.
//
// Every command name, event name and payload shape introduced in round 2
// (inline approvals, per-grant approval modes, web preview, local file
// preview) lives here and mirrors the core exactly:
//   - event payloads are serde structs WITHOUT rename_all, so their fields
//     are snake_case (src-tauri/src/tools/approvals.rs, src/preview.rs);
//   - command arguments are Tauri's default camelCase (`approval_id` in
//     Rust is `approvalId` here), like every other command in the app.
// The core stays the security model: the renderer only renders affordances
// and forwards the user's decision; the core decides and enforces.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AttachmentKind, BrowserBackend, GrantView } from "./types";

// ---------------------------------------------------------------------------
// Inline approvals (S14) - src-tauri/src/tools/approvals.rs
// ---------------------------------------------------------------------------

/// Event the core emits when an assistant action needs the user's decision.
export const APPROVAL_REQUEST_EVENT = "tools://approval-request";
/// Event the core emits when a pending request is closed (answered,
/// expired or abandoned by a stopped turn).
export const APPROVAL_RESOLVED_EVENT = "tools://approval-resolved";

/// Tool action kind (`ToolAction::kind()` in the core). Unknown kinds
/// render generically.
export type ApprovalAction =
  | "read_file"
  | "list_files"
  | "write_file"
  | "replace_file"
  | "move_path"
  | "delete_path"
  | "run_command"
  | (string & {});

/// `tools://approval-request` payload (`ApprovalRequest` in the core).
export interface ApprovalRequest {
  /// Pending request id; echoed back in `tools_approval_respond`.
  approval_id: string;
  conversation_id: number | null;
  action: ApprovalAction;
  /// Ready-made Spanish copy (the native dialog wording).
  title: string;
  text: string;
  summary: string;
  /// Target path (for run_command: the working folder).
  path: string | null;
  /// move_path destination.
  dest_path: string | null;
  /// run_command command line.
  command: string | null;
  /// Bounded change preview for writes.
  diff_preview: string | null;
  /// delete_path without a reachable trash: the deletion is permanent.
  permanent: boolean;
  /// The folder allows this without asking, but the assistant browsed the
  /// web in this task (in-app browser protection).
  after_browsing?: boolean;
  expires_in_secs: number;
  /// `share_artifact` only: what the share does (built by the core).
  share?: ShareAsk;
  /// Browser cards with the Chrome extension: the assistant's one-sentence
  /// description of the action (D23). Model text, shown as its claim.
  action_summary?: string;
  /// Browser cards: the request comes from the user's Chrome (the core
  /// knows the backend), so the card points at a Chrome tab.
  in_chrome?: boolean;
}

/// The share a `share_artifact` card asks about (`ShareAsk` in the core).
export interface ShareAsk {
  file_name: string;
  /// Which file: `folder` (location = full path, home as ~), `website` or
  /// `conversation` (written in this conversation; location = its name),
  /// `generated` (an image the app made).
  source: "folder" | "website" | "conversation" | "generated" | (string & {});
  location: string;
  title: string;
  audience: "public" | "emails" | "org" | (string & {});
  recipients: string[];
  /// 0 = never (org only).
  expires_days: number;
  notify: boolean;
  /// The risk the user's "Allow" accepts.
  risk: "public" | "external" | null;
}

/// `tools://approval-resolved` payload (`ApprovalResolved` in the core).
export interface ApprovalResolved {
  approval_id: string;
  granted: boolean;
}

/// Event the core emits after a NATIVE per-action dialog (computer-wide)
/// was answered. Informational only (it carries no capability): the chat
/// counts it for the allow-mode suggestion.
export const APPROVAL_NATIVE_EVENT = "tools://approval-native";

/// `tools://approval-native` payload (`NativeDecision` in the core).
export interface NativeDecision {
  conversation_id: number | null;
  action: ApprovalAction;
  path: string | null;
  granted: boolean;
  /// Asked only because the assistant browsed the web in this task.
  after_browsing?: boolean;
}

export function onNativeDecision(handler: (decision: NativeDecision) => void): Promise<UnlistenFn> {
  return listen<NativeDecision>(APPROVAL_NATIVE_EVENT, (event) => handler(event.payload));
}

/// `chat_send` arguments. `grantIds` is the conversation's folder
/// selection: the core validates its file actions against those grants
/// only (empty = no folder: the session temp folder is offered instead).
export type ChatSendArgs = {
  conversationId: number;
  model: string;
  content: string;
  grantIds: string[];
  /// The skill turned on for this conversation (T14). Only the id crosses
  /// the boundary: the core reads the skill from its own store and adds it
  /// to this reply's context. Omitted when no skill is on.
  skillId?: string;
  /// A "Continue" click on an unfinished turn. The content is a normal
  /// user message; the flag only reaches the core's turn summary.
  continuation?: boolean;
  /// Files attached in the composer: the staged id, plus the text the
  /// renderer extracted for a document. Omitted when there are none.
  attachments?: AttachmentInput[];
  /// Shared links for this account (`/api/auth/me`): `on` offers the model
  /// `share_artifact`; `paywall` only adds a one-line hint so it can explain
  /// the plan lacks them. Omitted when off/unknown.
  artifacts?: "on" | "paywall";
  /// R-V1: the technical details of a video request ("Ask for a change in
  /// this scene"), for the model only: the core validates them and adds a
  /// system note for this reply; they are never stored or shown.
  videoContext?: import("./video/api").VideoAskContext;
  /// Editing a sent message: the row it replaces and the attachments of it
  /// that stay. The core removes every later message in the same save.
  edit?: import("./messageEdit/api").EditPayload;
};

// ---------------------------------------------------------------------------
// Chat attachments - src-tauri/src/attachments.rs
//
// The core opens the native picker and reads dropped files from the
// window's own drop event, so the renderer never names a path; it only
// receives staged ids (plus a thumbnail path for images) and reads a
// staged DOCUMENT back once to extract its text locally.
// ---------------------------------------------------------------------------

/// A file staged for the next message (`StagedAttachment` in the core).
export interface StagedAttachment {
  id: string;
  kind: AttachmentKind;
  name: string;
  size: number;
  /// The prepared image (asset protocol); null for documents.
  preview_path: string | null;
}

/// A file that could not be attached, with the core's reason
/// (`too_many`, `too_large`, `total_too_large`, `unsupported`,
/// `unreadable`, `not_allowed`, `protocol`).
export interface RejectedFile {
  name: string;
  reason: string;
}

export interface StageResult {
  staged: StagedAttachment[];
  rejected: RejectedFile[];
}

export interface AttachmentInput {
  id: string;
  text?: string;
}

/// Files dropped on the window, staged by the core.
export const ATTACHMENTS_DROPPED_EVENT = "attachments://dropped";

export function pickAttachments(): Promise<StageResult> {
  return invoke<StageResult>("attachments_pick");
}

export function stageAttachmentBytes(name: string, dataBase64: string): Promise<StagedAttachment> {
  return invoke<StagedAttachment>("attachments_stage_bytes", { name, dataBase64 });
}

export async function readAttachment(id: string): Promise<Uint8Array> {
  // Raw IPC response: an ArrayBuffer (a number array from older shims).
  const raw = await invoke<ArrayBuffer | ArrayBufferView | number[]>("attachment_read", { id });
  if (Array.isArray(raw)) return Uint8Array.from(raw);
  if (ArrayBuffer.isView(raw)) return new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength);
  return new Uint8Array(raw);
}

export function discardAttachment(id: string): Promise<void> {
  return invoke("attachment_discard", { id });
}

export function onAttachmentsDropped(handler: (result: StageResult) => void): Promise<UnlistenFn> {
  return listen<StageResult>(ATTACHMENTS_DROPPED_EVENT, (event) => handler(event.payload));
}

export function sendChat(args: ChatSendArgs): Promise<void> {
  return invoke("chat_send", { ...args });
}

export function respondToApproval(approvalId: string, granted: boolean): Promise<void> {
  return invoke("tools_approval_respond", { approvalId, granted });
}

export function onApprovalRequest(handler: (req: ApprovalRequest) => void): Promise<UnlistenFn> {
  return listen<ApprovalRequest>(APPROVAL_REQUEST_EVENT, (event) => handler(event.payload));
}

export function onApprovalResolved(handler: (res: ApprovalResolved) => void): Promise<UnlistenFn> {
  return listen<ApprovalResolved>(APPROVAL_RESOLVED_EVENT, (event) => handler(event.payload));
}

// ---------------------------------------------------------------------------
// Per-grant approval mode (S13) - src-tauri/src/tools/mod.rs
// ---------------------------------------------------------------------------

/// `ApprovalMode` (serde snake_case). `Grant.mode` is part of every grant
/// in `tools_grant_list`, the whole-computer grant included (R22).
export type GrantMode = "ask" | "allow";

/// What a stored grant without a known mode means (the core's default):
/// always the safe `ask`. Also the whole-computer dialog's starting choice.
export const DEFAULT_GRANT_MODE: GrantMode = "ask";

/// The starting mode for a folder the user is about to add (0.2.16): early
/// testers found approving every action tiring and prefer to opt in to
/// asking. The core still confirms `allow` natively after the picker.
export const NEW_FOLDER_MODE: GrantMode = "allow";

export function normalizeGrantMode(value: unknown): GrantMode {
  return value === "allow" ? "allow" : "ask";
}

/// The stored mode of one grant.
export async function getGrantMode(grantId: string): Promise<GrantMode> {
  return normalizeGrantMode(await invoke<unknown>("tools_grant_mode_get", { grantId }));
}

/// Switch a grant's mode. `allow` shows a native confirmation in the core;
/// when the user declines it the grant comes back UNCHANGED, so callers
/// must trust the returned grant, not the requested mode.
export function setGrantMode(grantId: string, mode: GrantMode): Promise<GrantView> {
  return invoke<GrantView>("tools_grant_set_mode", { grantId, mode });
}

/// Set the in-app browser permission mode. `allow` shows a native
/// confirmation in the core and rejects (`declined`) when the user cancels;
/// `ask` also ends a session allow. Resolves to the stored mode.
export async function setBrowserMode(mode: GrantMode): Promise<GrantMode> {
  return normalizeGrantMode(await invoke<unknown>("tools_set_browser_mode", { mode }));
}

export type { BrowserBackend };

export function normalizeBrowserBackend(value: unknown): BrowserBackend {
  return value === "extension" ? "extension" : "in_app";
}

/// Choose the browser backend. Switching to the extension shows a native
/// confirmation in the core and rejects (`declined`) when the user cancels.
/// Resolves to the stored backend.
export async function setBrowserBackend(backend: BrowserBackend): Promise<BrowserBackend> {
  return normalizeBrowserBackend(await invoke<unknown>("tools_set_browser_backend", { backend }));
}

/// What the app knows about the Chrome extension (`extension_status` in the
/// core). The core sends no change event: the Browser section polls.
export type ExtensionStatus =
  | { state: "not_installed" }
  | { state: "disconnected" }
  | { state: "connected"; ext_version: string }
  | { state: "incompatible"; ext_version: string; update: "app" | "extension" };

/// How often the open Browser section asks for the extension's state, so a
/// fresh install shows up without a reload.
export const EXTENSION_STATUS_POLL_MS = 2000;

export function normalizeExtensionStatus(value: unknown): ExtensionStatus {
  const raw = (value ?? {}) as Record<string, unknown>;
  const ext_version = typeof raw.ext_version === "string" ? raw.ext_version : "";
  switch (raw.state) {
    case "disconnected":
      return { state: "disconnected" };
    case "connected":
      return { state: "connected", ext_version };
    case "incompatible":
      // An unknown side reads as the extension: updating it is the advice
      // that never asks for an app the user may already have up to date.
      return { state: "incompatible", ext_version, update: raw.update === "app" ? "app" : "extension" };
    default:
      return { state: "not_installed" };
  }
}

export async function getExtensionStatus(): Promise<ExtensionStatus> {
  return normalizeExtensionStatus(await invoke<unknown>("extension_status"));
}

/// Let the in-app browser work without asking until the app quits (the
/// core confirms natively and rejects when the user cancels).
export function allowBrowserForSession(): Promise<void> {
  return invoke<void>("tools_browser_allow_for_session");
}

/// Open the native folder picker and grant the chosen folder with `mode`
/// (the core confirms `allow` natively). Null when the picker was cancelled.
export function addGrant(profileId: string, mode: GrantMode = DEFAULT_GRANT_MODE): Promise<GrantView | null> {
  return invoke<GrantView | null>("tools_grant_add", { profileId, mode });
}

// ---------------------------------------------------------------------------
// Web preview through the platform fetch wrapper (S21) - src/preview.rs
// ---------------------------------------------------------------------------

export interface WebPreview {
  /// Final URL after redirects.
  url: string;
  title: string | null;
  content_type: string;
  /// Readable text (markdown or plain), capped at 256 KiB by the core.
  text: string;
}

/// Typed failure kinds of `web_preview_fetch` (`Rejection.kind`). Every one
/// of them falls back to the open-in-browser card.
export type WebPreviewErrorKind =
  | "invalid_url"
  | "unauthorized"
  | "not_found"
  | "rate_limited"
  | "unavailable"
  | "protocol";

export function fetchWebPreview(profileId: string, url: string): Promise<WebPreview> {
  return invoke<WebPreview>("web_preview_fetch", { profileId, url });
}

// ---------------------------------------------------------------------------
// Shared artifact links in the preview (issue #57) - src/artifact_link.rs
//
// The core fetches the share page and the artifact bytes itself (no
// credentials). HTML comes back as a sandboxed site URL (the same
// ephemeral document class as a user's own HTML file); every other type as
// base64 bytes for the existing renderers.
// ---------------------------------------------------------------------------

export type ArtifactLinkKind = "html" | "pdf" | "image" | "markdown" | "text" | "sheet" | "docx";

export interface ArtifactLinkPayload {
  kind: string;
  title?: string | null;
  filename?: string | null;
  size: number;
  base64?: string;
  siteUrl?: string;
}

export interface ArtifactLinkPreview {
  kind: ArtifactLinkKind | "unsupported";
  title: string | null;
  filename: string | null;
  bytes: Uint8Array;
  /// HTML only, and only the core's sandboxed scheme; null otherwise.
  siteUrl: string | null;
}

const ARTIFACT_KINDS: ReadonlySet<string> = new Set(["html", "pdf", "image", "markdown", "text", "sheet", "docx"]);

/// The sandboxed URL of an HTML artifact, or null (any other kind, or a
/// URL that is not the core's site scheme: never frame an arbitrary URL).
export function artifactSiteUrl(payload: ArtifactLinkPayload): string | null {
  if (payload.kind !== "html" || typeof payload.siteUrl !== "string") return null;
  return SITE_URL.test(payload.siteUrl) ? payload.siteUrl : null;
}

export async function fetchArtifactLinkPreview(url: string): Promise<ArtifactLinkPreview> {
  const payload = await invoke<ArtifactLinkPayload>("artifact_link_preview", { url });
  const label = (value: unknown) => (typeof value === "string" && value.trim() ? value : null);
  return {
    kind: ARTIFACT_KINDS.has(payload.kind) ? (payload.kind as ArtifactLinkKind) : "unsupported",
    title: label(payload.title),
    filename: label(payload.filename),
    bytes: typeof payload.base64 === "string" ? base64ToBytes(payload.base64) : new Uint8Array(),
    siteUrl: artifactSiteUrl(payload),
  };
}

// ---------------------------------------------------------------------------
// Local file preview (S21) - src/preview.rs
//
// The CSP forbids data:/blob: images and fetches to asset:, so the renderer
// never reads disk directly: the core reads a file inside an active grant
// (8 MiB cap, deny-list and symlinks refused) and returns its bytes.
// ---------------------------------------------------------------------------

export interface FilePreviewPayload {
  /// Standard base64 of the file bytes.
  base64: string;
  size: number;
  /// R20-D: set by the CORE only, when its gating marker says this is a
  /// website write_website wrote this session (src-tauri/src/site_preview.rs).
  selfContainedWebsite?: boolean;
  /// R22: set by the CORE only, for a user's own .html/.htm it registered
  /// in the ephemeral document class (same sandbox and no-network policy;
  /// released with releaseSitePreview when the preview closes).
  htmlDocument?: boolean;
  /// The sandboxed site URL, present with selfContainedWebsite or htmlDocument.
  siteUrl?: string;
}

export interface FileForPreview {
  bytes: Uint8Array;
  /// The sandboxed site URL when the core flagged the file as a
  /// self-contained website or a user HTML document; null otherwise.
  siteUrl: string | null;
  /// R22: true when siteUrl is an ephemeral user-document token the
  /// renderer must release on close (never for a tool website).
  releasable: boolean;
}

/// The only origins a sandboxed site may be loaded from (the core's custom
/// scheme; WebView2 serves it as http://nan-site.localhost). Anything else
/// in the reply is ignored, so the frame never loads an arbitrary URL.
const SITE_URL = /^(?:nan-site:\/\/localhost|http:\/\/nan-site\.localhost)\/[0-9a-f]{32}$/;

export function sandboxedSiteUrl(payload: FilePreviewPayload): string | null {
  const flagged = payload.selfContainedWebsite === true || payload.htmlDocument === true;
  if (!flagged || typeof payload.siteUrl !== "string") return null;
  return SITE_URL.test(payload.siteUrl) ? payload.siteUrl : null;
}

export async function readFileWithSiteForPreview(profileId: string, path: string): Promise<FileForPreview> {
  const payload = await invoke<FilePreviewPayload>("preview_read_file", { profileId, path });
  const siteUrl = sandboxedSiteUrl(payload);
  return {
    bytes: base64ToBytes(payload.base64),
    siteUrl,
    releasable: siteUrl !== null && payload.selfContainedWebsite !== true && payload.htmlDocument === true,
  };
}

/// R22: tell the core a user HTML document's preview closed, so it forgets
/// the bytes. Fire and forget: a failure only leaves the bytes to the
/// core's small ring, which evicts them anyway.
export function releaseSitePreview(siteUrl: string): void {
  const token = siteUrl.slice(siteUrl.lastIndexOf("/") + 1);
  void Promise.resolve()
    .then(() => invoke("preview_release_site", { token }))
    .catch(() => {});
}

/// The typed rejection kind a core command failed with, when it has one.
export function rejectionKind(err: unknown): string | null {
  if (typeof err === "object" && err !== null && typeof (err as { kind?: unknown }).kind === "string") {
    return (err as { kind: string }).kind;
  }
  return null;
}

/// True when a native confirmation was cancelled by the user (`declined`):
/// nothing changed and nothing failed. Commands reject with the plain string
/// (`tools_set_browser_backend`, `tools_set_browser_mode`) or a typed kind.
export function isDeclined(err: unknown): boolean {
  if (err === "declined") return true;
  if (rejectionKind(err) === "declined") return true;
  return err instanceof Error && err.message === "declined";
}

export async function readFileForPreview(profileId: string, path: string): Promise<Uint8Array> {
  return (await readFileWithSiteForPreview(profileId, path)).bytes;
}

// ---------------------------------------------------------------------------
// "Save as…" on a generated image (round 6) - src-tauri/src/images.rs
//
// The user's own action: the core opens the NATIVE save dialog and copies
// the image there, so the destination never comes from the renderer. The
// renderer only names which generated image (under app_data/images) to save.
// Resolves to the saved path, or null when the user cancelled the dialog.
// ---------------------------------------------------------------------------

export function saveImageAs(sourcePath: string): Promise<string | null> {
  return invoke<string | null>("image_save_as", { sourcePath });
}

// ---------------------------------------------------------------------------
// Auto-update (round 7) - src-tauri/src/updater.rs
// ---------------------------------------------------------------------------

/// A newer signed release the core found (and keeps ready to install).
export interface UpdateInfo {
  version: string;
  current_version: string;
}

/// Asks the release feed for a newer version. Never downloads anything.
export function checkForUpdate(): Promise<UpdateInfo | null> {
  return invoke<UpdateInfo | null>("update_check");
}

/// Downloads, verifies (minisign) and installs the update found by the last
/// check, then relaunches the app. Only ever called from the user's click.
export function installUpdate(): Promise<void> {
  return invoke<void>("update_install");
}

export function base64ToBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

// ---------------------------------------------------------------------------
// Crash telemetry - src-tauri/src/telemetry.rs
// ---------------------------------------------------------------------------

/// The only shape of an error the renderer may report: its NAME, from a
/// fixed list (standard error classes + the `typeof` of a non-Error
/// rejection). Mirrors `RENDERER_ERROR_NAMES` in the core, which validates
/// again and owns everything else (no message, no stack).
const ERROR_NAMES: ReadonlySet<string> = new Set([
  "Error",
  "TypeError",
  "RangeError",
  "ReferenceError",
  "SyntaxError",
  "EvalError",
  "URIError",
  "AggregateError",
  "AbortError",
  "DOMException",
  "string",
  "number",
  "bigint",
  "boolean",
  "symbol",
  "undefined",
  "object",
  "function",
]);

export function crashName(raw: unknown): string {
  return typeof raw === "string" && ERROR_NAMES.has(raw) ? raw : "Error";
}

/// Report a renderer crash by error name only. Fire-and-forget: it never
/// throws and never rejects (a failing report must not become a second
/// unhandled rejection).
export function reportRendererCrash(name: unknown): void {
  try {
    void invoke("telemetry_renderer_crash", { name: crashName(name) }).catch(() => undefined);
  } catch {
    // No IPC (tests, a torn-down window): nothing to do.
  }
}

// ---------------------------------------------------------------------------
// In-app browser (computer use, phase 1) - src-tauri/src/browser/mod.rs
// ---------------------------------------------------------------------------

/// Event the core emits (to this window only) whenever the assistant's
/// browser opens, navigates, loads, changes title, closes, or a reply
/// starts / stops driving it.
export const BROWSER_STATE_EVENT = "browser://state";
/// Event the core emits when a page in the browser tried to download a
/// file (downloads are always blocked).
export const BROWSER_DOWNLOAD_BLOCKED_EVENT = "browser://download-blocked";

/// `BrowserView` in the core.
export interface BrowserView {
  open: boolean;
  url: string | null;
  title: string | null;
  loading: boolean;
  /// The conversation whose reply is using the browser right now.
  agent_conversation: number | null;
  /// That reply drives the user's Chrome through the extension.
  in_chrome: boolean;
  /// With Chrome: the site of the page the assistant last read, or null.
  agent_host: string | null;
}

export type BrowserControl = "back" | "forward" | "reload" | "show" | "close";

export const CLOSED_BROWSER: BrowserView = {
  open: false,
  url: null,
  title: null,
  loading: false,
  agent_conversation: null,
  in_chrome: false,
  agent_host: null,
};

/// A well-formed view from whatever the core sent (anything else reads as
/// a closed browser).
export function normalizeBrowserView(raw: unknown): BrowserView {
  if (!raw || typeof raw !== "object") return CLOSED_BROWSER;
  const v = raw as Record<string, unknown>;
  return {
    open: v.open === true,
    url: typeof v.url === "string" ? v.url : null,
    title: typeof v.title === "string" ? v.title : null,
    loading: v.loading === true,
    agent_conversation: typeof v.agent_conversation === "number" ? v.agent_conversation : null,
    in_chrome: v.in_chrome === true,
    agent_host: typeof v.agent_host === "string" ? v.agent_host : null,
  };
}

export async function getBrowserState(): Promise<BrowserView> {
  return normalizeBrowserView(await invoke<unknown>("browser_state"));
}

export function controlBrowser(action: BrowserControl): Promise<void> {
  return invoke("browser_control", { action });
}

export function onBrowserState(handler: (view: BrowserView) => void): Promise<UnlistenFn> {
  return listen<unknown>(BROWSER_STATE_EVENT, (event) => handler(normalizeBrowserView(event.payload)));
}

/// Event the core emits when, in allow mode, the assistant starts using a
/// new site without asking (the chat shows a one-line notice).
export const BROWSER_SITE_USED_EVENT = "browser://site-used";

export interface BrowserSiteUsed {
  conversation_id: number;
  host: string;
}

export function onBrowserSiteUsed(handler: (used: BrowserSiteUsed) => void): Promise<UnlistenFn> {
  return listen<BrowserSiteUsed>(BROWSER_SITE_USED_EVENT, (event) => handler(event.payload));
}

/// The chat window's language, for the browser window title.
export function setBrowserLanguage(language: string): Promise<void> {
  return invoke("browser_set_language", { language });
}

/// The host of the page the browser shows (for "Using the browser on
/// <host>…"), or null.
export function browserHost(url: string | null): string | null {
  if (!url) return null;
  try {
    const parsed = new URL(url);
    return parsed.protocol === "http:" || parsed.protocol === "https:" ? parsed.host : null;
  } catch {
    return null;
  }
}

/// The host for "Using the browser on <host>…". A Chrome reply names the
/// tab the assistant last read, or null; an in-app window left open from
/// before the switch must not be named. Otherwise the in-app window's page.
export function browsingHostOf(view: BrowserView): string | null {
  return view.in_chrome ? view.agent_host : browserHost(view.url);
}

export function onBrowserDownloadBlocked(handler: () => void): Promise<UnlistenFn> {
  return listen(BROWSER_DOWNLOAD_BLOCKED_EVENT, () => handler());
}

/// What the browser bar shows as the address: scheme-less host + path,
/// never a username/password, bounded.
export function displayAddress(url: string | null): string {
  if (!url) return "";
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return "";
    const path = parsed.pathname === "/" ? "" : parsed.pathname;
    const text = `${parsed.host}${path}`;
    return text.length > 90 ? `${text.slice(0, 89)}…` : text;
  } catch {
    return "";
  }
}
