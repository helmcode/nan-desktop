/// Where the assistant browses (F5, SPEC §4.6): the built-in browser
/// window, or the user's Chrome through the NaN extension.
export type BrowserBackend = "in_app" | "extension";

// IPC payload shapes shared by the screens. The renderer never sees profile
// URLs, API keys or session tokens (S4/S12): only ids, names, classified
// error kinds and the user's own content cross the boundary.

export interface ProfileView {
  id: string;
  name: string;
  has_key: boolean;
  key_mask: string | null;
}

/** The account signed in to the active profile (privacy fix: per-user
 * realms). `realm` is the opaque realm hash, used to scope renderer storage;
 * the raw user id never crosses IPC. Absent when nobody is signed in. */
export interface ActiveUser {
  email: string | null;
  realm: string;
}

export interface ProfileOverview {
  profiles: ProfileView[];
  active_profile: string | null;
  active_user?: ActiveUser | null;
  /** The app was updated from a pre-realm build and nobody has signed in
   * since: the login screen says everyone signs in one more time. */
  relogin_pending?: boolean;
}

export interface WebSource {
  title: string;
  url: string;
}

export interface ConversationView {
  id: number;
  title: string;
  updated_at: string;
  last_message: string | null;
}

export interface ChatMessageRow {
  id: number;
  conversation_id: number;
  role: string;
  content: string;
  model: string | null;
  created_at: string;
  // Crash leftovers of a mid-stream kill: the reply never finished.
  partial: boolean;
  // Absolute path of a generated image (assistant image rows only).
  media_path: string | null;
  // Web pages the reply cited (built-in web search).
  sources: WebSource[];
  // Files the reply's tool actions produced and images it generated.
  // Optional: older cores did not send it.
  artifacts?: Artifact[];
  // Image edits: the message whose image the edit started from (null for
  // every other row). Optional: older cores did not send it.
  parent_message_id?: number | null;
  // Why this reply's turn ended: "completed", "tool_cap", "stream_cut",
  // "length" or "user_stop" (null for older replies and crash leftovers).
  // Optional: older cores did not send it.
  end_reason?: string | null;
  // Files attached to a user message (never the extracted text).
  // Optional: older cores did not send it.
  attachments?: MessageAttachment[];
  // Links the reply's share_artifact calls created. Optional: older cores
  // did not send it.
  shares?: SharedLink[];
}

/// A link the assistant created with share_artifact (`SharedLink` in the core).
export interface SharedLink {
  url: string;
  title: string;
  scope: "public" | "emails" | "org" | (string & {});
  recipients: string[];
  /// RFC 3339; null when the server set none.
  expires_at: string | null;
}

/// What a chat attachment is (`AttachmentKind` in the core).
export type AttachmentKind = "image" | "pdf" | "docx" | "sheet" | "text" | "other";

/// An attachment of a stored user message.
export interface MessageAttachment {
  id: string;
  kind: AttachmentKind;
  name: string;
  size: number;
  /// The image file (asset protocol); null for documents.
  path: string | null;
  /// Only the beginning of the document's text was used.
  truncated: boolean;
}

/// A local file picked for an image edit, staged by the core.
export interface StagedEditSource {
  path: string;
  name: string;
}

export interface Artifact {
  path: string;
  kind: "file" | "image";
}

export type GrantScope = "folder" | "computer_wide";

export interface GrantView {
  id: string;
  canonical_path: string;
  granted_at: string;
  profile_id: string;
  scope: GrantScope;
  /// S13 stored approval mode (`Grant.mode`, serde snake_case). The
  /// effective mode of a computer-wide grant is always "ask".
  mode: "ask" | "allow";
}

export interface ToolsSettingsView {
  tools_allow_run_command: boolean;
  /// In-app browser permission mode (`ask` by default; older cores omit it).
  browser_mode?: "ask" | "allow";
  /// The browser is allowed without asking until the app quits.
  browser_session_allow?: boolean;
  /// Where the assistant browses (F5; older cores omit it: `in_app`).
  browser_backend?: BrowserBackend;
}

export type MemoryMode = "remote" | "local";

export interface MemorySettingsView {
  mode: MemoryMode;
}

export interface AppInfo {
  version: string;
  /// S24: true only in builds with the core's `voice-ui` cargo feature.
  voice_ui: boolean;
}
