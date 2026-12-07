// Settings: working folders (with per-grant approval mode), commands, the
// browser (where it browses, the Chrome extension, its permission), memory,
// language, voice (hidden this round) and about/sign-out.
// Plain language only; the target user is not technical.

import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BrandMark } from "./brand";
import type { SettingsPane, SettingsSection } from "./components/UserMenu";
import { UpdateAction } from "./components/UpdateAction";
import { VOICES, folderName, grantErrorLabel, profileTitle } from "./copy";
import {
  DEFAULT_GRANT_MODE,
  EXTENSION_STATUS_POLL_MS,
  NEW_FOLDER_MODE,
  getExtensionStatus,
  isDeclined,
  normalizeBrowserBackend,
  normalizeGrantMode,
  setBrowserBackend,
  setBrowserMode,
  type BrowserBackend,
  type ExtensionStatus,
  type GrantMode,
} from "./core";
import { ModeSwitch } from "./components/ModeSwitch";
import { VOICE_UI } from "./flags";
import { LOCALES, useI18n, type Strings } from "./i18n";
import { REPORT_ISSUE_URL, REPOSITORY_URL } from "./communityLinks";
import { useExtensionStoreUrl } from "./browserExtension/useExtensionStoreUrl";
import {
  IconArrowLeft,
  IconCheck,
  IconComputer,
  IconExternal,
  IconFolder,
  IconIssue,
  IconPlus,
  IconStar,
  IconWarning,
} from "./icons";
import { openExternal } from "./Markdown";
import type { AppInfo, MemoryMode, MemorySettingsView, ProfileView, ToolsSettingsView } from "./types";
import { foldersStillAsking, type Workspace } from "./workspace";

