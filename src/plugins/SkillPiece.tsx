// A skill of a plugin: when to use it, its files and its actions.

import type { ReactNode } from "react";
import { IconBook } from "../icons";
import { PieceActions } from "./PieceActions";
import { usePluginStrings } from "./strings";
import type { SkillView } from "./types";

export function SkillPiece({
  skill,
  busy,
  onUse,
  exporting,
  onEdit,
  onRemove,
}: {
  skill: SkillView;
  busy: boolean;
  /** Not given while it can't be used in a chat. */
  onUse?: () => void;
  /** What exports it, if it can be. */
  exporting?: ReactNode;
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
          {onUse && (
            <button type="button" className="btn btn-ghost btn-sm" aria-label={s.useOne(skill.title)} onClick={onUse}>
              {s.use}
            </button>
          )}
          {exporting}
          <PieceActions name={skill.title} busy={busy} onEdit={onEdit} onRemove={onRemove} />
        </div>
      </div>
    </li>
  );
}
