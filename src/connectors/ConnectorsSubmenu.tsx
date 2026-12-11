// The "Connectors" entry of the composer's "+" menu. It opens a submenu
// beside the menu (hover, click, Enter or Arrow Right; Arrow Left goes back,
// and a submenu opened by hover closes when the pointer leaves it) with the
// visible connectors, each with a switch to use it in chats and a status
// shortcut when it needs attention (Authorize, for automatic connectors
// that need it, whose switch shows off and is locked until then), then "Add connector" and "Manage connectors". The list
// loads only once the entry is expanded. Adding and authorizing happen in a
// dialog over the whole window, which stays open once the menu closes.

import { createPortal } from "react-dom";
import { useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useT } from "../i18n";
import { IconChevronDown, IconPlug, IconPlus, IconGear } from "../icons";
import { AddConnectorDialog, savedNotice } from "./AddConnectorDialog";
import { useEscape } from "../escapeLayers";
import { ConnectorMark } from "./ConnectorMark";
import { awaitsAuthorization, EMPTY_FORM, formFor, overToolLimit, type ConnectorView } from "./types";
import { useConnectors } from "./useConnectors";
import "./connectors.css";

interface MenuActions {
  onAdd: () => void;
  onAuthorize: (connector: ConnectorView) => void;
  onManage: () => void;
}

export function ConnectorsSubmenu({ onAdd, onAuthorize, onManage }: MenuActions) {
  const t = useT();
  // How the submenu is open: by pointer, or by keyboard, which moves focus into it.
  const [open, setOpen] = useState<"pointer" | "keyboard" | null>(null);
  const entryRef = useRef<HTMLButtonElement | null>(null);
  const back = (): void => {
    setOpen(null);
    entryRef.current?.focus();
  };
  return (
    <div
      className="connector-submenu"
      onMouseEnter={() => setOpen((current) => current ?? "pointer")}
      onMouseLeave={() => setOpen((current) => (current === "pointer" ? null : current))}
    >
      <button
        ref={entryRef}
        type="button"
        role="menuitem"
        className={`composer-add-item${open ? " active" : ""}`}
        aria-haspopup="menu"
        aria-expanded={open !== null}
        onClick={() => setOpen((current) => (current ? null : "pointer"))}
        onKeyDown={(e) => {
          if (e.key !== "ArrowRight") return;
          e.preventDefault();
          setOpen("keyboard");
        }}
      >
        <IconPlug size={18} />
        <span className="connector-menu-grow">{t.connectors.title}</span>
        <IconChevronDown size={14} className="connector-submenu-chevron" />
      </button>
      {open && (
        <ConnectorList
          focusFirst={open === "keyboard"}
          onBack={back}
          onAdd={onAdd}
          onAuthorize={onAuthorize}
          onManage={onManage}
        />
      )}
    </div>
  );
}

/** Arrow Up and Down move through the submenu's items; Arrow Left goes back to its entry. */
function submenuKeys(onBack: () => void) {
  return (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      e.stopPropagation();
      onBack();
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    e.stopPropagation();
    const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    const at = items.findIndex((b) => b === document.activeElement);
    items[(at + step + items.length) % items.length]?.focus();
  };
}

function ConnectorList({
  focusFirst,
  onBack,
  onAdd,
  onAuthorize,
  onManage,
}: MenuActions & { focusFirst: boolean; onBack: () => void }) {
  const t = useT();
  const c = t.connectors;
  const m = c.menu;
  const { snapshot, failed, change } = useConnectors();
  const connectors = snapshot?.connectors ?? [];
  return (
    <div
      className="connector-menu connector-flyout"
      role="menu"
      aria-label={c.title}
      onKeyDown={submenuKeys(onBack)}
    >
      {failed && !snapshot && <p className="connector-menu-note">{c.loadFailed}</p>}
      {snapshot && connectors.length === 0 && <p className="connector-menu-note">{c.empty}</p>}
      {connectors.map((connector, index) => (
        <ConnectorRow
          key={connector.id}
          connector={connector}
          autoFocus={focusFirst && index === 0}
          onToggle={() => void change({ kind: "set_enabled", id: connector.id, enabled: !connector.enabled })}
          onAuthorize={() => onAuthorize(connector)}
          onManage={onManage}
        />
      ))}
      {snapshot && overToolLimit(snapshot) && (
        <p className="connector-menu-note connectors-warning" role="note">
          {c.toolWarning(snapshot.enabled_tools, snapshot.tool_warning_limit)}
        </p>
      )}
      <div className="connector-menu-sep" role="separator" />
      <button
        type="button"
        role="menuitem"
        className="composer-add-item"
        autoFocus={focusFirst && snapshot !== null && connectors.length === 0}
        onClick={onAdd}
      >
        <IconPlus size={18} />
        <span>{c.add}</span>
      </button>
      <button type="button" role="menuitem" className="composer-add-item" onClick={onManage}>
        <IconGear size={18} />
        <span>{m.manage}</span>
      </button>
    </div>
  );
}