export function Settings({
  profile,
  workspace,
  voice,
  onVoiceChange,
  onAskComputerWide,
  onBack,
  onSignOut,
  signingOut,
  focusSection = null,
  update = null,
}: {
  profile: ProfileView | undefined;
  workspace: Workspace;
  voice: string;
  onVoiceChange: (voice: string) => void;
  onAskComputerWide: () => void;
  onBack: () => void;
  onSignOut: () => void;
  signingOut: boolean;
  focusSection?: SettingsSection;
  /// Round 14 (C6): the newer version, when the update check found one. The
  /// same busy state as the banner and the account menu (one install at a
  /// time), so the Account section offers the update without leaving chat.
  update?: { version: string; onUpdate: () => Promise<void>; busy: boolean } | null;
}) {
  const { t, locale, setLocale } = useI18n();
  // S15: run_command is on by default; the core still asks per action.
  const [runCommand, setRunCommand] = useState(true);
  const [runCommandBusy, setRunCommandBusy] = useState(false);
  // In-app browser permission mode: ask by default; allow asks natively.
  const [browserMode, setBrowserModeState] = useState<GrantMode>("ask");
  const [browserSession, setBrowserSession] = useState(false);
  const [browserBusy, setBrowserBusy] = useState(false);
  // F5: where the assistant browses, and the Chrome extension's state while
  // the user's Chrome is chosen and the Browser section is open.
  const [browserBackend, setBrowserBackendState] = useState<BrowserBackend>("in_app");
  const [backendBusy, setBackendBusy] = useState(false);
  const [extension, setExtension] = useState<ExtensionStatus | null>(null);
  // The last extension_status read failed; the poll keeps trying.
  const [extensionCheckFailed, setExtensionCheckFailed] = useState(false);
  // A switch failed for a reason other than the user declining.
  const [backendFailed, setBackendFailed] = useState(false);
  const [memoryMode, setMemoryMode] = useState<MemoryMode>("remote");
  const [memoryBusy, setMemoryBusy] = useState(false);
  const [newFolderMode, setNewFolderMode] = useState<GrantMode>(NEW_FOLDER_MODE);
  const [version, setVersion] = useState("");
  const foldersRef = useRef<HTMLElement | null>(null);
  const browserRef = useRef<HTMLElement | null>(null);
  const memoryRef = useRef<HTMLElement | null>(null);
  const languageRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    void workspace.refresh();
    invoke<ToolsSettingsView>("tools_settings_get")
      .then((s) => {
        setRunCommand(s.tools_allow_run_command);
        setBrowserModeState(normalizeGrantMode(s.browser_mode));
        setBrowserSession(s.browser_session_allow === true);
        setBrowserBackendState(normalizeBrowserBackend(s.browser_backend));
      })
      .catch(() => {});
    invoke<MemorySettingsView>("memory_settings_get")
      .then((s) => setMemoryMode(s.mode))
      .catch(() => {});
    invoke<AppInfo>("app_info")
      .then((info) => setVersion(info.version))
      .catch(() => {});
    // Load once per visit (the workspace object changes identity per render).
  }, []);

  // Entry from the user menu: bring the requested section into view.
  useEffect(() => {
    const refs: Partial<Record<SettingsPane, RefObject<HTMLElement | null>>> = {
      folders: foldersRef,
      browser: browserRef,
      memory: memoryRef,
      language: languageRef,
    };
    const target = focusSection ? (refs[focusSection]?.current ?? null) : null;
    target?.scrollIntoView?.({ block: "start" });
  }, [focusSection]);

  // The core sends no event when the extension connects: while the user's
  // Chrome is chosen and this section is the open one, ask every few
  // seconds, so a fresh install shows up on its own (onboarding, F5).
  const pollExtension = browserBackend === "extension" && focusSection === "browser";
  useEffect(() => {
    if (!pollExtension) return;
    let alive = true;
    const read = () => {
      getExtensionStatus()
        .then((status) => {
          if (!alive) return;
          setExtension(status);
          setExtensionCheckFailed(false);
        })
        .catch(() => {
          if (alive) setExtensionCheckFailed(true);
        });
    };
    read();
    const timer = window.setInterval(read, EXTENSION_STATUS_POLL_MS);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [pollExtension]);

  // Round 14 (C2): Escape returns to the chat from the Settings surface in
  // App.tsx, so every section (Skills included) behaves the same and an inner
  // surface can consume the key first (B1/B2).

  const toggleRunCommand = async (enabled: boolean): Promise<void> => {
    setRunCommandBusy(true);
    const previous = runCommand;
    try {
      await invoke("tools_set_run_command_enabled", { enabled });
      setRunCommand(enabled);
    } catch {
      setRunCommand(previous);
    } finally {
      setRunCommandBusy(false);
    }
  };

  // The core confirms `allow` natively; a cancel keeps the shown mode.
  // Choosing `ask` also ends a session allow.
  const chooseBrowserMode = async (mode: GrantMode): Promise<void> => {
    setBrowserBusy(true);
    try {
      const stored = await setBrowserMode(mode);
      setBrowserModeState(stored);
      if (stored === "ask") setBrowserSession(false);
    } catch {
      // Declined or failed: nothing changed.
    } finally {
      setBrowserBusy(false);
    }
  };

  // The core confirms the switch to the user's Chrome natively; a cancel
  // keeps the shown choice. Back to the built-in browser needs no confirm.
  const chooseBrowserBackend = async (backend: BrowserBackend): Promise<void> => {
    if (backend === browserBackend) return;
    setBackendBusy(true);
    try {
      const stored = await setBrowserBackend(backend);
      setExtension(null);
      setExtensionCheckFailed(false);
      setBrowserBackendState(stored);
      setBackendFailed(false);
    } catch (err) {
      // Nothing changed. Declining the native confirmation is the user's
      // choice, so it says nothing; any other failure is told inline.
      if (!isDeclined(err)) setBackendFailed(true);
    } finally {
      setBackendBusy(false);
    }
  };

  const chooseMemory = async (mode: MemoryMode): Promise<void> => {
    if (!profile || mode === memoryMode) return;
    setMemoryBusy(true);
    const previous = memoryMode;
    setMemoryMode(mode);
    try {
      // The core migrates once, silently; nothing to configure.
      const view = await invoke<MemorySettingsView>("memory_set_mode", {
        profileId: profile.id,
        mode,
      });
      setMemoryMode(view.mode);
    } catch {
      setMemoryMode(previous);
    } finally {
      setMemoryBusy(false);
    }
  };

  const f = t.settings.folders;
  const b = t.settings.browser;
  // A failed check hides the last known state: it may be stale.
  const shownExtension = extensionCheckFailed ? null : extension;
  const storeUrl = useExtensionStoreUrl();
  const storeLabel = shownExtension && storeUrl ? storeLinkLabel(b, shownExtension) : null;
  const extensionStatusKind = extensionCheckFailed ? "failed" : (extension?.state ?? "checking");
  const errorText = grantErrorLabel(t, workspace.error);
  const wideId = workspace.computerWide?.id ?? null;
  const wideMode = wideId ? (workspace.modes[wideId] ?? DEFAULT_GRANT_MODE) : DEFAULT_GRANT_MODE;
  const stillAsking = foldersStillAsking(workspace);

  return (
    // Round 14 review (F4): every section carries an h1 and CSS shows one at a
    // time, so the surface names itself for region navigation.
    <section className="settings" aria-label={t.settings.title}>
      <header className="settings-header">
        <button type="button" className="btn btn-ghost btn-sm" onClick={onBack}>
          <IconArrowLeft size={16} />
          {t.settings.back}
        </button>
      </header>

      <div className="settings-body">
        {/* ---- Working folders ------------------------------------------ */}
        <section className="settings-section" aria-labelledby="ws-title" ref={foldersRef}>
          <h1 id="ws-title">{f.title}</h1>
          <p className="section-lede">{f.lede}</p>

          {stillAsking.length > 0 && (
            <div className="grant-still-asking" role="status">
              <IconWarning size={16} />
              <div>
                <p>{f.stillAsking(stillAsking.length)}</p>
                <ul>
                  {stillAsking.map((grant) => (
                    <li key={grant.id}>
                      <strong>{folderName(grant.canonical_path)}</strong>{" "}
                      <code className="grant-path">{grant.canonical_path}</code>
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          )}

          <ul className="grant-list">
            {workspace.computerWide && (
              <li className="grant-card grant-card-wide">
                <span className="grant-icon">
                  <IconComputer />
                </span>
                <div className="grant-text">
                  <strong>{f.wideTitle}</strong>
                  <span>{wideMode === "allow" ? f.wideBodyAllow : f.wideBodyAsk}</span>
                  <ModeSwitch
                    label={f.wideModeLabel}
                    value={wideMode}
                    disabled={workspace.busy}
                    onChange={(next) => {
                      if (wideId) void workspace.setMode(wideId, next);
                    }}
                  />
                  {wideMode === "allow" && <span className="grant-mode-hint">{f.modeAllowHint}</span>}
                </div>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => void workspace.disableComputerWide()}
                  disabled={workspace.busy}
                >
                  {f.disable}
                </button>
              </li>
            )}
            {workspace.folders.map((grant) => {
              const name = folderName(grant.canonical_path);
              const mode = workspace.modes[grant.id] ?? DEFAULT_GRANT_MODE;
              return (
                <li key={grant.id} className="grant-card">
                  <span className="grant-icon">
                    <IconFolder />
                  </span>
                  <div className="grant-text">
                    <strong>{name}</strong>
                    <span>{f.folderBody(name)}</span>
                    <code className="grant-path" title={grant.canonical_path}>
                      {grant.canonical_path}
                    </code>
                    <ModeSwitch
                      label={f.modeLabel(name)}
                      value={mode}
                      disabled={workspace.busy}
                      onChange={(next) => void workspace.setMode(grant.id, next)}
                    />
                    {mode === "allow" && <span className="grant-mode-hint">{f.modeAllowHint}</span>}
                  </div>
                  <div className="grant-actions">
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => void workspace.repickFolder(grant.id)}
                      disabled={workspace.busy}
                      aria-label={f.repickLabel(name)}
                    >
                      {f.repick}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => void workspace.removeGrant(grant.id)}
                      disabled={workspace.busy}
                      aria-label={f.removeLabel(name)}
                    >
                      {f.remove}
                    </button>
                  </div>
                </li>
              );
            })}
            {workspace.folders.length === 0 && !workspace.computerWide && (
              <li className="grant-empty">{f.empty}</li>
            )}
          </ul>

          <div className="row-actions">
            <ModeSwitch
              label={f.newFolderMode}
              showLabel
              value={newFolderMode}
              disabled={workspace.busy || !profile}
              onChange={setNewFolderMode}
            />
            <button
              type="button"
              className="btn btn-secondary"
              onClick={() => void workspace.addFolder(newFolderMode)}
              disabled={workspace.busy || !profile}
            >
              <IconPlus size={16} />
              {f.add}
            </button>
            {!workspace.computerWide && (
              <button
                type="button"
                className="btn btn-ghost btn-warn"
                onClick={onAskComputerWide}
                disabled={workspace.busy || !profile}
              >
                <IconWarning size={16} />
                {f.giveWide}
              </button>
            )}
          </div>
          {errorText && (
            <p className="inline-error" role="alert">
              {errorText}
            </p>
          )}

          <div className="danger-option">
            <label className="switch-row">
              <span className="switch">
                <input
                  type="checkbox"
                  role="switch"
                  checked={runCommand}
                  onChange={(e) => void toggleRunCommand(e.currentTarget.checked)}
                  disabled={runCommandBusy}
                />
                <span className="switch-track" aria-hidden="true" />
              </span>
              <span className="switch-label">
                <strong>{t.settings.commands.title}</strong>
              </span>
            </label>
            <p className="danger-note">
              <IconWarning size={16} />
              <span>{t.settings.commands.body}</span>
            </p>
          </div>
        </section>

        {/* ---- Browser (F5) --------------------------------------------- */}
        <section className="settings-section" aria-labelledby="browser-title" ref={browserRef}>
          <h1 id="browser-title">{b.title}</h1>
          <p className="section-lede">{b.lede}</p>
          <h2 id="browser-where" className="settings-subtitle">
            {b.where}
          </h2>
          <div className="choice-list" role="radiogroup" aria-labelledby="browser-where">
            <ChoiceCard
              selected={browserBackend === "in_app"}
              disabled={backendBusy}
              onSelect={() => void chooseBrowserBackend("in_app")}
              title={b.inAppTitle}
              description={b.inAppBody}
            />
            <ChoiceCard
              selected={browserBackend === "extension"}
              disabled={backendBusy}
              onSelect={() => void chooseBrowserBackend("extension")}
              title={b.extensionTitle}
              description={b.extensionBody}
            />
          </div>
          {backendFailed && (
            <p className="inline-error" role="alert">
              {t.browser.failed}
            </p>
          )}

          {browserBackend === "extension" && (
            <div className="extension-panel">
              {/* Always mounted while Chrome is chosen, so the first state is announced. */}
              <p className={`extension-status extension-status-${extensionStatusKind}`} role="status">
                <span className="extension-status-dot" aria-hidden="true" />
                <span>
                  {extensionCheckFailed
                    ? b.status.checkFailed
                    : extension
                      ? extensionStatusText(b, extension)
                      : b.status.checking}
                </span>
              </p>
              {storeLabel && (
                <div className="extension-store">
                  <CommunityLink href={storeUrl ?? ""} icon={<IconExternal />} label={storeLabel} />
                </div>
              )}
              <h2 id="browser-steps" className="settings-subtitle">
                {b.stepsTitle}
              </h2>
              <ol className="extension-steps" aria-labelledby="browser-steps">
                <li>{b.steps.install}</li>
                <li>{b.steps.connect}</li>
                <li>{b.steps.debugBar}</li>
                <li>{b.steps.busy}</li>
              </ol>
            </div>
          )}

          <div className="browser-mode">
            <ModeSwitch
              label={t.settings.browserMode.label}
              showLabel
              value={browserMode}
              describedBy="browser-mode-hint"
              disabled={browserBusy}
              onChange={(mode) => void chooseBrowserMode(mode)}
            />
            <p id="browser-mode-hint" className={`browser-mode-hint${browserMode === "allow" ? " warn" : ""}`}>
              {browserMode === "allow" ? t.settings.browserMode.allowHint : t.settings.browserMode.askHint}
            </p>
            {browserSession && browserMode === "ask" && (
              <p className="browser-mode-session" role="status">
                <span>{t.settings.browserMode.session}</span>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  disabled={browserBusy}
                  onClick={() => void chooseBrowserMode("ask")}
                >
                  {t.settings.browserMode.askAgain}
                </button>
              </p>
            )}
          </div>
        </section>

        {/* ---- Memory --------------------------------------------------- */}
        <section className="settings-section" aria-labelledby="mem-title" ref={memoryRef}>
          <h1 id="mem-title">{t.settings.memory.title}</h1>
          <p className="section-lede">{t.settings.memory.lede}</p>
          <div className="choice-list" role="radiogroup" aria-labelledby="mem-title">
            <ChoiceCard
              selected={memoryMode === "remote"}
              disabled={memoryBusy || !profile}
              onSelect={() => void chooseMemory("remote")}
              title={t.settings.memory.remoteTitle}
              badge={t.settings.memory.remoteBadge}
              description={t.settings.memory.remoteBody}
            />
            <ChoiceCard
              selected={memoryMode === "local"}
              disabled={memoryBusy || !profile}
              onSelect={() => void chooseMemory("local")}
              title={t.settings.memory.localTitle}
              description={t.settings.memory.localBody}
            />
          </div>
        </section>

        {/* ---- Language ------------------------------------------------- */}
        <section className="settings-section" aria-labelledby="lang-title" ref={languageRef}>
          <h1 id="lang-title">{t.settings.language.title}</h1>
          <p className="section-lede">{t.settings.language.lede}</p>
          <div className="choice-list choice-list-compact" role="radiogroup" aria-labelledby="lang-title">
            {LOCALES.map((id) => (
              <ChoiceCard
                key={id}
                selected={locale === id}
                onSelect={() => setLocale(id)}
                title={t.language.names[id]}
                lang={id}
              />
            ))}
          </div>
        </section>

        {/* ---- Voice (S24: hidden this round) ---------------------------- */}
        {VOICE_UI && (
          <section className="settings-section" aria-labelledby="voice-title">
            <h1 id="voice-title">{t.settings.voice.title}</h1>
            <p className="section-lede">{t.settings.voice.lede}</p>
            <div className="choice-list choice-list-compact" role="radiogroup" aria-labelledby="voice-title">
              {VOICES.map((v) => (
                <ChoiceCard
                  key={v.id}
                  selected={voice === v.id}
                  onSelect={() => onVoiceChange(v.id)}
                  title={v.label}
                  description={t.voices[v.id] ?? ""}
                />
              ))}
            </div>
          </section>
        )}

        {/* ---- About ---------------------------------------------------- */}
        <section className="settings-section" aria-labelledby="about-title">
          <h1 id="about-title">{t.settings.about.title}</h1>
          <div className="about-product">
            <BrandMark size="md" />
            <strong>{t.settings.about.product}</strong>
          </div>
          <dl className="about-list">
            <div>
              <dt>{t.settings.about.account}</dt>
              <dd>{profile ? profileTitle(t, profile.id, profile.name) : t.settings.about.none}</dd>
            </div>
            <div>
              <dt>{t.settings.about.version}</dt>
              <dd className="mono">{version || "-"}</dd>
            </div>
          </dl>
          {update && (
            <div className="about-update">
              <UpdateAction version={update.version} onUpdate={update.onUpdate} busy={update.busy} />
            </div>
          )}
          <div className="about-links">
            <CommunityLink href={REPOSITORY_URL} icon={<IconStar />} label={t.settings.about.starRepo} />
            <CommunityLink href={REPORT_ISSUE_URL} icon={<IconIssue />} label={t.settings.about.reportIssue} />
          </div>
          <button type="button" className="btn btn-ghost btn-danger" onClick={onSignOut} disabled={signingOut}>
            {t.settings.about.signOut}
          </button>
        </section>
      </div>
    </section>
  );
}

