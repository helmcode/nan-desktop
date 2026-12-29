// What the installed plugins give to the open chat: the rows of its "+" menu
// and the skills that it can pick.

import type { Skill } from "../skills/skills";
import { keyOf, ownerOf, takenBy, workingIn, type Installed, type PluginView } from "./types";

export interface ChatPlugins {
  /** Those of the chat's project, also the ones to review. */
  project: PluginView[];
  app: PluginView[];
  /** The folder names of the app's that the project has its own version of. */
  taken: ReadonlySet<string | null>;
  /** Those that can be picked, in the order of the menu. */
  skills: Skill[];
  toReview: boolean;
}

function skillsOf(plugin: PluginView): Skill[] {
  const { name, skills } = plugin;
  const title = skills.length === 1 && skills[0].title === name ? null : name;
  const group = { key: keyOf(ownerOf(plugin)), name, title };
  return skills.flatMap(({ id, ...skill }) =>
    id === null
      ? []
      : [
          {
            ...skill,
            id,
            references: [],
            created_at: plugin.created_at,
            updated_at: plugin.updated_at,
            plugin: group,
          },
        ],
  );
}

/** The project's plugins only work in a chat that uses its folder. */
export function chatPlugins(installed: Installed, project: string | null, usesFolder: boolean): ChatPlugins {
  const all = installed.projects.find((one) => one.project === project)?.plugins ?? [];
  const inside = usesFolder ? all : [];
  const working = [...workingIn(inside, []), ...workingIn(installed.plugins, inside)];
  return {
    project: inside,
    app: installed.plugins,
    taken: takenBy(inside),
    skills: working.flatMap(skillsOf),
    toReview: all.some((plugin) => plugin.approval !== "approved"),
  };
}
