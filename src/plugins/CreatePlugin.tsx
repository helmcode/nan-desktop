// Create a plugin: its name, its description and its pieces. Nothing is
// installed until "Create plugin"; leaving with pieces added asks first.

import { useCallback, useState, type FormEvent } from "react";
import { createPortal } from "react-dom";
import { useT } from "../i18n";
import { ConfirmDialog } from "../video/ConfirmDialog";
import { DetailsFields } from "./DetailsFields";
import { Editable } from "./Editable";
import { pluginErrorText } from "./errors";
import { PluginPieces } from "./PluginPieces";
import { usePluginStrings } from "./strings";
import { pieceCount, type PluginView } from "./types";
import { useAskToLeave } from "./useAskToLeave";
import { useDetails } from "./useDetails";
import { usePluginDraft, type PluginDraft } from "./usePluginDraft";

interface Props {
  plugins: readonly PluginView[];
  onCreated: (plugin: PluginView) => void;
  onCancel: () => void;
}

export function CreatePlugin(props: Props) {
  const p = usePluginStrings();
  const draft = usePluginDraft();
  return (
    <>
      <h1>{p.create}</h1>
      {draft.plugin ? (
        <CreateForm {...props} draft={draft} plugin={draft.plugin} />
      ) : (
        <>
          <p role={draft.failed ? "alert" : "status"}>{draft.failed ? p.errors.generic : p.loading}</p>
          <div className="plugin-actions">
            <button type="button" className="btn btn-ghost" onClick={props.onCancel}>
              {p.form.cancel}
            </button>
          </div>
        </>
      )}
    </>
  );
}

function CreateForm({
  plugins,
  draft,
  plugin,
  onCreated,
  onCancel,
}: Props & { draft: PluginDraft; plugin: PluginView }) {
  const t = useT();
  const p = usePluginStrings();
  const { details, filled, set } = useDetails(plugin);
  const [leaving, setLeaving] = useState<(() => void) | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const empty = pieceCount(plugin) === 0;
  const ask = useCallback((go: () => void) => setLeaving(() => go), []);
  useAskToLeave(empty ? null : ask);

  const create = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      onCreated(await draft.commit(details.name.value.trim(), details.description.value.trim()));
    } catch (err) {
      setError(err);
      setSaving(false);
      await draft.refresh();
    }
  };

  return (
    <>
      <form id="plugin-create" className="plugin-section" onSubmit={(e) => void create(e)}>
        <Editable disabled={saving}>
          <DetailsFields name={details.name.value} description={details.description.value} onChange={set} />
        </Editable>
        {filled && <p className="skill-hint">{p.form.filled}</p>}
      </form>
      <Editable disabled={saving}>
        <PluginPieces plugin={plugin} plugins={plugins} refresh={draft.refresh} />
      </Editable>
      {error !== null && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, error)}
        </p>
      )}
      <div className="plugin-actions plugin-form-actions">
        <button
          type="button"
          className="btn btn-ghost"
          disabled={saving}
          onClick={() => (empty ? onCancel() : ask(onCancel))}
        >
          {p.form.cancel}
        </button>
        <button
          type="submit"
          form="plugin-create"
          className="btn btn-primary"
          disabled={saving || empty || details.name.value.trim() === ""}
        >
          {p.create}
        </button>
      </div>
      {leaving &&
        createPortal(
          <ConfirmDialog
            title={p.form.leave}
            body={p.form.leaveBody}
            confirmLabel={p.form.leaveConfirm}
            onCancel={() => setLeaving(null)}
            onConfirm={() => {
              setLeaving(null);
              leaving();
            }}
          />,
          document.body,
        )}
    </>
  );
}
