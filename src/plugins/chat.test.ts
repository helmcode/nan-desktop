import { describe, expect, it } from "vitest";
import { connector } from "../connectors/testData";
import { filterSkills } from "../skills/skills";
import { chatPlugins } from "./chat";
import { plugin, projectPlugin, skill } from "./testData";
import type { PluginView } from "./types";

const installed = (plugins: PluginView[], inside: PluginView[] = []) => ({
  plugins,
  unreadable: [],
  projects: [{ project: "web", plugins: inside, unreadable: [], error: null }],
});
const picked = (plugins: PluginView[], inside: PluginView[] = [], project: string | null = "web", usesFolder = true) =>
  chatPlugins(installed(plugins, inside), project, usesFolder).skills.map((one) => one.id);

describe("the plugins of a chat", () => {
  it("can pick the skills of those that work, first the project's", () => {
    const app = [
      plugin({ id: "a", folder: "a", skills: [skill({ id: "a1" }), skill({ id: "a2", name: "other" })] }),
      plugin({ id: "b", folder: "b", enabled: false, skills: [skill({ id: "b1" })] }),
      plugin({ id: "c", folder: "c", skills: [skill({ id: null })] }),
    ];
    const inside = [
      projectPlugin({ dir: "x", skills: [skill({ id: "project:x1" })] }),
      projectPlugin({ dir: "y", approval: "new", skills: [skill({ id: "project:y1" })] }),
    ];
    expect(picked(app, inside)).toEqual(["project:x1", "a1", "a2"]);
    expect(picked(app, inside, null)).toEqual(["a1", "a2"]);
  });

  it("uses the project's version of a plugin of the app", () => {
    const app = [plugin({ skills: [skill({ id: "a1" })] })];
    expect(picked(app, [projectPlugin({ skills: [skill({ id: "project:x1" })] })])).toEqual(["project:x1"]);
    expect(picked(app, [projectPlugin({ enabled: false })])).toEqual(["a1"]);
  });

  it("leaves out those of the project while the chat does not use its folder", () => {
    const app = [plugin({ skills: [skill({ id: "a1" })] })];
    const inside = [projectPlugin({ skills: [skill({ id: "project:x1" })] })];
    expect(picked(app, inside, "web", false)).toEqual(["a1"]);
  });

  it("can pick by hand a skill that the app does not use by itself", () => {
    const [one] = chatPlugins(installed([plugin({ skills: [skill({ manual: true })] })]), null, false).skills;
    expect(one).toMatchObject({ id: "s1", title: "Minutes" });
  });

  it("finds a skill by the name of its plugin, and says it only when it adds something", () => {
    const { skills } = chatPlugins(installed([plugin(), plugin({ id: "p2", folder: "minutes", name: "Minutes" })]), null, false);
    expect(skills.map((one) => one.plugin?.title)).toEqual(["Issues", null]);
    expect(filterSkills(skills, "issu")).toEqual([skills[0]]);
  });

  it("counts the active tools that are connected", () => {
    const tool = (name: string, enabled: boolean) => ({ ...connector().tools[0], name, enabled });
    const tools = [tool("a", true), tool("b", false), tool("c", true)];
    const lost = connector({ tools, status: { state: "error", reason: "unreachable" } });
    const app = [
      plugin({ id: "a", folder: "a", connectors: [connector({ tools })] }),
      plugin({ id: "b", folder: "b", connectors: [lost] }),
      plugin({ id: "c", folder: "c", enabled: false, connectors: [connector({ tools })] }),
    ];
    expect(chatPlugins(installed(app), null, false).tools).toBe(2);
  });

  it("has something to review only for the open project", () => {
    const all = installed([], [projectPlugin({ approval: "changed" })]);
    expect(chatPlugins(all, "web", false).toReview).toBe(true);
    expect(chatPlugins(all, null, false).toReview).toBe(false);
  });
});
