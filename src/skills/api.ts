// IPC for skill folders: import a whole skill from a folder or a zip, add
// or remove the files the skill form does not edit, and list the skills the
// core cannot read. The native dialogs
// open in the core; `null` means the user closed the dialog.

import { invoke } from "@tauri-apps/api/core";
import type { Skill, UnreadableSkill } from "./skills";

export type ImportSource = "folder" | "zip";

export function importSkill(source: ImportSource): Promise<Skill | null> {
  return invoke<Skill | null>("skills_import", { request: { source } });
}

export function addSkillFiles(id: string): Promise<Skill | null> {
  return invoke<Skill | null>("skills_add_files", { request: { id } });
}

export function removeSkillFile(id: string, path: string): Promise<Skill> {
  return invoke<Skill>("skills_remove_file", { request: { id, path } });
}

/** Whether the model is told about the skill on its own (`team:<id>` for a
 *  team skill). The user can still pick it in the chat either way. */
export function setSkillConnected(id: string, connected: boolean): Promise<void> {
  return invoke<void>("skills_set_connected", { request: { id, connected } });
}

export function listUnreadableSkills(): Promise<UnreadableSkill[]> {
  return invoke<UnreadableSkill[]>("skills_unreadable");
}
