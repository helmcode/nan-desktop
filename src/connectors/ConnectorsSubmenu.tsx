// The "Connectors" entry of the composer's "+" menu: a submenu with the
// visible connectors, each with a switch to use it in chats (on an automatic
// connector that needs authorizing, the switch shows off and starts the
// authorization) and a status shortcut when it needs attention, then "Add
// connector" and "Manage connectors". The list loads only once the entry is
// expanded. Adding and authorizing happen in a dialog over the whole window,
// which stays open once the menu closes.

import { createPortal } from "react-dom";
import { useState } from "react";
import { useT } from "../i18n";
import { IconPlug, IconPlus, IconGear } from "../icons";
import { Submenu, SubmenuAction, SubmenuNote, SubmenuSeparator, SubmenuSwitch } from "../composer/Submenu";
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

export function ConnectorsSubmenu(actions: MenuActions) {
  const t = useT();
  return (
    <Submenu icon={<IconPlug size={18} />} label={t.connectors.title}>
      {(focusFirst) => <ConnectorList focusFirst={focusFirst} {...actions} />}
    </Submenu>
  );
}

function ConnectorList({ focusFirst, onAdd, onAuthorize, onManage }: MenuActions & { focusFirst: boolean }) {
  const c = useT().connectors;
  const { snapshot, failed, change } = useConnectors();
  const connectors = snapshot?.connectors ?? [];
  return (
    <>
      {failed && !snapshot && <SubmenuNote>{c.loadFailed}</SubmenuNote>}
      {snapshot && connectors.length === 0 && <SubmenuNote>{c.empty}</SubmenuNote>}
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
        <SubmenuNote warning>{c.toolWarning(snapshot.enabled_tools, snapshot.tool_warning_limit)}</SubmenuNote>
      )}
      <SubmenuSeparator />
      <SubmenuAction
        icon={<IconPlus size={18} />}
        label={c.add}
        autoFocus={focusFirst && snapshot !== null && connectors.length === 0}
        onClick={onAdd}
      />
      <SubmenuAction icon={<IconGear size={18} />} label={c.menu.manage} onClick={onManage} />
    </>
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
  const origin = connector.origin === "org" ? m.org : connector.origin === "shared" ? m.shared : null;
  const unauthorized = connector.status.state === "needs_authorization";
  const authorizable = awaitsAuthorization(connector);
  const locked = unauthorized && !authorizable;
  const attention = unauthorized
    ? t.connectors.status.needsAuthorization
    : connector.status.state === "error"
      ? m.cannotConnect
      : null;
  return (
    <div className="connector-menu-row">
      <SubmenuSwitch
        icon={<ConnectorMark name={connector.name} url={connector.url} />}
        label={connector.name}
        aside={origin}
        on={connector.enabled && !unauthorized}
        disabled={locked}
        autoFocus={autoFocus && !locked}
        onClick={authorizable ? onAuthorize : onToggle}
      />
      {attention && !authorizable && (
        <button
          type="button"
          role="menuitem"
          className="connector-menu-status"
          autoFocus={autoFocus && locked}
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
        startAuthorizing={connector !== undefined}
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
