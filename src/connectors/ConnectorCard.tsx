// One connector of "My connectors": its status, the on/off switch, its
// tools and the actions on it. Delete asks first. Connectors with
// automatic authentication are authorized in the browser: until then their
// switch shows off, and turning it on starts the authorization.

import { useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ConfirmDialog } from "../video/ConfirmDialog";
import { useT } from "../i18n";
import { IconPencil, IconTrash } from "../icons";
import { ConnectorMark } from "./ConnectorMark";
import { awaitsAuthorization, type Change, type ConnectorView } from "./types";
import { authorizeMessage, useAuthorize } from "./useAuthorize";

export function ConnectorCard({
  connector,
  onChange,
  onEdit,
}: {
  connector: ConnectorView;
  onChange: (change: Change) => void;
  onEdit: (connector: ConnectorView) => void;
}) {
  const t = useT();
  const c = t.connectors;
  const k = c.card;
  const [confirming, setConfirming] = useState(false);
  const { id, name, status } = connector;
  const enabledTools = connector.tools.filter((tool) => tool.enabled).length;
  const authorize = useAuthorize();
  const automatic = connector.auth === "automatic";
  const unauthorized = status.state === "needs_authorization";
  const awaiting = awaitsAuthorization(connector);
  const authorizeError = authorizeMessage(authorize.state, c.authorize);

  const statusText = (() => {
    switch (status.state) {
      case "off":
        return c.status.off;
      case "connecting":
        return c.status.connecting;
      case "connected":
        return c.status.connected(connector.tools.length);
      case "needs_authorization":
        return c.status.needsAuthorization;
      case "error":
        return c.status.error;
    }
  })();

  return (
    <li className="connector-card" data-state={status.state}>
      <div className="connector-card-head">
        <Switch
          label={k.enabled(name)}
          checked={connector.enabled && !unauthorized}
          disabled={unauthorized && !automatic}
          onChange={(enabled) => {
            if (awaiting) void authorize.start(id);
            else onChange({ kind: "set_enabled", id, enabled });
          }}
        >
          <ConnectorMark name={name} url={connector.url} />
          <strong>{name}</strong>
        </Switch>
        <span className="connector-status" role="status">
          <span className="connector-status-dot" aria-hidden="true" />
          {statusText}
        </span>
      </div>
      <code className="connector-url" title={connector.url}>
        {connector.url}
      </code>
      {status.state === "error" && <p className="connector-reason">{c.reason[status.reason]}</p>}
      {unauthorized && !automatic && connector.owner && <p className="connector-reason">{k.changeAuth}</p>}
      {authorize.state.kind === "waiting" ? (
        <div className="connector-authorizing" role="status">
          <span>{c.authorize.waiting}</span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={authorize.cancel}>
            {c.authorize.cancel}
          </button>
        </div>
      ) : (
        authorizeError && (
          <p className="inline-error" role="alert">
            {authorizeError}
          </p>
        )
      )}
      {status.state === "connected" && (
        <details className="connector-tools">
          <summary>{k.tools(enabledTools)}</summary>
          {connector.tools.length === 0 ? (
            <p className="skill-hint">{k.noTools}</p>
          ) : (
            <ul>
              {connector.tools.map((tool) => (
                <li key={tool.name} className="connector-tool">
                  <Switch
                    label={k.tool(tool.title ?? tool.name)}
                    checked={tool.enabled}
                    onChange={(enabled) => onChange({ kind: "set_tool", id, tool: tool.name, enabled })}
                  >
                    <strong>{tool.title ?? tool.name}</strong>
                    {tool.description && <span className="skill-hint">{tool.description}</span>}
                  </Switch>
                </li>
              ))}
            </ul>
          )}
        </details>
      )}
      {confirming &&
        createPortal(
          <ConfirmDialog
            title={k.delete}
            body={k.confirmDelete(name)}
            confirmLabel={k.confirm}
            onCancel={() => setConfirming(false)}
            onConfirm={() => {
              setConfirming(false);
              onChange({ kind: "delete", id });
            }}
          />,
          document.body,
        )}
      <div className="grant-actions connector-actions">
        {status.state === "connected" && (
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => onChange({ kind: "refresh_tools", id })}
          >
            {k.refresh}
          </button>
        )}
        {automatic && !unauthorized && authorize.state.kind !== "waiting" && (
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => void authorize.start(id)}>
            {c.authorize.again}
          </button>
        )}
        {connector.enabled && status.state === "error" && (
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => onChange({ kind: "reconnect", id })}>
            {k.reconnect}
          </button>
        )}
        {connector.owner && connector.auth !== "none" && (
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => onChange({ kind: "sign_out", id })}>
            {k.signOut}
          </button>
        )}
        {connector.owner && (
          <span className="connector-icon-actions">
            <button
              type="button"
              className="icon-btn connector-icon-btn"
              aria-label={k.edit}
              title={k.edit}
              onClick={() => onEdit(connector)}
            >
              <IconPencil size={16} />
            </button>
            <button
              type="button"
              className="icon-btn connector-icon-btn connector-icon-btn-danger"
              aria-label={k.delete}
              title={k.delete}
              onClick={() => setConfirming(true)}
            >
              <IconTrash size={16} />
            </button>
          </span>
        )}
      </div>
    </li>
  );
}

/** The app's on/off switch (`.switch-row` markup) with `children` as its text. */
function Switch({
  label,
  checked,
  disabled = false,
  onChange,
  children,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
  children: ReactNode;
}) {
  return (
    <label className="switch-row">
      <span className="switch">
        <input
          type="checkbox"
          role="switch"
          aria-label={label}
          checked={checked}
          disabled={disabled}
          onChange={(e) => onChange(e.currentTarget.checked)}
        />
        <span className="switch-track" aria-hidden="true" />
      </span>
      <span className="switch-label">{children}</span>
    </label>
  );
}
