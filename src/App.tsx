import { Fragment, Suspense, lazy, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import "./App.css";
import { BrandLogo, BrandMark } from "./brand";
import { approvalsReducer, pendingConversationIds, placeCards, type ApprovalCardState } from "./chat/approvals";
import { lastProducedTarget, type DeclaredOutput } from "./chat/autoOpen";
import { rowsForDisplay, titleFromFirstMessage, withConversation } from "./chat/conversationList";
import { messageFiles } from "./chat/filePaths";
import {
  adoptSelection,
  loadSelections,
  pruneSelection,
  saveSelections,
  selectionFor,
  type Selections,
} from "./chat/folderSelection";
import { stripToolMarkup } from "./chat/toolMarkup";
import { BrowserBar, useBrowserView } from "./components/BrowserBar";
import { ApprovalCard } from "./components/ApprovalCard";
import { AttachmentTray, attachProblemText } from "./components/Attachments";
import { useComposerAttachments } from "./chat/useComposerAttachments";
import {
  attachRefusal,
  attachmentPayload,
  pendingAsMessageAttachments,
  type PendingAttachment,
} from "./chat/attachments";
import { ChatImage } from "./components/ChatImage";
import { ChipSection } from "./components/ChipSection";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { FolderPicker } from "./components/FolderPicker";
import { LanguageScreen } from "./components/LanguageScreen";
import type { SaveImageResult } from "./components/useSaveImage";
import { Toast, type ToastNotice } from "./components/Toast";
import { UpdateBanner } from "./components/UpdateBanner";
import { useAppUpdates, type AppUpdates } from "./useAppUpdates";
import { UserMenu, type SettingsPane, type SettingsSection } from "./components/UserMenu";
import {
  DEFAULT_IMAGE_SIZE,
  IMAGE_SIZES,
  VOICE_STORAGE_KEY,
  chatErrorLabel,
  commandErrorLabel,
  editErrorLabel,
  folderName,
  grantErrorLabel,
  hostOf,
  imageErrorLabel,
  profileDescription,
  profileTitle,
  signInErrorLabel,
  storedVoice,
} from "./copy";
import {
  discardAttachment,
  onApprovalRequest,
  onBrowserSiteUsed,
  browsingHostOf,
  onApprovalResolved,
  sendChat,
} from "./core";
import { onVideoChanged, videoGet, videoList, type Aspect, type VideoAskContext } from "./video/api";
import { checkLayout, layoutProblems } from "./video/layoutCheck";
import { LayoutAutoFix } from "./video/layoutAutoFix";
import {
  exportFixChatClosed,
  exportFixDropped,
  exportFixTurnEnded,
  exportFixTurnStarted,
  setExportFixScreen,
  setExportFixSender,
} from "./video/exportFix";
import { useEscape } from "./escapeLayers";
import { VOICE_UI } from "./flags";
import { useI18n, useT, type Strings } from "./i18n";
import {
  IconArrowLeft,
  IconArrowUp,
  IconUser,
  IconBolt,
  IconFile,
  IconFilm,
  IconImage,
  IconPaperclip,
  IconFolder,
  IconBrowser,
  IconGlobe,
  IconMemory,
  IconMic,
  IconPanel,
  IconPencil,
  IconPlus,
  IconShield,
  IconSpeaker,
  IconStop,
  IconTrash,
  IconWarning,
  IconX,
  IconShare,
  IconPlug,
} from "./icons";
import { Markdown } from "./Markdown";
import { targetKey, type PreviewTarget } from "./preview/kind";
import { Settings } from "./Settings";
import { LevelChip } from "./permissions/LevelChip";
import type { ServerAnswer } from "./permissions/serverQuestion";
import { answerAllowInChat, answerApproval, answerServer } from "./permissions/answerApproval";
import { usePermissionLevel } from "./permissions/usePermissionLevel";
import type {
  ChatMessageRow,
  ConversationView,
  ProfileOverview,
  ProfileView,
  WebSource,
} from "./types";
import { ImageEditPanel } from "./imageEdit/ImageEditPanel";
import { useImageEdit } from "./imageEdit/useImageEdit";
import { MAX_EDIT_INSTRUCTION } from "./imageEdit/imageEdit";
import { SkillPicker } from "./skills/SkillPicker";
import { useChatSkills } from "./chat/useChatSkills";
import { reviewHintFor, type SkillFormDraft } from "./skills/chatDraft";
import { ConnectorCallCards } from "./connectors/ConnectorCallCards";
import { useConnectorCalls } from "./connectors/useConnectorCalls";
import { useConnectorLanguage } from "./connectors/useConnectorLanguage";
import { McpAppPanel } from "./connectors/apps/McpAppPanel";
import { useMcpApps } from "./connectors/apps/useMcpApps";
import { fetchAccess, shareSourceFor, type ArtifactsAccess, type ShareSource } from "./artifacts/artifacts";
import { SharedLinkCards } from "./artifacts/SharedLinkCards";
import { ShareArtifactDialog } from "./artifacts/ShareArtifactDialog";
import { SharedLinksView } from "./artifacts/SharedLinksView";
import {
  EMPTY_VIEW,
  TEAM_PROFILE,
  fetchSkillsSharing,
  isTeamSkillId,
  planNextSync,
  syncTeam,
  TEAM_PREFIX,
  scopedTeamView,
  pickableTeamSkills,
  type TeamState,
} from "./skills/team";
import { forgetTeamProject } from "./skills/api";
import { withTeamConnected } from "./skills/connected";
import {
  activeSkillFor,
  adoptActiveSkill,
  draftFromConversation,
  settleSkillDraft,
  filterSkills,
  parseSkillDraftEvent,
  slashQuery,
  withActiveSkill,
  type ActiveSkills,
  type Skill,
  type DistilledDraft,
} from "./skills/skills";
import { useHomeStrings } from "./projects/homeStrings";
import { useResourceFocus } from "./projects/useResourceFocus";
import { useProjectWorkspace } from "./projects/useProjectWorkspace";
import { useWorkspace } from "./workspace";
import { Gallery, useGalleryStrings } from "./gallery/Gallery";
import { ProjectProvider } from "./projects/ProjectProvider";
import { TurnIndicator, useTurnStarts, type ChatActivity, type TurnActivity } from "./chat/TurnIndicator";
import { AUTO_RETRY_DELAY_MS, isContinuable, shouldAutoRetry, UnfinishedTurn } from "./chat/UnfinishedTurn";
import {
  dropQueue,
  EMPTY_QUEUES,
  enqueue,
  heldAfter,
  hold,
  nextToSend,
  queueOf,
  release,
  removeQueued,
  requeueFront,
  takeQueued,
  wantsFlush,
  type Queues,
} from "./chat/queue";
import { QueuedMessages } from "./chat/QueuedMessages";
import { notifyProfile } from "./notify/api";
import { clearNotifyCycle } from "./notify/cycle";
import { NotifyBell } from "./notify/NotifyBell";
import { DeleteConversationDialog } from "./sidebar/DeleteConversationDialog";
import { IntelligencePicker } from "./intelligence/IntelligencePicker";
import { useChatModels } from "./models/useChatModels";
import { ComposerAddMenu } from "./composer/ComposerAddMenu";
import { useAutoGrow } from "./composer/useAutoGrow";
import { useComposerDrafts } from "./composer/useComposerDrafts";

import type { Resource } from "./projects/ProjectHome";
import { ProjectHeader } from "./projects/ProjectHeader";
import { useProjectHome } from "./projects/useProjectHome";
import { Projects } from "./projects/Projects";
import { useProjectStrings } from "./projects/strings";
import { forgetProject } from "./plugins/api";
import { ChatOffer } from "./plugins/ChatOffer";
import { LeaveGuardContext } from "./plugins/leaveGuard";
import { PluginsLink } from "./plugins/PluginsLink";
import type { PluginRoute, UseInChat } from "./plugins/PluginScreen";
import { PluginsSettings } from "./plugins/PluginsSettings";
import { PluginsView } from "./plugins/PluginsView";
import { PLUGINS_TITLE, usePluginStrings } from "./plugins/strings";
import { useChatPlugins } from "./plugins/useChatPlugins";
import type { Seed } from "./plugins/types";
import { useTellCore } from "./plugins/useTellCore";
import { MoveChat } from "./projects/MoveChat";
import { ChatSearch } from "./sidebar/ChatSearch";
import { RecentsSection } from "./sidebar/RecentsSection";
import { SubagentActivity } from "./subagents/SubagentActivity";
import { lastReplyId, RESULT_ROLE } from "./subagents/types";
import { useSubagents } from "./subagents/useSubagents";
import { SidebarToggle } from "./sidebar/SidebarToggle";
import { useSidebarPrefs } from "./sidebar/useSidebarPrefs";
import "./sidebar/sidebar.css";
import { NotifyHistory } from "./notify/NotifyHistory";
import { NotifyHost } from "./notify/NotifyHost";
import type { NotifyView } from "./notify/safety";
import { useNotifyUnseen } from "./notify/useNotifyUnseen";
import { ExtensionMissingCards } from "./browserExtension/ExtensionMissingCards";
import { cardsAt } from "./browserExtension/extensionMissing";
import { useExtensionMissing } from "./browserExtension/useExtensionMissing";
import { FeedbackModal } from "./feedback/FeedbackModal";
import { EMPTY_DRAFT, isFeedbackShortcut, isMacPlatform, pageFor, type AppView, type FeedbackDraft } from "./feedback/feedback";
import { UserMessage } from "./messageEdit/UserMessage";
import { EditBox } from "./messageEdit/EditBox";
import { useMessageEdit, type EditSubmit } from "./messageEdit/useMessageEdit";
import { isEditRefusal, rowsBefore } from "./messageEdit/editDraft";

// The preview pane and its renderers load on first use (S21).
const PreviewPane = lazy(() => import("./preview/PreviewPane"));
import { PreviewDivider } from "./preview/PreviewDivider";
import { usePreviewWidth } from "./preview/usePreviewWidth";
const VideosSurface = lazy(() => import("./video/VideosSurface").then((m) => ({ default: m.VideosSurface })));

// The renderer never sees profile URLs, API keys or session tokens (S4/S12):
// profiles arrive as {id, name, has_key, key_mask} from the Rust core, and
// all HTTP (sign-in, chat streaming, web search, memory sync, web preview)
// happens in Rust. Chat arrives as delta/done/error/activity events only.

// Device-flow payloads (Rust core -> renderer): only non-secret fields.
interface DeviceStarted {
  user_code: string;
}
interface DeviceApproved {
  key_alias: string;
  profile_id: string;
}
interface DeviceError {
  kind: string;
}

// Chat payloads: delta text, conversation ids and classified error kinds.
interface ChatDelta {
  conversation_id: number;
  delta: string;
}
interface ChatIdPayload {
  conversation_id: number;
  // Why the turn ended (`chat://done`: completed / tool_cap / stream_cut /
  // length / interrupted; `chat://stopped`: user_stop). The stored reply
  // carries it too (`end_reason`), which is what the transcript renders from.
  reason?: string;
  // For `interrupted`: the failure kind (`rate_limited` asks to wait).
  error_kind?: string;
}
interface ChatError {
  conversation_id: number;
  kind: string;
}
interface TtsError {
  kind: string;
}
interface ImagesError {
  conversation_id: number;
  kind: string;
}

// Must match src-tauri/src/chat.rs DEFAULT_MODEL.
const DEFAULT_MODEL = "deepseek-v4-flash";

// Must match src-tauri/src/stt.rs MAX_AUDIO_BYTES.
const MAX_STT_BYTES = 25 * 1024 * 1024;

// Recorder MIME types in preference order (webm/opus, then mp4/AAC).
const RECORDING_MIME_CANDIDATES = ["audio/webm", "audio/mp4"];

// Preview state key for a chat that has no conversation row yet.
const NEW_CHAT_KEY = -1;

// Core event: a conversation the account no longer has went from this device
// too (must match `memory::DELETED_EVENT`). The core reports the ids it
// deleted; the renderer never compares lists, because another reply can
// refresh the list during the same sync.
const MEMORY_DELETED_EVENT = "memory://deleted";
interface MemoryDeletedEntry {
  conversation_id: number;
  title: string;
}
interface MemoryDeleted {
  profile_id: string;
  conversations: MemoryDeletedEntry[];
}

/// Longest conversation title the deletion notice quotes; the rest is cut.
const NOTICE_TITLE_MAX = 48;
function cutNoticeTitle(title: string): string {
  const chars = Array.from(title);
  if (chars.length <= NOTICE_TITLE_MAX) return title;
  return `${chars.slice(0, NOTICE_TITLE_MAX).join("").trimEnd()}…`;
}

// Longest conversation title the rename field accepts; mirrors the core's
// `RENAME_MAX_CHARS` (src-tauri/src/chat.rs), which enforces it on save.
const RENAME_MAX_CHARS = 100;

// Round 14 (S2): the Settings surface lists its sections in the sidebar that
// normally holds the chats, and shows one section at a time. Order is the
// reading order of the owner's reference; Permissions comes first: it decides
// when the assistant asks. Account follows with "about" and sign out.
// "links" (Shared links) only shows while shared artifacts are available.
const SETTINGS_SECTIONS: readonly SettingsPane[] = [
  "permissions",
  "account",
  "folders",
  "browser",
  "memory",
  "language",
  "plugins",
  "links",
];

/// The sidebar text of a Settings section.
function settingsSectionLabel(t: Strings, section: SettingsPane): string {
  switch (section) {
    case "permissions":
      return t.settings.permissions.title;
    case "account":
      return t.userMenu.account;
    case "folders":
      return t.settings.folders.title;
    case "browser":
      return t.settings.browser.title;
    case "memory":
      return t.settings.memory.title;
    case "language":
      return t.settings.language.title;
    case "plugins":
      return PLUGINS_TITLE;
    case "links":
      return t.artifacts.links.title;
  }
}

/// The sidebar glyph of a Settings section (the same icon set as the rail).
function SettingsSectionIcon({ section }: { section: SettingsPane }) {
  switch (section) {
    case "permissions":
      return <IconShield size={16} />;
    case "account":
      return <IconUser size={16} />;
    case "folders":
      return <IconFolder size={16} />;
    case "browser":
      return <IconBrowser size={16} />;
    case "memory":
      return <IconMemory size={16} />;
    case "language":
      return <IconGlobe size={16} />;
    case "plugins":
      return <IconPlug size={16} />;
    case "links":
      return <IconShare size={16} />;
  }
}

/// A copy of `set` without `key` (state updates never mutate).
function withoutKey(set: Set<number>, key: number): Set<number> {
  const next = new Set(set);
  next.delete(key);
  return next;
}

type Screen = "loading" | "error" | "picker" | "authorizing" | "chat";
type AuthPhase = "waiting" | "denied" | "expired" | "error";

interface PreviewState {
  target: PreviewTarget;
  open: boolean;
}

/// Citation chips under an answer that used the built-in web search. They
/// open the preview pane; the pane links out to the browser.
function SourceChips({ sources, onOpen }: { sources: WebSource[]; onOpen: (url: string) => void }) {
  const t = useT();
  if (sources.length === 0) return null;
  return (
    <ChipSection label={t.chat.sources} count={sources.length}>
      {sources.map((source, index) => (
        <li key={source.url}>
          <button type="button" className="source-chip" title={source.url} onClick={() => onOpen(source.url)}>
            <span className="source-index">{index + 1}</span>
            <span className="source-title">{source.title}</span>
            <span className="source-host">{hostOf(source.url)}</span>
          </button>
        </li>
      ))}
    </ChipSection>
  );
}

/// Chips for the local files recorded on a reply.
function FileChips({
  paths,
  onOpen,
  onShare,
}: {
  paths: string[];
  onOpen: (path: string) => void;
  /** Shared artifacts available: a share button on each shareable chip. */
  onShare?: (source: ShareSource) => void;
}) {
  const t = useT();
  if (paths.length === 0) return null;
  return (
    <ChipSection label={t.chat.files} count={paths.length}>
        {paths.map((path) => (
          <li key={path}>
            <button
              type="button"
              className="source-chip file-chip"
              title={path}
              aria-label={`${t.preview.open}: ${folderName(path)}`}
              onClick={() => onOpen(path)}
            >
              <IconFile size={13} />
              <span className="source-title">{folderName(path)}</span>
            </button>
            {onShare && shareSourceFor({ kind: "file", ref: path }) && (
              <button
                type="button"
                className="icon-btn file-chip-share"
                aria-label={t.artifacts.shareLabel(folderName(path))}
                title={t.artifacts.share}
                onClick={() => onShare({ kind: "file", path })}
              >
                <IconShare size={13} />
              </button>
            )}
          </li>
        ))}
      </ChipSection>
  );
}

/// R-V1: the videos a reply created or changed. Each opens in the preview
/// pane (the sandboxed player); the pane offers the editor.
function VideoChips({
  ids,
  titles,
  onOpen,
}: {
  ids: string[];
  titles: ReadonlyMap<string, string>;
  onOpen: (projectId: string) => void;
}) {
  const t = useT();
  if (ids.length === 0) return null;
  return (
    <ChipSection label={t.video.previewTitle} count={ids.length}>
      {ids.map((id) => (
        <li key={id}>
          <button type="button" className="source-chip file-chip" onClick={() => onOpen(id)}>
            <IconFilm size={13} />
            <span className="source-title">{titles.has(id) ? t.video.chip(titles.get(id)!) : t.video.chipOpen}</span>
          </button>
        </li>
      ))}
    </ChipSection>
  );
}

// ---------------------------------------------------------------------------
// Sign-in screens
// ---------------------------------------------------------------------------

function CenterScreen({ children }: { children: ReactNode }) {
  return (
    <main className="center-screen">
      <div className="center-card">{children}</div>
    </main>
  );
}

function BrandHero() {
  const t = useT();
  return (
    <div className="brand-hero">
      <BrandLogo label={t.app.name} />
    </div>
  );
}

export function ProfilePicker({
  overview,
  busy,
  error,
  onPick,
}: {
  overview: ProfileOverview;
  busy: boolean;
  error: string;
  onPick: (id: string) => void;
}) {
  const t = useT();
  return (
    <CenterScreen>
      <BrandHero />
      <h1>{t.login.title}</h1>
      <p className="lede">{t.login.choose}</p>
      <div className="profile-cards">
        {overview.profiles.map((p) => (
          <button key={p.id} type="button" className="profile-card" onClick={() => onPick(p.id)} disabled={busy}>
            <span className="profile-card-text">
              <strong>{profileTitle(t, p.id, p.name)}</strong>
              <span>{profileDescription(t, p.id)}</span>
              {p.has_key && <span className="profile-card-meta">{t.login.signedInBefore}</span>}
            </span>
            <span className="profile-card-arrow" aria-hidden="true">
              →
            </span>
          </button>
        ))}
      </div>
      <p className="hint">{t.login.hint}</p>
      {overview.relogin_pending && <p className="hint">{t.login.reloginAfterUpdate}</p>}
      {error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
    </CenterScreen>
  );
}

function Authorizing({
  profileName,
  userCode,
  phase,
  errorKind,
  onTryAgain,
  onPickAnother,
  onCancel,
}: {
  profileName: string;
  userCode: string;
  phase: AuthPhase;
  errorKind: string;
  onTryAgain: () => void;
  onPickAnother: () => void;
  onCancel: () => void;
}) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const waiting = phase === "waiting";
  const headline =
    phase === "denied"
      ? t.login.deniedTitle
      : phase === "expired"
        ? t.login.expiredTitle
        : phase === "error"
          ? t.login.failedTitle
          : t.login.confirmTitle;

  return (
    <CenterScreen>
      <BrandHero />
      <p className="eyebrow">{profileName}</p>
      <h1>{headline}</h1>
      {waiting ? (
        <>
          <p className="lede">{t.login.confirmBody}</p>
          <div className="device-code-row">
            <div className="device-code" aria-label={t.login.codeLabel}>
              {userCode || "····-····"}
            </div>
            {userCode ? (
              <button
                type="button"
                className="btn btn-ghost code-copy"
                aria-label={t.login.copyCode}
                title={t.login.copyCode}
                onClick={() => {
                  void navigator.clipboard.writeText(userCode);
                  setCopied(true);
                }}
              >
                {copied ? "✓" : "⧉"}
              </button>
            ) : null}
          </div>
          <p className="status-line" role="status">
            <span className="pulse-dot" aria-hidden="true" />
            {t.login.waiting}
          </p>
          <div className="actions">
            <button type="button" className="btn btn-ghost" onClick={onCancel}>
              {t.app.cancel}
            </button>
          </div>
        </>
      ) : (
        <>
          <p className="lede">
            {phase === "denied" && t.login.deniedBody}
            {phase === "expired" && t.login.expiredBody}
            {phase === "error" && signInErrorLabel(t, errorKind)}
          </p>
          <div className="actions">
            <button type="button" className="btn btn-primary" onClick={onTryAgain}>
              {t.app.tryAgain}
            </button>
            <button type="button" className="btn btn-ghost" onClick={onPickAnother}>
              {t.login.pickAnother}
            </button>
          </div>
        </>
      )}
    </CenterScreen>
  );
}

// ---------------------------------------------------------------------------
// Conversation row menu (round 17, S4): the three dots on hover or focus
// ---------------------------------------------------------------------------

/// "Rename" and "Delete" for one conversation. Delete closes the menu and
/// asks in a confirmation dialog; Escape or a click outside closes the menu
/// and gives focus back to its button.
function ConversationMenu({
  id,
  title,
  deleteLocked,
  onMove,
  onRename,
  onDelete,
}: {
  id: number;
  title: string;
  /// An image job (creation or edit) writes to this chat: deleting waits.
  deleteLocked: boolean;
  onMove: () => void;
  onRename: () => void;
  onDelete: () => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const moveLabel = useProjectStrings().move;
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  // Round 14 review (F1/F2): only the innermost open surface consumes Escape,
  // never during an IME composition (see escapeLayers.useEscape).
  useEscape(open, (e) => {
    e.preventDefault();
    setOpen(false);
    triggerRef.current?.focus();
  });

  useEffect(() => {
    if (!open) return;
    menuRef.current?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => {
      window.removeEventListener("mousedown", onDown);
    };
  }, [open]);

  /** Up/Down move between the items, Home/End jump, Tab closes. */
  const onMenuKey = (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    const items = Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? []);
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    const move = (index: number): void => {
      e.preventDefault();
      items[(index + items.length) % items.length]?.focus();
    };
    if (e.key === "ArrowDown") move(at + 1);
    else if (e.key === "ArrowUp") move(at - 1);
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(items.length - 1);
    else if (e.key === "Tab") setOpen(false);
  };

  return (
    <div className={`conv-menu${open ? " open" : ""}`} ref={rootRef}>
      <button
        ref={triggerRef}
        type="button"
        className="conv-menu-btn"
        data-conv-menu={id}
        aria-label={t.sidebar.optionsLabel(title)}
        title={t.sidebar.options}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        <IconDots size={15} />
      </button>
      {open && (
        <div className="conv-menu-pop" role="menu" aria-label={t.sidebar.optionsLabel(title)} ref={menuRef} onKeyDown={onMenuKey}>
          <button
            type="button"
            role="menuitem"
            className="ws-menu-item"
            onClick={() => {
              setOpen(false);
              onRename();
            }}
          >
            <IconPencil size={15} />
            <span className="ws-menu-text">{t.sidebar.rename}</span>
          </button>
          <button type="button" role="menuitem" className="ws-menu-item" onClick={() => {
            triggerRef.current?.focus();
            setOpen(false);
            onMove();
          }}>
            <IconFolder size={15} /><span className="ws-menu-text">{moveLabel}</span>
          </button>
          <button
            type="button"
            role="menuitem"
            className="ws-menu-item conv-menu-delete"
            aria-label={t.sidebar.deleteLabel(title)}
            aria-disabled={deleteLocked ? "true" : undefined}
            aria-describedby={deleteLocked ? `conv-delete-lock-${id}` : undefined}
            title={deleteLocked ? t.sidebar.deleteImageBusy : t.sidebar.deleteTitle}
            onClick={() => {
              if (deleteLocked) return;
              setOpen(false);
              onDelete();
            }}
          >
            <IconTrash size={15} />
            <span className="ws-menu-text">{t.sidebar.deleteTitle}</span>
          </button>
          {deleteLocked && (
            <span id={`conv-delete-lock-${id}`} className="visually-hidden">
              {t.sidebar.deleteImageBusy}
            </span>
          )}
        </div>
      )}
    </div>
  );
}

/// Three vertical dots (the row menu button).
function IconDots({ size = 16 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" focusable="false">
      <circle cx="12" cy="5" r="1.6" />
      <circle cx="12" cy="12" r="1.6" />
      <circle cx="12" cy="19" r="1.6" />
    </svg>
  );
}

// ---------------------------------------------------------------------------
// Whole-computer confirmation (the composer folder picker opens it)
// ---------------------------------------------------------------------------

/// Plain-language warning before whole-computer access. Continuing asks
/// the Rust core, which shows its own native confirmation: this dialog
/// explains, the native one decides (the renderer cannot grant anything).
function ComputerWideDialog({
  onCancel,
  onContinue,
}: {
  onCancel: () => void;
  onContinue: () => void;
}) {
  const t = useT();
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  // Focus once on open; re-renders of the shell must not steal focus back.
  useEffect(() => {
    cancelRef.current?.focus();
  }, []);
  // Round 14 (B1/B2) + review (F1/F2): an open dialog is the innermost
  // surface and consumes Escape (not an IME composition), so the surface
  // behind it stays where it is.
  useEscape(true, (e) => {
    e.preventDefault();
    onCancel();
  });

  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={onCancel}>
      <div
        className="modal modal-warn"
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="cw-title"
        aria-describedby="cw-body"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <span className="modal-icon">
          <IconWarning size={22} />
        </span>
        <h2 id="cw-title">{t.computerWide.title}</h2>
        <div id="cw-body">
          <ul className="modal-points">
            <li>{t.computerWide.point1}</li>
            <li>{t.computerWide.point2}</li>
            <li>{t.computerWide.point3}</li>
            <li>{t.computerWide.point4}</li>
          </ul>
          <p className="modal-note">{t.computerWide.note}</p>
        </div>
        <div className="modal-actions">
          <button ref={cancelRef} type="button" className="btn btn-ghost" onClick={onCancel}>
            {t.app.cancel}
          </button>
          <button type="button" className="btn btn-warn-solid" onClick={onContinue}>
            {t.computerWide.continue}
          </button>
        </div>
      </div>
    </div>
  );
}

