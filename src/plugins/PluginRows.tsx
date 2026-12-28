// The rows of installed plugins, of the app or of one project: what each
// one is made of, its status and its switch. One that has to be approved
// has "Review" instead, and one that cannot be read, only its folder or, if
// it is the app's own, deleting it.

import { useState } from "react";
import { Switch } from "../components/Switch";
import { ConnectorMark } from "../connectors/ConnectorMark";
import { awaitsAuthorization } from "../connectors/types";
import { useT } from "../i18n";
import { IconPlug, IconWarning } from "../icons";
import { deletePlugin, revealPlugin, setPluginEnabled } from "./api";
import { Confirm } from "./Confirm";
import { pluginErrorText, reviewReason, unreadableText } from "./errors";
import type { PluginRoute } from "./PluginScreen";
import { StatusText } from "./StatusText";
import { usePluginStrings } from "./strings";
import { keyOf, ownerOf, statusOf, type Owner, type PluginError, type PluginView, type Unmigrated } from "./types";

export interface Damaged {
  owner: Owner;
  dir: string | null;
  reason: PluginError;
}

export function PluginRows({
  label,
  plugins,
  damaged,
  failed = [],
  stage,
  refresh,
  onRoute,
}: {
  label: string;
  plugins: readonly PluginView[];
  damaged: readonly Damaged[];
  /** The pieces of older versions that are not plugins yet. */
  failed?: readonly Unmigrated[];
  stage?: (plugin: PluginView, enabled: boolean) => void;
  refresh: () => Promise<void>;
  onRoute: (route: PluginRoute) => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const [failure, setFailure] = useState<{ error: unknown; scope: Owner["scope"] } | null>(null);
  /** The plugin whose switch is being saved. */
  const [switching, setSwitching] = useState<string | null>(null);
  const [deleting, setDeleting] = useState<Damaged | null>(null);

  const run = async ({ scope }: Owner, job: Promise<void>): Promise<void> => {
    setFailure(null);
    try {
      await job;
    } catch (error) {
      setFailure({ error, scope });
    }
    await refresh();
  };

  const row = (plugin: PluginView) => {
    const [first] = plugin.connectors;
    const owner = ownerOf(plugin);
    const status = statusOf(plugin);
    const waiting = status?.kind === "authorize" ? plugin.connectors.find(awaitsAuthorization) : undefined;
    const open = (authorize: string | null): void => onRoute({ kind: "detail", owner, authorize });
    const review =
      owner.scope === "project" && plugin.approval !== "approved"
        ? (): void => onRoute({ kind: "review", project: owner.project, dir: owner.dir })
        : null;
    const text = review ? (reviewReason(p, plugin.approval)) : plugin.description;
    return (
      <li key={keyOf(owner)} className="plugin-row">
        {first ? <ConnectorMark name={first.name} url={first.url} /> : <IconPlug size={20} />}
        <div className="plugin-text">
          {review ? (
            <strong>{plugin.name}</strong>
          ) : (
            <button type="button" className="plugin-open" onClick={() => open(null)}>
              {plugin.name}
            </button>
          )}
          {text && <span className="skill-hint">{text}</span>}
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
              onClick={() => open(waiting.id)}
            >
              {p.authorize}
            </button>
          )}
          {review ? (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              aria-label={p.review.actionOne(plugin.name)}
              onClick={review}
            >
              {p.review.action}
            </button>
          ) : (
            <Switch
              label={p.use(plugin.name)}
              checked={plugin.enabled}
              disabled={switching === keyOf(owner)}
              onChange={(enabled) => {
                if (stage) return stage(plugin, enabled);
                setSwitching(keyOf(owner));
                void run(owner, setPluginEnabled(owner, enabled)).then(() => setSwitching(null));
              }}
            />
          )}
        </div>
      </li>
    );
  };

  const why = (name: string, reason: string) => (
    <>
      <IconWarning size={20} />
      <div className="plugin-text">
        <strong>{name}</strong>
        <StatusText status={{ kind: "unreadable" }} />
        <span className="skill-hint">{reason}</span>
      </div>
    </>
  );
  const unreadable = (plugin: Damaged) => (
    <li key={keyOf(plugin.owner)} className="plugin-row">
      {why(plugin.dir ?? p.unreadable.unnamed, unreadableText(p, plugin.reason))}
      <div className="plugin-actions">
        {plugin.dir !== null && (
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            onClick={() => void run(plugin.owner, revealPlugin(plugin.owner))}
          >
            {p.unreadable.reveal}
          </button>
        )}
        {plugin.owner.scope === "app" && (
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => setDeleting(plugin)}>
            {p.unreadable.delete}
          </button>
        )}
      </div>
    </li>
  );

  return (
    <>
      {failure && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, failure.error, failure.scope)}
        </p>
      )}
      {plugins.length + damaged.length + failed.length > 0 && (
        <ul className="plugin-list" aria-label={label}>
          {plugins.map(row)}
          {damaged.map(unreadable)}
          {failed.map(({ piece, id, name, reason }) => (
            <li key={`${piece}:${id}:${name ?? ""}`} className="plugin-row">
              {why(
                name ?? p.unreadable.unnamedPiece[piece],
                reason.code === "unreadable" ? unreadableText(p, reason) : pluginErrorText(t, p, reason, "app"),
              )}
            </li>
          ))}
        </ul>
      )}
      {deleting && (
        <Confirm
          title={p.unreadable.confirm(deleting.dir ?? p.unreadable.unnamed)}
          body={p.unreadable.body}
          confirmLabel={p.unreadable.delete}
          onCancel={() => setDeleting(null)}
          onConfirm={() => {
            setDeleting(null);
            void run(deleting.owner, deletePlugin(deleting.owner, null));
          }}
        />
      )}
    </>
  );
}
