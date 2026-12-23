// IPC for skills: those that a chat wrote, and "Use" and "Stop using" on a
// team skill.

import { invoke } from "@tauri-apps/api/core";
import type { CacheView, WireSkill } from "./team";

export type ChatCandidate = { message_id: number; path: string; resources: string[] };

export function listChatCandidates(conversation_id: number): Promise<ChatCandidate[]> {
  return invoke("skills_chat_candidates", { request: { conversation_id } });
}

/** Whether the model is told about the skill on its own (`team:<id>` for a
 *  team skill). The user can still pick it in the chat either way. */
export function setSkillConnected(id: string, connected: boolean): Promise<void> {
  return invoke<void>("skills_set_connected", { request: { id, connected } });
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

export function forgetTeamProject(profileId: string, projectId: string): Promise<CacheView> {
  return invoke<CacheView>("skills_team_forget_project", { profileId, projectId });
}
