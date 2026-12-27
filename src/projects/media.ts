import { baseName } from "../chat/autoOpen";
import type { ChatMessageRow } from "../types";

type MediaRow = Pick<ChatMessageRow, "id" | "conversation_id" | "content" | "artifacts" | "media_path" | "attachments">;
type MediaItem = { id: string; title: string; path: string };

export function messageImages(row: MediaRow): MediaItem[] {
  const prefix = `${row.conversation_id}:${row.id}:`;
  const images: MediaItem[] = [];
  if (row.media_path) {
    images.push({ id: prefix + "main", title: row.content || baseName(row.media_path), path: row.media_path });
  }
  for (const file of row.attachments ?? []) {
    if (file.kind === "image" && file.path) images.push({ id: prefix + file.id, title: file.name, path: file.path });
  }
  row.artifacts?.forEach((file, i) => {
    if (file.kind === "image" && file.path && file.path !== row.media_path) {
      images.push({ id: prefix + "result" + i, title: baseName(file.path), path: file.path });
    }
  });
  return images;
}

// A sync can replace text rows and change their ids. Multiple writes
// to one path in a chat refer to the same file. Resolve only against
// paths returned by the active library, never from renderer storage.
export async function projectFileId(row: Pick<ChatMessageRow, "conversation_id">, path: string) {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(path));
  const digest = Array.from(new Uint8Array(bytes), byte => byte.toString(16).padStart(2, "0")).join("");
  return `${row.conversation_id}:${digest}`;
}

export async function messageFiles(row: MediaRow): Promise<MediaItem[]> {
  if (!crypto.subtle) return [];
  const paths = new Set(row.artifacts?.filter(f => f.kind === "file" && f.path).map(f => f.path));
  return Promise.all(Array.from(paths, async path => ({
    id: await projectFileId(row, path), title: baseName(path), path,
  })));
}
