// What the user can do to share an installed plugin with the team.

import { useCallback, useMemo } from "react";
import type { TeamProps } from "../skills/SkillsView";
import type { Skill } from "../skills/skills";
import { isServed, remoteNameFor, shareStateFor, type LocalBundle, type ShareState } from "../skills/team";
import { shareBundle } from "./api";
import { errorCode, isStale } from "./errors";
import { asSkill } from "./teamAdapter";
import { appIdOf, type PluginView } from "./types";
import { useFresh } from "./useFresh";

/** What the dialog shows and sends: exactly these files, or none. */
export interface Shareable {
  skill: Skill;
  state: ShareState;
  bundleOf: (name?: string) => Promise<LocalBundle>;
}

export type TeamShare =
  | ({ kind: "ready"; edited: boolean } & Shareable)
  /** It was shared, but what was added since cannot be: the team keeps the
   *  version it has. */
  | { kind: "outgrown" }
  | { kind: "failed"; error: unknown; retry: () => Promise<void> };

/** Null when the plugin is not one that can be shared. `reread` reads the
 *  plugin again, which its files may not match any longer. */
export function useTeamShare(team: TeamProps, plugin: PluginView, reread: () => Promise<void>): TeamShare | null {
  const { skills: rows, links } = team.state.view;
  const ofApp = plugin.scope === "app" ? plugin.skills.flatMap((one) => (one.id === null ? [] : [asSkill(plugin, one)])) : [];
  const alone = plugin.connectors.length === 0 && plugin.skills.length === 1;
  const linked = ofApp.find(({ id }) => rows.some((row) => row.id === links[id]?.remote_id));
  const skill = linked ?? (alone ? ofApp[0] : undefined);
  const link = linked && links[linked.id];

  const readable = alone && skill !== undefined;
  const remoteName = link && linked && remoteNameFor(link, rows, linked);
  const { base } = plugin;
  const id = appIdOf(plugin);
  const read = useCallback(
    async (name?: string): Promise<LocalBundle> => {
      try {
        return await shareBundle(id, base, name);
      } catch (err) {
        if (isStale(err)) await reread();
        throw err;
      }
    },
    [id, base, reread],
  );
  const { value: bundle, error, refresh } = useFresh(
    useMemo(() => (readable ? () => read(remoteName) : null), [readable, read, remoteName]),
  );
  if (!skill) return null;
  const code = errorCode(error);
  if (!readable || code === "not_shareable") {
    const live = rows.some((row) => row.id === link?.remote_id && isServed(row));
    return live ? { kind: "outgrown" } : null;
  }
  if (error !== null) return { kind: "failed", error, retry: refresh };
  if (!bundle) return null;
  return {
    kind: "ready",
    skill,
    state: shareStateFor(skill, team.state.view),
    bundleOf: read,
    edited: link !== undefined && link.sha !== bundle.sha,
  };
}
