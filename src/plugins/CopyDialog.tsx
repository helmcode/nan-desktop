// Copy a plugin to a project: an independent one, without credentials.

import { useState, type FormEvent } from "react";
import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { copyToProject } from "./api";
import { Dialog } from "./Dialog";
import { Editable } from "./Editable";
import { pluginErrorText } from "./errors";
import { firstWithFolder, ProjectPicker } from "./ProjectPicker";
import { usePluginStrings } from "./strings";
import { ownerOf, type PluginView } from "./types";

export function CopyDialog({
  plugin,
  base,
  projects,
  onCopied,
  onClose,
}: {
  plugin: PluginView;
  /** The version that was on screen when it opened. */
  base: string;
  /** Where it can go. */
  projects: readonly Project[];
  onCopied: (copy: PluginView) => void;
  onClose: () => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const [project, setProject] = useState(() => firstWithFolder(projects));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<unknown>(null);

  const onSubmit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      onCopied(await copyToProject({ owner: ownerOf(plugin), base, project }));
    } catch (err) {
      setError(err);
      setSaving(false);
    }
  };

  return (
    <Dialog title={p.copy.title(plugin.name)} busy={saving} onClose={onClose}>
      <form className="connector-form" onSubmit={(e) => void onSubmit(e)}>
        {projects.length === 0 ? (
          <p>{p.copy.none}</p>
        ) : (
          <Editable disabled={saving}>
            <ProjectPicker project={project} projects={projects} onChange={setProject} />
          </Editable>
        )}
        {error !== null && (
          <p className="inline-error" role="alert">
            {pluginErrorText(t, p, error, "project")}
          </p>
        )}
        <div className="modal-actions">
          <button type="button" className="btn btn-ghost" disabled={saving} onClick={onClose}>
            {p.form.cancel}
          </button>
          <button type="submit" className="btn btn-primary" disabled={saving || project === ""}>
            {p.copy.submit}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
