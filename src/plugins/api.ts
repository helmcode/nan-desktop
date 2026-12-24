// The renderer side of the core's plugins_* commands
// (src-tauri/src/plugins/commands.rs) and its change event.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { LocalBundle } from "../skills/team";
import type { Import, Preview } from "./importing";
import type { Review } from "./review";
import type {
  ConnectorSaved,
  Draft,
  InProject,
  Listed,
  Owner,
  PluginError,
  PluginView,
  RemovePiece,
  SaveConnector,
  SaveSkill,
} from "./types";

/** Emitted by the core whenever a plugin is created, changed or deleted. */
export const PLUGINS_CHANGED_EVENT = "plugins://changed";

export function listPlugins(): Promise<Listed> {
  return invoke<Listed>("plugins_list");
}

/** The plugins of these projects. One without a folder is left out. */
export function pluginsInProjects(projects: string[]): Promise<InProject[]> {
  return invoke<InProject[]>("plugins_in_projects", { request: { projects } });
}

/** What the plugin `dir` of the project has, to approve it or not. */
export function reviewPlugin(project: string, dir: string): Promise<Review> {
  return invoke<Review>("plugins_review", { request: { project, dir } });
}

/** Approve the plugin with exactly the files that `sha256` covers. */
export function approvePlugin(project: string, dir: string, sha256: string): Promise<PluginView> {
  return invoke<PluginView>("plugins_approve", { request: { project, dir, sha256 } });
}

/** What sharing the plugin `id` of the app with the team sends. Refused if
 *  its files are no longer those of `base`. */
export async function shareBundle(id: string | null, base: string | null, name?: string): Promise<LocalBundle> {
  if (id === null) throw { code: "not_found" };
  try {
    return await invoke<LocalBundle>("plugins_share_bundle", {
      request: { id, base, name: name ?? null },
    });
  } catch (error) {
    // The dialog knows the refusals of a skill.
    const { code, error: ofSkill } = error as PluginError;
    throw code === "skill" ? ofSkill : error;
  }
}

export function getPlugin(owner: Owner): Promise<PluginView> {
  return invoke<PluginView>("plugins_get", { owner });
}

/** Let the user pick a plugin to import. Null if they cancel. */
export function pickImport(source: "folder" | "file"): Promise<Preview | null> {
  return invoke<Preview | null>("plugins_import_pick", { request: { source } });
}

/** Install a plugin that was picked, as it was then. */
export function commitImport(request: Import): Promise<PluginView> {
  return invoke<PluginView>("plugins_import_commit", { request });
}

/** Start creating a plugin. */
export function openDraft(): Promise<Draft> {
  return invoke<Draft>("plugins_draft_open");
}

/** Forget a plugin being created, with its credentials. */
export function discardDraft(id: string): Promise<void> {
  return invoke<void>("plugins_draft_discard", { request: { id } });
}

/** Create the plugin in the whole app, or in `project`. */
export function commitDraft(request: {
  id: string;
  name: string;
  description: string;
  project: string | null;
}): Promise<PluginView> {
  return invoke<PluginView>("plugins_draft_commit", { request });
}

export function updatePlugin(request: {
  owner: Owner;
  base: string;
  name: string;
  description: string;
}): Promise<PluginView> {
  return invoke<PluginView>("plugins_update", { request });
}

export function savePluginConnector(request: SaveConnector): Promise<ConnectorSaved> {
  return invoke<ConnectorSaved>("plugins_connector_save", { request });
}

/** Resolves to null when the user closes the file dialog. */
export function savePluginSkill(request: SaveSkill): Promise<PluginView | null> {
  return invoke<PluginView | null>("plugins_skill_save", { request });
}

export function removePiece(request: RemovePiece): Promise<PluginView> {
  return invoke<PluginView>("plugins_piece_remove", { request });
}

export function setPluginEnabled(owner: Owner, enabled: boolean): Promise<void> {
  return invoke<void>("plugins_set_enabled", { request: { owner, enabled } });
}

/** Delete the plugin, which must still have the content hash `base` if it is of
 *  a project. */
export function deletePlugin(owner: Owner, base: string | null): Promise<void> {
  return invoke<void>("plugins_delete", { request: { owner, base } });
}

/** Save the version `base` of the plugin, or only its skill `skill`, in a file
 *  that the user picks. Resolves to false if they pick none. */
export function exportPlugin(request: { owner: Owner; base: string; skill: string | null }): Promise<boolean> {
  return invoke<boolean>("plugins_export", { request });
}

/** Write a copy of the version `base` of the plugin in `project`. */
export function copyToProject(request: { owner: Owner; base: string; project: string }): Promise<PluginView> {
  return invoke<PluginView>("plugins_copy_to_project", { request });
}

/** Show the plugin's folder in the file manager. */
export function revealPlugin(owner: Owner): Promise<void> {
  return invoke<void>("plugins_reveal", { request: { owner } });
}

/** Say what the servers of the catalog are for, by address: the descriptions
 *  of the plugins made of older connectors. */
export function describeServers(descriptions: Record<string, string>): Promise<void> {
  return invoke<void>("plugins_describe", { request: { descriptions } });
}

/** Keep the connectors of `projects`, the ones on screen, running. */
export function showProjects(projects: string[]): Promise<void> {
  return invoke<void>("plugins_show_projects", { request: { projects } });
}

/** Forget what the app knows of the plugins of a project deleted from it. */
export function forgetProject(project: string): Promise<void> {
  return invoke<void>("plugins_forget_project", { request: { project } });
}

export function onPluginsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen(PLUGINS_CHANGED_EVENT, () => handler());
}