function ApprovalCards({
  cards,
  onRespond,
  onAllowInChat,
  onAnswer,
}: {
  cards: ApprovalCardState[] | undefined;
  onRespond: (id: string, granted: boolean) => void;
  onAllowInChat: (id: string) => void;
  onAnswer: (id: string, answer: ServerAnswer, label?: string) => void;
}) {
  if (!cards || cards.length === 0) return null;
  return (
    <>
      {cards.map((card) => (
        <ApprovalCard key={card.id} card={card} onRespond={onRespond} onAllowInChat={onAllowInChat} onAnswer={onAnswer} />
      ))}
    </>
  );
}

// ---------------------------------------------------------------------------
// Chat shell
// ---------------------------------------------------------------------------

function ChatShell({
  overview,
  busy,
  onSignOut,
  updates,
}: {
  overview: ProfileOverview;
  busy: boolean;
  onSignOut: () => void;
  /** The app window's one update state (useAppUpdates), signed in or not. */
  updates: AppUpdates;
}) {
  const t = useT();
  // Privacy fix: per-conversation renderer storage is scoped to the realm.
  const realm = overview.active_user?.realm ?? "";
  const activeProfile: ProfileView | undefined = overview.profiles.find((p) => p.id === overview.active_profile);

  const gallery = useGalleryStrings();
  const projectStrings = useProjectStrings();
  const plugins = usePluginStrings();
  const [panel, setPanel] = useState<Resource>();
  const [moving, setMoving] = useState<{ chat: number; scope: string }>();
  const [projectPage, setProjectPage] = useState<string>();
  const [view, showView] = useState<AppView>("chat");
  const returnFocus = useResourceFocus(view);
  const homeStrings = useHomeStrings();
  const pluginsGuard = useContext(LeaveGuardContext);
  /** Show `next` and run `then`, once the user agrees to leave what is on screen. */
  const setView = useCallback(
    (next: AppView, then?: () => void): void =>
      pluginsGuard.leave(() => {
        setPanel(undefined);
        showView(next);
        then?.();
      }),
    [pluginsGuard],
  );
  // R-V1: the project the Videos surface shows in its editor (null: the lists).
  const [videoProject, setVideoProject] = useState<string | null>(null);
  // Titles of the user's videos, for the chips under the replies.
  const [videoTitles, setVideoTitles] = useState<ReadonlyMap<string, string>>(() => new Map());
  const viewRef = useRef(view);
  useEffect(() => {
    viewRef.current = view;
  }, [view]);
  // Which Settings section the surface shows (the sidebar picks it).
  const [settingsSection, setSettingsSection] = useState<SettingsPane>("account");
  /** Where the Plugins screen starts; `null` is its list. `opened` counts the times it was asked
   *  for: each one starts it again, also while it is on screen. */
  const [pluginsOpen, setPluginsOpen] = useState<{ route: PluginRoute | null; opened: number }>({ route: null, opened: 0 });
  // R19-A: "Retry" on the main surface's fallback re-mounts it.
  const [surfaceRetry, setSurfaceRetry] = useState(0);
  const [askComputerWide, setAskComputerWide] = useState(false);

  const [conversations, setConversations] = useState<ConversationView[]>([]);
  const [messages, setMessages] = useState<ChatMessageRow[]>([]);
  const [drafts, setDrafts] = useState<Map<number, string>>(() => new Map());
  const [streamingIds, setStreamingIds] = useState<Set<number>>(() => new Set());
  const [activities, setActivities] = useState<Map<number, TurnActivity>>(() => new Map());
  const {
    activeConvId, activeConvRef, activeKey, listUnsavedDrafts, selectDraft, discardDraft, adoptDraft, isCurrentDraft,
    releaseDraft, draftKeyFor, draftText, appendToDraft, newUnsavedDraft,
    composerText, videoText, videoAsk, setComposer, setPlainComposer, clearVideoDraft, insertVideo, appendDictation,
  } = useComposerDrafts();
  const [model, setModel] = useState(DEFAULT_MODEL);
  const models = useChatModels(setModel, DEFAULT_MODEL);
  const [sessionExpired, setSessionExpired] = useState(false);
  const [inlineError, setInlineError] = useState("");
  // Turn continuity: the conversation whose cut / too-long reply is about
  // to be resumed automatically (once, cancellable; see UnfinishedTurn).
  const [autoRetryConvId, setAutoRetryConvId] = useState<number | null>(null);
  // Conversations whose running turn IS that automatic continuation: if it
  // stops the same way, the manual notice is shown instead (never a loop).
  const autoRetryTurnsRef = useRef<Set<number>>(new Set());
  // Conversations whose last turn was interrupted because the service was
  // busy (rate limited): the notice asks to wait a moment. Session-only.
  const [busyInterrupted, setBusyInterrupted] = useState<ReadonlySet<number>>(new Set());
  // Composer queue (chat/queue.ts): messages sent while a reply runs, per
  // conversation, in memory for this session (the shell is keyed by realm,
  // so sign-out and realm switches drop it).
  const [queues, setQueues] = useState<Queues>(EMPTY_QUEUES);
  const queuesRef = useRef(queues);
  // Layout effect: the ref is current before any click handler can run, so
  // Edit never takes a message the flush already took.
  useLayoutEffect(() => {
    queuesRef.current = queues;
  }, [queues]);
  const queueSeq = useRef(0);
  const tRef = useRef(t);
  tRef.current = t;
  // Round 25: when a turn that made or changed a video completes, check it
  // in ITS OWN format (the one the user asked for; the other formats are
  // only checked when the user exports them, see video/exportFix.ts) and,
  // if it comes out cut off, queue ONE automatic fix message for that
  // conversation (bounded, see video/layoutAutoFix.ts).
  const layoutFixRef = useRef<LayoutAutoFix | null>(null);
  // The conversation that last created or changed each video (this app
  // session): an export's fix request goes there.
  const videoConversationRef = useRef<Map<string, number>>(new Map());
  // Export fix requests (by id) sitting in a send queue, and the ones taken
  // out to be sent: one that disappears otherwise left unsent.
  const queuedFixesRef = useRef<Set<number>>(new Set());
  const sentFixesRef = useRef<Set<number>>(new Set());
  layoutFixRef.current ??= new LayoutAutoFix({
    check: async (projectId) => {
      const profileId = activeProfileRef.current;
      if (!profileId) return {};
      const { meta } = await videoGet(profileId, projectId);
      return checkLayout(profileId, projectId, [meta.aspect]);
    },
    send: ({ conversationId, projectId, title, broken, report }) => {
      const strings = tRef.current.video;
      const formats = strings.formatsPhrase(...broken.map((aspect) => strings.aspectInline[aspect]));
      // The user stopped that conversation on purpose: an automatic message
      // never releases (nor joins) a held queue.
      if (queueOf(queuesRef.current, conversationId).held) return;
      queueSeq.current += 1;
      const seq = queueSeq.current;
      // The visible text never quotes the (model-written) title: it rides
      // only in the hidden context, which the core cleans and escapes.
      setQueues((prev) =>
        enqueue(prev, conversationId, strings.layoutAutoFixText(formats), seq, [], {
          videoContext: { project_id: projectId, title, problems: layoutProblems(report, broken) },
          skipSkill: true,
          autoFix: true,
        }),
      );
    },
    isActive: (conversationId) => activeConvRef.current === conversationId,
  });
  // Round 14/S1: the newer version the updater found. ONE check (owned by
  // the app window, before sign-in) feeds the banner, the user menu and
  // Settings, so a dismissed banner never hides the update; one install at a
  // time across all of them.
  const { available: availableUpdate, installing, startInstall } = updates;

  // Inline approval cards (S14) and per-conversation preview pane (S21).
  const [approvals, dispatchApproval] = useReducer(approvalsReducer, [] as ApprovalCardState[]);
  const permission = usePermissionLevel();
  const [previews, setPreviews] = useState<Map<number, PreviewState>>(() => new Map());

  // Per-conversation folder selection (composer picker): none by default.
  const [selections, setSelections] = useState<Selections>(() => loadSelections(realm));
  useEffect(() => saveSelections(selections, realm), [selections, realm]);

  // Image mode: the composer sends the prompt to `image_generate`. It is a
  // per-conversation setting (round 4): switching chats shows that chat's
  // own mode; the unsaved new chat uses NEW_CHAT_KEY until its row exists.
  const [imageModes, setImageModes] = useState<Set<number>>(() => new Set());
  const imageMode = !videoAsk && imageModes.has(activeConvId ?? NEW_CHAT_KEY);
  const [imageFailures, setImageFailures] = useState(new Map<number, { prompt: string; kind: string }>());
  const imageFailure = activeConvId !== null ? imageFailures.get(activeConvId) : undefined;
  const composer = videoAsk ? videoText : imageMode && imageFailure ? imageFailure.prompt : composerText;
  const clearImageFailure = useCallback((id: number) => {
    setImageFailures(prev => {
      if (!prev.has(id)) return prev;
      const next = new Map(prev);
      next.delete(id);
      return next;
    });
  }, []);
  const [imageSize, setImageSize] = useState(DEFAULT_IMAGE_SIZE);
  const [retryingImages, setRetryingImages] = useState<Set<number>>(() => new Set());
  const [imageGeneratingIds, setImageGeneratingIds] = useState<Set<number>>(() => new Set());
  const imageGeneratingIdsRef = useRef(imageGeneratingIds);
  imageGeneratingIdsRef.current = imageGeneratingIds;

  // Skills (T14/S1). `activeSkills` is the skill turned on per
  // conversation (the blank chat uses NEW_CHAT_KEY until its row exists);
  // only its id travels with `chat_send`, the core adds the text. The
  // picker opens from the "Use skill" button or a leading "/".
  const [activeSkills, setActiveSkills] = useState<ActiveSkills>(() => new Map());
  const [slashDismissed, setSlashDismissed] = useState(false);
  const [pickerIndex, setPickerIndex] = useState(0);

  // Shared skills (S4, Helmcode only; the community has no orgs): the team
  // library as the core caches it plus the last sync problem, and the org's
  // `skills_sharing` flag (the share actions). A team skill turns on like a
  // local one; its id is `team:<id>` and the core reads the cached bundle.
  // Only team skills in use resolve for the picker and the pill, so a skill
  // the user stopped using (or the org revoked) drops out of the composer.
  const teamProfile = overview.active_profile === TEAM_PROFILE ? TEAM_PROFILE : null;
  const [teamState, setTeamState] = useState<TeamState>({ view: EMPTY_VIEW, problem: null });
  const [skillsSharing, setSkillsSharing] = useState<boolean | null>(null);

  // Shared artifacts (design 5.1): whether the share action shows for the
  // active profile (Helmcode org flag, community capability) and whether
  // the user is an org admin (the Organization tab of Shared links). Read
  // from /api/auth/me on every profile change; hidden until it answers.
  const [accessLoading, setAccessLoading] = useState(true);
  const [accessAttempt, setAccessAttempt] = useState(0);
  const [artifactsAccess, setArtifactsAccess] = useState<ArtifactsAccess>({ availability: "off", admin: false });
  // The open conversation's folder selection (only folders that exist).
  const projectSpace = useProjectWorkspace(overview.active_profile, realm,
    accessLoading ? undefined : artifactsAccess.orgId, activeConvId, () => setInlineError(projectStrings.saveError));
  const granted = useWorkspace(overview.active_profile, projectSpace.scope);
  const workspace = { ...granted, folders: granted.folders.filter(folder =>
    !folder.id.startsWith("project-folder-") || projectSpace.rows.some(p => p.folderGrantId === folder.id)) };
  const selectedFolders = pruneSelection(projectSpace.folders(selectionFor(selections, activeConvId ?? NEW_CHAT_KEY)), workspace.folders);
  const projectId = projectSpace.project?.id ?? null;
  const grant = projectSpace.project?.folderGrantId;
  const grantId = grant && selectedFolders.includes(grant) ? grant : null;
  const inChat = useChatPlugins(projectSpace.project ?? null, grantId !== null);
  useTellCore(projectSpace.project ?? null);
  const scopedTeam = useMemo(() => scopedTeamView(teamState.view, projectId), [teamState.view, projectId]);
  const pickerSkills = useMemo(() => [...inChat.skills, ...pickableTeamSkills(scopedTeam)], [inChat.skills, scopedTeam]);
  const activeSkill = activeSkillFor(activeSkills, activeConvId ?? NEW_CHAT_KEY, pickerSkills);
  const [sharingSource, setSharingSource] = useState<ShareSource | null>(null);
  useEffect(() => {
    const profileId = overview.active_profile;
    setAccessLoading(!!profileId);
    setArtifactsAccess({ availability: "off", admin: false });
    setSharingSource(null);
    if (!profileId) return;
    let alive = true;
    void fetchAccess(profileId).then((access) => {
      if (alive) {
        setArtifactsAccess(access);
        setAccessLoading(false);
      }
    });
    return () => {
      alive = false;
    };
  }, [overview.active_profile, accessAttempt]);
  const artifactsOn = artifactsAccess.availability !== "off";
  const openShare = useCallback((source: ShareSource): void => setSharingSource(source), []);
  const closeShare = useCallback((): void => setSharingSource(null), []);
  const artifactsNotice = useCallback(
    (kind: "success" | "error", text: string): void => setNotice({ id: Date.now(), kind, text }),
    [],
  );

  // Image edits happen in the chat (`useImageEdit`, below): `editingIds`
  // tracks which running image jobs are edits (chat copy and error labels).
  // Image generation and editing are offered on BOTH profiles: each
  // tenant's platform serves them to desktop sessions only (desktop routes
  // server-side), and the plan is enforced there (403 tier_restricted, 404
  // not_available when a route is not mounted).
  const [editingIds, setEditingIds] = useState<Set<number>>(() => new Set());
  // Set once the edit mode exists (below): hands an image error to it; true
  // when it was the edit mode's own job and its panel shows it.
  const editTakesErrorRef = useRef<(conversationId: number, kind: string) => boolean>(() => false);
  // Set below too: the edit mode is open on this conversation.
  const editModeOnRef = useRef<(conversationId: number) => boolean>(() => false);
  // Set below: leave the edit mode (the caller has already taken back the
  // tray's images it borrowed).
  const editExitRef = useRef<() => void>(() => undefined);
  // Set below too: the images of the edit open on a conversation, or null.
  const editImagesOnRef = useRef<(conversationId: number) => readonly { path: string }[] | null>(() => null);
  // The composer's attached images the edit mode holds as references (by
  // path), to give back to the tray when it closes.
  const lentFromTrayRef = useRef<Map<string, { item: PendingAttachment; preexisting: boolean }>>(new Map());
  // The tray's image chips when the edit mode opened (the only ones that
  // can go back to it).
  const trayAtEditOpenRef = useRef({ key: activeKey, ids: new Set<string>() });
  const attachDiscardRef = useRef<(id: string) => void>(() => undefined);
  const attachRestoreRef = useRef<(items: PendingAttachment[], reason: string | undefined, key: string) => void>(
    () => undefined,
  );
  // The ref is updated synchronously so the image event handlers always know
  // whether the job that just ended was an edit.
  const editingIdsRef = useRef(editingIds);
  const markEditing = useCallback((conversationId: number, editing: boolean): void => {
    const next = new Set(editingIdsRef.current);
    if (editing) next.add(conversationId);
    else next.delete(conversationId);
    editingIdsRef.current = next;
    setEditingIds(next);
  }, []);

  // Voice: read-aloud + dictation (hidden this round, S24).
  const [voice, setVoice] = useState<string>(storedVoice);
  const [speakingMsgId, setSpeakingMsgId] = useState<number | null>(null);
  // Round 6: transient notice (the outcome of "Save as…" on an image).
  const [notice, setNotice] = useState<ToastNotice | null>(null);
  const dismissNotice = useCallback((): void => setNotice(null), []);

  // F3: "Send feedback" (account menu, Cmd/Ctrl+Shift+F). The draft outlives
  // the modal (closing keeps it); a sent report clears it and the localized
  // thank-you shows as the toast.
  const [feedbackOpen, setFeedbackOpen] = useState(false);
  const feedbackDraftRef = useRef<FeedbackDraft>(EMPTY_DRAFT);
  const keepFeedbackDraft = useCallback((draft: FeedbackDraft): void => {
    feedbackDraftRef.current = draft;
  }, []);
  const openFeedback = useCallback((): void => setFeedbackOpen(true), []);
  const closeFeedback = useCallback((): void => setFeedbackOpen(false), []);
  const onFeedbackSent = useCallback((): void => {
    feedbackDraftRef.current = EMPTY_DRAFT;
    setFeedbackOpen(false);
    setNotice({ id: Date.now(), kind: "success", text: t.feedback.thanks });
  }, [t]);
  const feedbackShortcut = useMemo(() => {
    const mac = isMacPlatform();
    return { label: t.feedback.shortcut(mac), keys: mac ? "Meta+Shift+F" : "Control+Shift+F" };
  }, [t]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.defaultPrevented || !isFeedbackShortcut(e)) return;
      // Another modal dialog (a share, a confirmation) keeps the keyboard.
      if (document.querySelector('[role="dialog"][aria-modal="true"], [role="alertdialog"][aria-modal="true"]')) return;
      e.preventDefault();
      setFeedbackOpen(true);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const onImageSaved = useCallback(
    (result: SaveImageResult): void =>
      setNotice({
        id: Date.now(),
        kind: result.kind === "saved" ? "success" : "error",
        text: result.kind === "saved" ? t.chat.imageSaved(result.path) : t.chat.imageSaveFailed,
      }),
    [t],
  );
  const [ttsHint, setTtsHint] = useState("");
  const [recording, setRecording] = useState(false);
  const [sttBusy, setSttBusy] = useState(false);
  const [sttHint, setSttHint] = useState("");
  const recorderRef = useRef<MediaRecorder | null>(null);

  // Mirrored during render (not in an effect): an event handler that runs
  // before the next paint must never act on the previous profile.
  const activeProfileRef = useRef<string | null>(overview.active_profile);
  activeProfileRef.current = overview.active_profile;
  // Round 25: videos whose turn ended while their conversation was off
  // screen are checked again (as they are now) when it comes back.
  useEffect(() => {
    if (activeConvId !== null) void layoutFixRef.current?.activated(activeConvId);
  }, [activeConvId]);
  const messageCountRef = useRef(0);
  useEffect(() => {
    messageCountRef.current = messages.length;
  }, [messages]);
  const streamingIdsRef = useRef(streamingIds);
  streamingIdsRef.current = streamingIds;

  const imagePrompts = useRef(new Map<number, string>());
  const restoreImagePrompt = useCallback((id: number, kind: string) => {
    const prompt = imagePrompts.current.get(id);
    imagePrompts.current.delete(id);
    if (prompt) setImageFailures(prev => new Map(prev).set(id, { prompt, kind }));
    return !!prompt;
  }, []);
  const messagesRef = useRef<HTMLDivElement | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  useAutoGrow(composerRef, composer);

  // Composer attachments (paperclip, drop on the window, pasted images).
  // They stay usable while a reply runs: they then go with the queued
  // message.
  const homeKey = view === "projects" && projectPage ? JSON.stringify([projectSpace.scope, projectPage]) : null;
  // Attaching leaves image mode: files go with a chat message.
  const attach = useComposerAttachments({
    enabled: view === "chat" || !!homeKey,
    draftKey: homeKey ?? activeKey,
    pastedImageName: t.attachments.pastedImage,
    onAdded: () => {
      if (homeKey) return;
      const key = activeConvRef.current ?? NEW_CHAT_KEY;
      setImageModes((prev) => (prev.has(key) ? withoutKey(prev, key) : prev));
    },
  });
  const unsavedDrafts = listUnsavedDrafts(attach.firstFileName);
  // Why the core refused a queued message's files (read by the flush).
  const queueRefusalRef = useRef<string | null>(null);
  // Conversations deleted in this session (a flush in flight must not
  // recreate their queue).
  const deletedConvsRef = useRef<Set<number>>(new Set());
  // The chat shell goes away (sign-out, account switch): queued files are
  // discarded in the core (the tray's own are discarded by its hook).
  useEffect(
    () => () => {
      for (const queue of queuesRef.current.values()) {
        for (const item of queue.items) {
          for (const file of item.attachments ?? []) void discardAttachment(file.id).catch(() => {});
        }
      }
    },
    [],
  );
  const attachAppendRef = useRef(attach.append);
  attachAppendRef.current = attach.append;
  const attachAppendToRef = useRef(attach.appendTo);
  attachAppendToRef.current = attach.appendTo;
  const attachFirstFileNameRef = useRef(attach.firstFileName);
  attachFirstFileNameRef.current = attach.firstFileName;
  // The unsaved draft that took what a deleted conversation never sent, so
  // a send that fails for the same conversation joins it instead of opening
  // a second one.
  const movedDraftKeyRef = useRef<Map<number, string>>(new Map());
  const newUnsavedDraftRef = useRef(newUnsavedDraft);
  newUnsavedDraftRef.current = newUnsavedDraft;
  // An open "Edit message" box: what it changed is unsent text too. Assigned
  // where the hook is created (below), read when a deletion arrives.
  const messageEditTakeRef = useRef<
    ((id: number) => { text: string; files: PendingAttachment[] } | null) | null
  >(null);

  // `null` = the list could not be read (the sidebar stays as-is); an empty
  // array is a real answer.
  const refreshConversations = useCallback(async (): Promise<ConversationView[] | null> => {
    const profileId = activeProfileRef.current;
    if (!profileId) return [];
    try {
      const list = await invoke<ConversationView[]>("conversation_list", { profileId });
      setConversations(list);
      return list;
    } catch {
      return null; // the sidebar stays as-is on a transient failure
    }
  }, []);

  const [loadedChat, setLoadedChat] = useState<number>();
  const messageLoad = useRef(0);
  const loadMessages = useCallback(async (conversationId: number): Promise<void> => {
    if (activeConvRef.current !== conversationId) return;
    const request = ++messageLoad.current;
    const isCurrent = () => activeConvRef.current === conversationId && request === messageLoad.current;
    try {
      const rows = await invoke<ChatMessageRow[]>("messages_list", { conversationId });
      if (!isCurrent()) return;
      // A conversation still streaming (the user switched away and back)
      // shows its live draft, not the core's in-progress copy of it.
      setLoadedChat(conversationId);
      setMessages(rowsForDisplay(rows, streamingIdsRef.current.has(conversationId)));
    } catch {
      if (isCurrent()) setMessages([]);
    }
  }, []);

  // The draft helpers below are recreated whenever the drafts change; the
  // cleanup must stay stable (it rides the memory sync's dependency chain,
  // which a refresh effect depends on).
  const forgetHelpers = useRef({ discardDraft, selectDraft });
  forgetHelpers.current = { discardDraft, selectDraft };

  // A conversation deleted HERE loses every piece of UI state tied to it:
  // the open chat, its draft, its queued messages, its tray and its panes.
  // Nothing is ever written into an id that is gone. A deletion reported by
  // the account is handled by `forgetRemoteConversation` (it keeps what was
  // never sent).
  const forgetConversation = useCallback((conversationId: number): void => {
    if (activeConvRef.current === conversationId) {
      forgetHelpers.current.selectDraft(null);
      setMessages([]);
    }
    dispatchApproval({ type: "clearConversation", conversationId });
    // Its queued and pending files are discarded with it; a send in flight
    // for it never brings its queue back.
    deletedConvsRef.current.add(conversationId);
    const draftKey = forgetHelpers.current.discardDraft(conversationId);
    clearImageFailure(conversationId);
    if (draftKey) attach.discardFor(draftKey);
    for (const item of queueOf(queuesRef.current, conversationId).items) {
      for (const file of item.attachments ?? []) void discardAttachment(file.id).catch(() => {});
      if (item.exportFix) exportFixDropped(item.exportFix, "deleted");
    }
    setQueues((prev) => dropQueue(prev, conversationId));
    setSelections((prev) => {
      const next = { ...prev };
      delete next[String(conversationId)];
      return next;
    });
    setPreviews((prev) => {
      const next = new Map(prev);
      next.delete(conversationId);
      return next;
    });
    setImageModes((prev) => withoutKey(prev, conversationId));
    setUnreadIds((prev) => (prev.has(conversationId) ? withoutKey(prev, conversationId) : prev));
  }, []);

  // Moves files into `key` and whatever does not fit into fresh unsaved
  // drafts, in order: the tray never discards a queued file.
  const moveFilesToDraft = useCallback((files: readonly PendingAttachment[], key: string): void => {
    let rest = files;
    let target = key;
    while (rest.length > 0) {
      const overflow = attachAppendToRef.current(rest, target);
      if (overflow.length === 0) return;
      target = newUnsavedDraftRef.current();
      rest = overflow;
    }
  }, []);

  // A conversation the account deleted elsewhere. What was never sent is not
  // thrown away with it: the composer text, the queued messages and their
  // files move to a new unsent chat (the draft keeps its key, so its files
  // stay), and a notice says so. `extra` is a send or an image request that
  // failed because the conversation was gone: its text and files join the
  // same moved draft. Everything else tied to the id goes. A queued message
  // never goes out by itself from the new chat. Only ids the core reports
  // reach this (never a conversation created here just now: the core only
  // deletes uploaded ones, and ids are not reused).
  const forgetRemoteConversation = useCallback((
    conversationId: number,
    extra?: { text?: string; files?: readonly PendingAttachment[]; notice?: boolean },
  ): boolean => {
    const open = activeConvRef.current === conversationId;
    const queued = queueOf(queuesRef.current, conversationId).items;
    const queuedFiles = queued.flatMap((item) => item.attachments ?? []);
    // An open message edit is unsent text too: the text it changed and the
    // files it added (never the stored message's own attachments) join the
    // draft, and the box closes without discarding them.
    const edit = messageEditTakeRef.current?.(conversationId) ?? null;
    const extraText = [extra?.text ?? "", edit?.text ?? ""]
      .filter((text) => text.trim().length > 0)
      .join("\n\n");
    // An open image edit on it holds images the composer lent: they are
    // unsent too. They leave the lent map and the mode closes BEFORE the
    // draft is worked out, so its release cannot put them back into a draft
    // that is about to go nor drop them.
    const lent: PendingAttachment[] = [];
    const editImages = editImagesOnRef.current(conversationId);
    if (editImages) {
      // Only the images of this edit: the map can still hold one that an
      // earlier edit of another chat used up.
      for (const { path } of editImages) {
        const entry = lentFromTrayRef.current.get(path);
        if (!entry) continue;
        lent.push(entry.item);
        lentFromTrayRef.current.delete(path);
      }
      // No edit is open any more: the draft must not lend these images
      // again (the effect that lends tray chips still sees the previous
      // render here, so the closed mode alone does not stop it).
      trayAtEditOpenRef.current = { key: "", ids: new Set() };
      editExitRef.current();
    }
    const extraFiles = [...(extra?.files ?? []), ...(edit?.files ?? []), ...lent];
    const key = draftKeyFor(conversationId);
    const hasFiles = key !== null && attachFirstFileNameRef.current(key) !== undefined;
    const unsent = draftText(conversationId).trim().length > 0
      || queued.length > 0
      || hasFiles
      || extraText.trim().length > 0
      || extraFiles.length > 0;
    const keptKey = unsent
      ? releaseDraft(conversationId, true)
      : releaseDraft(conversationId, false);
    if (keptKey) {
      for (const item of queued) {
        appendToDraft(keptKey, item.text);
        if (item.exportFix) exportFixDropped(item.exportFix, "deleted");
      }
      if (extraText.trim().length > 0) appendToDraft(keptKey, extraText);
      moveFilesToDraft([...queuedFiles, ...extraFiles], keptKey);
      movedDraftKeyRef.current.set(conversationId, keptKey);
    }
    dispatchApproval({ type: "clearConversation", conversationId });
    // A send in flight for it never brings its queue (or a send) back.
    deletedConvsRef.current.add(conversationId);
    clearImageFailure(conversationId);
    setQueues((prev) => dropQueue(prev, conversationId));
    setConversations((prev) => prev.filter((conversation) => conversation.id !== conversationId));
    setSelections((prev) => {
      const next = { ...prev };
      delete next[String(conversationId)];
      return next;
    });
    setPreviews((prev) => {
      const next = new Map(prev);
      next.delete(conversationId);
      return next;
    });
    setImageModes((prev) => withoutKey(prev, conversationId));
    setUnreadIds((prev) => (prev.has(conversationId) ? withoutKey(prev, conversationId) : prev));
    if (open) {
      // The kept draft (or a fresh one) is the composer now.
      setMessages([]);
      composerRef.current?.focus();
    }
    if (extra?.notice !== false) {
      setNotice({
        id: Date.now(),
        kind: "info",
        text: unsent ? t.chat.deletedElsewhereMoved : t.chat.deletedElsewhere,
      });
    }
    return unsent;
  }, [draftKeyFor, draftText, releaseDraft, appendToDraft, moveFilesToDraft, t]);

  // A send or an image request that failed because the conversation is gone:
  // its text and files join the draft the deletion already opened (or a new
  // one), never lost and never sent by itself.
  const appendToDeletedDraft = useCallback((
    conversationId: number,
    text: string,
    files: readonly PendingAttachment[],
  ): void => {
    // Prefer the conversation's own draft while it still exists: the
    // deletion that is about to apply moves it with the "moved" wording.
    // When it is already gone, the blank new chat on screen (the draft the
    // deletion left) takes the text, so the user sees it in the composer.
    let key = draftKeyFor(conversationId) ?? movedDraftKeyRef.current.get(conversationId);
    if (!key && activeConvRef.current === null) key = activeKey;
    if (!key) key = newUnsavedDraftRef.current();
    movedDraftKeyRef.current.set(conversationId, key);
    appendToDraft(key, text);
    moveFilesToDraft(files, key);
    if (text.trim().length > 0 || files.length > 0) {
      setNotice({ id: Date.now(), kind: "info", text: t.chat.deletedElsewhereMoved });
    }
  }, [activeKey, draftKeyFor, appendToDraft, moveFilesToDraft, t]);
  const appendToDeletedDraftRef = useRef(appendToDeletedDraft);
  appendToDeletedDraftRef.current = appendToDeletedDraft;

  // Deletions the account reported while a turn was still writing: they go
  // when it ends (the core never removes a conversation mid-reply). The
  // title travels so the notice can name the conversation.
  const pendingRemoteDeletionsRef = useRef<Map<number, string>>(new Map());
  // Reported at least once: a repeat is not a second deletion.
  const remoteDeletedRef = useRef<Set<number>>(new Set());
  const forgetRemoteRef = useRef(forgetRemoteConversation);
  forgetRemoteRef.current = forgetRemoteConversation;

  // One notice per sync: the event carries every id the sync removed, so
  // several deletions whose unsent text moved say so once, in the plural.
  const reportDeleted = useCallback((entries: readonly MemoryDeletedEntry[]): void => {
    if (entries.length === 0) return;
    const openId = activeConvRef.current;
    let moved = false;
    for (const entry of entries) {
      if (forgetRemoteRef.current(entry.conversation_id, { notice: false })) moved = true;
    }
    let text: string;
    if (entries.length === 1) {
      const only = entries[0];
      if (only.conversation_id === openId) {
        text = moved ? t.chat.deletedElsewhereMoved : t.chat.deletedElsewhere;
      } else {
        const title = cutNoticeTitle(only.title.trim() || t.sidebar.newChat);
        text = moved
          ? t.chat.deletedElsewhereTitleMoved(title)
          : t.chat.deletedElsewhereTitle(title);
      }
    } else {
      text = moved
        ? t.chat.deletedManyElsewhereMoved(entries.length)
        : t.chat.deletedManyElsewhere(entries.length);
    }
    setNotice({ id: Date.now(), kind: "info", text });
  }, [t]);
  const reportDeletedRef = useRef(reportDeleted);
  reportDeletedRef.current = reportDeleted;

  const applyRemoteDeletions = useCallback((entries: readonly MemoryDeletedEntry[]): void => {
    const fresh: MemoryDeletedEntry[] = [];
    for (const entry of entries) {
      const id = entry.conversation_id;
      // A repeated report is not a second deletion. One already handled here
      // by a failing send is not reported again either (the notice said so).
      if (remoteDeletedRef.current.has(id)) continue;
      remoteDeletedRef.current.add(id);
      if (deletedConvsRef.current.has(id)) continue;
      fresh.push(entry);
    }
    const ready: MemoryDeletedEntry[] = [];
    for (const entry of fresh) {
      const id = entry.conversation_id;
      if (streamingIdsRef.current.has(id) || imageGeneratingIdsRef.current.has(id)) {
        // Nothing is moved in the middle of a reply: it ends and then the
        // deletion applies.
        deletedConvsRef.current.add(id);
        pendingRemoteDeletionsRef.current.set(id, entry.title);
      } else {
        ready.push(entry);
      }
    }
    reportDeleted(ready);
  }, [reportDeleted]);
  const applyRemoteDeletionsRef = useRef(applyRemoteDeletions);
  applyRemoteDeletionsRef.current = applyRemoteDeletions;

  // The core reports the conversations it deleted because the account no
  // longer has them. Never derived from the list: another reply can refresh
  // that list during the same sync. The event carries the profile: a window
  // showing another account (a switch while the sync was in flight) ignores
  // ids that belong to its own database.
  useEffect(
    () => {
      const unlisten = listen<MemoryDeleted>(MEMORY_DELETED_EVENT, (event) => {
        if (event.payload.profile_id !== activeProfileRef.current) return;
        applyRemoteDeletionsRef.current(event.payload.conversations ?? []);
      });
      return () => {
        void unlisten.then((fn) => fn());
      };
    },
    [],
  );

  // A deferred remote deletion goes as soon as the turn is over.
  useEffect(() => {
    if (pendingRemoteDeletionsRef.current.size === 0) return;
    const ready: MemoryDeletedEntry[] = [];
    for (const [conversation_id, title] of [...pendingRemoteDeletionsRef.current]) {
      if (streamingIds.has(conversation_id) || imageGeneratingIds.has(conversation_id)) continue;
      pendingRemoteDeletionsRef.current.delete(conversation_id);
      ready.push({ conversation_id, title });
    }
    if (ready.length > 0) reportDeletedRef.current(ready);
  }, [streamingIds, imageGeneratingIds]);

  // A wake-up turn (the core resumed the chat for a subagent's result)
  // streams like any turn, so the composer queues meanwhile.
  const subagents = useSubagents(activeConvId, (conversationId) => {
    setStreamingIds((prev) => new Set(prev).add(conversationId));
    setDrafts((prev) => new Map(prev).set(conversationId, ""));
    declaredOutputsRef.current.delete(conversationId);
    if (activeConvRef.current === conversationId) void loadMessages(conversationId);
  }, messages);

  // Round 15 (F4): "Save as skill" drafts. The model's distilled draft per
  // conversation (chat://skill_draft), the conversations whose "Save as
  // skill" waits for one, and the drafts ready to open once their chat is
  // on screen and idle (see the effect next to openSkills).
  const distilledDraftsRef = useRef<Map<number, DistilledDraft>>(new Map());
  const awaitingSkillRef = useRef<Set<number>>(new Set());
  const [readySkillDrafts, setReadySkillDrafts] = useState<Map<number, SkillFormDraft>>(() => new Map());
  const settleSkillTurn = useCallback(
    (conversationId: number, rows: ReadonlyArray<{ role: string; content: string }>): void => {
      const distilled = distilledDraftsRef.current.get(conversationId);
      const awaiting = awaitingSkillRef.current.has(conversationId);
      const settled = settleSkillDraft(distilled, awaiting, rows);
      distilledDraftsRef.current.delete(conversationId);
      awaitingSkillRef.current.delete(conversationId);
      if (!settled) return;
      // D3/D4: say why the form opened. A draft nobody asked for (the model
      // called the tool on its own, e.g. steered by a web page or a file) is
      // a proposal; an ask with no draft back is the copied-start fallback.
      const draft: SkillFormDraft = distilled
        ? awaiting
          ? settled
          : { ...settled, origin: "proposed" }
        : { ...settled, origin: "fallback" };
      setReadySkillDrafts((prev) => new Map(prev).set(conversationId, draft));
    },
    [],
  );
  /** A turn that failed: settle with the stored rows (nothing if none waits). */
  const settleSkillAfterError = useCallback(
    async (conversationId: number): Promise<void> => {
      if (!distilledDraftsRef.current.has(conversationId) && !awaitingSkillRef.current.has(conversationId)) return;
      let rows: ChatMessageRow[] = [];
      try {
        rows = await invoke<ChatMessageRow[]>("messages_list", { conversationId });
      } catch {
        // The template then starts empty; the form still opens.
      }
      settleSkillTurn(conversationId, rows);
    },
    [settleSkillTurn],
  );

  // A reply (or a composer image) just finished in `conversationId`: reload
  // its rows and open what it produced in that conversation's preview pane
  // (round 4 auto-open; see chat/autoOpen.ts). Works for a conversation the
  // user is not looking at too: the pane is open when they come back.
  // Round 17 (S1): what the turn's tools declared they produced
  // (chat://output), per conversation, consumed when the turn finishes.
  const declaredOutputsRef = useRef<Map<number, DeclaredOutput[]>>(new Map());
  // Round 17 (S5): conversations whose reply finished while another one was
  // on screen; their sidebar title is bold until they are opened.
  const [unreadIds, setUnreadIds] = useState<Set<number>>(() => new Set());
  const reloadAfterReply = useCallback(async (conversationId: number, quietPane = false): Promise<void> => {
    // Gone (deleted here or elsewhere): a late reply must not bring it back.
    if (deletedConvsRef.current.has(conversationId)) return;
    if (activeConvRef.current !== conversationId) setUnreadIds((prev) => new Set(prev).add(conversationId));
    const declared = declaredOutputsRef.current.get(conversationId) ?? [];
    declaredOutputsRef.current.delete(conversationId);
    let rows: ChatMessageRow[];
    try {
      rows = await invoke<ChatMessageRow[]>("messages_list", { conversationId });
    } catch {
      if (activeConvRef.current === conversationId) setMessages([]);
      settleSkillTurn(conversationId, []);
      return;
    }
    if (activeConvRef.current === conversationId) setMessages(rows);
    const target = lastProducedTarget(rows, declared);
    if (target) {
      setPreviews((prev) => {
        // `quietPane` (an edit result while the chat's edit mode is open):
        // the result already shows in the edit panel, so a closed pane
        // stays closed; an open one switches to the result.
        if (quietPane && !prev.get(conversationId)?.open) return prev;
        return new Map(prev).set(conversationId, { target, open: true });
      });
    }
    settleSkillTurn(conversationId, rows);
  }, [settleSkillTurn]);

  const refreshMemory = useCallback(async (): Promise<void> => {
    const profileId = activeProfileRef.current;
    const list = await refreshConversations();
    // Unreadable (the sidebar keeps its copy) or another account now: the
    // open chat is not reloaded.
    if (!list || activeProfileRef.current !== profileId) return;
    // Deleted conversations were already handled: the core reports each id
    // it deleted (memory://deleted). A missing id here proves nothing, since
    // another reply can refresh this list during the same sync.
    const current = activeConvRef.current;
    if (current !== null && list.some((conversation) => conversation.id === current)) {
      await loadMessages(current);
    }
  }, [refreshConversations, loadMessages]);

  // Account memory: reconcile with the account in the background. Silent
  // by design: any failure keeps the local copy; nothing is ever shown.
  const syncMemory = useCallback(async (): Promise<void> => {
    const profileId = activeProfileRef.current;
    if (!profileId) return;
    try {
      const changed = await invoke<boolean>("memory_sync", { profileId });
      if (changed) await refreshMemory();
    } catch {
      // Silent: memory sync never interrupts the user.
    }
  }, [refreshMemory]);

  // Boot: conversations, most recent conversation open, then sync.
  useEffect(() => {
    void refreshConversations().then((list) => {
      if (list && list.length > 0) {
        adoptDraft(list[0].id);
        void loadMessages(list[0].id);
      }
      void syncMemory();
    });
  }, [refreshConversations, loadMessages, syncMemory, adoptDraft]);

  // Auto-update (round 7): the window-level schedule lives in
  // useAppUpdates (it runs before and without a session); the shell only
  // shows its result.

  // Team library (S4): one sync now, then again when the previous round is
  // due, and whenever the Plugins view opens. ETag-conditional, so a quiet
  // sync is a 304. The cached copy shows first (offline "Use" keeps working).
  // Round 14/S3: a round stopped by a rate limit or an expired session left
  // the rows listed with no bundles on disk, so it retries in a minute
  // instead of waiting the full 15 minutes.
  const teamRound = useRef(0);
  const syncTeamLibrary = useCallback(async (): Promise<TeamState | null> => {
    const profileId = activeProfileRef.current;
    if (profileId !== TEAM_PROFILE) return null;
    const round = ++teamRound.current;
    const current = () => round === teamRound.current && activeProfileRef.current === profileId;
    // A verified organization change invalidates the old cache in the core.
    // Wait for that check before showing cached rows or using their ETag.
    const sharing = await fetchSkillsSharing(profileId);
    if (!current()) return null;
    setSkillsSharing(sharing);
    const next = await syncTeam(profileId, {
      current,
      onCache: view => setTeamState(prev => ({ ...prev, view })),
    }).catch(() => null);
    if (!current() || !next) return null;
    setTeamState(next);
    if (next.problem === "expired") setSessionExpired(true);
    return next;
  }, []);

  useEffect(() => {
    if (!teamProfile) {
      setTeamState({ view: EMPTY_VIEW, problem: null });
      setSkillsSharing(null);
      return;
    }
    let alive = true;
    let timer = 0;
    let failures = 0;

    function scheduleNext(state: TeamState | null): void {
      const plan = planNextSync(state?.problem ?? null, failures);
      failures = plan.failures;
      timer = window.setTimeout(() => void runRound(), plan.delayMs);
    }

    async function runRound(): Promise<void> {
      const state = await syncTeamLibrary();
      if (alive) scheduleNext(state);
    }

    void runRound();
    return () => {
      alive = false;
      teamRound.current++;
      window.clearTimeout(timer);
    };
  }, [teamProfile, realm, syncTeamLibrary]);

  // Chat event transport. Registered once; refs carry the active ids.
  useEffect(() => {
    const markStreaming = (conversationId: number, streaming: boolean): void => {
      setStreamingIds((prev) => {
        const next = new Set(prev);
        if (streaming) next.add(conversationId);
        else next.delete(conversationId);
        return next;
      });
    };
    const clearDraft = (conversationId: number): void => {
      setDrafts((prev) => {
        const next = new Map(prev);
        next.delete(conversationId);
        return next;
      });
      setActivities((prev) => {
        const next = new Map(prev);
        next.delete(conversationId);
        return next;
      });
    };
    const finish = (conversationId: number): void => {
      markStreaming(conversationId, false);
      clearDraft(conversationId);
      void reloadAfterReply(conversationId);
      void refreshConversations();
    };
    const unlistens: Promise<UnlistenFn>[] = [
      listen<ChatDelta>("chat://delta", (event) => {
        const { conversation_id, delta } = event.payload;
        setDrafts((prev) => {
          const next = new Map(prev);
          next.set(conversation_id, (next.get(conversation_id) ?? "") + delta);
          return next;
        });
      }),
      listen<ChatActivity>("chat://activity", (event) => {
        const { conversation_id, activity } = event.payload;
        setActivities((prev) => {
          const next = new Map(prev);
          // A local read can finish before the next paint. Keep one chip for the turn.
          const attachmentLookup = activity === "reading_attachment" || prev.get(conversation_id)?.attachmentLookup === true;
          if (activity || attachmentLookup) next.set(conversation_id, { activity, attachmentLookup });
          else next.delete(conversation_id);
          return next;
        });
      }),
      // Round 17 (S1): a tool declared a produced file deliverable or byproduct.
      listen<DeclaredOutput & { conversation_id: number }>("chat://output", (event) => {
        const { conversation_id, path, role, kind } = event.payload;
        const list = declaredOutputsRef.current.get(conversation_id) ?? [];
        declaredOutputsRef.current.set(conversation_id, [...list, { path, role, kind }]);
      }),
      // Round 15 (F4): the model distilled the chat (save_chat_as_skill);
      // the form opens with it when the turn ends.
      // R19-A: parsed defensively; a malformed payload is ignored.
      listen<unknown>("chat://skill_draft", (event) => {
        const parsed = parseSkillDraftEvent(event.payload);
        if (parsed) distilledDraftsRef.current.set(parsed.conversationId, parsed.draft);
      }),
      listen<ChatIdPayload>("chat://done", (event) => {
        const { conversation_id: id, reason, error_kind } = event.payload;
        const wasAutoRetry = autoRetryTurnsRef.current.delete(id);
        const busy = reason === "interrupted" && error_kind === "rate_limited";
        setBusyInterrupted((prev) => {
          if (busy === prev.has(id)) return prev;
          const next = new Set(prev);
          if (busy) next.add(id);
          else next.delete(id);
          return next;
        });
        // Only the conversation on screen resumes by itself, and never when
        // the user already queued what comes next (the queue wins).
        if (
          shouldAutoRetry(reason, wasAutoRetry) &&
          activeConvRef.current === id &&
          queueOf(queuesRef.current, id).items.length === 0
        )
          setAutoRetryConvId(id);
        const heldReason = heldAfter(reason, error_kind);
        if (heldReason) setQueues((prev) => hold(prev, id, heldReason));
        finish(id);
        void syncMemory();
        void layoutFixRef.current?.turnEnded(id, reason);
        exportFixTurnEnded(id, reason);
      }),
      // The user pressed Stop: what arrived stays persisted.
      // D1: Stop cancels a pending "Save as skill" too: forget the ask and
      // any draft before the finish path settles, so no form opens and the
      // view never jumps to Settings.
      listen<ChatIdPayload>("chat://stopped", (event) => {
        const id = event.payload.conversation_id;
        awaitingSkillRef.current.delete(id);
        distilledDraftsRef.current.delete(id);
        autoRetryTurnsRef.current.delete(id);
        layoutFixRef.current?.forget(id);
        exportFixTurnEnded(id, "stopped");
        // Stopped on purpose: queued messages wait for the user.
        setQueues((prev) => hold(prev, id, "stopped"));
        finish(id);
        // A deletion the account reported mid-turn goes now.
        void syncMemory();
      }),
      listen<ChatError>("chat://error", (event) => {
        const { conversation_id, kind } = event.payload;
        autoRetryTurnsRef.current.delete(conversation_id);
        layoutFixRef.current?.forget(conversation_id);
        exportFixTurnEnded(conversation_id, "error");
        markStreaming(conversation_id, false);
        clearDraft(conversation_id);
        declaredOutputsRef.current.delete(conversation_id);
        void settleSkillAfterError(conversation_id);
        // Any failure holds the queue (the error stays on screen next to it;
        // sending right away would likely fail the same way).
        setQueues((prev) => hold(prev, conversation_id, "failed"));
        if (kind === "unauthorized") {
          setSessionExpired(true);
        } else if (activeConvRef.current === conversation_id) {
          setInlineError(kind);
        }
        void refreshConversations();
        // A deletion the account reported mid-turn goes now.
        void syncMemory();
      }),
    ];
    return () => {
      unlistens.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, [reloadAfterReply, refreshConversations, syncMemory, settleSkillAfterError]);

  // Approval transport (S14): the core asks, the card answers in place.
  useEffect(() => {
    const unlistens: Promise<UnlistenFn>[] = [
      onApprovalRequest((incoming) => {
        // A request the core did not tie to a conversation belongs to the
        // one on screen (otherwise its card would never render and the
        // request would silently expire as a deny).
        const request = { ...incoming, conversation_id: incoming.conversation_id ?? activeConvRef.current };
        const anchorIndex = activeConvRef.current === request.conversation_id ? messageCountRef.current : null;
        dispatchApproval({ type: "request", request, anchorIndex });
      }),
      onApprovalResolved((resolved) => {
        dispatchApproval({ type: "resolved", id: resolved.approval_id, granted: resolved.granted });
      }),
      // R-V1: a video the assistant just created or changed opens in that
      // conversation's preview pane right away (before the turn ends).
      onVideoChanged((changed) => {
        videoConversationRef.current.set(changed.project_id, changed.conversation_id);
        layoutFixRef.current?.videoChanged(changed.conversation_id, changed.project_id, changed.title);
        setPreviews((prev) =>
          new Map(prev).set(changed.conversation_id, {
            target: { kind: "video", ref: changed.project_id },
            open: true,
          }),
        );
      }),
      // The assistant started using a site without a card: one "Using <host>" line per site and conversation.
      onBrowserSiteUsed((used) => {
        dispatchApproval({
          type: "notice",
          id: `site-used:${used.conversation_id}:${used.host}`,
          conversationId: used.conversation_id,
          action: "browser_site_used",
          target: used.host,
          anchorIndex: activeConvRef.current === used.conversation_id ? messageCountRef.current : null,
        });
      }),
    ];
    return () => {
      unlistens.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, []);

  const respondApproval = useCallback((id: string, granted: boolean): void => {
    void answerApproval(id, granted, dispatchApproval);
  }, []);

  const allowApprovalInChat = useCallback((id: string): void => {
    void answerAllowInChat(id, dispatchApproval);
  }, []);

  const answerServerQuestion = useCallback((id: string, answer: ServerAnswer, label?: string): void => {
    void answerServer(id, answer, label, dispatchApproval);
  }, []);

  // Image event transport: the core persists the row before `done`.
  useEffect(() => {
    const markGenerating = (conversationId: number, generating: boolean): void => {
      setImageGeneratingIds((prev) => {
        const next = new Set(prev);
        if (generating) next.add(conversationId);
        else next.delete(conversationId);
        return next;
      });
      if (!generating) {
        setRetryingImages(prev => withoutKey(prev, conversationId));
        markEditing(conversationId, false);
      }
    };
    const unlistens: Promise<UnlistenFn>[] = [
      listen<ChatIdPayload>("images://started", (event) => {
        markGenerating(event.payload.conversation_id, true);
      }),
      listen<ChatIdPayload>("images://done", (event) => {
        const conversationId = event.payload.conversation_id;
        imagePrompts.current.delete(conversationId);
        // Read before the edit mode handles the same event.
        const editingHere = editModeOnRef.current(conversationId);
        markGenerating(conversationId, false);
        void reloadAfterReply(conversationId, editingHere);
        void refreshConversations();
        void syncMemory();
      }),
      listen<ImagesError>("images://error", (event) => {
        const { conversation_id, kind } = event.payload;
        // Read before markGenerating clears it: edits get their own copy.
        const prefix = editingIdsRef.current.has(conversation_id) ? "edit" : "image";
        const restored = prefix === "image" && restoreImagePrompt(conversation_id, kind);
        // The edit mode takes its own job's errors (shown in its panel).
        const inPanel = editTakesErrorRef.current(conversation_id, kind);
        markGenerating(conversation_id, false);
        if (kind === "unauthorized") {
          setSessionExpired(true);
        } else if (activeConvRef.current === conversation_id && !inPanel && !restored) {
          setInlineError(`${prefix}:${kind}`);
        }
        void refreshConversations();
        // The image is over: a deletion it held back goes now.
        void syncMemory();
      }),
      listen<ChatIdPayload>("images://stopped", (event) => {
        imagePrompts.current.delete(event.payload.conversation_id);
        markGenerating(event.payload.conversation_id, false);
        // The image is over: a deletion it held back goes now.
        void syncMemory();
      }),
    ];
    return () => {
      unlistens.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, [reloadAfterReply, refreshConversations, syncMemory, markEditing, restoreImagePrompt]);

  // Voice transport: one global playback.
  useEffect(() => {
    const unlistens: Promise<UnlistenFn>[] = [
      listen("tts://ended", () => setSpeakingMsgId(null)),
      listen<TtsError>("tts://error", (event) => {
        setSpeakingMsgId(null);
        setTtsHint(`chat:${event.payload.kind}`);
      }),
    ];
    return () => {
      unlistens.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, []);

  useEffect(() => {
    window.localStorage.setItem(VOICE_STORAGE_KEY, voice);
  }, [voice]);

  // Stop playback and recording when the shell unmounts.
  useEffect(() => {
    return () => {
      recorderRef.current?.stop();
      recorderRef.current = null;
      void invoke("tts_stop").catch(() => {});
    };
  }, []);

  const selectConversation = useCallback(
    (conversationId: number): void =>
      setView("chat", () => {
        projectSpace.visitChat(conversationId);
        selectDraft(conversationId);
        setUnreadIds((prev) => (prev.has(conversationId) ? withoutKey(prev, conversationId) : prev));
        setInlineError("");
        setSessionExpired(false);
        void loadMessages(conversationId);
      }),
    [loadMessages, selectDraft, setView, projectSpace.visitChat],
  );

  const toggleSpeak = useCallback(
    async (message: ChatMessageRow): Promise<void> => {
      setTtsHint("");
      if (speakingMsgId === message.id) {
        try {
          await invoke("tts_stop");
        } catch (err) {
          setSpeakingMsgId(null);
          setTtsHint(`cmd:${String(err)}`);
        }
        return;
      }
      const profileId = activeProfileRef.current;
      if (!profileId) return;
      setSpeakingMsgId(message.id);
      try {
        await invoke("tts_speak", { profileId, voice, input: message.content });
      } catch (err) {
        setSpeakingMsgId(null);
        setTtsHint(`cmd:${String(err)}`);
      }
    },
    [speakingMsgId, voice],
  );

  const finishRecording = useCallback(
    async (chunks: Blob[], mimeType: string): Promise<void> => {
      const profileId = activeProfileRef.current;
      if (!profileId) return;
      const blob = new Blob(chunks, { type: mimeType || "audio/webm" });
      if (blob.size === 0) {
        setSttHint(t.chat.sttEmpty);
        return;
      }
      if (blob.size > MAX_STT_BYTES) {
        setSttHint(t.chat.sttTooLong);
        return;
      }
      setSttBusy(true);
      try {
        const bytes = new Uint8Array(await blob.arrayBuffer());
        const { text } = await invoke<{ text: string }>("stt_transcribe", {
          profileId,
          audioBytes: bytes,
          mime: blob.type,
        });
        if (text.trim().length > 0) {
          appendDictation(text);
          if (isCurrentDraft()) composerRef.current?.focus();
        } else {
          setSttHint(t.chat.sttNotUnderstood);
        }
      } catch (err) {
        setSttHint(commandErrorLabel(t, err));
      } finally {
        setSttBusy(false);
      }
    },
    [t, appendDictation, isCurrentDraft],
  );

  const toggleRecording = useCallback(async (): Promise<void> => {
    setSttHint("");
    if (recording) {
      recorderRef.current?.stop();
      recorderRef.current = null;
      setRecording(false);
      return;
    }
    if (!navigator.mediaDevices?.getUserMedia || typeof window.MediaRecorder === "undefined") {
      setSttHint(t.chat.sttUnavailable);
      return;
    }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const mimeType = RECORDING_MIME_CANDIDATES.find((type) => MediaRecorder.isTypeSupported(type));
      const recorder = new MediaRecorder(stream, mimeType ? { mimeType } : undefined);
      const chunks: Blob[] = [];
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) chunks.push(event.data);
      };
      recorder.onstop = () => {
        stream.getTracks().forEach((track) => track.stop());
        void finishRecording(chunks, recorder.mimeType);
      };
      recorderRef.current = recorder;
      recorder.start();
      setRecording(true);
    } catch {
      setSttHint(t.chat.sttNoPermission);
    }
  }, [recording, finishRecording, t]);

  const openUnsavedChat = useCallback((key: string | null): void => setView("chat", () => {
    selectDraft(key);
    setMessages([]);
    setInlineError("");
    setSessionExpired(false);
    setPreviews((prev) => {
      const next = new Map(prev);
      next.delete(NEW_CHAT_KEY);
      return next;
    });
    // A new conversation starts with no folder selected and in text mode.
    setSelections((prev) => {
      const next = { ...prev };
      delete next[String(NEW_CHAT_KEY)];
      return next;
    });
    setImageModes((prev) => withoutKey(prev, NEW_CHAT_KEY));
    composerRef.current?.focus();
  }), [selectDraft, setView]);

  const newChatBtnRef = useRef<HTMLButtonElement | null>(null);
  const sidebar = useSidebarPrefs();
  const deleteConversation = useCallback(
    async (conversationId: number): Promise<void> => {
      try {
        await invoke("conversation_delete", { conversationId });
      } catch {
        return; // keep the list untouched on failure
      }
      forgetConversation(conversationId);
      await refreshConversations();
      // Round 17 review (U4): the deleted row (and the menu that had focus)
      // is gone; focus lands on "New chat", a stable control at the top of
      // the sidebar, instead of falling back to <body>.
      newChatBtnRef.current?.focus();
      void syncMemory();
    },
    [refreshConversations, syncMemory, forgetConversation],
  );

  // Deletion is permanent: the chat a confirmation dialog is asking about.
  const [pendingDeleteId, setPendingDeleteId] = useState<number | null>(null);
  const confirmDeleteConversation = useCallback((): void => {
    const conversationId = pendingDeleteId;
    setPendingDeleteId(null);
    // An image job (creation or edit) still writes to this chat.
    if (conversationId === null || imageGeneratingIdsRef.current.has(conversationId)) return;
    void deleteConversation(conversationId);
  }, [pendingDeleteId, deleteConversation]);

  // Round 17 (S4): rename a conversation inline from its row menu. Enter
  // (or leaving the field) saves, Escape cancels; focus goes back to the
  // row's menu button either way.
  const [renaming, setRenaming] = useState<{ id: number; draft: string } | null>(null);
  // Round 17 review (U3): a rename the core rejected says so inline (the
  // optimistic title flips back); the next attempt clears it.
  const [renameError, setRenameError] = useState(false);
  const [focusMenuOf, setFocusMenuOf] = useState<number | null>(null);
  useEffect(() => {
    if (focusMenuOf === null) return;
    document.querySelector<HTMLButtonElement>(`[data-conv-menu="${focusMenuOf}"]`)?.focus();
    setFocusMenuOf(null);
  }, [focusMenuOf]);
  // The live edit, read synchronously: Enter unmounts the field, and a
  // webview that fires blur on removal must not save it a second time.
  const renamingRef = useRef<{ id: number; draft: string } | null>(null);
  renamingRef.current = renaming;
  const finishRename = useCallback(
    async (save: boolean): Promise<void> => {
      const current = renamingRef.current;
      if (!current) return;
      renamingRef.current = null;
      setRenaming(null);
      setFocusMenuOf(current.id);
      const before = conversations.find((c) => c.id === current.id)?.title ?? "";
      const title = current.draft.trim();
      if (!save || title.length === 0 || title === before) return;
      setRenameError(false);
      // Optimistic: the list shows the new title at once; the core's stored
      // (normalized) one replaces it, a failure restores the old one.
      setConversations((prev) => prev.map((c) => (c.id === current.id ? { ...c, title } : c)));
      try {
        await invoke<string>("conversation_rename", { conversationId: current.id, title });
      } catch {
        // The refresh below brings the stored title back; the inline error
        // explains why it flipped.
        setRenameError(true);
      }
      await refreshConversations();
      void syncMemory();
    },
    [conversations, refreshConversations, syncMemory],
  );

  const streamingActive = activeConvId !== null && streamingIds.has(activeConvId);
  const imageStarts = useTurnStarts(imageGeneratingIds);
  const turnStarts = useTurnStarts(streamingIds);
  const activeTurnStart = activeConvId !== null ? turnStarts.get(activeConvId) : undefined;
  const activeDraft = activeConvId !== null ? drafts.get(activeConvId) : undefined;
  const visibleDraft = activeDraft !== undefined ? stripToolMarkup(activeDraft, { streaming: true }) : undefined;
  const turnActivity = activeConvId !== null ? activities.get(activeConvId) : undefined;
  const activeActivity = turnActivity?.activity;
  const readingAttachment = activeActivity === "reading_attachment";
  const browser = useBrowserView();
  const browsingHost = browsingHostOf(browser.view);
  const imageGeneratingActive = activeConvId !== null && imageGeneratingIds.has(activeConvId);
  const composerBusy = streamingActive || imageGeneratingActive;

  // Preview pane (S21): one state per conversation.
  const previewKey = activeConvId ?? NEW_CHAT_KEY;
  const preview = previews.get(previewKey);
  const previewWidth = usePreviewWidth();
  const openPreview = useCallback((target: PreviewTarget): void => {
    const key = activeConvRef.current ?? NEW_CHAT_KEY;
    setPreviews((prev) => new Map(prev).set(key, { target, open: true }));
  }, []);
  const openResult = useCallback((id: number, target: PreviewTarget) => {
    selectConversation(id);
    setPreviews(prev => new Map(prev).set(id, { target, open: true }));
  }, [selectConversation]);
  const openWebPreview = useCallback((url: string) => openPreview({ kind: "web", ref: url }), [openPreview]);
  const openFilePreview = useCallback((path: string) => openPreview({ kind: "file", ref: path }), [openPreview]);
  const openVideoPreview = useCallback((id: string) => openPreview({ kind: "video", ref: id }), [openPreview]);
  const setPreviewOpen = useCallback((open: boolean): void => {
    const key = activeConvRef.current ?? NEW_CHAT_KEY;
    setPreviews((prev) => {
      const current = prev.get(key);
      if (!current) return prev;
      return new Map(prev).set(key, { ...current, open });
    });
  }, []);
  const closePreview = useCallback(() => setPreviewOpen(false), [setPreviewOpen]);
  // "Remove from preview" on an image: the pane forgets it (no reopen
  // toggle until something else is opened). The file itself is untouched.
  const removeFromPreview = useCallback((): void => {
    const key = activeConvRef.current ?? NEW_CHAT_KEY;
    setPreviews((prev) => {
      if (!prev.has(key)) return prev;
      const next = new Map(prev);
      next.delete(key);
      return next;
    });
  }, []);

  // Image mode toggles for the open conversation only.
  const toggleImageMode = useCallback((): void => {
    const key = activeConvRef.current ?? NEW_CHAT_KEY;
    setImageModes((prev) => {
      if (prev.has(key)) return withoutKey(prev, key);
      return new Set(prev).add(key);
    });
  }, []);

  const changeSelection = useCallback((grantIds: string[]): void => {
    const key = String(activeConvRef.current ?? NEW_CHAT_KEY);
    const manual = projectSpace.manual(grantIds);
    setSelections((prev) => ({ ...prev, [key]: manual }));
  }, [projectSpace]);

  // Stop: abort the stream; what already arrived stays persisted.
  // Stop a conversation's reply: the composer's Stop and the browser bar's
  // Stop share this one path. The queue is held FIRST: if the turn ends on
  // its own before the stop reaches the core (no chat://stopped), nothing
  // goes out by itself.
  const stopConversation = useCallback(async (conversationId: number): Promise<void> => {
    setQueues((prev) => hold(prev, conversationId, "stopped"));
    try {
      await invoke("chat_stop", { conversationId });
    } catch (err) {
      setInlineError(`cmd:${String(err)}`);
    }
  }, []);

  const stopGenerating = useCallback(async (): Promise<void> => {
    const conversationId = activeConvRef.current;
    if (conversationId === null) return;
    await stopConversation(conversationId);
  }, [stopConversation]);

  const cancelImage = useCallback(async (): Promise<void> => {
    const conversationId = activeConvRef.current;
    if (conversationId === null) return;
    try {
      await invoke("image_cancel", { conversationId });
    } catch (err) {
      setInlineError(`cmd:${String(err)}`);
      return;
    }
    setImageGeneratingIds((prev) => {
      const next = new Set(prev);
      next.delete(conversationId);
      return next;
    });
    markEditing(conversationId, false);
  }, [markEditing]);

  const ensureConversation = useCallback(async (): Promise<number | null> => {
    const profileId = activeProfileRef.current;
    if (!profileId) return null;
    if (activeConvRef.current !== null) return activeConvRef.current;
    const created = await invoke<number>("conversation_create", { profileId });
    adoptDraft(created, activeKey);
    if (!isCurrentDraft()) return created;
    // Carry a preview opened on the blank chat over to the new row.
    setPreviews((prev) => {
      const pending = prev.get(NEW_CHAT_KEY);
      if (!pending) return prev;
      const next = new Map(prev);
      next.delete(NEW_CHAT_KEY);
      next.set(created, pending);
      return next;
    });
    // ...and the folders picked on the blank chat, and its image mode.
    setSelections((prev) => adoptSelection(prev, NEW_CHAT_KEY, created));
    setImageModes((prev) => {
      if (!prev.has(NEW_CHAT_KEY)) return prev;
      const next = withoutKey(prev, NEW_CHAT_KEY);
      next.add(created);
      return next;
    });
    // ...and the skill turned on there.
    setActiveSkills((prev) => adoptActiveSkill(prev, NEW_CHAT_KEY, created));
    return created;
  }, [adoptDraft, activeKey, isCurrentDraft]);

  // Image edits happen in the chat: "Edit" on any chat image (or the
  // composer's "Edit images") opens the edit mode above the composer; the
  // instruction is typed in the composer and the result lands in this
  // conversation as a child of the base image's message.
  const imageEdit = useImageEdit({
    profileId: overview.active_profile,
    activeConversationId: activeConvId,
    visible: view === "chat" && !videoAsk,
    ensureConversation,
    onJob: useCallback(
      (conversationId: number, running: boolean, instruction: string): void => {
        markEditing(conversationId, running);
        if (running) {
          setInlineError("");
          setImageGeneratingIds((prev) => new Set(prev).add(conversationId));
          setConversations((prev) => withConversation(prev, conversationId, titleFromFirstMessage(instruction)));
        } else {
          setImageGeneratingIds((prev) => withoutKey(prev, conversationId));
        }
      },
      [markEditing],
    ),
    onDone: useCallback((instruction: string): void => {
      setPlainComposer((current) => (current.trim() === instruction ? "" : current));
    }, [setPlainComposer]),
    annotationSuffix: t.imageEdit.annotationSuffix,
    // Attached images the edit mode took from the composer's tray. Only the
    // ones that were in the tray when the edit mode opened, and only when
    // no edit ran, go back to the tray on close (still attached for the
    // next message). Images pasted or dropped while editing, and images an
    // edit used, belong to the edit and are dropped.
    onRelease: useCallback(
      (images: { path: string }[], _conversationId: number | null, used: boolean): void => {
        const back: PendingAttachment[] = [];
        for (const image of images) {
          const lent = lentFromTrayRef.current.get(image.path);
          if (!lent) continue;
          lentFromTrayRef.current.delete(image.path);
          if (lent.preexisting && !used) back.push(lent.item);
          // Never used by an edit: nothing needs the file any more. (A used
          // one may still be read by an edit that just started; the 24 h
          // sweep removes it.)
          else if (!used) attachDiscardRef.current(lent.item.id);
        }
        if (back.length > 0) attachRestoreRef.current(back, undefined, trayAtEditOpenRef.current.key);
      },
      [],
    ),
    // An attached image removed from the edit (its X, or a base replaced by
    // another "Edit") is dropped: the user took it out.
    onDrop: useCallback((images: { path: string }[]): void => {
      for (const image of images) {
        const lent = lentFromTrayRef.current.get(image.path);
        if (!lent) continue;
        lentFromTrayRef.current.delete(image.path);
        attachDiscardRef.current(lent.item.id);
      }
    }, []),
    // The conversation was deleted on another device while the edit was
    // starting: nothing was edited. The attached images that came from the
    // tray had left the draft's tray for the edit, so they go back to the
    // unsent draft the deletion opens (the instruction is that draft's own
    // text). Never lost, never sent by itself.
    onGone: useCallback((images: { path: string }[], conversationId: number): void => {
      const files: PendingAttachment[] = [];
      for (const image of images) {
        const lent = lentFromTrayRef.current.get(image.path);
        if (!lent) continue;
        lentFromTrayRef.current.delete(image.path);
        files.push(lent.item);
      }
      if (deletedConvsRef.current.has(conversationId)) {
        appendToDeletedDraftRef.current(conversationId, "", files);
      } else {
        forgetRemoteRef.current(conversationId, { text: "", files });
      }
      void refreshConversations();
    }, [refreshConversations]),
  });
  editTakesErrorRef.current = imageEdit.takeError;
  editModeOnRef.current = imageEdit.isOpenOn;
  editExitRef.current = imageEdit.exit;
  editImagesOnRef.current = imageEdit.imagesOn;
  const startImageEdit = imageEdit.startOn;

  // While editing, image chips in the composer's tray (already there, or
  // pasted) join the edit as references, up to its cap; their prepared
  // copies are app images, so nothing is copied again. Documents stay in
  // the tray for the next message.
  const takeTrayImages = attach.takeImages;
  const attachItemsRef = useRef(attach.items);
  attachItemsRef.current = attach.items;
  attachRestoreRef.current = attach.restore;
  attachDiscardRef.current = attach.remove;
  // Declared before the effect that takes the chips, so the snapshot is
  // taken first in the commit that opens the edit mode.
  const editOpen = imageEdit.editing;
  useEffect(() => {
    if (editOpen) {
      const images = attachItemsRef.current.filter((item) => item.kind === "image");
      trayAtEditOpenRef.current = { key: activeKey, ids: new Set(images.map((item) => item.id)) };
    }
  }, [editOpen]);
  const addEditImages = imageEdit.addImages;
  const editingImage = imageEdit.editing && !videoAsk;
  const editRoom = editingImage && !imageEdit.preparing ? imageEdit.max - imageEdit.images.length : 0;
  // What stays in the tray while editing (documents, or images once the
  // edit is full), known only once the base is ready: no flicker of image
  // chips that are about to move into the edit.
  const trayKeptWhileEditing =
    editingImage &&
    !imageEdit.preparing &&
    attach.items.some(
      (item) => item.kind !== "image" || item.status !== "ready" || !item.previewPath || editRoom <= 0,
    );
  useEffect(() => {
    if (view !== "chat" || editRoom <= 0 || trayAtEditOpenRef.current.key !== activeKey) return;
    const taken = takeTrayImages(editRoom);
    if (taken.length === 0) return;
    for (const item of taken) {
      if (item.previewPath) {
        lentFromTrayRef.current.set(item.previewPath, { item, preexisting: trayAtEditOpenRef.current.ids.has(item.id) });
      }
    }
    addEditImages(
      taken.map((item) => ({ path: item.previewPath ?? "", label: item.name, messageId: null })),
    );
  }, [view, editRoom, activeKey, attach.items, takeTrayImages, addEditImages]);
  const startEdit = useCallback(
    (messageId: number | null, path: string, label: string): void => {
      setImageModes((prev) => withoutKey(prev, activeConvRef.current ?? NEW_CHAT_KEY));
      void startImageEdit(path, label, messageId);
      composerRef.current?.focus();
    },
    [startImageEdit],
  );

  // "Edit image" in the preview pane: the same edit mode, on the image the
  // pane shows (linked to its chat message when it is one; a user file from
  // a working folder is staged by the core first).
  const editFromPreview = useCallback(
    (target: PreviewTarget): void => {
      if (target.kind !== "media" && target.kind !== "file") return;
      const row = messages.find(
        (m) => m.media_path === target.ref || (m.artifacts ?? []).some((a) => a.path === target.ref),
      );
      const label = row && row.media_path === target.ref ? row.content : folderName(target.ref);
      setView("chat");
      startEdit(row?.id ?? null, target.ref, label);
    },
    [messages, startEdit],
  );

  // `override` sends a fixed text (round 15: "Save as skill") without
  // touching what the user is typing; the result says whether it went out.
  // `continuation` marks the "Continue" button of an unfinished turn.
  // `queuedFiles`: the attachments of a queued message being flushed (the
  // tray is not involved). Otherwise the tray's files go with what the user
  // typed, never with a fixed text.
  // `videoOverride` (round 24): a fixed video request's hidden context (the
  // automatic check's "fix it"); the composer's own video chip is untouched.
  // `edit`: an edited sent message; it replaces that message and every
  // later one on screen, and a failure goes back to the edit box.
  const send = useCallback(async (
    override?: string,
    continuation = false,
    queuedFiles?: readonly PendingAttachment[],
    videoOverride?: VideoAskContext,
    skipSkill = false,
    autoFix = false,
    exportFix = 0,
    edit?: EditSubmit,
  ): Promise<boolean> => {
    const text = (override ?? composer).trim();
    const fromTray = queuedFiles === undefined && override === undefined && attach.items.length > 0;
    const files = queuedFiles ?? (fromTray ? attach.items : []);
    const withFiles = files.length > 0;
    if ((!text && !withFiles) || streamingActive || projectSpace.ambiguous.length) return false;
    if (grant && !projectSpace.resolved) return false;
    if (fromTray && (attach.reading || !attach.validate())) return false;
    queueRefusalRef.current = null;
    const attachments = attachmentPayload(files);
    const shownAttachments = pendingAsMessageAttachments(files);
    const takenAttachments = fromTray ? attach.takeAll() : [];
    // Any send replaces a pending automatic continuation.
    setAutoRetryConvId(null);
    setSessionExpired(false);
    setInlineError("");
    let conversationId: number | null = null;
    // The open conversation's folders (read before a new row adopts them).
    const grantIds = selectedFolders;
    // ...and its skill: only the id is sent; the core reads the text.
    // (An app-made request, such as a video's "fix it", goes without it.)
    const skillId = skipSkill ? null : (activeSkill?.id ?? null);
    // ...and a video request's hidden context (typed messages only).
    const videoContext = videoOverride ?? (override === undefined && queuedFiles === undefined ? videoAsk : null);
    try {
      conversationId = await ensureConversation();
      if (conversationId === null) return false;
      const id = conversationId;
      // Optimistic user bubble; the core persists the real row first.
      if (activeConvRef.current === id) setMessages((prev) => [
        ...(edit ? rowsBefore(prev, edit.messageId) : prev),
        {
          id: -Date.now(),
          conversation_id: id,
          role: "user",
          content: text,
          model: null,
          created_at: "",
          partial: false,
          media_path: null,
          sources: [],
          attachments: edit ? [...edit.kept, ...shownAttachments] : shownAttachments,
        },
      ]);
      if (override === undefined) setComposer("");
      // Only what the user sends renews the automatic-fix allowance (an
      // automatic continuation of a cut reply does not).
      layoutFixRef.current?.turnStarted(id, autoFix || continuation, exportFix > 0);
      // An export's fix request: its turn's end drives that export.
      if (exportFix) exportFixTurnStarted(id, exportFix);
      setStreamingIds((prev) => new Set(prev).add(id));
      setDrafts((prev) => new Map(prev).set(id, ""));
      declaredOutputsRef.current.delete(id);
      // Round 5: a new chat is listed (streaming) right away, so switching
      // away mid-reply never hides it; the refresh after `chat_send` swaps
      // in the core's stored title and ordering.
      setConversations((prev) =>
        withConversation(prev, id, titleFromFirstMessage(text || (shownAttachments[0]?.name ?? ""))),
      );
      projectSpace.touch(projectId ?? undefined);
      await sendChat({
        conversationId: id,
        model,
        content: text,
        grantIds,
        ...(skillId ? { skillId } : {}),
        ...(projectSpace.project?.instructions ? { projectInstructions: projectSpace.project.instructions } : {}),
        ...(projectId ? { projectScope: { project_id: projectId, grant_id: grantId } } : {}),
        ...(continuation ? { continuation: true } : {}),
        ...(attachments.length > 0 ? { attachments } : {}),
        // Offers the share-by-talking tool (whether the core asks first depends on the permission level),
        // or behind the paywall only a hint so the model can explain.
        ...(artifactsAccess.availability !== "off" ? { artifacts: artifactsAccess.availability } : {}),
        ...(videoContext ? { videoContext } : {}),
        ...(edit ? { edit: { messageId: edit.messageId, revision: edit.revision, keepAttachments: edit.kept.map((file) => file.id) } } : {}),
      });
      if (videoContext && !videoOverride) clearVideoDraft();
      // An edit follows a stopped or failed turn: the held queue goes out
      // after the new reply, and typing goes on in the composer.
      if (edit) {
        setQueues((prev) => release(prev, id));
        composerRef.current?.focus();
      }
      void refreshConversations();
      return true;
    } catch (err) {
      // Refused before anything was stored: the turn stops streaming and
      // the conversation, when on screen, reloads.
      const dropTurn = (stop: boolean): void => {
        if (conversationId === null) return;
        const id = conversationId;
        if (stop) {
          setStreamingIds((prev) => withoutKey(prev, id));
          setDrafts((prev) => {
            const next = new Map(prev);
            next.delete(id);
            return next;
          });
        }
        if (activeConvRef.current === id) void loadMessages(id);
      };
      // The conversation was deleted on another device while this send was
      // starting: nothing was stored. The text and files move to the unsent
      // draft the deletion opened (or a new one), with the notice that says
      // so; never lost, never sent by itself.
      if (String(err) === "conversation_gone" && conversationId !== null) {
        const id = conversationId;
        dropTurn(true);
        const movedText = queuedFiles !== undefined || override === undefined ? text : "";
        const movedFiles = queuedFiles ?? takenAttachments;
        if (deletedConvsRef.current.has(id)) {
          appendToDeletedDraftRef.current(id, movedText, movedFiles);
        } else {
          forgetRemoteRef.current(id, { text: movedText, files: movedFiles });
        }
        if (edit) edit.onError(err);
        void refreshConversations();
        return false;
      }
      // An edit the core refused before saving goes back to the edit box
      // alone. A removed skill and any other failure also take the paths
      // below (skill recovery, normal send error).
      if (edit) {
        const refused = isEditRefusal(err);
        dropTurn(refused);
        edit.onError(err);
        if (refused) {
          void refreshConversations();
          return false;
        }
      }
      // Nothing was sent: give the files back (to the composer, or to the
      // queued message through queueRefusalRef).
      const refusal = attachRefusal(err);
      // Explicit key: a new chat was created (and the screen may have
      // changed) while the send ran.
      if (takenAttachments.length > 0) {
        attach.restore(takenAttachments, refusal ?? undefined, activeKey);
      }
      if (withFiles) {
        // The core refused the files before storing anything: the text
        // comes back too and the optimistic bubble goes away.
        if (refusal) {
          if (!fromTray) queueRefusalRef.current = refusal;
          if (override === undefined) setComposer(text);
          dropTurn(true);
          void refreshConversations();
          return false;
        }
      }
      // The skill was deleted elsewhere: nothing was sent or stored. Turn it
      // off and give the text back so the user can resend.
      if (skillId && String(err).startsWith("skill:")) {
        const key = conversationId ?? NEW_CHAT_KEY;
        setActiveSkills((prev) => withActiveSkill(withActiveSkill(prev, key, null), NEW_CHAT_KEY, null));
        // A team skill revoked since the last sync: refresh the library.
        if (isTeamSkillId(skillId)) void syncTeamLibrary();
        else inChat.refresh();
        if (override === undefined) setComposer(text);
        if (conversationId !== null) {
          const id = conversationId;
          setStreamingIds((prev) => withoutKey(prev, id));
          setDrafts((prev) => {
            const next = new Map(prev);
            next.delete(id);
            return next;
          });
          void loadMessages(id);
        }
        if (!edit) setInlineError("skill");
        void refreshConversations();
        return false;
      }
      dropTurn(true);
      if (isCurrentDraft()) setInlineError("send");
      void refreshConversations();
      return false;
    }
  }, [composer, streamingActive, projectSpace, grant, ensureConversation, model, refreshConversations, selectedFolders, projectId, grantId, inChat.refresh, activeSkill, loadMessages, syncTeamLibrary, attach, artifactsAccess.availability, videoAsk, setComposer, clearVideoDraft, isCurrentDraft, activeKey]);

  const messageEdit = useMessageEdit({
    conversationId: activeConvId,
    messages,
    busy: streamingActive || imageGeneratingActive,
    send: (request) => send(request.text, false, request.files, undefined, false, false, 0, request),
  });
  messageEditTakeRef.current = messageEdit.takeForDeletion;

  const sendImage = useCallback(async (): Promise<void> => {
    const prompt = composer.trim();
    if (!prompt || imageGeneratingActive) return;
    setSessionExpired(false);
    setInlineError("");
    let conversationId: number | null = null;
    try {
      conversationId = await ensureConversation();
      if (conversationId === null) return;
      const id = conversationId;
      setImageGeneratingIds((prev) => new Set(prev).add(id));
      if (imageFailure) setRetryingImages(prev => new Set(prev).add(id));
      clearImageFailure(id);
      imagePrompts.current.set(id, prompt);
      setComposer("");
      setConversations((prev) => withConversation(prev, id, titleFromFirstMessage(prompt)));
      await invoke("image_generate", { conversationId: id, prompt, size: imageSize });
      void refreshConversations();
    } catch (err) {
      if (conversationId !== null) {
        const id = conversationId;
        setImageGeneratingIds((prev) => withoutKey(prev, id));
      }
      if (conversationId !== null) {
        const failedId = conversationId;
        // Deleted on another device while the request was starting: nothing
        // was generated. The prompt moves to the unsent draft the deletion
        // opened (or a new one), with the notice that says so.
        if (String(err) === "conversation_gone") {
          imagePrompts.current.delete(failedId);
          setRetryingImages(prev => withoutKey(prev, failedId));
          clearImageFailure(failedId);
          if (deletedConvsRef.current.has(failedId)) {
            appendToDeletedDraftRef.current(failedId, prompt, []);
          } else {
            forgetRemoteRef.current(failedId, { text: prompt, files: [] });
          }
          void refreshConversations();
          return;
        }
        setRetryingImages(prev => withoutKey(prev, failedId));
        restoreImagePrompt(failedId, String(err));
      }
      else setInlineError(`image:${String(err)}`);
      void refreshConversations();
    }
  }, [composer, imageGeneratingActive, imageFailure, ensureConversation, imageSize, refreshConversations, restoreImagePrompt, clearImageFailure, setComposer]);

  // Keep the reader in control even when several deltas arrive in one frame.
  const following = useRef(true);
  const [showLatest, setShowLatest] = useState(false);
  const jumpToLatest = useCallback(() => {
    following.current = true;
    setShowLatest(false);
    const el = messagesRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, []);
  useLayoutEffect(jumpToLatest, [activeConvId, view, jumpToLatest]);
  useLayoutEffect(() => {
    const el = messagesRef.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  }, [messages, activeDraft, activeActivity, streamingActive, imageGeneratingActive, approvals, inlineError]);

  const confirmComputerWide = useCallback(
    async (): Promise<void> => {
      setAskComputerWide(false);
      await workspace.enableComputerWide();
    },
    [workspace],
  );

  const openPlugins = useCallback((route: PluginRoute | null = null): void => {
    setView("plugins", () => setPluginsOpen(({ opened }) => ({ route, opened: opened + 1 })));
  }, [setView]);
  // Settings opens on a section; `null` opens Account, which is what the
  // menu's own "Settings" entry means.
  const openSettings = useCallback((target: SettingsSection): void => {
    setSettingsSection(target ?? "account");
    setView("settings");
  }, []);
  const openFolderSettings = useCallback((): void => openSettings("folders"), [openSettings]);
  // Chat cards from core events: the Chrome extension cannot act
  // (browserExtension/), and connector tool calls (connectors/).
  const anchorFor = (id: number): number | null => (activeConvRef.current === id ? messageCountRef.current : null);
  const extensionMissing = useExtensionMissing(anchorFor);
  const connectorCalls = useConnectorCalls(anchorFor, activeConvId);
  const mcpApps = useMcpApps(connectorCalls.state.cards, activeConvId, setComposer, closePreview);
  const appsShown = mcpApps.shown && !preview?.open;

  // Centralized notifications, from the active profile's platform.
  const notifyFrom = notifyProfile(overview.active_profile);
  const notifyUnseen = useNotifyUnseen(notifyFrom);
  const [notifyHistoryOpen, setNotifyHistoryOpen] = useState(false);
  const openNotifyView = useCallback(
    (target: NotifyView): void => {
      if (target === "settings") openSettings(null);
      else setView("chat");
    },
    [openSettings],
  );
  const closeNotifyHistory = useCallback((): void => setNotifyHistoryOpen(false), []);
  const markNotifyUnavailable = notifyUnseen.markUnavailable;
  const notifyHistoryUnavailable = useCallback((): void => {
    setNotifyHistoryOpen(false);
    markNotifyUnavailable();
  }, [markNotifyUnavailable]);

  // Leaving Settings returns to the chat. The chat pane is
  // unmounted while Settings is open (its state lives here, so the open
  // conversation and the composer survive), hence the focus comes back in an
  // effect once it is mounted again: the entry point is the composer, the
  // same as when the Plugins view returns to the chat.
  const focusChatOnReturn = useRef(false);
  const settingsNavRef = useRef<HTMLElement | null>(null);
  const leaveSettings = useCallback((): void => {
    focusChatOnReturn.current = true;
    setView("chat");
  }, []);
  // R-V1: the titles of the user's videos named in this chat (chips).
  const videoIdsKey = messages
    .flatMap((m) => (m.artifacts ?? []).filter((a) => a.kind === "video").map((a) => a.path))
    .join(",");
  useEffect(() => {
    const profileId = overview.active_profile;
    if (!videoIdsKey || !profileId) return;
    let alive = true;
    videoList(profileId)
      .then((list) => alive && setVideoTitles(new Map(list.map((v) => [v.id, v.title]))))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [videoIdsKey, overview.active_profile]);

  // R-V1: the Videos surface (library, templates, editor). "Edit video" in
  // the side panel opens the editor on that project.
  const openVideos = useCallback((projectId: string | null): void => {
    setVideoProject(projectId);
    setView("videos");
  }, []);
  // "Ask for a change in this scene" / "Ask the assistant to fix it": back
  // to the chat with the request in the composer, ready to complete.
  // The composer keeps what the user was writing: the request is added on
  // a new line. The technical details ride along hidden (see videoAsk).
  const composeVideo = useCallback((text: string, context: VideoAskContext, prepend = false): void => {
    insertVideo(text, context, imageEdit.editing || imageMode, prepend);
  }, [imageEdit.editing, imageMode, insertVideo]);
  const askAssistantAboutVideo = useCallback((text: string, context: VideoAskContext): void => {
    composeVideo(text, context);
    focusChatOnReturn.current = true;
    setView("chat");
  }, [composeVideo]);
  // The automatic check's "Ask the assistant to fix it" (round 24): a
  // complete request, so it is SENT right away, as if the user had typed and
  // sent it, without touching the composer (its draft and its video chip
  // stay). When it cannot go out now (a reply is still streaming, or the
  // send failed) it falls back to the composer, so it is never lost.
  // It goes to the conversation on screen (a video opened from the library
  // has no conversation of its own) WITHOUT the active skill (an app-made
  // request, not the user's). While a reply runs (or messages already
  // wait) it joins that conversation's send queue, like a message the user
  // sends meanwhile.
  const sendAssistantAboutVideo = useCallback(
    (text: string, context: VideoAskContext): void => {
      // Coming from the Videos surface, the keyboard goes to the composer.
      if (viewRef.current !== "chat") focusChatOnReturn.current = true;
      setView("chat");
      const id = activeConvRef.current;
      if (id !== null && (streamingIds.has(id) || queueOf(queuesRef.current, id).items.length > 0)) {
        queueSeq.current += 1;
        const seq = queueSeq.current;
        setQueues((prev) => enqueue(prev, id, text, seq, [], { videoContext: context, skipSkill: true }));
        return;
      }
      void send(text, false, undefined, context, true).then((sent) => {
        if (!sent) composeVideo(text, context);
      });
    },
    [send, composeVideo, streamingIds],
  );

  // Export on demand (video/exportFix.ts): a format the user exports that
  // comes out cut off is fixed by the assistant without leaving the export
  // panel. The request joins the send queue of the conversation that made
  // or last changed the video (else the one on screen); it goes out when
  // that conversation is idle and on screen, and the user sees it there and
  // can remove it. It goes without the active skill, as an automatic
  // message. With no conversation at all it starts one. The view is not
  // switched: the panel says what is happening (and, when the request waits
  // in a conversation that is not on screen, which one).
  useEffect(
    () =>
      setExportFixSender(async ({ fixId, projectId, title, own, aspects, report }) => {
        const strings = tRef.current.video;
        const phrase = (list: readonly Aspect[]) => strings.formatsPhrase(...list.map((aspect) => strings.aspectInline[aspect]));
        // The visible text never quotes the (model-written) title.
        const text = strings.layoutFixText(phrase(aspects), phrase([own]));
        const context: VideoAskContext = { project_id: projectId, title, problems: layoutProblems(report, aspects) };
        const made = videoConversationRef.current.get(projectId);
        const listed = made !== undefined && !deletedConvsRef.current.has(made) && conversationsRef.current.some((c) => c.id === made);
        const target = listed ? made : activeConvRef.current;
        // The user stopped that conversation on purpose: an automatic
        // request never releases a held queue (their messages would go).
        if (target !== null && queueOf(queuesRef.current, target).held) return "held";
        if (target !== null) {
          queueSeq.current += 1;
          const seq = queueSeq.current;
          setQueues((prev) =>
            enqueue(prev, target, text, seq, [], { videoContext: context, skipSkill: true, autoFix: true, exportFix: fixId }),
          );
          return { withdraw: () => setQueues((prev) => removeQueued(prev, target, seq)), conversationId: target };
        }
        const sent = await sendRef.current(text, false, undefined, context, true, true, fixId);
        return sent ? { withdraw: () => undefined, conversationId: null } : null;
      }),
    [],
  );
  const conversationsRef = useRef(conversations);
  useLayoutEffect(() => {
    conversationsRef.current = conversations;
  }, [conversations]);
  // This chat going away (sign-out, another profile or realm): its queues
  // go with it, so every fix request still queued is lost, and no turn of
  // another chat (same conversation ids) may drive those exports.
  useEffect(
    () => () => {
      for (const [, queue] of queuesRef.current)
        for (const message of queue.items) if (message.exportFix) exportFixDropped(message.exportFix, "removed");
      exportFixChatClosed();
    },
    [],
  );
  // The panel names the conversation a request waits in.
  useEffect(() => {
    setExportFixScreen(activeConvId, (id) => conversations.find((c) => c.id === id)?.title.trim() || null);
  }, [activeConvId, conversations]);
  // A fix request that leaves a send queue unsent (removed, edited, its
  // conversation deleted) ends its export's wait; one in a held queue (a
  // Stop, a failed send) is taken out, so it never goes out after the
  // export gave up on it.
  useEffect(() => {
    const present = new Set<number>();
    const held: [number, number][] = [];
    for (const [conversationId, queue] of queues) {
      for (const message of queue.items) {
        if (!message.exportFix) continue;
        if (queue.held) {
          held.push([conversationId, message.id]);
          exportFixDropped(message.exportFix, "held");
        } else present.add(message.exportFix);
      }
    }
    for (const fixId of queuedFixesRef.current) {
      if (present.has(fixId)) continue;
      // Taken out to be sent: its turn drives the export from here.
      if (sentFixesRef.current.delete(fixId)) continue;
      exportFixDropped(fixId, "removed");
    }
    queuedFixesRef.current = present;
    if (held.length > 0) setQueues((prev) => held.reduce((acc, [conversationId, id]) => removeQueued(acc, conversationId, id), prev));
  }, [queues]);

  useEffect(() => {
    if (view !== "chat" || !focusChatOnReturn.current) return;
    focusChatOnReturn.current = false;
    composerRef.current?.focus();
  }, [view]);

  // Entering Settings puts the keyboard in the section list: the menu item
  // that opened it is gone with the chat sidebar.
  useEffect(() => {
    if (view !== "settings") return;
    settingsNavRef.current?.querySelector<HTMLButtonElement>('[aria-current="page"]')?.focus();
  }, [view]);

  // Round 14 (C2): Escape leaves Settings from ANY section (Account, Folders,
  // Memory, Language, Skills alike). Inner surfaces register their own Escape
  // handler in the capture phase and call preventDefault (B1/B2), so only the
  // innermost thing closes and this handler never fires for them.
  useEffect(() => {
    if (view !== "settings") return;
    const onKey = (e: KeyboardEvent) => {
      // Round 14 review (F1): an Escape that cancels an IME composition is not
      // a dismissal here either.
      if (e.isComposing) return;
      if (e.defaultPrevented) return;
      if (e.key !== "Escape") return;
      leaveSettings();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, leaveSettings]);

  // Composer queue: while a reply runs (or messages already wait), sending
  // adds to this conversation's queue instead; the flush below sends it.
  const activeQueue = activeConvId !== null ? queueOf(queues, activeConvId) : null;
  const queueing = activeConvId !== null && (streamingActive || (activeQueue?.items.length ?? 0) > 0);
  const enqueueComposer = (): void => {
    const id = activeConvId;
    if (id === null || attach.reading) return;
    if (!composer.trim() && attach.items.length === 0) return;
    if (!attach.validate()) return;
    queueSeq.current += 1;
    const seq = queueSeq.current;
    // The tray's files leave with the queued message.
    const files = attach.takeAll();
    setQueues((prev) => enqueue(prev, id, composer, seq, files, { videoContext: videoAsk ?? undefined }));
    clearVideoDraft();
    setComposer("");
  };
  const submit = (): void => {
    // The edit mode sends the composer text as the edit instruction; like
    // image mode it never queues.
    if (editingImage) {
      if (!composerBusy) void imageEdit.submit(composer);
      return;
    }
    // Image mode never queues: it waits for the running reply (its toggle
    // is disabled meanwhile).
    if (imageMode) {
      if (!composerBusy) void sendImage();
      return;
    }
    if (queueing) {
      enqueueComposer();
      return;
    }
    void send();
  };

  // ---- skills -------------------------------------------------------------
  // While a reply runs a leading "/" is plain text: skills wait too.
  const slash = imageMode || editingImage || slashDismissed || composerBusy ? null : slashQuery(composer);
  const pickerVisible = view === "chat" && !composerBusy && slash !== null;
  const pickerItems = pickerVisible ? filterSkills(pickerSkills, slash ?? "") : [];
  const pickerActive = Math.min(pickerIndex, Math.max(pickerItems.length - 1, 0));

  const closeSkillPicker = useCallback((): void => {
    setPickerIndex(0);
  }, []);

  /// Turn a skill on for the open conversation (picker, "/" or the list).
  const activateSkill = useCallback(
    (skill: Skill): void => {
      setActiveSkills((prev) => withActiveSkill(prev, activeConvRef.current ?? NEW_CHAT_KEY, skill.id));
      setPickerIndex(0);
      // A "/query" typed to find it is not part of the message.
      setComposer((prev) => (slashQuery(prev) !== null ? "" : prev));
      setView("chat");
      composerRef.current?.focus();
    },
    [setComposer],
  );

  const deactivateSkill = useCallback((): void => {
    setActiveSkills((prev) => withActiveSkill(prev, activeConvRef.current ?? NEW_CHAT_KEY, null));
  }, []);

  // The "Plugins" submenu changed the switch of a team skill.
  const setTeamEnabled = useCallback((id: string, connected: boolean): void => {
    setTeamState((prev) => ({ ...prev, view: withTeamConnected(prev.view, id.slice(TEAM_PREFIX.length), connected) }));
  }, []);

  const createPlugin = useCallback(
    (seed?: Seed): void => openPlugins({ kind: "create", project: grantId ? projectId : null, seed }),
    [openPlugins, grantId, projectId],
  );
  /** Create a plugin with the skill that `form` has. */
  const openSkill = useCallback(
    (form: SkillFormDraft): void => createPlugin({ kind: "text", title: form.title, description: form.description,
      instructions: form.instructions, hint: reviewHintFor(t.skills, form) }),
    [createPlugin, t],
  );

  // Round 15 (F4): a settled "Save as skill" draft opens the save form once
  // its conversation is on screen and no longer running.
  useEffect(() => {
    if (view !== "chat" || activeConvId === null || streamingIds.has(activeConvId)) return;
    const draft = readySkillDrafts.get(activeConvId);
    if (!draft || draft.distilled) return;
    setReadySkillDrafts((prev) => {
      const next = new Map(prev);
      next.delete(activeConvId);
      return next;
    });
    openSkill(draft);
  }, [view, activeConvId, streamingIds, readySkillDrafts, openSkill]);

  // "Save as skill": ask the model to distill the whole chat (it answers by
  // calling save_chat_as_skill); the template is the fallback when it does
  // not, or when the request cannot even be sent.
  const saveChatAsSkill = useCallback(async (): Promise<void> => {
    const id = activeConvRef.current;
    if (id === null || streamingActive) return;
    awaitingSkillRef.current.add(id);
    const sent = await send(t.skills.distillPrompt);
    if (!sent) {
      awaitingSkillRef.current.delete(id);
      const draft: SkillFormDraft = { ...draftFromConversation(messages), origin: "fallback" };
      setReadySkillDrafts((prev) => new Map(prev).set(id, draft));
    }
  }, [streamingActive, send, t, messages]);

  // Turn continuity: resume a reply that stopped before finishing (the
  // composer text, if any, is left untouched).
  const continueTurn = useCallback((): void => {
    if (streamingActive) return;
    void send(t.chat.continuePrompt, true);
    // The button goes away with the click: keep focus in the composer.
    composerRef.current?.focus();
  }, [streamingActive, send, t]);

  const cancelAutoRetry = useCallback((): void => {
    setAutoRetryConvId(null);
    composerRef.current?.focus();
  }, []);

  // The automatic continuation: after a short pause, once, only for the
  // conversation still on screen and only while nothing else runs there.
  const projectHome = useProjectHome(projectSpace, homeKey, attach, id => {
    setView("chat", () => { selectDraft(id); setMessages([]); setInlineError(""); });
  }, activeConvId, grantId, send, (text, files) => {
    appendToDraft(activeKey, text);
    attach.restore(files, undefined, activeKey);
  });
  const sendRef = useRef(send);
  useEffect(() => {
    sendRef.current = send;
  }, [send]);
  useEffect(() => {
    if (autoRetryConvId === null) return;
    if (autoRetryConvId !== activeConvId) {
      setAutoRetryConvId(null);
      return;
    }
    if (streamingActive) return;
    const id = autoRetryConvId;
    const timer = window.setTimeout(() => {
      // Its Cancel button goes away: keep focus in the composer.
      if (document.activeElement instanceof HTMLElement && document.activeElement.closest(".unfinished-turn")) {
        composerRef.current?.focus();
      }
      autoRetryTurnsRef.current.add(id);
      void sendRef.current(t.chat.continuePrompt, true).then((sent) => {
        if (!sent) autoRetryTurnsRef.current.delete(id);
      });
    }, AUTO_RETRY_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [autoRetryConvId, activeConvId, streamingActive, t]);

  // Composer queue flush: once the conversation on screen is idle, send its
  // next queued message as its own turn. One at a time: the next waits for
  // that reply to end. A queued message replaces a pending automatic
  // continuation. A failed send goes back to the front, held.
  const [flushing, setFlushing] = useState(false);
  useEffect(() => {
    // A conversation the account deleted (even before the reply that
    // delayed the removal ends) never sends a queued message.
    if (activeConvId === null || flushing || composerBusy || sessionExpired) return;
    if (deletedConvsRef.current.has(activeConvId)) return;
    if (!wantsFlush(queues, activeConvId)) return;
    const id = activeConvId;
    const message = nextToSend(queues, id);
    if (!message) return;
    setFlushing(true);
    // An export's fix request leaving to be sent is not "removed".
    if (message.exportFix) sentFixesRef.current.add(message.exportFix);
    setQueues((prev) => takeQueued(prev, id));
    setAutoRetryConvId((prev) => (prev === id ? null : prev));
    void sendRef
      .current(
        message.text,
        false,
        message.attachments ?? [],
        message.videoContext,
        message.skipSkill ?? false,
        message.autoFix ?? false,
        message.exportFix ?? 0,
      )
      .then((sent) => {
        if (sent) return;
        // Deleted while this send was in flight: no queue comes back. Its
        // text and files already moved to the unsent draft with the notice.
        if (deletedConvsRef.current.has(id)) {
          if (message.exportFix) exportFixDropped(message.exportFix, "removed");
          return;
        }
        // Refused files: held with the reason (Edit to fix it).
        const problem = queueRefusalRef.current ?? undefined;
        queueRefusalRef.current = null;
        setQueues((prev) => requeueFront(prev, id, problem ? { ...message, problem } : message));
      })
      .finally(() => setFlushing(false));
  }, [queues, activeConvId, flushing, composerBusy, sessionExpired]);

  const editQueued = useCallback((itemId: number): void => {
    const id = activeConvRef.current;
    if (id === null) return;
    const item = queueOf(queuesRef.current, id).items.find((m) => m.id === itemId);
    if (!item) return;
    setQueues((prev) => removeQueued(prev, id, itemId));
    // Back into the composer, ahead of anything typed since; its files go
    // back to the tray.
    if (item.videoContext) {
      composeVideo(item.text, item.videoContext, true);
    } else {
      setComposer(prev => prev.trim() ? `${item.text}\n${prev}` : item.text);
    }
    attachAppendRef.current(item.attachments ?? []);
    composerRef.current?.focus();
  }, [composeVideo, setComposer]);
  const removeQueuedMessage = useCallback((itemId: number): void => {
    const id = activeConvRef.current;
    if (id === null) return;
    const item = queueOf(queuesRef.current, id).items.find((m) => m.id === itemId);
    for (const file of item?.attachments ?? []) void discardAttachment(file.id).catch(() => {});
    setQueues((prev) => removeQueued(prev, id, itemId));
    composerRef.current?.focus();
  }, []);
  const sendQueuedNow = useCallback((): void => {
    const id = activeConvRef.current;
    if (id === null) return;
    setQueues((prev) => release(prev, id));
    // The button goes away with the click: keep focus in the composer.
    composerRef.current?.focus();
  }, []);

  const team = teamProfile
    ? { profileId: teamProfile, sharing: skillsSharing, state: teamState, onState: setTeamState,
        onRetry: () => void syncTeamLibrary(), onSignIn: onSignOut }
    : null;

  /** Use a skill of a plugin in a new chat. */
  const startChatWith: UseInChat = (skill, project) => {
    const pick = (chat: number): void => setActiveSkills((prev) => withActiveSkill(prev, chat, skill));
    if (!project) {
      openUnsavedChat(null);
      pick(NEW_CHAT_KEY);
      return;
    }
    void projectSpace.start(project, (id) => {
      void refreshConversations();
      selectConversation(id);
      pick(id);
    });
  };

  // Opening Plugins refreshes the team library (a 304 when quiet).
  useEffect(() => {
    if (view === "plugins") void syncTeamLibrary();
  }, [view, syncTeamLibrary]);

  /// Composer keys while the skill picker is open: arrows move, Enter picks,
  /// Escape closes. Returns true when the key was handled.
  const pickerKey = (e: ReactKeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!pickerVisible) return false;
    if (e.key === "Escape") {
      e.preventDefault();
      if (slash !== null) setSlashDismissed(true);
      closeSkillPicker();
      return true;
    }
    if (pickerItems.length === 0) return false;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const step = e.key === "ArrowDown" ? 1 : -1;
      setPickerIndex((pickerActive + step + pickerItems.length) % pickerItems.length);
      return true;
    }
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      activateSkill(pickerItems[pickerActive]);
      return true;
    }
    return false;
  };

  // Errors are stored as kinds and localized here, so a language switch
  // re-renders them in the new language.
  const errorText = (code: string): string => {
    if (!code) return "";
    if (code === "send") return t.chat.sendFailed;
    if (code === "skill") return t.skills.errors.send;
    if (code.startsWith("image:")) return imageErrorLabel(t, code.slice("image:".length));
    if (code.startsWith("edit:")) return editErrorLabel(t, code.slice("edit:".length));
    if (code.startsWith("cmd:")) return commandErrorLabel(t, code.slice("cmd:".length));
    if (code.startsWith("chat:")) return chatErrorLabel(t, code.slice("chat:".length));
    return chatErrorLabel(t, code);
  };

  const profileLabel = activeProfile ? profileTitle(t, activeProfile.id, activeProfile.name) : t.sidebar.noAccount;
  // Round 13 + privacy fix: the chip names the account whose realm is open
  // (the identity the core verified at login), never a cached guess.
  const accountName = overview.active_user?.email || profileLabel;
  const placed = placeCards(approvals, activeConvId, messages.length);
  const emptyChat = !messages.length && activeDraft === undefined && !placed.tail.length &&
    (activeConvId === null || loadedChat === activeConvId);
  const awaitingIds = pendingConversationIds(approvals);
  const chatCardsFor = (slot: number): ReactNode => (
    <>
      <ConnectorCallCards
        calls={connectorCalls}
        conversationId={activeConvId}
        slot={slot}
        messages={messages}
        onOpenApp={mcpApps.open}
      />
      <ExtensionMissingCards
        cards={cardsAt(extensionMissing.cards, activeConvId, slot, messages.length)}
        onOpenSettings={() => openSettings("browser")}
        onDismiss={extensionMissing.dismiss}
      />
    </>
  );
  const workspaceError = grantErrorLabel(t, workspace.error);

  // The lineage link of an edited image: bring its original into view.
  const scrollToMessage = (messageId: number): void => {
    const target = document.getElementById(`msg-${messageId}`);
    target?.scrollIntoView?.({ behavior: "smooth", block: "center" });
  };

  const { candidates, suggestion, dismiss } = useChatSkills({
    messages, activeConvId, streamingActive, readySkillDrafts, setReadySkillDrafts,
  });
  const renderMessage = (m: ChatMessageRow): ReactNode => {
    if (m.role === RESULT_ROLE) return null;
    if (m.role !== "assistant") {
      return (
        <UserMessage
          message={m}
          edit={messageEdit}
          onEditImage={videoAsk ? undefined : (path, name) => startEdit(m.id, path, name)}
          onImageSaved={onImageSaved}
        />
      );
    }
    if (m.media_path) {
      const mediaPath = m.media_path;
      const parentId = m.parent_message_id ?? null;
      const parentShown = parentId !== null && messages.some((row) => row.id === parentId);
      return (
        <article className="msg msg-assistant" id={`msg-${m.id}`}>
          <ChatImage
            path={mediaPath}
            alt={m.content}
            onResult={onImageSaved}
            onEdit={videoAsk ? undefined : () => startEdit(m.id, mediaPath, m.content)}
            previewed={preview?.open && preview.target.kind === "media" && preview.target.ref === mediaPath}
            selected={imageEdit.base?.path === mediaPath}
          />
          {parentId !== null && (
            <p className="edit-lineage">
              <span className="edit-badge">{t.chat.editedBadge}</span>
              {parentShown && (
                <button type="button" className="edit-parent-link" onClick={() => scrollToMessage(parentId)}>
                  {t.chat.viewOriginal}
                </button>
              )}
            </p>
          )}
          <p className="image-caption">{m.content}</p>
        </article>
      );
    }
    const visible = stripToolMarkup(m.content);
    const offers = candidates.filter(c => c.message_id === m.id && m.role === "assistant");
    const files = messageFiles(m.artifacts, offers);
    // Only the latest reply offers to continue, and not while a reply runs.
    // A queued message about to go out replaces it too.
    const offerContinue =
      !streamingActive &&
      !(activeConvId !== null && wantsFlush(queues, activeConvId)) &&
      isContinuable(m.end_reason) &&
      lastReplyId(messages) === m.id;
    // A row that was only tool markup has nothing to show (S16).
    if (
      visible.trim().length === 0 &&
      !offerContinue &&
      !m.partial &&
      (m.sources ?? []).length === 0 &&
      (m.shares ?? []).length === 0 &&
      files.chips.length === 0 &&
      files.images.length === 0 &&
      files.videos.length === 0
    )
      return null;
    return (
      <article id={`msg-${m.id}`} className={`msg msg-assistant${speakingMsgId === m.id ? " speaking" : ""}`}>
        <Markdown text={visible} onOpenLink={openWebPreview} />
        {files.images.map((path) => (
          <figure key={path} className="msg-figure">
            <ChatImage
              path={path}
              alt={t.chat.generatedImage}
              onResult={onImageSaved}
              onEdit={videoAsk ? undefined : () => startEdit(m.id, path, t.chat.generatedImage)}
              previewed={preview?.open && preview.target.kind === "media" && preview.target.ref === path}
              selected={imageEdit.base?.path === path}
            />
          </figure>
        ))}
        {m.partial && (
          <p className="partial-note" role="note">
            {t.chat.interrupted}
          </p>
        )}
        {offerContinue && (
          <UnfinishedTurn
            reason={m.end_reason}
            onContinue={continueTurn}
            autoRetrying={autoRetryConvId === m.conversation_id}
            onCancelAutoRetry={cancelAutoRetry}
            busy={busyInterrupted.has(m.conversation_id)}
          />
        )}
        <SourceChips sources={m.sources ?? []} onOpen={openWebPreview} />
        <SharedLinkCards links={m.shares ?? []} />
        <VideoChips ids={files.videos} titles={videoTitles} onOpen={openVideoPreview} />
        <FileChips paths={files.chips} onOpen={openFilePreview} onShare={artifactsOn ? openShare : undefined} />
        {!streamingActive && offers.filter(c => files.chips.includes(c.path)).map(({ path }) => (
          <ChatOffer key={path} name={path.split(/[\\/]/).slice(-2).join("/")}
            onInstall={() => createPlugin({ kind: "chat", conversation_id: m.conversation_id, message_id: m.id, path })} />
        ))}
        {VOICE_UI && visible.trim().length > 0 && (
          <div className="msg-actions">
            <button
              type="button"
              className={`msg-action${speakingMsgId === m.id ? " active" : ""}`}
              onClick={() => void toggleSpeak(m)}
            >
              {speakingMsgId === m.id ? <IconStop size={14} /> : <IconSpeaker size={14} />}
              {speakingMsgId === m.id ? t.chat.stop : t.chat.listen}
            </button>
          </div>
        )}
      </article>
    );
  };

  const openResource = (key: Resource, fromHeader = false) => {
    if (projectId) setView("projects", () => {
      returnFocus.current = fromHeader ? ".chat-project summary" : ".composer-box .composer-add-btn";
      setProjectPage(projectId);
      setPanel(key);
    });
  };
  const addMenu = !editingImage && (
    <ComposerAddMenu
      projectResource={projectId ? openResource : undefined}
      imageMode={imageMode}
      plugins={{ plugins: inChat, onOpen: openPlugins, team: scopedTeam, onTeamEnabled: setTeamEnabled }}
      disabled={imageGeneratingActive}
      uploadOnly={streamingActive || !!videoAsk}
      onUpload={() => void attach.pick()}
      onSavePlugin={
        messages.some((m) => (m.role === "user" || m.role === "system") && m.content.trim().length > 0)
          ? () => void saveChatAsSkill()
          : undefined
      }
      onToggleImage={toggleImageMode}
    />
  );
  return (
    <ProjectProvider profileId={overview.active_profile} realm={realm} orgId={artifactsAccess.orgId}
      workspaceRevision={projectSpace.revision} onProjectsChanged={projectSpace.changed}
      loading={accessLoading} onRetry={() => setAccessAttempt(n => n + 1)}>
    {moving && moving.scope === projectSpace.scope && conversations.some(c => c.id === moving.chat) &&
      <MoveChat id={moving.chat} moved={projectSpace.open} close={() => setMoving(undefined)} />}
    <main className={`shell${sidebar.collapsed ? " sidebar-collapsed" : ""}`}>
      {/* Round 14 (S2): inside Settings the same sidebar lists the sections
          instead of the chats, so the whole window becomes Settings. */}
      <aside
        className={`sidebar${sidebar.collapsed ? " collapsed" : ""}`}
        aria-label={view === "settings" ? t.settings.sections : t.sidebar.conversations}
      >
        <div className="sidebar-top">
          <div className="sidebar-head">
            <div className="sidebar-brand">
              <BrandMark size="sm" />
              <span className="sidebar-name">{t.app.name}</span>
            </div>
            <SidebarToggle collapsed={sidebar.collapsed} onToggle={sidebar.toggleCollapsed} />
          </div>
          {view === "settings" ? (
            <button
              type="button"
              className="sidebar-link"
              title={sidebar.collapsed ? t.settings.back : undefined}
              onClick={leaveSettings}
            >
              <IconArrowLeft size={16} />
              <span className="sidebar-label">{t.settings.back}</span>
            </button>
          ) : (
            <>
              <button
                ref={newChatBtnRef}
                type="button"
                className="sidebar-link sidebar-link-new"
                title={sidebar.collapsed ? t.sidebar.newChat : undefined}
                onClick={() => openUnsavedChat(null)}
              >
                <IconPlus size={16} />
                <span className="sidebar-label">{t.sidebar.newChat}</span>
              </button>
              <ChatSearch chats={conversations} select={selectConversation} collapsed={sidebar.collapsed} />
              {realm && <button type="button" className={`sidebar-link${view === "projects" ? " active" : ""}`}
                aria-current={view === "projects" ? "page" : undefined}
                aria-label={projectStrings.title} title={sidebar.collapsed ? projectStrings.title : undefined}
                onClick={() => setView("projects", () => setProjectPage(undefined))}>
                <IconFolder size={16} /><span className="sidebar-label">{projectStrings.title}</span>
              </button>}
              <PluginsLink active={view === "plugins"} collapsed={sidebar.collapsed} toReview={inChat.toReview}
                onOpen={() => openPlugins()} />
              <button type="button"
                className={`sidebar-link${view === "gallery" ? " active" : ""}`}
                aria-current={view === "gallery" ? "page" : undefined}
                title={sidebar.collapsed ? gallery.title : undefined}
                onClick={() => setView("gallery")}
              >
                <IconImage size={16} />
                <span className="sidebar-label">{gallery.title}</span>
              </button>
              <button
                type="button"
                className={`sidebar-link${view === "videos" ? " active" : ""}`}
                aria-current={view === "videos" ? "page" : undefined}
                title={sidebar.collapsed ? t.video.sidebar : undefined}
                onClick={() => openVideos(view === "videos" ? null : videoProject)}
              >
                <IconFilm size={16} />
                <span className="sidebar-label">{t.video.sidebar}</span>
              </button>
            </>
          )}
        </div>
        {view === "settings" ? (
          <nav className="settings-nav" aria-label={t.settings.sections} ref={settingsNavRef}>
            {SETTINGS_SECTIONS.filter((section) => section !== "links" || artifactsOn).map((section) => (
              <button
                key={section}
                type="button"
                className={`sidebar-link${settingsSection === section ? " active" : ""}`}
                aria-current={settingsSection === section ? "page" : undefined}
                title={sidebar.collapsed ? settingsSectionLabel(t, section) : undefined}
                onClick={() => setSettingsSection(section)}
              >
                <SettingsSectionIcon section={section} />
                <span className="sidebar-label">{settingsSectionLabel(t, section)}</span>
              </button>
            ))}
          </nav>
        ) : sidebar.collapsed ? null : (
          <nav className="conv-list" aria-label={t.sidebar.history}>
            <RecentsSection open={sidebar.recentsOpen} onToggle={sidebar.toggleRecents}>
            {unsavedDrafts.map(({ key, title }) => (
              <div key={key} className="conv-item">
                <button type="button" className="conv-main" onClick={() => openUnsavedChat(key)}>
                  <IconPencil size={13} />
                  <span className="conv-title">{t.sidebar.draft}{title && ` · ${title}`}</span>
                </button>
              </div>
            ))}
            {!conversations.length && !unsavedDrafts.length && <p className="conv-empty">{t.sidebar.empty}</p>}
            {renameError && (
              <p className="inline-error conv-error" role="alert">
                {t.sidebar.renameFailed}
              </p>
            )}
            {/* Round 17 (S5): what a bold (unread) chat means, for assistive tech. */}
            <span id="conv-unread-hint" className="visually-hidden">
              {t.sidebar.unread}
            </span>
            {conversations.map((c) => {
              const unread = unreadIds.has(c.id) && c.id !== activeConvId;
              const live = streamingIds.has(c.id) || imageGeneratingIds.has(c.id);
              return (
                <div
                  key={c.id}
                  className={`conv-item${c.id === activeConvId && view === "chat" ? " active" : ""}${live ? " streaming" : ""}${unread ? " unread" : ""}`}
                >
                  {renaming?.id === c.id ? (
                    <input
                      className="conv-rename"
                      aria-label={t.sidebar.renameLabel(c.title)}
                      title={t.sidebar.renameHint}
                      value={renaming.draft}
                      maxLength={RENAME_MAX_CHARS}
                      autoFocus
                      onFocus={(e) => e.currentTarget.select()}
                      onChange={(e) => setRenaming({ id: c.id, draft: e.target.value })}
                      onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === "Enter") {
                          e.preventDefault();
                          void finishRename(true);
                        } else if (e.key === "Escape") {
                          e.preventDefault();
                          e.stopPropagation();
                          void finishRename(false);
                        }
                      }}
                      onBlur={() => void finishRename(true)}
                    />
                  ) : (
                    <button
                      type="button"
                      className="conv-main"
                      onClick={() => selectConversation(c.id)}
                      title={c.title}
                      aria-current={view === "chat" && c.id === activeConvId ? "page" : undefined}
                      aria-describedby={unread ? "conv-unread-hint" : undefined}
                    >
                      <span className="conv-title">{c.title}</span>
                      {awaitingIds.has(c.id) && (
                        <>
                          <span className="conv-approval-dot" aria-hidden="true" />{" "}
                          <span className="visually-hidden">{t.sidebar.pendingApproval}</span>
                        </>
                      )}
                      {live && (
                        <>
                          <span className="pulse-dot" aria-hidden="true" />
                          {/* Inline spans concatenate in the accessible name:
                              the space keeps it "Fox Replying", not "FoxReplying". */}{" "}
                          <span className="visually-hidden">{t.sidebar.replying}</span>
                        </>
                      )}
                    </button>
                  )}
                  <ConversationMenu
                    id={c.id}
                    title={c.title}
                    deleteLocked={imageGeneratingIds.has(c.id)}
                    onMove={() => setMoving({ chat: c.id, scope: projectSpace.scope })}
                    onRename={() => setRenaming({ id: c.id, draft: c.title })}
                    onDelete={() => setPendingDeleteId(c.id)}
                  />
                </div>
              );
            })}
            </RecentsSection>
          </nav>
        )}
        {pendingDeleteId !== null && (
          <DeleteConversationDialog
            onConfirm={confirmDeleteConversation}
            onCancel={() => {
              setFocusMenuOf(pendingDeleteId);
              setPendingDeleteId(null);
            }}
          />
        )}
        <div className="sidebar-bottom">
          <UserMenu
            accountName={accountName}
            organization={artifactsAccess.orgName}
            update={
              availableUpdate
                ? { version: availableUpdate.version, onUpdate: startInstall, busy: installing }
                : null
            }
            onOpenSettings={openSettings}
            onSignOut={onSignOut}
            signingOut={busy}
            onFeedback={openFeedback}
            feedbackShortcut={feedbackShortcut}
          />
          {notifyUnseen.available && (
            <NotifyBell unseen={notifyUnseen.unseen} onOpen={() => setNotifyHistoryOpen(true)} />
          )}
        </div>
      </aside>

      {/* R19-A: always mounted while the surface changes. "Save as plugin"
          can open the Plugins screen by itself when the turn ends, deleting
          the whole chat area (preview pane included). A throw while that
          subtree tears down skips the boundaries being deleted with it, so
          without this one it reached the root and blanked the window. */}
      <ErrorBoundary
        resetKey={`${view}|${settingsSection}|${surfaceRetry}`}
        fallback={
          <section className="settings settings-fallback">
            <p className="inline-error" role="alert">
              {t.settings.surfaceCrashed}
            </p>
            <div className="actions">
              <button type="button" className="btn btn-primary" onClick={() => setSurfaceRetry((n) => n + 1)}>
                {t.crash.retry}
              </button>
            </div>
          </section>
        }
      >
      {view === "videos" && overview.active_profile && (
        <ErrorBoundary
          resetKey={`videos|${videoProject ?? ""}`}
          fallback={
            <section className="surface-fallback">
              <p className="inline-error" role="alert">
                {t.settings.surfaceCrashed}
              </p>
            </section>
          }
        >
          <Suspense fallback={<section className="surface-fallback" aria-busy="true" />}>
            <VideosSurface
              profileId={overview.active_profile}
              active
              projectId={videoProject}
              onOpenProject={openVideos}
              onClose={() => setView("chat")}
              onAskAssistant={askAssistantAboutVideo}
              onSendToAssistant={sendAssistantAboutVideo}
              onSignIn={onSignOut}
            />
          </Suspense>
        </ErrorBoundary>
      )}
      {view === "gallery" && overview.active_profile ? (
        <Gallery profileId={overview.active_profile} chats={conversations} onOpen={openResult}
          onVideo={openVideos} onClose={() => setView("chat")} />
      ) : view === "plugins" && overview.active_profile ? (
        <PluginsView key={`${overview.active_profile} ${pluginsOpen.opened}`} initial={pluginsOpen.route} team={team} onClose={() => setView("chat")}
          onUse={startChatWith} onTextUsed={dismiss}
          onOpenProject={(id) => { projectSpace.touch(id); setProjectPage(id); setView("projects"); }} />
      ) : view === "projects" && overview.active_profile ? (
        <Projects
          profileId={overview.active_profile}
          realm={realm}
          orgId={artifactsAccess.orgId}
          chats={conversations}
          folders={workspace.folders} refreshFolders={workspace.refresh}
          initialPanel={panel} key={projectPage} initialProjectId={projectPage} navigate={id => { projectSpace.touch(id); setProjectPage(id); }}
          onForgetProject={async id => {
            await forgetProject(id);
            if (!teamProfile) return;
            const view = await forgetTeamProject(teamProfile, id);
            setTeamState(prev => ({ ...prev, view }));
          }}
          onBindFolder={projectSpace.bind}
          onChat={(id, project) => { projectSpace.open(id, project); selectConversation(id); }}
          home={{ ...projectHome, options: <><IntelligencePicker prefix={homeStrings.intelligence} models={models} value={model} onChange={setModel} />
            <LevelChip permission={permission} /></> }} refresh={refreshConversations}
          onOpenPlugins={() => openPlugins()} onUseSkill={startChatWith}
          onClose={() => setView("chat")}
        />
      ) : view === "videos" ? null : view === "settings" ? (
        // The surface shows one section at a time; the section list in the
        // sidebar picks it. `data-section` is what App.css keys the visible
        // section off (see .settings-surface there).
        <div className="settings-surface" data-section={settingsSection}>
          {settingsSection === "links" && artifactsOn && overview.active_profile ? (
            <SharedLinksView
              profileId={overview.active_profile}
              admin={artifactsAccess.admin}
              onBack={leaveSettings}
              onNotice={artifactsNotice}
              onSignIn={onSignOut}
            />
          ) : settingsSection === "plugins" ? (
            <PluginsSettings onBack={leaveSettings} onOpen={() => openPlugins()} />
          ) : (
            <Settings
              profile={activeProfile}
              onMemoryChanged={refreshMemory}
              onReport={openFeedback}
              workspace={workspace}
              permission={permission}
              voice={voice}
              onVoiceChange={setVoice}
              onAskComputerWide={() => setAskComputerWide(true)}
              onBack={leaveSettings}
              onSignOut={onSignOut}
              signingOut={busy}
              focusSection={settingsSection}
              update={
                availableUpdate
                  ? { version: availableUpdate.version, onUpdate: startInstall, busy: installing }
                  : null
              }
            />
          )}
        </div>
      ) : (
        <ErrorBoundary
          resetKey={previewKey}
          fallback={
            <div className="chat-area">
              <section className="chat-main chat-fallback">
                <p className="inline-error" role="alert">
                  {t.preview.shellCrashed}
                </p>
              </section>
            </div>
          }
        >
        <div
          ref={previewWidth.areaRef}
          className={`chat-area${preview?.open || appsShown ? " with-preview" : ""}`}
          style={previewWidth.areaStyle}
        >
          <section className={emptyChat ? "chat-main chat-empty" : "chat-main"}>
            {sessionExpired && (
              <div className="banner" role="alert">
                <span>{t.chat.sessionExpired}</span>
                <button type="button" className="btn btn-ghost btn-sm" onClick={onSignOut}>
                  {t.chat.signInAgain}
                </button>
              </div>
            )}
            <header className="chat-header">
              <ProjectHeader refresh={workspace.refresh} open={key => openResource(key, true)} space={projectSpace} chat={conversations.find(c => c.id === activeConvId)}
                back={id => { projectSpace.touch(id); setProjectPage(id); setView("projects"); }} />
              {preview && (
                <button
                  type="button"
                  className={`icon-btn${preview.open ? " active" : ""}`}
                  aria-pressed={preview.open}
                  aria-label={preview.open ? t.preview.close : t.preview.open}
                  title={preview.open ? t.preview.close : t.preview.open}
                  onClick={() => setPreviewOpen(!preview.open)}
                >
                  <IconPanel size={18} />
                </button>
              )}
            </header>
            <UpdateBanner
              update={availableUpdate}
              onReport={openFeedback}
              checkSeq={updates.checkSeq}
              install={startInstall}
              externalBusy={installing}
              dismissedSeq={updates.dismissedSeq}
              onDismiss={updates.dismiss}
            />

            <div className="messages" ref={messagesRef} onScroll={({ currentTarget: el }) => {
              following.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
              setShowLatest(!following.current);
            }}>
              <div className="messages-inner">
                {emptyChat && (
                  <div className="empty-state">
                    <BrandMark size="xl" />
                    <p className="empty-title">{imageMode ? t.chat.placeholderImage : t.chat.emptyTitle}</p>
                    {!videoAsk && !imageMode && !editingImage && !composerBusy && !attach.items.length && (
                      <div className="start-actions">
                        <button type="button" className="btn btn-secondary btn-sm" onClick={() => void attach.pick()}>
                          <IconPaperclip size={16} />{t.attachments.attach}
                        </button>
                        <button type="button" className="btn btn-secondary btn-sm" onClick={() => {
                          toggleImageMode();
                          composerRef.current?.focus();
                        }}>
                          <IconImage size={16} />{t.composerAdd.createImage}
                        </button>
                      </div>
                    )}
                  </div>
                )}
                <ApprovalCards
                  cards={placed.after.get(0)}
                  onRespond={respondApproval}
                  onAllowInChat={allowApprovalInChat}
                  onAnswer={answerServerQuestion}
                />
                {messages.length > 0 && chatCardsFor(0)}
                {messages.map((m, index) => (
                  <Fragment key={m.id}>
                    <ErrorBoundary
                      resetKey={m.id}
                      fallback={
                        <p className="inline-error" role="alert">
                          {t.preview.messageCrashed}
                        </p>
                      }
                    >
                      {renderMessage(m)}
                    </ErrorBoundary>
                    <ApprovalCards
                      cards={placed.after.get(index + 1)}
                      onRespond={respondApproval}
                      onAllowInChat={allowApprovalInChat}
                      onAnswer={answerServerQuestion}
                    />
                    {index + 1 < messages.length && chatCardsFor(index + 1)}
                  </Fragment>
                ))}
                {suggestion && (
                  <ChatOffer name={suggestion.title} description={suggestion.description}
                    hint={reviewHintFor(t.skills, suggestion)}
                    onInstall={() => openSkill(suggestion)} onDismiss={dismiss} />
                )}
                <ApprovalCards
                  cards={placed.tail}
                  onRespond={respondApproval}
                  onAllowInChat={allowApprovalInChat}
                  onAnswer={answerServerQuestion}
                />
                {chatCardsFor(messages.length)}
                {messageEdit.orphan && <EditBox draft={messageEdit.orphan} edit={messageEdit} />}
                {streamingActive && visibleDraft !== undefined && (
                  <article className="msg msg-assistant streaming" aria-live="polite">
                    {turnActivity?.attachmentLookup && !readingAttachment && (
                      <div className="artifact-chips">
                        <span className="artifact-chip"><IconFile size={13} />{t.chat.attachmentLookup}</span>
                      </div>
                    )}
                    {visibleDraft.length > 0 && <Markdown text={visibleDraft} onOpenLink={openWebPreview} />}
                    {activeActivity || visibleDraft.length === 0 ? (
                      <TurnIndicator
                        startedAt={activeTurnStart}
                        icon={
                          activeActivity === "searching" || activeActivity === "browsing" ? (
                            <IconGlobe size={15} />
                          ) : readingAttachment ? (
                            <IconFile size={15} />
                          ) : activeActivity && activeActivity !== "generating_image" ? (
                            <IconFolder size={15} />
                          ) : undefined
                        }
                        label={
                          activeActivity === "searching"
                            ? t.chat.searching
                            : activeActivity === "browsing"
                              ? browsingHost
                                ? t.chat.browsingOn(browsingHost)
                                : t.chat.browsing
                              : activeActivity === "generating_image"
                                ? t.chat.generatingImage
                                : readingAttachment
                                  ? t.chat.readingAttachment
                                  : activeActivity
                                    ? t.chat.working
                                    : t.chat.thinking
                        }
                      />
                    ) : (
                      <>
                        <span className="caret" aria-hidden="true" />
                        {/* Round 17 (S2): the clock stays while text streams. */}
                        <TurnIndicator startedAt={activeTurnStart} label={t.chat.writing} dots={false} />
                      </>
                    )}
                  </article>
                )}
                <SubagentActivity runs={subagents.runs} messages={messages} onStop={subagents.stop} />
                {imageGeneratingActive && (
                  <article className="msg msg-assistant">
                    <TurnIndicator startedAt={imageStarts.get(activeConvId)}
                      label={editingIds.has(activeConvId) ? t.chat.editingImage
                        : retryingImages.has(activeConvId) ? t.chat.retryImage : t.chat.generatingImage} />
                  </article>
                )}
                {ttsHint && (
                  <p className="inline-error" role="status">
                    {errorText(ttsHint)}
                  </p>
                )}
                {imageFailure && (
                  <div className="inline-error image-failure" role="alert">
                    <span>{imageErrorLabel(t, imageFailure.kind)}</span>
                    <button className="btn btn-ghost btn-sm" type="button" onClick={openFeedback}>
                      {t.feedback.reportProblem}
                    </button>
                    <button className="icon-btn" type="button" aria-label={t.attachments.dismissProblem}
                      onClick={() => { if (activeConvId !== null) clearImageFailure(activeConvId); }}>
                      <IconX size={15} />
                    </button>
                  </div>
                )}
                {inlineError && (
                  <p className="inline-error" role="alert">
                    {errorText(inlineError)}
                  </p>
                )}
              </div>
            </div>

            <BrowserBar
              view={browser.view}
              activeConversationId={activeConvId}
              downloadBlocked={browser.downloadBlocked}
              onDismissDownload={browser.dismissDownload}
              onStopAssistant={(id) => void stopConversation(id)}
            />
            <footer className="composer">
              {showLatest && (
                <button type="button" className="btn btn-sm jump-latest" onClick={jumpToLatest}>
                  <IconArrowUp size={14} />{t.chat.jumpToLatest}
                </button>
              )}
              {activeSkill && (
                <div className="skill-pill-row">
                  <span className="skill-pill" role="status">
                    <IconBolt size={13} />
                    <span className="skill-pill-text">{t.skills.using(activeSkill.title)}</span>
                    <button
                      type="button"
                      className="skill-pill-x"
                      aria-label={t.skills.turnOff(activeSkill.title)}
                      title={t.skills.turnOff(activeSkill.title)}
                      onClick={deactivateSkill}
                    >
                      <IconX size={13} />
                    </button>
                  </span>
                </div>
              )}
              <QueuedMessages
                items={activeQueue?.items ?? []}
                held={activeQueue?.held ?? false}
                canSendNow={!sessionExpired}
                onEdit={editQueued}
                onRemove={removeQueuedMessage}
                onSendNow={sendQueuedNow}
              />
              {pickerVisible && (
                <div className="skill-picker-anchor">
                  <SkillPicker
                    items={pickerItems}
                    hasSkills={pickerSkills.length > 0}
                    activeIndex={pickerActive}
                    onPick={activateSkill}
                    onCreate={() => createPlugin()}
                    createLabel={plugins.create}
                  />
                </div>
              )}
              {editingImage && (
                <ImageEditPanel onImageSaved={onImageSaved} edit={imageEdit} onOpenSettings={openFolderSettings} trayShown={trayKeptWhileEditing} />
              )}
              <div
                className={`composer-box${imageMode || editingImage ? " image-mode" : ""}${attach.dragging ? " drop-target" : ""}`}
              >
                {attach.dragging && (
                  <p className="drop-hint" role="status">
                    {editingImage ? t.imageEdit.dropHint : t.attachments.dropHint}
                  </p>
                )}
                {editingImage && (
                  <div className="edit-chip" role="status">
                    <IconPencil size={13} />
                    <span className="edit-chip-text">
                      {imageEdit.base ? t.imageEdit.chip(imageEdit.base.label) : t.imageEdit.panelLabel}
                    </span>
                    {imageEdit.images.length > 1 && (
                      <span className="edit-chip-refs" title={t.imageEdit.chipRefs(imageEdit.images.length - 1)}>
                        {imageEdit.images.slice(1).map((image) => (
                          <img key={image.path} src={convertFileSrc(image.path)} alt="" />
                        ))}
                        <span className="visually-hidden">{t.imageEdit.chipRefs(imageEdit.images.length - 1)}</span>
                      </span>
                    )}
                    <button
                      type="button"
                      className="icon-btn"
                      aria-label={t.imageEdit.stopEditing}
                      title={t.imageEdit.stopEditing}
                      onClick={imageEdit.exit}
                      disabled={imageEdit.running}
                    >
                      <IconX size={12} />
                    </button>
                  </div>
                )}
                {videoAsk && (
                  <div className="video-ask-chip" role="status">
                    <IconFilm size={13} />
                    <span>{t.video.contextChip(videoAsk.title ?? "")}</span>
                    <button
                      type="button"
                      className="icon-btn"
                      aria-label={t.video.contextRemove}
                      title={t.video.contextRemove}
                      onClick={() => {
                        if (!imageEdit.editing && !imageModes.has(previewKey)) setPlainComposer(videoText);
                        clearVideoDraft();
                      }}
                    >
                      <IconX size={12} />
                    </button>
                  </div>
                )}
                {trayKeptWhileEditing && (
                  <p className="composer-hint edit-tray-note" role="note">
                    {t.imageEdit.trayNote}
                  </p>
                )}
                <AttachmentTray
                  items={editingImage && !trayKeptWhileEditing ? [] : attach.items}
                  onRemove={attach.remove}
                  onFocusComposer={() => composerRef.current?.focus()}
                  disabled={imageGeneratingActive}
                />
                <div className="composer-bar">
                  <textarea
                    ref={composerRef}
                    className="composer-input"
                    value={composer}
                    onChange={(e) => {
                      const value = e.currentTarget.value;
                      if (!videoAsk && imageFailure && activeConvId !== null) clearImageFailure(activeConvId);
                      setComposer(value);
                      setPickerIndex(0);
                      if (!value.startsWith("/")) setSlashDismissed(false);
                    }}
                    onPaste={attach.paste}
                    onKeyDown={(e) => {
                      if (pickerKey(e)) return;
                      if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                        e.preventDefault();
                        submit();
                      }
                    }}
                    placeholder={
                      sttBusy
                        ? t.chat.placeholderTranscribing
                        : editingImage
                          ? t.imageEdit.placeholder
                          : imageMode
                            ? t.chat.placeholderImage
                            : t.chat.placeholder
                    }
                    aria-label={
                      editingImage
                        ? t.imageEdit.instructionLabel
                        : imageMode
                          ? t.chat.imagePromptLabel
                          : t.chat.messageLabel
                    }
                    maxLength={editingImage ? MAX_EDIT_INSTRUCTION - imageEdit.reserved : undefined}
                    rows={1}
                    disabled={imageGeneratingActive}
                  />
                  {projectId && addMenu}
                  <div className="composer-tools">
                    {imageGeneratingActive ? (
                      <button type="button" className="btn btn-ghost btn-sm" onClick={() => void cancelImage()}>
                        <IconStop size={14} />
                        {t.chat.cancel}
                      </button>
                    ) : streamingActive ? (
                      <>
                        <button type="button" className="btn btn-ghost btn-sm" onClick={() => void stopGenerating()}>
                          <IconStop size={14} />
                          {t.chat.stop}
                        </button>
                        <button
                          type="button"
                          className="send-btn"
                          onClick={submit}
                          disabled={
                            imageMode ||
                            editingImage ||
                            (composer.trim().length === 0 && attach.items.length === 0) ||
                            attach.reading
                          }
                          aria-label={t.chat.queueSend}
                          title={t.chat.queueSend}
                        >
                          <IconArrowUp size={18} />
                        </button>
                      </>
                    ) : (
                      <button
                        type="button"
                        className="send-btn"
                        onClick={submit}
                        disabled={
                          editingImage
                            ? !imageEdit.canSubmit(composer)
                            : imageMode
                              ? composer.trim().length === 0
                              : (composer.trim().length === 0 && attach.items.length === 0) || attach.reading
                        }
                        aria-label={editingImage ? t.imageEdit.apply : imageMode ? t.chat.createImage : t.chat.send}
                        title={editingImage ? t.imageEdit.apply : imageMode ? t.chat.createImage : t.chat.send}
                      >
                        <IconArrowUp size={18} />
                      </button>
                    )}
                  </div>
                </div>
              </div>
              <div className="composer-under">
                <div className="composer-under-start">
                  {!projectId && addMenu}
                  <FolderPicker
                    workspace={workspace}
                    selected={selectedFolders}
                    onChange={changeSelection}
                    onAskComputerWide={() => setAskComputerWide(true)}
                    onOpenSettings={() => openSettings("folders")}
                    locked={streamingActive}
                  />
                  <LevelChip permission={permission} />
                </div>
                <div className="composer-under-end">
                  {!imageMode && !editingImage && (
                    <IntelligencePicker models={models} value={model} onChange={setModel} />
                  )}
                  {imageMode && (
                    <label className="size-picker">
                      <span className="visually-hidden">{t.chat.imageSizeLabel}</span>
                      <select
                        value={imageSize}
                        onChange={(e) => setImageSize(e.currentTarget.value)}
                        aria-label={t.chat.imageSizeLabel}
                      >
                        {IMAGE_SIZES.map((size) => (
                          <option key={size} value={size}>
                            {t.imageSizes[size] ?? size}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                  {VOICE_UI && !projectId && (
                    <button
                      type="button"
                      className={`icon-btn${recording ? " recording" : ""}`}
                      aria-label={recording ? t.chat.stopDictation : t.chat.dictate}
                      title={recording ? t.chat.stopDictation : t.chat.dictate}
                      onClick={() => void toggleRecording()}
                      disabled={sttBusy || (composerBusy && !recording)}
                    >
                      {recording ? <IconStop size={18} /> : <IconMic size={18} />}
                    </button>
                  )}
                </div>
              </div>
              {attach.problem && (
                <p className="composer-hint attach-problem" role="alert">
                  {attachProblemText(t, attach.problem)}
                  <button
                    type="button"
                    className="attach-problem-x"
                    aria-label={t.attachments.dismissProblem}
                    title={t.attachments.dismissProblem}
                    onClick={attach.dismissProblem}
                  >
                    <IconX size={12} />
                  </button>
                </p>
              )}
              {(sttHint || workspaceError) && (
                <p className="composer-hint" role="status">
                  {sttHint || workspaceError}
                </p>
              )}
            </footer>
          </section>

          {/* Always mounted, so a failure while the pane renders OR while it
              unmounts (switching conversations) is caught here instead of
              blanking the whole window (round 4 post-PDF freeze). */}
          <ErrorBoundary
            resetKey={`${previewKey}|${preview?.open ? targetKey(preview.target) : "closed"}`}
            fallback={
              preview?.open ? (
                <aside className="preview-pane" aria-label={t.preview.title}>
                  <header className="preview-header">
                    <span className="preview-title">{t.preview.title}</span>
                    <button
                      type="button"
                      className="icon-btn"
                      aria-label={t.preview.close}
                      title={t.preview.close}
                      onClick={closePreview}
                    >
                      <IconX size={16} />
                    </button>
                  </header>
                  <p className="preview-note" role="alert">
                    {t.preview.crashed}
                  </p>
                </aside>
              ) : null
            }
          >
            {preview?.open && overview.active_profile && (
              <Suspense fallback={<aside className="preview-pane" aria-busy="true" />}>
                <PreviewPane
                  editingImagePath={editingImage ? imageEdit.base?.path : undefined}
                  onImageSaved={onImageSaved}
                  key={previewKey}
                  target={preview.target}
                  profileId={overview.active_profile}
                  onClose={closePreview}
                  onOpenLink={openWebPreview}
                  onEditImage={videoAsk ? undefined : editFromPreview}
                  onRemove={removeFromPreview}
                  onShare={artifactsOn ? openShare : undefined}
                  onOpenVideo={openVideos}
                  onSignIn={onSignOut}
                  onFixLayout={sendAssistantAboutVideo}
                />
              </Suspense>
            )}
            {appsShown && <McpAppPanel apps={mcpApps} />}
          </ErrorBoundary>
          {(preview?.open || appsShown) && <PreviewDivider width={previewWidth} />}
        </div>
        </ErrorBoundary>
      )}
      </ErrorBoundary>

      {askComputerWide && (
        <ComputerWideDialog onCancel={() => setAskComputerWide(false)} onContinue={() => void confirmComputerWide()} />
      )}
      {/* Stays open if the server turns the feature off mid-share (404), so
          the dialog can say so; the share buttons are gone by then. */}
      {sharingSource && overview.active_profile && (
        <ShareArtifactDialog
          key={`${sharingSource.kind}:${sharingSource.path}`}
          profileId={overview.active_profile}
          source={sharingSource}
          availability={artifactsAccess.availability === "paywall" ? "paywall" : "on"}
          selfEmail={overview.active_user?.email ?? artifactsAccess.email ?? null}
          onClose={closeShare}
          onManage={() => {
            setSharingSource(null);
            openSettings("links");
          }}
          onNotice={artifactsNotice}
          onSignIn={onSignOut}
          onDisabled={() => setArtifactsAccess(prev => ({ ...prev, availability: "off", admin: false }))}
        />
      )}
      {notifyFrom && (
        <NotifyHost
          profile={notifyFrom}
          userKey={overview.active_user?.realm ?? notifyFrom}
          onOpenView={openNotifyView}
          onShowAll={() => setNotifyHistoryOpen(true)}
        />
      )}
      {notifyFrom && notifyHistoryOpen && (
        <NotifyHistory
          profile={notifyFrom}
          onClose={closeNotifyHistory}
          onUnavailable={notifyHistoryUnavailable}
          onOpenView={openNotifyView}
        />
      )}
      {feedbackOpen && (
        <FeedbackModal
          draft={feedbackDraftRef.current}
          onDraftChange={keepFeedbackDraft}
          page={pageFor(view, view === "settings" ? settingsSection : null)}
          onClose={closeFeedback}
          onSent={onFeedbackSent}
        />
      )}
      <Toast notice={notice} onDismiss={dismissNotice} />
    </main>
    </ProjectProvider>
  );
}

// ---------------------------------------------------------------------------
// App state machine
// ---------------------------------------------------------------------------

/// Updates before sign-in: the banner over the loading, sign-in and error
/// screens (fixed at the top, above the centered card). The chat shell shows
/// the same state in its own place.
function PreloginUpdateBanner({ updates }: { updates: AppUpdates }) {
  return (
    <div className="update-banner-host">
      <UpdateBanner
        update={updates.available}
        checkSeq={updates.checkSeq}
        install={updates.startInstall}
        externalBusy={updates.installing}
        dismissedSeq={updates.dismissedSeq}
        onDismiss={updates.dismiss}
      />
    </div>
  );
}

function App() {
  const { t, firstRun } = useI18n();
  useConnectorLanguage();
  // Updates never depend on a session: the schedule starts with the window,
  // before the sign-in state resolves (an expired session still learns about
  // a new version on the sign-in screen).
  const updates = useAppUpdates();
  const [screen, setScreen] = useState<Screen>("loading");
  const [overview, setOverview] = useState<ProfileOverview | null>(null);
  const [pickerError, setPickerError] = useState(false);
  const [busy, setBusy] = useState(false);

  // Device-flow login state.
  const [authProfileId, setAuthProfileId] = useState<string | null>(null);
  const [authPhase, setAuthPhase] = useState<AuthPhase>("waiting");
  const [userCode, setUserCode] = useState("");
  const [errorKind, setErrorKind] = useState("");
  const authProfileRef = useRef<string | null>(null);
  useEffect(() => {
    authProfileRef.current = authProfileId;
  }, [authProfileId]);

  const refreshOverview = useCallback(async (): Promise<ProfileOverview> => invoke<ProfileOverview>("profiles_load"), []);

  const boot = useCallback(async (): Promise<void> => {
    setScreen("loading");
    try {
      const next = await refreshOverview();
      setOverview(next);
      const active = next.profiles.find((p) => p.id === next.active_profile);
      const signedIn = Boolean(active && active.has_key);
      // No session (signed out, or found gone): the next sign-in owns a
      // new notify cycle.
      if (!signedIn) clearNotifyCycle();
      setScreen(signedIn ? "chat" : "picker");
    } catch {
      setScreen("error");
    }
  }, [refreshOverview]);

  useEffect(() => {
    void boot();
  }, [boot]);

  // Rust -> frontend sign-in events. Registered once; cleanup on unmount.
  useEffect(() => {
    const unlistens: Promise<UnlistenFn>[] = [
      listen<DeviceStarted>("device://started", (event) => {
        setUserCode(event.payload.user_code);
      }),
      listen<DeviceApproved>("device://approved", (event) => {
        // Ignore stale approvals from an earlier, cancelled flow.
        if (authProfileRef.current !== event.payload.profile_id) return;
        refreshOverview()
          .then((next) => {
            setOverview(next);
            setAuthProfileId(null);
            setScreen("chat");
          })
          .catch(() => setScreen("error"));
      }),
      listen("device://denied", () => setAuthPhase("denied")),
      listen("device://expired", () => setAuthPhase("expired")),
      listen<DeviceError>("device://error", (event) => {
        setErrorKind(event.payload.kind);
        setAuthPhase("error");
      }),
    ];
    return () => {
      unlistens.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, [refreshOverview]);

  const startLogin = useCallback(async (profileId: string): Promise<void> => {
    setBusy(true);
    setPickerError(false);
    // Track the flow from before the request so no early event is missed.
    setAuthProfileId(profileId);
    setAuthPhase("waiting");
    setUserCode("");
    setErrorKind("");
    try {
      await invoke("device_login_start", { profileId });
      setScreen("authorizing");
    } catch {
      setAuthProfileId(null);
      setPickerError(true);
    } finally {
      setBusy(false);
    }
  }, []);

  const cancelLogin = useCallback(async (): Promise<void> => {
    try {
      await invoke("device_login_cancel");
    } catch {
      // The loop may already have finished; nothing to undo.
    }
    setAuthProfileId(null);
    setScreen("picker");
  }, []);

  const signOut = useCallback(async (): Promise<void> => {
    const profileId = overview?.active_profile;
    if (!profileId) return;
    setBusy(true);
    try {
      await invoke("device_logout", { profileId });
      // The sign-in ended: the next one runs its notify cycle again.
      clearNotifyCycle();
      const next = await refreshOverview();
      setOverview(next);
      setScreen("picker");
    } catch {
      setScreen("error");
    } finally {
      setBusy(false);
    }
  }, [overview, refreshOverview]);

  // Every screen before the chat shows the update banner on top of it (the
  // banner keeps its place, and its state, across these screens).
  const withUpdates = (node: ReactNode): ReactNode => (
    <>
      <PreloginUpdateBanner updates={updates} />
      {node}
    </>
  );

  // S19: the language comes first, before any tenant choice.
  if (firstRun) {
    return withUpdates(<LanguageScreen />);
  }

  if (screen === "loading") {
    return withUpdates(
      <CenterScreen>
        <BrandHero />
        <p className="status-line" role="status">
          <span className="pulse-dot" aria-hidden="true" />
          {t.app.loading}
        </p>
      </CenterScreen>
    );
  }

  if (screen === "error") {
    return withUpdates(
      <CenterScreen>
        <BrandHero />
        <h1>{t.app.errorTitle}</h1>
        <p className="lede">{t.app.errorBody}</p>
        <div className="actions">
          <button type="button" className="btn btn-primary" onClick={() => void boot()}>
            {t.app.tryAgain}
          </button>
        </div>
      </CenterScreen>
    );
  }

  if (screen === "authorizing" && authProfileId) {
    const profile = overview?.profiles.find((p) => p.id === authProfileId);
    return withUpdates(
      <Authorizing
        profileName={profileTitle(t, authProfileId, profile?.name ?? authProfileId)}
        userCode={userCode}
        phase={authPhase}
        errorKind={errorKind}
        onTryAgain={() => void startLogin(authProfileId)}
        onPickAnother={() => void cancelLogin()}
        onCancel={() => void cancelLogin()}
      />
    );
  }

  if (screen === "picker" && overview) {
    return withUpdates(
      <ProfilePicker
        overview={overview}
        busy={busy}
        error={pickerError ? t.login.startError : ""}
        onPick={(id) => void startLogin(id)}
      />
    );
  }

  if (screen !== "chat" || !overview) {
    return null; // unreachable with a consistent state machine
  }

  // Keyed by the realm: another account never inherits this shell's state
  // (conversation ids restart at 1 in every realm).
  return (
    <ChatShell
      key={overview.active_user?.realm ?? overview.active_profile ?? ""}
      overview={overview}
      busy={busy}
      onSignOut={() => void signOut()}
      updates={updates}
    />
  );
}

export default App;
