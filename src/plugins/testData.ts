// Fixtures shared by the plugins tests.

import { connector } from "../connectors/testData";
import type { PluginView, SkillView } from "./types";

export function skill(patch: Partial<SkillView> = {}): SkillView {
  return {
    name: "minutes",
    title: "Minutes",
    description: "When a meeting ends",
    instructions: "Write the minutes.",
    manual: false,
    files: [],
    ...patch,
  };
}

export function plugin(patch: Partial<PluginView> = {}): PluginView {
  const base = {
    base: "b1",
    dir: "issues",
    name: "Issues",
    description: "Sort the team's issues",
    enabled: true,
    connectors: [connector()],
    skills: [skill()],
    created_at: 1,
    updated_at: 1,
  };
  return { scope: "app", id: "p1", ...base, ...patch };
}
