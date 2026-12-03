// S20: bottom-left user chip (avatar initial + account name + chevron) and
// its menu: account info, working folders, memory, language and sign out.
// The menu opens the Settings surface (round 14: a whole window whose own
// sidebar lists the sections), on the section the entry names.
// Round 14/S1: the account section also offers "Update" whenever a newer
// version exists, so closing the banner never hides the update.
// F3: "Send feedback" opens the feedback modal (also Cmd/Ctrl+Shift+F).

import { useEffect, useRef, useState } from "react";
import { accountInitial } from "../copy";
import { useEscape } from "../escapeLayers";
import { LOCALES, useI18n } from "../i18n";
import {
  IconBell,
  IconCheck,
  IconChevronDown,
  IconFeedback,
  IconFolder,
  IconGear,
  IconGlobe,
  IconLogout,
  IconMemory,
  IconShare,
} from "../icons";
import { UpdateAction } from "./UpdateAction";

/** One of the sections the Settings surface shows (its sidebar lists them). */
export type SettingsPane = "account" | "folders" | "browser" | "memory" | "language" | "skills" | "links";

/** A section to open: a pane, or null for the first one (Account). */
export type SettingsSection = SettingsPane | null;

/** What an account-menu entry asks for: one of the sections it names, or
 *  null for the first one (Account). */
export type SettingsTarget = Exclude<SettingsPane, "skills"> | null;

/** The newer version the updater found: the same check the banner reads. */
export type UserMenuUpdate = {
  version: string;
  /** The banner's install flow: download, verify, install, relaunch. */
  onUpdate: () => Promise<void>;
  /** Any update install in progress across surfaces, this menu's own
   *  included (one install at a time); the row's own guard stops re-entry. */
  busy: boolean;
};

/** The "Updates" entry (NaN notifications); absent for Helmcode. */
export type UserMenuNotify = {
  /** Something is unseen: a dot on the entry and on the chip. */
  unseen: boolean;
  onOpen: () => void;
};

export function UserMenu({
  accountName,
  accountDetail,
  update = null,
  onOpenSettings,
  onSignOut,
  signingOut,
  sharedLinks = false,
  notify = null,
  onFeedback,
  feedbackShortcut,
}: {
  accountName: string;
  accountDetail: string;
  update?: UserMenuUpdate | null;
  /** Shared artifacts are available: offer the "Shared links" entry. */
  sharedLinks?: boolean;
  notify?: UserMenuNotify | null;
  onOpenSettings: (section: SettingsTarget) => void;
  onSignOut: () => void;
  signingOut: boolean;
  /** Opens the feedback modal; the entry is shown only when given. */
  onFeedback?: () => void;
  /** The entry's shortcut: shown ("Cmd+Shift+F") and announced
   *  (aria-keyshortcuts "Meta+Shift+F"). */
  feedbackShortcut?: { label: string; keys: string };
}) {
  const { t, locale, setLocale } = useI18n();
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
          <div className="user-menu-account">
            <span className="avatar avatar-lg" aria-hidden="true">
              {accountInitial(accountName)}
            </span>
            <span className="user-menu-account-text">
              <strong>{accountName}</strong>
              <span>{accountDetail}</span>
            </span>
          </div>
          {update && (
            <div className="user-menu-update">
              {/* Round 14 (C6): the same row the Settings Account section
                  shows. It unmounts with the popover, so a failure from a
                  previous attempt never survives a re-open (C7). */}
              <UpdateAction
                version={update.version}
                onUpdate={update.onUpdate}
                busy={update.busy}
                menuItem
              />
            </div>
          )}
          <div className="ws-menu-sep" role="separator" />
          {notify && (
            <button
              type="button"
              role="menuitem"
              className="ws-menu-item"
              onClick={() => {
                setOpen(false);
                // Focus the chip first, so closing the history returns here.
                triggerRef.current?.focus();
                notify.onOpen();
              }}
            >
              <IconBell size={15} />
              <span className="ws-menu-text">{t.userMenu.notifications}</span>
              {notify.unseen && (
                <>
                  <span className="notify-menu-dot" aria-hidden="true" data-unseen-dot="" />
                  <span className="visually-hidden"> ({t.userMenu.notificationsUnseen})</span>
                </>
              )}
            </button>
          )}
          <button type="button" role="menuitem" className="ws-menu-item" onClick={() => go("folders")}>
            <IconFolder size={15} />
            <span className="ws-menu-text">{t.userMenu.workingFolders}</span>
          </button>
          <button type="button" role="menuitem" className="ws-menu-item" onClick={() => go("memory")}>
            <IconMemory size={15} />
            <span className="ws-menu-text">{t.userMenu.memory}</span>
          </button>
          {sharedLinks && (
            <button type="button" role="menuitem" className="ws-menu-item" onClick={() => go("links")}>
              <IconShare size={15} />
              <span className="ws-menu-text">{t.userMenu.sharedLinks}</span>
            </button>
          )}
          <p className="ws-menu-heading">
            <IconGlobe size={13} /> {t.userMenu.language}
          </p>
          {LOCALES.map((id) => (
            <button
              key={id}
              type="button"
              role="menuitemradio"
              aria-checked={locale === id}
              lang={id}
              className="ws-menu-item"
              onClick={() => setLocale(id)}
            >
              <span className="ws-menu-text">{t.language.names[id]}</span>
              {locale === id && <IconCheck size={14} />}
            </button>
          ))}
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
        <span className="avatar" aria-hidden="true">
          {accountInitial(accountName)}
        </span>
        <span className="user-chip-name">{accountName}</span>
        {notify?.unseen && <span className="notify-menu-dot" aria-hidden="true" />}
        <IconChevronDown size={14} />
      </button>
    </div>
  );
}