/// The extension's state in one sentence (Settings > Browser, F5).
function extensionStatusText(b: Strings["settings"]["browser"], status: ExtensionStatus): string {
  switch (status.state) {
    case "not_installed":
      return b.status.notInstalled;
    case "disconnected":
      return b.status.disconnected;
    case "connected":
      return b.status.connected(status.ext_version);
    case "incompatible":
      return status.update === "app" ? b.status.updateApp : b.status.updateExtension;
  }
}

/// The Web Store link's text when the extension is missing or too old;
/// null when the store has nothing to offer (connected, disconnected, or
/// the app is the side to update).
function storeLinkLabel(b: Strings["settings"]["browser"], status: ExtensionStatus): string | null {
  if (status.state === "not_installed") return b.install;
  if (status.state === "incompatible" && status.update === "extension") return b.update;
  return null;
}

/// R22: an Account-section link to the public repository. The href is real
/// (hover and assistive tech show the target) but the click never navigates
/// the window: it goes to the system browser through the core.
function CommunityLink({ href, icon, label }: { href: string; icon: ReactNode; label: string }) {
  return (
    <a
      className="btn btn-ghost btn-sm about-link"
      href={href}
      onClick={(event) => {
        event.preventDefault();
        openExternal(href);
      }}
    >
      {icon}
      <span>{label}</span>
    </a>
  );
}

/// Two-option segmented switch for a grant's approval mode (S13).
function ChoiceCard({
  selected,
  disabled,
  onSelect,
  title,
  description,
  badge,
  lang,
}: {
  selected: boolean;
  disabled?: boolean;
  onSelect: () => void;
  title: string;
  description?: string;
  badge?: string;
  lang?: string;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      className={`choice-card${selected ? " selected" : ""}`}
      onClick={onSelect}
      disabled={disabled}
      lang={lang}
    >
      <span className="choice-dot" aria-hidden="true">
        {selected && <IconCheck size={12} />}
      </span>
      <span className="choice-text">
        <strong>
          {title}
          {badge && <span className="tag">{badge}</span>}
        </strong>
        {description && <span>{description}</span>}
      </span>
    </button>
  );
}
