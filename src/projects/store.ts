// Links hold only identifiers. Resolve paths and captions from the active
// account's library when the project opens, never from renderer storage.
export const kinds = ["project", "chat", "image", "video", "file"] as const;
export type Kind = typeof kinds[number];
export type Link = { kind: Kind; id: string };
export type Project = { id: string; title: string; links: Link[]; folderGrantId?: string };

function titleKey(title: string): string {
  // Fold both forms of sharp S to SS and both Greek sigmas to Σ.
  // Dotless ı stays distinct from i under locale-independent case folding.
  return title.normalize("NFKC").trim().toLowerCase()
    .replace(/[^ı]+/gu, part => part.toUpperCase()).normalize("NFKC");
}

export function hasProjectTitle(projects: Project[], title: string, exceptId: string | null = null): boolean {
  if (!title) return false;
  const candidate = titleKey(title);
  return projects.some(p => p.id !== exceptId && titleKey(p.title) === candidate);
}

function key(profileId: string, realm: string) {
  if (!profileId || !realm) throw Error("No active account");
  return `helmcode.projects.v1:${profileId}:${realm}`;
}

function validProject(item: Project): boolean {
  return typeof item?.id === "string" && !!item.id && typeof item.title === "string" && !!item.title.trim()
    && (item.folderGrantId === undefined || (typeof item.folderGrantId === "string" && !!item.folderGrantId.trim()))
    && Array.isArray(item.links) && item.links.every((link) =>
      kinds.includes(link?.kind) && typeof link.id === "string" && !!link.id);
}

export function readProjects(profileId: string, realm: string): Project[] | null {
  try {
    const rows = JSON.parse(localStorage.getItem(key(profileId, realm)) ?? "[]");
    return Array.isArray(rows) && rows.every(validProject) ? rows : null;
  } catch {
    return null;
  }
}

export function writeProjects(profileId: string, realm: string, projects: Project[]): boolean {
  try {
    localStorage.setItem(key(profileId, realm), JSON.stringify(projects));
    return true;
  } catch {
    return false;
  }
}
