// The team library as plugins. What the server shares is one skill with its
// title and description, so each of its rows is a plugin with that skill and
// no connector.

import { isTeamConnected } from "../skills/connected";
import type { Skill } from "../skills/skills";
import { isAdopted, isBundleCached, isServed, teamLibrary, type CacheView, type TeamMeta } from "../skills/team";
import type { PluginView, SkillView } from "./types";

export interface TeamPlugin {
  id: string;
  name: string;
  description: string;
  /** When the version that the team uses was published. */
  updated: string;
  publisher: string;
  connectors: never[];
  skills: Array<{ title: string }>;
  /** The row it comes from. */
  meta: TeamMeta;
}

function asPlugin(meta: TeamMeta): TeamPlugin {
  return {
    id: meta.id,
    name: meta.title,
    description: meta.description,
    updated: meta.updated_at,
    publisher: meta.author_name,
    connectors: [],
    skills: [{ title: meta.title }],
    meta,
  };
}

/** Those that others shared, featured first. */
export function fromOthers(view: CacheView): TeamPlugin[] {
  return teamLibrary(view)
    .filter((meta) => !meta.mine)
    .map(asPlugin);
}

/** Those that the user shared, whatever their status. */
export function sharedByUser(view: CacheView): TeamPlugin[] {
  return view.skills.filter((meta) => meta.mine).map(asPlugin);
}

export function findTeamPlugin(view: CacheView, id: string): TeamPlugin | null {
  const meta = view.skills.find((row) => row.id === id && (row.mine || isServed(row)));
  return meta ? asPlugin(meta) : null;
}

export interface Use {
  /** The projects it is used in; null is the whole app. */
  projects: readonly string[] | null;
  enabled: boolean;
  /** Its files are here, so chats can use it. */
  ready: boolean;
}

/** How the user uses the plugin, or null if they do not. */
export function usageOf(view: CacheView, { id, meta }: TeamPlugin): Use | null {
  if (!isServed(meta) || !isAdopted(view, id)) return null;
  return {
    projects: view.project_ids?.[id] ?? null,
    enabled: isTeamConnected(view, id),
    ready: isBundleCached(view, meta),
  };
}

/** The installed plugin that the user shares as `plugin`. */
export function sourceOf(view: CacheView, { id }: TeamPlugin, installed: readonly PluginView[]): PluginView | null {
  const isSource = (skill: SkillView): boolean => skill.id !== null && view.links[skill.id]?.remote_id === id;
  return installed.find((plugin) => plugin.scope === "app" && plugin.skills.some(isSource)) ?? null;
}

/** The plugins in use, without those whose own copy the core uses instead. */
export function inUse(view: CacheView, installed: readonly PluginView[]): Array<{ plugin: TeamPlugin; use: Use }> {
  return teamLibrary(view).flatMap((meta) => {
    const plugin = asPlugin(meta);
    const use = usageOf(view, plugin);
    return use && !(meta.mine && sourceOf(view, plugin, installed)) ? [{ plugin, use }] : [];
  });
}

const REFERENCES = "references/";

/** A skill of `plugin` as the team library's functions take it. The core
 *  reads the content of its files when it is shared. */
export function asSkill(plugin: PluginView, skill: SkillView): Skill {
  const { name, title, description, instructions } = skill;
  return {
    id: skill.id ?? "",
    name,
    title,
    description,
    instructions,
    references: skill.files
      .filter((file) => file.path.startsWith(REFERENCES))
      .map((file) => ({ name: file.path.slice(REFERENCES.length), content: "" })),
    created_at: plugin.created_at,
    updated_at: plugin.updated_at,
  };
}
