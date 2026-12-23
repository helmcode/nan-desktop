// The renderer side of the core's plugins_* commands
// (src-tauri/src/plugins/commands.rs) and its change event.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ConnectorSaved, Listed, Owner, PluginView, RemovePiece, SaveConnector, SaveSkill } from "./types";

/** Emitted by the core whenever a plugin is created, changed or deleted. */
export const PLUGINS_CHANGED_EVENT = "plugins://changed";

export function listPlugins(): Promise<Listed> {
  return invoke<Listed>("plugins_list");
}

export function getPlugin(owner: Owner): Promise<PluginView> {
  return invoke<PluginView>("plugins_get", { owner });
}

/** Start creating a plugin. */
export function openDraft(): Promise<PluginView> {
  return invoke<PluginView>("plugins_draft_open");
}

/** Forget a plugin being created, with its credentials. */
export function discardDraft(id: string): Promise<void> {
  return invoke<void>("plugins_draft_discard", { request: { id } });
}

export function commitDraft(id: string, name: string, description: string): Promise<PluginView> {
  return invoke<PluginView>("plugins_draft_commit", { request: { id, name, description } });
}

export function updatePlugin(request: {
  id: string;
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

export function setPluginEnabled(id: string, enabled: boolean): Promise<void> {
  return invoke<void>("plugins_set_enabled", { request: { id, enabled } });
}

export function deletePlugin(id: string): Promise<void> {
  return invoke<void>("plugins_delete", { request: { id } });
}

/** Show the plugin's folder in the file manager. */
export function revealPlugin(id: string): Promise<void> {
  return invoke<void>("plugins_reveal", { request: { id } });
}

export function onPluginsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen(PLUGINS_CHANGED_EVENT, () => handler());
}
