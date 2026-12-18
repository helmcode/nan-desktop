// The "View skills" entry of the composer's "+" menu. Its submenu lists the
// user's skills and the team skills in use, each with a switch for whether
// the assistant sees it on its own (the same "Connected" choice as on the
// skill's card), then "New skill" and "Manage skills".

import { useT } from "../i18n";
import { IconBolt, IconBook, IconGear, IconPlus } from "../icons";
import { Submenu, SubmenuAction, SubmenuNote, SubmenuSeparator, SubmenuSwitch } from "../composer/Submenu";
import { isTeamConnected } from "./connected";
import type { Skill } from "./skills";
import { TEAM_PREFIX, usableTeamSkills, type CacheView } from "./team";
import { isProjectSkill, useProjectSkillStrings } from "./projectStrings";
import { useConnectedToggle } from "./useConnectedToggle";

export type SkillsMenu = {
  /** The user's own skills. */
  skills: Skill[];
  /** The team cache: its skills in use are listed after the user's own. */
  team: CacheView;
  /** The core stored a new connected state for the skill `id`. */
  onConnected: (id: string, connected: boolean) => void;
  onProjectConnected?: (id: string, connected: boolean) => Promise<void>;
  onCreate: () => void;
  onManage: () => void;
};

type Row = { skill: Skill; team: boolean; connected: boolean };

function rowsFor(skills: Skill[], team: CacheView): Row[] {
  return [
    ...skills.map((skill) => ({ skill, team: false, connected: skill.connected !== false })),
    ...usableTeamSkills(team).map((skill) => ({
      skill,
      team: true,
      connected: isTeamConnected(team, skill.id.slice(TEAM_PREFIX.length)),
    })),
  ];
}

export function SkillsSubmenu({ disabled, ...menu }: SkillsMenu & { disabled: boolean }) {
  const t = useT();
  return (
    <Submenu icon={<IconBook size={18} />} label={t.composerAdd.skills} disabled={disabled}>
      {(focusFirst) => <SkillsList {...menu} focusFirst={focusFirst} />}
    </Submenu>
  );
}

function SkillsList({ skills, team, onConnected, onProjectConnected, onCreate, onManage, focusFirst }: SkillsMenu & { focusFirst: boolean }) {
  const s = useT().skills;
  const labels = useProjectSkillStrings();
  const mixed = skills.some(isProjectSkill);
  const rows = rowsFor(skills, team);
  const titleCounts = new Map<string, number>();
  for (const { skill } of rows) {
    titleCounts.set(skill.title, (titleCounts.get(skill.title) ?? 0) + 1);
  }
  return (
    <>
      {rows.length === 0 && <SubmenuNote>{s.emptyTitle}</SubmenuNote>}
      {rows.map((row, index) => (
        <SkillRow
          key={row.skill.id}
          row={row}
          aside={row.team ? s.team.tabTeam : mixed ? (isProjectSkill(row.skill) ? labels.project : labels.global) : undefined}
          persist={onProjectConnected}
          showName={titleCounts.get(row.skill.title) !== 1}
          autoFocus={focusFirst && index === 0}
          onChanged={(connected) => onConnected(row.skill.id, connected)}
        />
      ))}
      <SubmenuSeparator />
      <SubmenuAction
        icon={<IconPlus size={18} />}
        label={s.newSkill}
        autoFocus={focusFirst && rows.length === 0}
        onClick={onCreate}
      />
      <SubmenuAction icon={<IconGear size={18} />} label={s.manage} onClick={onManage} />
    </>
  );
}

function SkillRow({
  row,
  aside,
  persist,
  showName,
  autoFocus,
  onChanged,
}: {
  row: Row;
  aside?: string;
  persist?: SkillsMenu["onProjectConnected"];
  showName: boolean;
  autoFocus: boolean;
  onChanged: (connected: boolean) => void;
}) {
  const s = useT().skills;
  const project = isProjectSkill(row.skill);
  const { busy, failed, toggle } = useConnectedToggle(
    row.skill.id, project ? undefined : onChanged, project ? persist : undefined,
  );
  return (
    <>
      <SubmenuSwitch
        icon={<IconBolt size={18} />}
        label={row.skill.title}
        detail={showName ? row.skill.name : undefined}
        aside={aside}
        disabled={project && !persist}
        on={row.connected}
        busy={busy}
        autoFocus={autoFocus}
        onClick={() => void toggle(!row.connected)}
      />
      {failed && <SubmenuNote warning>{s.connectedError}</SubmenuNote>}
    </>
  );
}
