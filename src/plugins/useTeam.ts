// Using and leaving the plugins of the team.

import { useEffect } from "react";
import { setSkillConnected, stopUsingTeamSkill } from "../skills/api";
import { withTeamConnected } from "../skills/connected";
import type { TeamProps } from "../skills/SkillsView";
import { problemForError, startUsingTeamSkill, TEAM_PREFIX, type CacheView, type TeamProblem } from "../skills/team";
import { withUseOf } from "./teamState";
import { forgetProblem, reportProblem, useTeamWork, workOn } from "./teamWork";
import { useTeamAnswer } from "./useTeamAnswer";

type Done = { view: CacheView } | { apply: (view: CacheView) => CacheView } | { problem: TeamProblem };

export interface TeamActions {
  /** Whether the plugin `id` has a change under way, started here or not. */
  busy: (id: string) => boolean;
  /** Why the last change to one of `ids` failed. */
  problem: TeamProblem | null;
  /** Why the last change to the plugin `id` failed. */
  problemOf: (id: string) => TeamProblem | null;
  /** Use it in the whole app (null) or only in these projects. Whether it
   *  went through. */
  use: (id: string, projects: string[] | null) => Promise<boolean>;
  stop: (id: string) => Promise<unknown>;
  setEnabled: (id: string, enabled: boolean) => Promise<unknown>;
}

/** `ids` are the plugins on the screen. */
export function useTeam(team: TeamProps, ids: readonly string[]): TeamActions {
  const { profileId, state, onState } = team;
  const { working, problems } = useTeamWork();
  const answer = useTeamAnswer(team);
  const failed = [...problems.keys()].filter((id) => ids.includes(id)).pop();
  // It is over once it was seen and the screen closes or shows another one.
  useEffect(() => (failed === undefined ? undefined : () => forgetProblem(failed)), [failed]);

  const run = async (id: string, job: () => Promise<Done>): Promise<boolean> => {
    const went = await workOn(id, async () => {
      if (failed !== undefined) forgetProblem(failed);
      forgetProblem(id);
      const done = await job().catch((error: unknown) => ({ problem: problemForError(error) }));
      if ("problem" in done) {
        reportProblem(id, done.problem);
        return false;
      }
      if ("apply" in done) onState((prev) => ({ ...prev, view: done.apply(prev.view) }));
      else answer(state.view, (view) => withUseOf(view, done.view, id));
      return true;
    });
    return went ?? false;
  };

  return {
    busy: (id) => working.has(id),
    problem: (failed !== undefined && problems.get(failed)) || null,
    problemOf: (id) => problems.get(id) ?? null,
    use: (id, projects) => run(id, () => startUsingTeamSkill(profileId, id, projects)),
    stop: (id) => run(id, async () => ({ view: await stopUsingTeamSkill(profileId, id) })),
    setEnabled: (id, enabled) =>
      run(id, async () => {
        await setSkillConnected(`${TEAM_PREFIX}${id}`, enabled);
        return { apply: (view) => withTeamConnected(view, id, enabled) };
      }),
  };
}
