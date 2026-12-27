// What one assistant reply shows under its text comes only from the
// artifacts the core recorded on it. The reply text is never parsed for paths.

import type { Artifact } from "../types";

const MAX_FILE_CHIPS = 3;

/// The reply's chips, in recording order and once each: file chips,
/// generated images (rendered inline) and video projects.
export function messageFiles(artifacts: Artifact[] | undefined,
  candidates: { path: string; resources: string[] }[] = []): {
  chips: string[];
  images: string[];
  videos: string[];
} {
  const produced = artifacts ?? [];
  const images = produced.filter((a) => a.kind === "image").map((a) => a.path);
  const videos = [...new Set(produced.filter((a) => a.kind === "video").map((a) => a.path))];
  // Mirror the display budget of show_files even after a restart. Only
  // a current candidate from the core can enable the install action.
  const paths = produced.filter(a => a.kind === "file").map(a => a.path);
  const known = new Set(paths);
  function grouped(path: string) {
    const sep = path.includes("/") ? "/" : "\\";
    const parts = path.split(sep);
    for (let depth = 2; depth <= Math.min(3, parts.length); depth++) {
      const index = parts.length - depth;
      if (!["scripts", "assets", "references"].includes(parts[index])) continue;
      const manifest = [...parts.slice(0, index), "SKILL.md"].join(sep);
      if (known.has(manifest)) return manifest;
    }
    return path;
  }
  const groups = new Map(candidates.flatMap(c => c.resources.map(path => [path, c.path] as const)));
  const chips = [...new Set(paths.map(path => groups.get(path) ?? grouped(path)))]
    .slice(0, MAX_FILE_CHIPS);
  return { chips, images, videos };
}
