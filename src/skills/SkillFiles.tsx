// The files of a skill that the form does not edit (scripts, data, images
// and references the team library cannot carry): listed with their size,
// added with the native picker and removed one by one. Each change is saved
// at once, apart from the form's Save.

import { useState } from "react";
import { useT } from "../i18n";
import { IconFile, IconPlus, IconX } from "../icons";
import { addSkillFiles, removeSkillFile } from "./api";
import { folderErrorText, formatBytes, type Skill } from "./skills";

export function SkillFiles({ skill, onUpdated }: { skill: Skill; onUpdated: (skill: Skill) => void }) {
  const t = useT();
  const s = t.skills;
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const files = skill.files ?? [];
  const ignored = skill.ignored ?? [];

  const run = async (job: () => Promise<Skill | null>): Promise<void> => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const updated = await job();
      if (updated) onUpdated(updated);
    } catch (err) {
      setError(folderErrorText(t, err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="skill-field">
      <span className="skill-label">{s.otherFilesLabel}</span>
      <span className="skill-hint">{s.otherFilesHint}</span>
      {files.length > 0 && (
        <ul className="skill-files" aria-label={s.otherFilesLabel}>
          {files.map((file) => (
            <li key={file.path} className="skill-file">
              <IconFile size={14} />
              <span className="skill-file-name">{file.path}</span>
              <span className="skill-hint">{formatBytes(file.bytes)}</span>
              <button
                type="button"
                className="icon-btn"
                aria-label={s.removeFile(file.path)}
                title={s.removeFile(file.path)}
                disabled={busy}
                onClick={() => void run(() => removeSkillFile(skill.id, file.path))}
              >
                <IconX size={14} />
              </button>
            </li>
          ))}
        </ul>
      )}
      {ignored.length > 0 && (
        <span className="skill-hint" title={ignored.join("\n")}>
          {s.ignoredFiles(ignored.length)}
        </span>
      )}
      <div>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          disabled={busy}
          onClick={() => void run(() => addSkillFiles(skill.id))}
        >
          <IconPlus size={14} />
          {s.addOtherFiles}
        </button>
      </div>
      {error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
