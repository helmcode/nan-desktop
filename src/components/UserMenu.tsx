// S20: bottom-left user chip (account name + chevron) and
// its menu: account email and theme switch on top, then feedback, settings
// and sign out. The settings sections (folders, memory, language, shared links)
// are reached through Settings only.
// "Settings" opens the Settings surface (round 14: a whole window whose own
// sidebar lists the sections) on its first section.
// Round 14/S1: the account section also offers "Update" whenever a newer
// version exists, so closing the banner never hides the update.
// F3: "Send feedback" opens the feedback modal (also Cmd/Ctrl+Shift+F).

import { useEffect, useRef, useState } from "react";
import { useEscape } from "../escapeLayers";
import { useI18n } from "../i18n";
import { IconChevronDown, IconFeedback, IconGear, IconLogout } from "../icons";
import { ThemeSwitch } from "../theme/ThemeSwitch";
import { UpdateAction } from "./UpdateAction";

/** One of the sections the Settings surface shows (its sidebar lists them). */
export type SettingsPane =
  | "permissions"
  | "account"
  | "folders"
  | "browser"
  | "memory"
  | "language"
  | "skills"
  | "connectors"
  | "plugins"
  | "links";

/** A section to open: a pane, or null for Account. */
export type SettingsSection = SettingsPane | null;

/** What an account-menu entry asks for: one of the sections it names, or
 *  null for Account. */
export type SettingsTarget = Exclude<SettingsPane, "skills" | "connectors" | "plugins"> | null;

/** The newer version the updater found: the same check the banner reads. */
export type UserMenuUpdate = {
  version: string;
  /** The banner's install flow: download, verify, install, relaunch. */
  onUpdate: () => Promise<void>;
  /** Any update install in progress across surfaces, this menu's own
   *  included (one install at a time); the row's own guard stops re-entry. */
  busy: boolean;
};

export function UserMenu({
  accountName,
  organization,
  update = null,
  onOpenSettings,
  onSignOut,
  signingOut,
  onFeedback,
  feedbackShortcut,
}: {
  accountName: string;
  organization?: string;
  update?: UserMenuUpdate | null;
  onOpenSettings: (section: SettingsTarget) => void;
  onSignOut: () => void;
  signingOut: boolean;
  /** Opens the feedback modal; the entry is shown only when given. */
  onFeedback?: () => void;
  /** The entry's shortcut: shown ("Cmd+Shift+F") and announced
   *  (aria-keyshortcuts "Meta+Shift+F"). */
  feedbackShortcut?: { label: string; keys: string };
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  // Round 14 review (F1/F2): an Escape that cancels an IME composition is
  // not a dismissal, and with several surfaces open only the innermost one
  // consumes the key (the skills form, say, keeps its draft). Round 14 (B1):
  // when it is the innermost surface the menu consumes Escape. The capture
  // phase runs before the Settings surface's own Escape handler, whose first
  // line checks `defaultPrevented`.
  useEscape(open, (e) => {
    e.preventDefault();
    setOpen(false);
    triggerRef.current?.focus();
  });

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => {
      window.removeEventListener("mousedown", onDown);
    };
  }, [open]);

  const go = (section: SettingsTarget): void => {
    setOpen(false);
    onOpenSettings(section);
  };

  return (
    <div className="user-menu" ref={rootRef}>
      {open && (
        <div className="user-menu-pop" role="menu" aria-label={t.userMenu.open}>
          <p className="user-menu-email">{accountName}</p>
          {organization && <p className="user-menu-email">{organization}</p>}
          <ThemeSwitch />
          {update && (
            <div className="user-menu-update">
              {/* Round 14 (C6): the same row the Settings Account section
                  shows. It unmounts with the popover, so a failure from a
                  previous attempt never survives a re-open (C7). */}
              <UpdateAction
                version={update.version}
                onUpdate={update.onUpdate}
                busy={update.busy}
                onReport={onFeedback && (() => { setOpen(false); onFeedback(); })}
                menuItem
              />
            </div>
          )}
          <div className="ws-menu-sep" role="separator" />
          {onFeedback && (
            <button
              type="button"
              role="menuitem"
              className="ws-menu-item"
              aria-keyshortcuts={feedbackShortcut?.keys}
              onClick={() => {
                setOpen(false);
                onFeedback();
              }}
            >
              <IconFeedback size={15} />
              <span className="ws-menu-text">{t.feedback.menuItem}</span>
              {feedbackShortcut && <kbd className="ws-menu-kbd">{feedbackShortcut.label}</kbd>}
            </button>
          )}
          <button type="button" role="menuitem" className="ws-menu-item" onClick={() => go(null)}>
            <IconGear size={15} />
            <span className="ws-menu-text">{t.userMenu.settings}</span>
          </button>
          <p className="user-menu-email">{t.userMenu.switchHint}</p>
          <button
            type="button"
            role="menuitem"
            className="ws-menu-item ws-menu-item-danger"
            onClick={() => {
              setOpen(false);
              onSignOut();
            }}
            disabled={signingOut}
          >
            <IconLogout size={15} />
            <span className="ws-menu-text">{t.userMenu.signOut}</span>
          </button>
        </div>
      )}
      <button
        ref={triggerRef}
        type="button"
        className="user-chip"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`${t.userMenu.open}: ${accountName}`}
        onClick={() => setOpen((v) => !v)}
      >
        <span className="user-chip-name">{accountName}
          {organization && <small title={organization}>{organization}</small>}
        </span>
        <IconChevronDown size={14} />
      </button>
    </div>
  );
}
