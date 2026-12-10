// What one assistant reply shows under its text comes only from the
// artifacts the core recorded on it: the files its tools wrote and the
// files the assistant named with `show_files`. The reply text is never
// parsed for paths.

import type { Artifact } from "../types";

/// The reply's chips, in recording order and once each: file chips,
/// generated images (rendered inline) and video projects.
export function messageFiles(artifacts: Artifact[] | undefined): {
  chips: string[];
  images: string[];
  videos: string[];
} {
  const produced = artifacts ?? [];
  const images = produced.filter((a) => a.kind === "image").map((a) => a.path);
  const videos = [...new Set(produced.filter((a) => a.kind === "video").map((a) => a.path))];
  const chips = [...new Set(produced.filter((a) => a.kind === "file").map((a) => a.path))];
  return { chips, images, videos };
}
