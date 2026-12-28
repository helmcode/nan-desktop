import { ENTERPRISE_PROFILE } from "../artifacts/artifacts";
import type { Project } from "./store";

type Choice = { id: string; enabled: boolean };
export type Choices = Record<number, Choice>;

export function activeProject(rows: Project[], chat: number | null, map: Choices) {
  if (chat === null) return;
  const candidates = rows.filter(p => p.conversationIds.includes(chat));
  return candidates.length === 1 ? candidates[0] : candidates.find(p => p.id === map[chat]?.id);
}

export function markProject(map: Choices, chat: number, project: Project, enabled = map[chat]?.id === project.id ? map[chat].enabled : true): Choices {
  return { ...map, [chat]: {id: project.id, enabled} };
}

export function effectiveFolders(manual: string[], project?: Project, choice?: Choice): string[] {
  const grant = project?.folderGrantId;
  return grant && (choice?.id !== project?.id || choice?.enabled) && !manual.includes(grant)
    ? [...manual, grant] : manual;
}

export function projectScope(profile: string | null, realm: string, org?: string) {
  if (!profile || !realm) return "";
  if (profile !== ENTERPRISE_PROFILE) return realm;
  return org && org !== "00000000-0000-0000-0000-000000000000" ? realm + ":" + org : "";
}
