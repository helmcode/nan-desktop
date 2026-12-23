// The installed plugins: what each one is made of, its status and its
// switch. A plugin the core cannot read can only be shown in its folder or
// deleted.

import { useState } from "react";
import { createPortal } from "react-dom";
import { Switch } from "../components/Switch";
import { ConnectorMark } from "../connectors/ConnectorMark";
import { awaitsAuthorization } from "../connectors/types";
import { useT } from "../i18n";
import { IconPlug, IconWarning } from "../icons";
import { ConfirmDialog } from "../video/ConfirmDialog";
import { deletePlugin, revealPlugin, setPluginEnabled } from "./api";
import { pluginErrorText, unreadableText } from "./errors";
import { StatusText } from "./StatusText";
import { usePluginStrings } from "./strings";
import { statusOf, type Listed, type PluginView, type Unreadable } from "./types";

export function InstalledList({
  listed,
  refresh,
  onOpen,
}: {
  listed: Listed;
  refresh: () => Promise<void>;
  /** Open a plugin, authorizing one of its connectors if given. */
  onOpen: (id: string, authorize: string | null) => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const [error, setError] = useState<unknown>(null);
  const [deleting, setDeleting] = useState<Unreadable | null>(null);

  const run = async (job: Promise<void>): Promise<void> => {
    setError(null);
    try {
      await job;
    } catch (err) {
      setError(err);
    }
    await refresh();
  };

  const row = (plugin: PluginView) => {
    const [first] = plugin.connectors;
    const status = statusOf(plugin);
    const waiting = status?.kind === "authorize" ? plugin.connectors.find(awaitsAuthorization) : undefined;
    return (
      <li key={plugin.id} className="plugin-row">
        {first ? <ConnectorMark name={first.name} url={first.url} /> : <IconPlug size={20} />}
        <div className="plugin-text">
          <button type="button" className="plugin-open" onClick={() => onOpen(plugin.id, null)}>
            {plugin.name}
          </button>
          {plugin.description && <span className="skill-hint">{plugin.description}</span>}
          <span className="plugin-facts">
            <span>{p.pieces(plugin.connectors.length, plugin.skills.length)}</span>
            {status && <StatusText status={status} />}
          </span>
        </div>
        <div className="plugin-actions">
          {waiting && (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              aria-label={p.authorizeOne(waiting.name)}
              onClick={() => onOpen(plugin.id, waiting.id)}
            >
              {p.authorize}
            </button>
          )}
          <Switch
            label={p.use(plugin.name)}
            checked={plugin.enabled}
            onChange={(enabled) => void run(setPluginEnabled(plugin.id, enabled))}
          />
        </div>
      </li>
    );
  };

  const damaged = (plugin: Unreadable) => (
    <li key={plugin.id} className="plugin-row">
      <IconWarning size={20} />
      <div className="plugin-text">
        <strong>{plugin.dir ?? p.unreadable.unnamed}</strong>
        <StatusText status={{ kind: "unreadable" }} />
        <span className="skill-hint">{unreadableText(p, plugin.reason)}</span>
      </div>
      <div className="plugin-actions">
        {plugin.dir !== null && (
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => void run(revealPlugin(plugin.id))}>
            {p.unreadable.reveal}
          </button>
        )}
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => setDeleting(plugin)}>
          {p.unreadable.delete}
        </button>
      </div>
    </li>
  );

  return (
    <section className="plugin-section" aria-label={p.everywhere}>
      <h2>{p.everywhere}</h2>
      {error !== null && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, error)}
        </p>
      )}
      <ul className="plugin-list" aria-label={p.everywhere}>
        {listed.plugins.map(row)}
        {listed.unreadable.map(damaged)}
      </ul>
      {deleting &&
        createPortal(
          <ConfirmDialog
            title={p.unreadable.confirm(deleting.dir ?? p.unreadable.unnamed)}
            body={p.unreadable.body}
            confirmLabel={p.unreadable.delete}
            onCancel={() => setDeleting(null)}
            onConfirm={() => {
              setDeleting(null);
              void run(deletePlugin(deleting.id));
            }}
          />,
          document.body,
        )}
    </section>
  );
}
