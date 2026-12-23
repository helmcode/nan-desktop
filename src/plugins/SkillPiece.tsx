// A skill of a plugin: when to use it, its files and its actions.

import { IconBook, IconPencil, IconTrash } from "../icons";
import { usePluginStrings } from "./strings";
import type { SkillView } from "./types";

export function SkillPiece({
  skill,
  busy,
  onEdit,
  onRemove,
}: {
  skill: SkillView;
  busy: boolean;
  onEdit: () => void;
  /** Not given for the only piece of an installed plugin. */
  onRemove?: () => void;
}) {
  const s = usePluginStrings().piece;
  return (
    <li className="plugin-piece">
      <div className="plugin-piece-head">
        <IconBook size={20} />
        <div className="plugin-text">
          <strong>{skill.title}</strong>
          <span className="skill-hint">{s.skill(skill.files.length)}</span>
          <span className="skill-hint">{skill.description}</span>
        </div>
        <div className="plugin-actions">
          <button
            type="button"
            className="icon-btn"
            aria-label={s.edit(skill.title)}
            title={s.edit(skill.title)}
            disabled={busy}
            onClick={onEdit}
          >
            <IconPencil size={16} />
          </button>
          {onRemove && (
            <button
              type="button"
              className="icon-btn"
              aria-label={s.remove(skill.title)}
              title={s.remove(skill.title)}
              disabled={busy}
              onClick={onRemove}
            >
              <IconTrash size={16} />
            </button>
          )}
        </div>
      </div>
    </li>
  );
}
