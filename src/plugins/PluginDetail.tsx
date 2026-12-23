// An installed plugin: its name and description, its switch, its pieces and
// deleting it. Every change is saved on its own.

import { useMemo, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { Switch } from "../components/Switch";
import { useT } from "../i18n";
import { ConfirmDialog } from "../video/ConfirmDialog";
import { deletePlugin, getPlugin, setPluginEnabled, updatePlugin } from "./api";
import { DetailsFields } from "./DetailsFields";
import { Editable } from "./Editable";
import { pluginErrorText } from "./errors";
import { PluginPieces } from "./PluginPieces";
import { StatusText } from "./StatusText";
import { usePluginStrings } from "./strings";
import { statusOf, type PluginView } from "./types";
import { useFresh } from "./useFresh";

export function PluginDetail({
  id,
  plugins,
  authorize,
  onDeleted,
}: {
  id: string;
  plugins: readonly PluginView[];
  /** The connector to authorize on opening, if any. */
  authorize: string | null;
  onDeleted: () => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const { value: plugin, failed, refresh } = useFresh(useMemo(() => () => getPlugin({ scope: "app", id }), [id]));
  const [editing, setEditing] = useState<{ base: string | null; name: string; description: string } | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);

  if (failed || !plugin) return <p role={failed ? "alert" : "status"}>{failed ? p.gone : p.loading}</p>;

  /** Whether `job` went through. */
  const run = async (job: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      await job();
      return true;
    } catch (err) {
      setError(err);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const save = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    if (!editing || editing.base === null) return;
    const { base } = editing;
    const details = { name: editing.name.trim(), description: editing.description.trim() };
    if (await run(() => updatePlugin({ id, base, ...details }))) setEditing(null);
    await refresh();
  };

  const status = statusOf(plugin);
  return (
    <>
      {editing ? (
        <form className="plugin-section" onSubmit={(e) => void save(e)}>
          <h1>{plugin.name}</h1>
          <Editable disabled={busy}>
            <DetailsFields
              name={editing.name}
              description={editing.description}
              onChange={(field, value) => setEditing({ ...editing, [field]: value })}
            />
          </Editable>
          <div className="plugin-actions">
            <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setEditing(null)}>
              {p.form.cancel}
            </button>
            <button type="submit" className="btn btn-primary" disabled={busy || editing.name.trim() === ""}>
              {p.form.save}
            </button>
          </div>
        </form>
      ) : (
        <header className="plugin-head">
          <div className="plugin-text">
            <h1>{plugin.name}</h1>
            {plugin.description && <p>{plugin.description}</p>}
            <span className="plugin-facts">
              <span>{p.everywhere}</span>
              {status && <StatusText status={status} />}
            </span>
          </div>
          <div className="plugin-actions">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => {
                const { base, name, description } = plugin;
                setEditing({ base, name, description: description ?? "" });
              }}
            >
              {p.detail.edit}
            </button>
            <Switch
              label={p.use(plugin.name)}
              checked={plugin.enabled}
              disabled={busy}
              onChange={(enabled) => void run(() => setPluginEnabled(id, enabled)).then(refresh)}
            />
          </div>
        </header>
      )}
      {error !== null && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, error)}
        </p>
      )}
      {/* A piece saved now would make the version being edited an old one. */}
      <Editable disabled={editing !== null}>
        <PluginPieces plugin={plugin} plugins={plugins} refresh={refresh} authorizeFirst={authorize} />
      </Editable>
      <div className="plugin-actions">
        <button type="button" className="btn btn-ghost" disabled={busy} onClick={() => setDeleting(true)}>
          {p.detail.delete}
        </button>
      </div>
      {deleting &&
        createPortal(
          <ConfirmDialog
            title={p.detail.confirm(plugin.name)}
            body={p.detail.body(plugin.connectors.length, plugin.skills.length)}
            confirmLabel={p.detail.confirmLabel}
            onCancel={() => setDeleting(false)}
            onConfirm={() => {
              setDeleting(false);
              void run(() => deletePlugin(id)).then((deleted) => deleted && onDeleted());
            }}
          />,
          document.body,
        )}
    </>
  );
}
