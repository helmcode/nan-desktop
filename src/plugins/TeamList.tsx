// The Team tab: the plugins that the team shares and those that the user
// shared.

import { useT } from "../i18n";
import type { Project } from "../projects/store";
import { teamProblemText, type TeamProps } from "../skills/SkillsView";
import { isServed } from "../skills/team";
import type { PluginRoute } from "./PluginScreen";
import { usePluginStrings } from "./strings";
import { fromOthers, sharedByUser, sourceOf, usageOf, type TeamPlugin } from "./teamAdapter";
import { TeamProblemNote, TeamRow } from "./TeamParts";
import type { PluginView } from "./types";
import { UseTeamPlugin } from "./UseTeamPlugin";
import { useTeam } from "./useTeam";

export function TeamList({
  team,
  plugins,
  projects,
  onRoute,
}: {
  team: TeamProps;
  /** The installed plugins, to know which ones the user already has. */
  plugins: readonly PluginView[];
  projects: readonly Project[];
  onRoute: (route: PluginRoute) => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.team;
  const actions = useTeam(
    team,
    team.state.view.skills.map(({ id }) => id),
  );
  const { view, problem } = team.state;
  if (problem === "disabled") return <p>{teamProblemText(t, problem)}</p>;
  const others = fromOthers(view);
  const own = sharedByUser(view);

  const row = (plugin: TeamPlugin) => {
    const use = usageOf(view, plugin);
    const usable = isServed(plugin.meta) && !(plugin.meta.mine && sourceOf(view, plugin.id, plugins));
    return (
      <TeamRow
        key={plugin.id}
        plugin={plugin}
        onRoute={onRoute}
        facts={use && usable && <span>{use.ready ? s.inUse : s.using}</span>}
      >
        {usable && !use && <UseTeamPlugin plugin={plugin} use={null} projects={projects} actions={actions} />}
      </TeamRow>
    );
  };

  return (
    <>
      {problem && <TeamProblemNote problem={problem} team={team} onRetry={team.onRetry} />}
      {actions.problem && <TeamProblemNote problem={actions.problem} team={team} />}
      {others.length > 0 ? (
        <ul className="plugin-list" aria-label={s.title}>
          {others.map(row)}
        </ul>
      ) : (
        !problem && <p>{s.empty}</p>
      )}
      {own.length > 0 && (
        <section className="plugin-section" aria-label={s.own}>
          <h2>{s.own}</h2>
          <ul className="plugin-list" aria-label={s.own}>
            {own.map(row)}
          </ul>
        </section>
      )}
    </>
  );
}
