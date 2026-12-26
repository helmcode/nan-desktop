// IPC for skill folders: import a whole skill from a folder or a zip, add
// or remove the files the skill form does not edit, and list the skills the
// core cannot read. The native dialogs
// open in the core; `null` means the user closed the dialog. Also "Use" and
// "Stop using" on a team skill.

import { invoke } from "@tauri-apps/api/core";
import type { Skill, SkillFileEntry, SkillInput, UnreadableSkill } from "./skills";
import type { CacheView, WireSkill } from "./team";

export type ImportSource = "folder" | "zip";

export type ChatCandidate = { message_id: number; path: string; resources: string[] };

export function listChatCandidates(conversation_id: number): Promise<ChatCandidate[]> {
  return invoke("skills_chat_candidates", { request: { conversation_id } });
}

export type InstallSource =
  | { source: "default"; name: string }
  | { source: ImportSource }
  | { source: "form"; input: SkillInput; conversation_id?: number }
  | { source: "chat"; conversation_id: number; message_id: number; path: string };
export type InstallDraft = Pick<Skill, "name" | "title" | "description" | "instructions"> & {
  draft_id: string;
  files: SkillFileEntry[];
  connected: boolean;
};

export function prepareInstall(request: InstallSource): Promise<InstallDraft | null> {
  return invoke("skills_prepare_install", { request });
}

export function confirmInstall(request: {
  conversation_id?: number;
  draft_id: string;
  project: { project_id: string; grant_id: string } | null;
  connected: boolean;
  replace_id: string | null;
  rename: string | null;
}): Promise<Skill> {
  return invoke("skills_confirm_install", { request });
}

export function discardInstall(draft_id: string): Promise<void> {
  return invoke("skills_discard_install", { request: { draft_id } });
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

/** "Use" on a team skill: the core caches its fetched bundle as a folder
 *  and records it as in use. */
export function startUsingTeamSkill(
  profileId: string, skill: WireSkill, project_ids: string[] | null = null,
): Promise<CacheView> {
  return invoke<CacheView>("skills_team_use", { request: { profile_id: profileId, skill, project_ids } });
}

/** "Stop using" a team skill: the core forgets it is in use and removes its
 *  cached folder and its switch state. */
export function stopUsingTeamSkill(profileId: string, id: string): Promise<CacheView> {
  return invoke<CacheView>("skills_team_stop_using", { request: { profile_id: profileId, id } });
}

export type ProjectSkill = Skill & { approved: boolean };

export function listProjectSkills(project_id: string, grant_id: string) {
  return invoke<ProjectSkill[]>("skills_project_list", { request: { project_id, grant_id } });
}

export function approveProjectSkill(project_id: string, grant_id: string, id: string, connected: boolean) {
  return invoke<void>("skills_project_approve", { request: { project_id, grant_id, id, connected } });
}

export function forgetTeamProject(profileId: string, projectId: string): Promise<CacheView> {
  return invoke<CacheView>("skills_team_forget_project", { profileId, projectId });
}

export type ExportProject = { project_id: string; grant_id: string };

/** Only the native save dialog can choose the destination. False on cancel. */
export function exportSkill(id: string, project: ExportProject | null): Promise<boolean> {
  return invoke("skills_export", { request: { id, project } });
}