function ConnectorRow({
  connector,
  autoFocus,
  onToggle,
  onAuthorize,
  onManage,
}: {
  connector: ConnectorView;
  autoFocus: boolean;
  onToggle: () => void;
  onAuthorize: () => void;
  onManage: () => void;
}) {
  const t = useT();
  const m = t.connectors.menu;
  const a = t.connectors.authorize;
  const origin = connector.origin === "org" ? m.org : connector.origin === "shared" ? m.shared : null;
  // Off and locked until authorized; the Authorize shortcut below stands in for it.
  const authorizable = awaitsAuthorization(connector);
  const on = connector.enabled && !authorizable;
  const attention =
    connector.status.state === "needs_authorization"
      ? t.connectors.status.needsAuthorization
      : connector.status.state === "error"
        ? m.cannotConnect
        : null;
  return (
    <div className="connector-menu-row">
      <button
        type="button"
        role="menuitemcheckbox"
        aria-checked={on}
        className="composer-add-item"
        disabled={authorizable}
        autoFocus={autoFocus}
        onClick={onToggle}
      >
        <ConnectorMark name={connector.name} url={connector.url} />
        <span className="connector-menu-grow">{connector.name}</span>
        {origin && <span className="connector-menu-origin">{origin}</span>}
        <span className={`connector-menu-switch${on ? " on" : ""}`} aria-hidden="true" />
      </button>
      {authorizable && (
        <button
          type="button"
          role="menuitem"
          className="connector-menu-status"
          aria-label={t.connectors.connectedNotice(connector.name, a.authorize)}
          onClick={onAuthorize}
        >
          {a.authorize}
        </button>
      )}
      {attention && !authorizable && (
        <button
          type="button"
          role="menuitem"
          className="connector-menu-status"
          aria-label={t.connectors.connectedNotice(connector.name, attention)}
          onClick={onManage}
        >
          {attention}
        </button>
      )}
    </div>
  );
}

/** The dialog opened from the menu, over the whole window: adding a
 *  connector, or authorizing `connector`. Once the connector connects or is
 *  authorized, it says so until Done. */
export function AddConnectorFromMenu({ connector, onClose }: { connector?: ConnectorView; onClose: () => void }) {
  const c = useT().connectors;
  const { snapshot, save } = useConnectors();
  const [result, setResult] = useState("");
  const otherNames = (snapshot?.connectors ?? [])
    .filter((other) => other.id !== connector?.id)
    .map((other) => other.name);
  return createPortal(
    result ? (
      <AddedNotice text={result} onDone={onClose} />
    ) : (
      <AddConnectorDialog
        initial={connector ? formFor(connector) : EMPTY_FORM}
        authorizeFirst={connector !== undefined}
        canEdit={connector?.owner ?? true}
        otherNames={otherNames}
        onSave={save}
        onSaved={(name, test) => {
          const notice = savedNotice(c, name, test);
          if (notice) setResult(notice);
          else onClose();
        }}
        onAuthorized={(name) => setResult(c.authorize.done(name))}
        onClose={onClose}
      />
    ),
    document.body,
  );
}

function AddedNotice({ text, onDone }: { text: string; onDone: () => void }) {
  const d = useT().connectors.dialog;
  useEscape(true, (e) => {
    e.preventDefault();
    onDone();
  });
  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={onDone}>
      <div
        className="modal connector-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={d.addTitle}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <p role="status">{text}</p>
        <div className="modal-actions">
          <button type="button" className="btn btn-primary" autoFocus onClick={onDone}>
            {d.done}
          </button>
        </div>
      </div>
    </div>
  );
}
