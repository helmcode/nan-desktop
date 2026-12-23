// What the installed plugins give to the open chat: the rows of its "+" menu
// and the skills that it can pick.

import type { Skill } from "../skills/skills";
import { keyOf, ownerOf, takenBy, workingIn, type Installed, type PluginView } from "./types";

/** With more active tools than these, the model starts picking worse: the
 *  `TOOL_WARNING_LIMIT` of the core. */
export const TOOL_WARNING_LIMIT = 40;

export interface ChatPlugins {
  /** Those of the chat's project, also the ones to review. */
  project: PluginView[];
  app: PluginView[];
  /** The folder names of the app's that the project has its own version of. */
  taken: ReadonlySet<string | null>;
  /** Those that can be picked, in the order of the menu. */
  skills: Skill[];
  /** The active tools of all of them. */
  tools: number;
  toReview: boolean;
}

function skillsOf(plugin: PluginView): Skill[] {
  const { name, skills } = plugin;
  const title = skills.length === 1 && skills[0].title === name ? null : name;
  const group = { key: keyOf(ownerOf(plugin)), name, title };
  return skills.flatMap(({ id, manual, ...skill }) =>
    id === null
      ? []
      : [
          {
            ...skill,
            id,
            connected: !manual,
            references: [],
            created_at: plugin.created_at,
            updated_at: plugin.updated_at,
            plugin: group,
          },
        ],
  );
}

/** How many tools the plugin gives to the model. */
function toolsOf(plugin: PluginView): number {
  return plugin.connectors
    .filter((connector) => connector.status.state === "connected")
    .reduce((total, connector) => total + connector.tools.filter((tool) => tool.enabled).length, 0);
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
    tools: working.reduce((total, plugin) => total + toolsOf(plugin), 0),
    toReview: all.some((plugin) => plugin.approval !== "approved"),
  };
}
