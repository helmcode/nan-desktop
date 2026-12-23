// A connector of a plugin: its address, status and actions. An installed
// plugin also shows its tools and the actions on its connection.

import { Switch } from "../components/Switch";
import { ConnectorMark } from "../connectors/ConnectorMark";
import { awaitsAuthorization, type Change, type ConnectorView } from "../connectors/types";
import { authorizeMessage, type AuthorizeState } from "../connectors/useAuthorize";
import { useT } from "../i18n";
import { IconPencil, IconTrash } from "../icons";
import { usePluginStrings } from "./strings";

export function ConnectorPiece({
  connector,
  installed,
  enabled,
  busy,
  authorizing,
  onAuthorize,
  onCancelAuthorization,
  onChange,
  onEdit,
  onRemove,
}: {
  connector: ConnectorView;
  installed: boolean;
  /** Whether its plugin is on. */
  enabled: boolean;
  busy: boolean;
  authorizing: AuthorizeState;
  onAuthorize: () => void;
  onCancelAuthorization: () => void;
  onChange: (change: Change) => void;
  onEdit: () => void;
  /** Not given for the only piece of an installed plugin. */
  onRemove?: () => void;
}) {
  const c = useT().connectors;
  const p = usePluginStrings();
  const { id, name, status } = connector;
  const waiting = authorizing.kind === "waiting";
  const problem = authorizeMessage(authorizing, c.authorize);
  const texts = {
    off: c.status.off,
    connecting: c.status.connecting,
    connected: c.status.connected(connector.tools.length),
    needs_authorization: c.status.needsAuthorization,
    error: c.status.error,
  };
  const act = (kind: "reconnect" | "refresh_tools" | "sign_out", text: string) => (
    <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => onChange({ kind, id })}>
      {text}
    </button>
  );

  return (
    <li className="plugin-piece">
      <div className="plugin-piece-head">
        <ConnectorMark name={name} url={connector.url} />
        <div className="plugin-text">
          <strong>{name}</strong>
          {!installed && <span className="skill-hint">{p.piece.connector}</span>}
          <code className="plugin-url">{connector.url}</code>
          <span className="plugin-status" data-status={status.state} role="status">
            <span className="plugin-status-dot" aria-hidden="true" />
            {texts[status.state]}
          </span>
          {status.state === "error" && <span className="skill-hint">{c.reason[status.reason]}</span>}
        </div>
        <div className="plugin-actions">
          {awaitsAuthorization(connector) && !waiting && (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              aria-label={p.authorizeOne(name)}
              onClick={onAuthorize}
            >
              {p.authorize}
            </button>
          )}
          <button
            type="button"
            className="icon-btn"
            aria-label={p.piece.edit(name)}
            title={p.piece.edit(name)}
            disabled={busy}
            onClick={onEdit}
          >
            <IconPencil size={16} />
          </button>
          {onRemove && (
            <button
              type="button"
              className="icon-btn"
              aria-label={p.piece.remove(name)}
              title={p.piece.remove(name)}
              disabled={busy}
              onClick={onRemove}
            >
              <IconTrash size={16} />
            </button>
          )}
        </div>
      </div>
      {waiting && (
        <div className="connector-authorizing" role="status">
          <span>{c.authorize.waiting}</span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={onCancelAuthorization}>
            {c.authorize.cancel}
          </button>
        </div>
      )}
      {problem && (
        <p className="inline-error" role="alert">
          {problem}
        </p>
      )}
      {installed && connector.tools.length > 0 && (
        <details className="connector-tools">
          <summary>{c.card.tools(connector.tools.filter((tool) => tool.enabled).length)}</summary>
          <ul>
            {connector.tools.map((tool) => (
              <li key={tool.name}>
                <Switch
                  label={c.card.tool(tool.title ?? tool.name)}
                  checked={tool.enabled}
                  disabled={!enabled || busy}
                  onChange={(on) => onChange({ kind: "set_tool", id, tool: tool.name, enabled: on })}
                >
                  <strong>{tool.title ?? tool.name}</strong>
                  {tool.description && <span className="skill-hint">{tool.description}</span>}
                </Switch>
              </li>
            ))}
          </ul>
        </details>
      )}
      {installed && enabled && (
        <div className="plugin-actions">
          {status.state === "error" && act("reconnect", c.card.reconnect)}
          {status.state === "connected" && act("refresh_tools", c.card.refresh)}
          {connector.auth !== "none" && status.state !== "needs_authorization" && act("sign_out", c.card.signOut)}
        </div>
      )}
    </li>
  );
}
