// Fixtures shared by the plugins tests.

import { connector } from "../connectors/testData";
import type { Project } from "../projects/store";
import { EMPTY_VIEW, type CacheView, type TeamMeta } from "../skills/team";
import type { Preview } from "./importing";
import type { Review } from "./review";
import type { Owner, PluginView, SkillView } from "./types";

export function skill(patch: Partial<SkillView> = {}): SkillView {
  return {
    id: "s1",
    name: "minutes",
    title: "Minutes",
    description: "When a meeting ends",
    instructions: "Write the minutes.",
    manual: false,
    files: [],
    ...patch,
  };
}

type Files = Omit<PluginView, keyof Owner>;

const FILES: Files = {
  base: "b1",
  folder: "issues",
  name: "Issues",
  description: "Sort the team's issues",
  enabled: true,
  approval: "approved",
  legacy: false,
  connectors: [connector()],
  skills: [skill()],
  created_at: 1,
  updated_at: 1,
};

export function plugin({ id = "p1", ...patch }: Partial<Files> & { id?: string } = {}): PluginView {
  return { scope: "app", id, ...FILES, ...patch };
}

/** A plugin of the project "web". */
export function projectPlugin({ dir = "issues", ...patch }: Partial<Files> & { dir?: string } = {}): PluginView {
  return { scope: "project", project: "web", dir, ...FILES, folder: dir, ...patch };
}

export const PROJECTS: Project[] = [
  { id: "web", title: "Web", conversationIds: [], folderGrantId: "g1" },
  { id: "loose", title: "Loose", conversationIds: [] },
];

/** The whole of `plugin`, to review it for the first time. */
export function review(patch: Partial<Review> = {}): Review {
  return {
    dir: "issues",
    sha256: "h1",
    status: "new",
    name: "Issues",
    description: "Sort the team's issues",
    connectors: { linear: { name: "Linear", url: "https://mcp.linear.app/mcp", auth: "automatic" } },
    skills: [skill()],
    files: [],
    changes: null,
    ...patch,
  };
}

/** What a picked Claude Code plugin has. */
export function preview(patch: Partial<Preview> = {}): Preview {
  const { name, description, connectors, skills, files } = review();
  return {
    id: "i1",
    source: "claude",
    name,
    description,
    connectors,
    skills,
    files,
    undescribed: [],
    left_out: [],
    notices: [],
    ...patch,
  };
}

/** A row of the team library, approved for everyone. */
export function teamRow(patch: Partial<TeamMeta> = {}): TeamMeta {
  return {
    id: "t1",
    name: "releases",
    title: "Releases",
    description: "How we publish a release",
    status: "approved",
    featured: false,
    author_name: "Ana",
    updated_at: "2026-10-01T10:00:00Z",
    bundle_bytes: 100,
    approved_sha256: "sha",
    ...patch,
  };
}

/** The library with `skills`, all of them on disk, and what the user does
 *  with them. */
export function teamView(skills: TeamMeta[], patch: Partial<CacheView> = {}): CacheView {
  const cached = Object.fromEntries(skills.map((row) => [row.id, row.updated_at]));
  return { ...EMPTY_VIEW, skills, cached, ...patch };
}
