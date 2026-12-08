// The "Connectors" entry of the composer's "+" menu. It expands into the
// visible connectors, each with a switch to use it in chats and a status
// shortcut when it needs attention (Authorize, for automatic connectors
// that need it), then "Add connector" and "Manage connectors". The list
// loads only once the entry is expanded.

import { createPortal } from "react-dom";
import { useState } from "react";
import { useT } from "../i18n";
import { IconChevronDown, IconPlug, IconPlus, IconGear } from "../icons";
import { AddConnectorDialog, savedNotice } from "./AddConnectorDialog";
import { useEscape } from "../escapeLayers";
import { ConnectorLetter } from "./ConnectorLetter";
import { EMPTY_FORM, overToolLimit, type ConnectorView } from "./types";
import { authorizeMessage, useAuthorize } from "./useAuthorize";
import { useConnectors } from "./useConnectors";
import "./connectors.css";

export function ConnectorsSubmenu({ onAdd, onManage }: { onAdd: () => void; onManage: () => void }) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  return (
    <>
      <button
        type="button"
        role="menuitem"
        className={`composer-add-item${expanded ? " active" : ""}`}
        aria-haspopup="menu"
        aria-expanded={expanded}
        onClick={() => setExpanded((open) => !open)}
      >
        <IconPlug size={18} />
        <span className="connector-menu-grow">{t.connectors.title}</span>
        <IconChevronDown size={14} />
      </button>
      {expanded && <ConnectorList onAdd={onAdd} onManage={onManage} />}
    </>
  );
}

function ConnectorList({ onAdd, onManage }: { onAdd: () => void; onManage: () => void }) {
  const t = useT();
  const c = t.connectors;
  const m = c.menu;
  const { snapshot, failed, change } = useConnectors();
  const connectors = snapshot?.connectors ?? [];
  return (
    <div className="connector-menu" role="menu" aria-label={c.title}>
      {failed && !snapshot && <p className="connector-menu-note">{c.loadFailed}</p>}
      {snapshot && connectors.length === 0 && <p className="connector-menu-note">{c.empty}</p>}
      {connectors.map((connector) => (
        <ConnectorRow
          key={connector.id}
          connector={connector}
          onToggle={() => void change({ kind: "set_enabled", id: connector.id, enabled: !connector.enabled })}
          onManage={onManage}
        />
      ))}
      {snapshot && overToolLimit(snapshot) && (
        <p className="connector-menu-note connectors-warning" role="note">
          {c.toolWarning(snapshot.enabled_tools, snapshot.tool_warning_limit)}
        </p>
      )}
      <div className="connector-menu-sep" role="separator" />
      <button type="button" role="menuitem" className="composer-add-item" onClick={onAdd}>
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
  onToggle,
  onManage,
}: {
  connector: ConnectorView;
  onToggle: () => void;
  onManage: () => void;
}) {
  const t = useT();
  const m = t.connectors.menu;
  const a = t.connectors.authorize;
  const authorize = useAuthorize();
  const origin = connector.origin === "org" ? m.org : connector.origin === "shared" ? m.shared : null;
  const authorizable = connector.auth === "automatic" && connector.status.state === "needs_authorization";
  const waiting = authorizable && authorize.state.kind === "waiting";
  const authorizeError = authorizeMessage(authorize.state, a);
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
        aria-checked={connector.enabled}
        className="composer-add-item"
        onClick={onToggle}
      >
        <ConnectorLetter name={connector.name} />
        <span className="connector-menu-grow">{connector.name}</span>
        {origin && <span className="connector-menu-origin">{origin}</span>}
        <span className={`connector-menu-switch${connector.enabled ? " on" : ""}`} aria-hidden="true" />
      </button>
      {waiting && (
        <button
          type="button"
          role="menuitem"
          className="connector-menu-status"
          aria-label={`${a.waiting} ${a.cancel}`}
          onClick={authorize.cancel}
        >
          {a.cancel}
        </button>
      )}
      {authorizable && !waiting && (
        <button
          type="button"
          role="menuitem"
          className="connector-menu-status"
          aria-label={t.connectors.connectedNotice(connector.name, a.authorize)}
          onClick={() => void authorize.start(connector.id)}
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
      {waiting && (
        <p className="connector-menu-note" role="status">
          {a.waiting}
        </p>
      )}
      {authorizable && authorizeError && (
        <p className="connector-menu-note" role="alert">
          {authorizeError}
        </p>
      )}
    </div>
  );
}

/** The add dialog opened from the menu, over the whole window. Once the
 *  connector connects or is authorized, it says so until Done. */
export function AddConnectorFromMenu({ onClose }: { onClose: () => void }) {
  const c = useT().connectors;
  const { snapshot, save } = useConnectors();
  const [result, setResult] = useState("");
  const otherNames = (snapshot?.connectors ?? []).map((connector) => connector.name);
  return createPortal(
    result ? (
      <AddedNotice text={result} onDone={onClose} />
    ) : (
      <AddConnectorDialog
        initial={EMPTY_FORM}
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
