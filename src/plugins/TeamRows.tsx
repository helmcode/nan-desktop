// The plugins of the team that the user has in use, among the installed.

import { Switch } from "../components/Switch";
import type { TeamProps } from "../skills/SkillsView";
import type { PluginRoute } from "./PluginScreen";
import { usePluginStrings } from "./strings";
import type { TeamPlugin, Use } from "./teamAdapter";
import { TeamProblemNote, TeamRow } from "./TeamParts";
import { useTeam } from "./useTeam";

export type InUse = { plugin: TeamPlugin; use: Use };

export function TeamRows({ team, rows, onRoute }: { team: TeamProps; rows: readonly InUse[]; onRoute: (route: PluginRoute) => void }) {
  const p = usePluginStrings();
  const s = p.team;
  const { busy, problem, stop, setEnabled } = useTeam(
    team,
    rows.map(({ plugin }) => plugin.id),
  );
  if (rows.length === 0) return null;
  return (
    <>
      {problem && <TeamProblemNote problem={problem} team={team} />}
      <ul className="plugin-list" aria-label={s.origin}>
        {rows.map(({ plugin, use }) => (
          <TeamRow
            key={plugin.id}
            plugin={plugin}
            onRoute={onRoute}
            facts={
              <>
                <span>{s.origin}</span>
                {!use.ready && <span>{s.using}</span>}
              </>
            }
          >
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              aria-label={s.stopOne(plugin.name)}
              disabled={busy(plugin.id)}
              onClick={() => void stop(plugin.id)}
            >
              {s.stop}
            </button>
            <Switch
              label={p.use(plugin.name)}
              checked={use.enabled}
              disabled={busy(plugin.id)}
              onChange={(enabled) => void setEnabled(plugin.id, enabled)}
            />
          </TeamRow>
        ))}
      </ul>
    </>
  );
}
