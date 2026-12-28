import { invoke } from "@tauri-apps/api/core";

export function createChat(profileId: string) {
  return invoke<number>("conversation_create", { profileId });
}

export function bindFolder(profile_id: string, project_id: string, grant_id: string | null) {
  return invoke<void>("projects_bind_folder", { request: { profile_id, project_id, grant_id } });
}

export function resolveFolder(profile_id: string, project_id: string) {
  return invoke<string | null>("projects_resolve_folder", { request: { profile_id, project_id } });
}

export function renameChat(conversationId: number, title: string) {
  return invoke<string>("conversation_rename", { conversationId, title });
}

import type { GrantView } from "../types";
export type Pick = { token: string; path: string };

export function pickFolder(profileId: string) {
  return invoke<Pick | null>("projects_pick_folder", { profileId });
}
export function prepareFolder(profileId: string, title: string, token?: string) {
  return invoke<GrantView>("projects_prepare_folder", { profileId, title, token });
}
