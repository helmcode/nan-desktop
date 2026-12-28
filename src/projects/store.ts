export type Project = { id: string; title: string; conversationIds: number[]; lastUsed?: number; instructions?: string; files?: {name: string; size: number}[]; folderGrantId?: string };

function byUsage(a: Project, b: Project) {
  return (b.lastUsed ?? 0) - (a.lastUsed ?? 0);
}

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

function key(profileId: string, realm: string, version: number) {
  if (!profileId || !realm) throw Error("No active account");
  return `helmcode.projects.v${version}:${profileId}:${realm}`;
}

function validProject(item: Project): boolean {
  return typeof item?.id === "string" && !!item.id && typeof item.title === "string" && !!item.title.trim()
    && (item.folderGrantId === undefined || (typeof item.folderGrantId === "string" && !!item.folderGrantId.trim()))
    && (item.instructions === undefined || typeof item.instructions === "string")
    && (item.files === undefined || (Array.isArray(item.files) && item.files.every(f =>
      typeof f?.name === "string" && !!f.name && Number.isFinite(f.size) && f.size >= 0)))
    && Array.isArray(item.conversationIds) && item.conversationIds.every(id => Number.isSafeInteger(id) && id > 0);
}

type Legacy = Omit<Project, "conversationIds"> & { links: { kind: string; id: string }[] };

function migrate({ id, title, folderGrantId, links }: Legacy): Project {
  const conversations = links
    .filter(link => link?.kind === "chat" && typeof link.id === "string" && /^[1-9][0-9]*$/.test(link.id))
    .map(link => Number(link.id)).filter(Number.isSafeInteger);
  return { id, title, folderGrantId, conversationIds: [...new Set(conversations)] };
}

export function readProjects(profileId: string, realm: string): Project[] | null {
  try {
    const current = localStorage.getItem(key(profileId, realm, 2));
    if (current !== null) {
      const rows = JSON.parse(current);
      return Array.isArray(rows) && rows.every(validProject) ? rows.sort(byUsage) : null;
    }
    const previous = localStorage.getItem(key(profileId, realm, 1));
    if (previous === null) return [];
    const rows: Project[] = JSON.parse(previous).map(migrate);
    if (!rows.every(validProject)) return null;
    // Keep the library readable when there is only room for the original.
    writeProjects(profileId, realm, rows);
    return rows;
  } catch {
    return null;
  }
}

export function writeProjects(profileId: string, realm: string, projects: Project[]): boolean {
  try {
    if (!projects.every(validProject)) return false;
    const target = key(profileId, realm, 2);
    const encoded = JSON.stringify(projects);
    localStorage.setItem(target, encoded);
    return localStorage.getItem(target) === encoded;
  } catch {
    return false;
  }
}
