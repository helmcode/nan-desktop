// The composer's skill picker (T14/S1): opened by the "Use skill" button or
// by typing "/" at the start of the message. Picking a skill turns it on for
// the open conversation; the composer shows it as a removable pill.

import { useT } from "../i18n";
import { IconBolt, IconPlus } from "../icons";
import { isTeamSkillId } from "./team";
import { isProjectSkill, useProjectSkillStrings } from "./projectStrings";
import type { Skill } from "./skills";

export type SkillPickerProps = {
  /** The skills to offer (already filtered by the "/" query). */
  items: Skill[];
  /** Whether the user has any skill at all (empty vs no match). */
  hasSkills: boolean;
  /** The highlighted option (keyboard). */
  activeIndex: number;
  onPick: (skill: Skill) => void;
  onCreate: () => void;
  /** What the button for the user without skills says, in place of its usual
   *  text and introduction. */
  createLabel?: string;
};

interface Group {
  group: { key: string; title: string } | null;
  options: Skill[];
}

/** The items under the title of their plugin; those next to each other
 *  without one go together. */
function grouped(items: readonly Skill[]): Group[] {
  const groups: Group[] = [];
  for (const skill of items) {
    const { key, title } = skill.plugin ?? { key: "", title: null };
    const last = groups[groups.length - 1];
    if (last && (last.group?.key ?? null) === (title === null ? null : key)) last.options.push(skill);
    else groups.push({ group: title === null ? null : { key, title }, options: [skill] });
  }
  return groups;
}

export function SkillPicker({ items, hasSkills, activeIndex, onPick, onCreate, createLabel }: SkillPickerProps) {
  const t = useT();
  const s = t.skills;
  const labels = useProjectSkillStrings();
  const mixed = items.some((skill) => isProjectSkill(skill) && !skill.plugin);
  const option = (skill: Skill) => {
    const active = items[activeIndex] === skill;
    return (
      <li
        key={skill.id}
        id={`skill-option-${skill.id}`}
        role="option"
        aria-selected={active}
        className={`skill-option${active ? " active" : ""}`}
        // mousedown keeps the composer focused (no blur flash).
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => onPick(skill)}
      >
        <IconBolt size={14} />
        <span className="skill-option-text">
          <span className="skill-option-title">{skill.title}</span>
          <span className="skill-option-description">{skill.description}</span>
        </span>
        {mixed && (
          <span className="skill-badge">
            {isTeamSkillId(skill.id) ? s.team.tabTeam : isProjectSkill(skill) ? labels.project : labels.global}
          </span>
        )}
      </li>
    );
  };
  return (
    <div className="skill-picker">
      <p className="skill-picker-title" id="skill-picker-title">
        {s.pickerLabel}
      </p>
      {items.length > 0 ? (
        <ul className="skill-picker-list" role="listbox" aria-labelledby="skill-picker-title">
          {grouped(items).map(({ group, options }) =>
            group ? (
              <li key={group.key} role="group" aria-label={group.title}>
                <p className="skill-picker-group" aria-hidden="true">
                  {group.title}
                </p>
                <ul className="skill-picker-options" role="none">
                  {options.map(option)}
                </ul>
              </li>
            ) : (
              options.map(option)
            ),
          )}
        </ul>
      ) : (
        <p className="skill-picker-empty">{hasSkills ? s.pickerNoMatch : s.pickerEmpty}</p>
      )}
      {!hasSkills && (
        <>
          {!createLabel && <p className="skill-picker-empty">{s.intro}</p>}
          <button type="button" className="btn btn-ghost btn-sm" onClick={onCreate}>
            <IconPlus size={14} />
            {createLabel ?? s.pickerCreate}
          </button>
        </>
      )}
    </div>
  );
}
