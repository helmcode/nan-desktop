// Create a plugin: its name, its description, its pieces and where it is
// installed. Nothing is installed until "Create plugin"; leaving with pieces
// added asks first.

import { useState, type FormEvent } from "react";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { Destination, type Target } from "./Destination";
import { DetailsFields } from "./DetailsFields";
import { Editable } from "./Editable";
import { PluginPieces } from "./PluginPieces";
import { useLeaveDialog } from "./useLeaveDialog";
import { usePluginStrings } from "./strings";
import { errorCode, pluginErrorText } from "./errors";
import { pieceCount, type PluginView, type Seed } from "./types";
import { useDetails } from "./useDetails";
import { usePluginDraft, type PluginDraft } from "./usePluginDraft";

interface Props {
  plugins: readonly PluginView[];
  projects: readonly Project[];
  /** The project it was opened from, if any. */
  project: string | null;
  /** The skill it starts with, if any. */
  seed: Seed | null;
  onCreated: (plugin: PluginView) => void;
  onCancel: () => void;
}

export function CreatePlugin(props: Props) {
  const p = usePluginStrings();
  const draft = usePluginDraft(props.seed);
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
  projects,
  project,
  seed,
  draft,
  plugin,
  onCreated,
  onCancel,
}: Props & { draft: PluginDraft; plugin: PluginView }) {
  const t = useT();
  const p = usePluginStrings();
  const { details, filled, set } = useDetails(plugin);
  const [choice, setTarget] = useState<Target>({ kind: "app" });
  const target: Target = project === null ? choice : { kind: "project", project };
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const empty = pieceCount(plugin) === 0;
  const { unseeded } = draft;
  /** The text of a chat that the user has to complete or correct. */
  const text = unseeded && seed?.kind === "text" ? { ...seed, error: unseeded.error } : null;
  /** The skill of the chat that could not be added. */
  const missing = unseeded !== null && seed?.kind === "chat" && empty;
  const [question, leave] = useLeaveDialog(!empty, saving, { title: p.form.leave, body: p.form.leaveBody });

  const create = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      const [name, description] = [details.name.value.trim(), details.description.value.trim()];
      onCreated(await draft.commit(name, description, target.kind === "app" ? null : target.project));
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
          <DetailsFields autoFocus name={details.name.value} description={details.description.value} onChange={set} />
        </Editable>
        {filled && <p className="skill-hint">{p.form.filled}</p>}
      </form>
      <Editable disabled={saving}>
        {missing && (
          <p className="inline-error" role="alert">
            {errorCode(unseeded.error) === "not_found"
              ? p.form.chatSkillGone
              : pluginErrorText(t, p, unseeded.error, "draft")}
          </p>
        )}
        <PluginPieces plugin={plugin} plugins={plugins} refresh={draft.refresh} text={text} />
        {project === null && <Destination target={target} projects={projects} onChange={setTarget} />}
      </Editable>
      {error !== null && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, error, target.kind)}
        </p>
      )}
      <div className="plugin-actions plugin-form-actions">
        <button
          type="button"
          className="btn btn-ghost"
          disabled={saving}
          onClick={() => leave(onCancel)}
        >
          {p.form.cancel}
        </button>
        <button
          type="submit"
          form="plugin-create"
          className="btn btn-primary"
          disabled={
            saving || empty || details.name.value.trim() === "" || (target.kind === "project" && target.project === "")
          }
        >
          {p.create}
        </button>
      </div>
      {question}
    </>
  );
}
