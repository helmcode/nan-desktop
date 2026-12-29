// Import a plugin from a folder or a zip: pick it, see what would be added
// and what not, and choose where. The core installs exactly what it read.

import { useState, type FormEvent } from "react";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { commitImport, pickImport } from "./api";
import { Destination, type Target } from "./Destination";
import { DetailsFields } from "./DetailsFields";
import { Editable } from "./Editable";
import { errorCode, pluginErrorText } from "./errors";
import { ImportedPieces } from "./ImportedPieces";
import type { Preview } from "./importing";
import { visible } from "./review";
import { usePluginStrings } from "./strings";
import { MAX_PLUGIN_DESCRIPTION, type PluginView } from "./types";
import { useLeaveDialog } from "./useLeaveDialog";

interface Props {
  plugins: readonly PluginView[];
  projects: readonly Project[];
  /** The project it was opened from, if any. */
  project: string | null;
  onImported: (plugin: PluginView) => void;
  onCancel: () => void;
}

export function ImportPlugin(props: Props) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.import;
  const [preview, setPreview] = useState<Preview | null>(null);
  const [picking, setPicking] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const pick = async (source: "folder" | "file"): Promise<void> => {
    setPicking(true);
    setProblem(null);
    try {
      setPreview(await pickImport(source));
    } catch (err) {
      setProblem(pluginErrorText(t, p, err));
    } finally {
      setPicking(false);
    }
  };

  if (preview) {
    return (
      <ImportForm
        {...props}
        preview={preview}
        onExpired={() => {
          setPreview(null);
          setProblem(s.expired);
        }}
      />
    );
  }
  return (
    <>
      <h1>{s.title}</h1>
      <p>{s.hint}</p>
      <div className="plugin-actions">
        {(["folder", "file"] as const).map((source) => (
          <button
            key={source}
            type="button"
            className="btn btn-secondary"
            disabled={picking}
            onClick={() => void pick(source)}
          >
            {source === "folder" ? s.pickFolder : s.pickZip}
          </button>
        ))}
      </div>
      {picking && <p role="status">{p.loading}</p>}
      {problem !== null && (
        <p className="inline-error" role="alert">
          {problem}
        </p>
      )}
    </>
  );
}

/** What was picked takes the place of the button that had the focus. */
const focus = (title: HTMLElement | null): void => title?.focus();

function ImportForm({
  plugins,
  projects,
  project,
  preview,
  onImported,
  onCancel,
  onExpired,
}: Props & { preview: Preview; onExpired: () => void }) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.import;
  const [details, setDetails] = useState({ name: preview.name, description: preview.description ?? "" });
  const [when, setWhen] = useState<Record<string, string>>({});
  const [choice, setTarget] = useState<Target>({ kind: "app" });
  const target: Target = project === null ? choice : { kind: "project", project };
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const { id, undescribed } = preview;
  const changed =
    details.name !== preview.name ||
    details.description !== (preview.description ?? "") ||
    Object.values(when).some((text) => text !== "");
  const [question, leave] = useLeaveDialog(changed, saving, { title: s.leave, body: s.leaveBody });
  const incomplete =
    details.name.trim() === "" ||
    undescribed.some((name) => (when[name] ?? "").trim() === "") ||
    (target.kind === "project" && target.project === "");

  const install = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    if (id === null) return;
    setSaving(true);
    setError(null);
    try {
      onImported(
        await commitImport({
          id,
          name: details.name.trim(),
          description: details.description.trim(),
          when,
          project: target.kind === "app" ? null : target.project,
        }),
      );
    } catch (err) {
      if (errorCode(err) === "not_found") return onExpired();
      setError(err);
      setSaving(false);
    }
  };

  return (
    <>
      <h1 ref={focus} tabIndex={-1}>
        {s.titleOf(visible(preview.name))}
      </h1>
      {id === null ? <p>{s.unusable}</p> : preview.source === "claude" && <p>{s.claude}</p>}
      {id !== null && (
        <form id="plugin-import" className="plugin-section" onSubmit={(e) => void install(e)}>
          <Editable disabled={saving}>
            <DetailsFields
              {...details}
              onChange={(field, value) => setDetails((prev) => ({ ...prev, [field]: value }))}
            />
            {undescribed.map((name) => (
              <label key={name} className="artifact-field">
                <span className="artifact-label">
                  {s.when(visible(preview.skills.find((skill) => skill.name === name)?.title ?? name))}
                </span>
                <input
                  type="text"
                  className="text-input"
                  value={when[name] ?? ""}
                  maxLength={MAX_PLUGIN_DESCRIPTION}
                  onChange={(e) => setWhen((prev) => ({ ...prev, [name]: e.target.value }))}
                />
                <span className="skill-hint">{p.skill.whenHint}</span>
              </label>
            ))}
          </Editable>
        </form>
      )}
      <ImportedPieces preview={preview} plugins={plugins} />
      {id !== null && (
        <Editable disabled={saving}>
          {project === null && <Destination target={target} projects={projects} onChange={setTarget} />}
        </Editable>
      )}
      {error !== null && (
        <p className="inline-error" role="alert">
          {pluginErrorText(t, p, error, target.kind)}
        </p>
      )}
      <div className="plugin-actions plugin-form-actions">
        <button type="button" className="btn btn-ghost" disabled={saving} onClick={() => leave(onCancel)}>
          {p.form.cancel}
        </button>
        {id !== null && (
          <button type="submit" form="plugin-import" className="btn btn-primary" disabled={saving || incomplete}>
            {s.title}
          </button>
        )}
      </div>
      {question}
    </>
  );
}
