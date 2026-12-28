import { invoke } from "@tauri-apps/api/core";
import type { GrantView } from "../types";
import { listen } from "@tauri-apps/api/event";
import type { Project } from "./store";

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

export type Pick = { token: string; path: string };

export function pickFolder(profileId: string) {
  return invoke<Pick | null>("projects_pick_folder", { profileId });
}
export function prepareFolder(profileId: string, title: string, token?: string) {
  return invoke<GrantView>("projects_prepare_folder", { profileId, title, token });
}

export type ProjectFile = { name: string; size: number; token?: string };

export const pickFiles = (profileId: string) => invoke<ProjectFile[]>("projects_pick_files", { profileId });

export function syncFiles(profile_id: string, project: Project, tokens: string[]) {
  return invoke<string[]>("projects_files", {
    request: { profile_id, project_id: project.id, grant_id: project.folderGrantId },
    tokens, names: (project.files ?? []).map(f => f.name),
  });
}

export function targetDrops(target: { id: string; profile: string; composer?: number[] } | null) {
  return invoke("projects_drop_target", { target });
}

export function listenFiles(handle: (id: string, files: ProjectFile[] | null) => void) {
  return listen<[string, ProjectFile[] | null]>("projects://files", event => handle(...event.payload));
}

export async function releaseFolder(profileId: string, grantId: string | null) {
  if (grantId?.startsWith("project-folder-")) {
    await invoke("projects_release_folder", { profileId, grantId });
  }
}
