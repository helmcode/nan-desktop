// Skills the core cannot read (a damaged SKILL.md or sidecar, a record that
// does not parse), each with why and a two-step Delete that removes what is
// left of it, and folders no skill owns, shown for information only.

import { useState } from "react";
import { useT } from "../i18n";
import { IconTrash } from "../icons";
import { deleteSkill, skillErrorText, type UnreadableSkill } from "./skills";
import { useArmedDelete } from "./useArmedDelete";

export function UnreadableSkills({ skills, onDeleted }: { skills: UnreadableSkill[]; onDeleted: () => void }) {
  const t = useT();
  const s = t.skills;
  const [error, setError] = useState("");
  const armedDelete = useArmedDelete();
  if (skills.length === 0) return null;

  const remove = async (id: string): Promise<void> => {
    if (!armedDelete.confirm(id)) return;
    setError("");
    try {
      await deleteSkill(id);
      onDeleted();
    } catch {
      setError(s.errors.delete);
    }
  };

  return (
    <div className="skills-unreadable">
      <p className="skill-hint">{s.unreadableHint}</p>
      <ul className="grant-list" aria-label={s.unreadableTitle}>
        {skills.map((skill) => {
          const label = skill.name ?? skill.id ?? "";
          const id = skill.id;
          const armed = id !== null && armedDelete.isArmed(id);
          return (
            <li key={id ?? `folder:${label}`} className="grant-card skill-card" data-reason={skill.reason.code}>
              <div className="skill-text">
                <p className="skill-title">{label}</p>
                <p className="skill-share-note">
                  {id === null ? s.unownedFolder : `${s.unreadableTitle}: ${skillErrorText(t, skill.reason)}`}
                </p>
              </div>
              {id !== null && (
                <div className="grant-actions">
                  <button
                    type="button"
                    className={`btn btn-sm ${armed ? "btn-danger" : "btn-ghost"}`}
                    aria-label={armed ? s.deleteArmedLabel(label) : s.deleteLabel(label)}
                    onClick={() => void remove(id)}
                    onBlur={() => armed && armedDelete.disarm()}
                  >
                    {armed ? s.deleteArmed : <IconTrash size={14} />}
                  </button>
                </div>
              )}
            </li>
          );
        })}
      </ul>
      {error && (
        <p className="inline-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
