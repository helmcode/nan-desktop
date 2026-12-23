// Fixtures shared by the plugins tests.

import { connector } from "../connectors/testData";
import type { Project } from "../projects/store";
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
  { id: "web", title: "Web", links: [], folderGrantId: "g1" },
  { id: "loose", title: "Loose", links: [] },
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
