import { describe, expect, it } from "vitest";
import { connector } from "../connectors/testData";
import { en } from "../i18n/en";
import { plugin, projectPlugin, skill } from "./testData";
import { detailsFrom, NO_DETAILS, ownerOf, pluginUsing, statusOf, usable, workingIn } from "./types";

const about = en.connectors.catalog.about;
const ready = connector();
const waiting = connector({ id: "c2", name: "GitHub", status: { state: "needs_authorization" } });
const broken = connector({ id: "c3", name: "Slack", status: { state: "error", reason: "unreachable" } });
const starting = connector({ id: "c4", name: "Linear", status: { state: "connecting" } });

describe("statusOf", () => {
  it("shows the first state that needs attention", () => {
    const all = [ready, starting, broken, waiting];
    expect(statusOf(projectPlugin({ approval: "new", enabled: false, connectors: all }))).toEqual({ kind: "review" });
    expect(statusOf(plugin({ enabled: false, connectors: all }))).toEqual({ kind: "off" });
    expect(statusOf(plugin({ connectors: all }))).toEqual({ kind: "authorize", names: ["GitHub"] });
    expect(statusOf(plugin({ connectors: [ready, starting, broken] }))).toEqual({ kind: "failed", names: ["Slack"] });
    expect(statusOf(plugin({ connectors: [ready, starting] }))).toEqual({ kind: "connecting" });
    expect(statusOf(plugin({ connectors: [ready] }))).toEqual({ kind: "connected" });
  });

  it("says nothing about a connector that does not run because its project is not in use", () => {
    const idle = connector({ id: "c5", name: "Jira", status: { state: "idle" } });
    expect(statusOf(plugin({ connectors: [idle] }))).toBeNull();
    expect(statusOf(plugin({ enabled: false, connectors: [idle] }))).toEqual({ kind: "off" });
  });

  it("says nothing about a plugin with only skills, unless it is off", () => {
    expect(statusOf(plugin({ connectors: [] }))).toBeNull();
    expect(statusOf(plugin({ connectors: [], enabled: false }))).toEqual({ kind: "off" });
  });
});

describe("detailsFrom", () => {
  const github = connector({ name: "GitHub", url: "https://api.githubcopilot.com/mcp/" });

  it("takes the name and description of the only piece", () => {
    const fromSkill = detailsFrom(NO_DETAILS, plugin({ connectors: [] }), about);
    expect([fromSkill.name.value, fromSkill.description.value]).toEqual(["Minutes", "When a meeting ends"]);
    const fromCatalog = detailsFrom(NO_DETAILS, plugin({ connectors: [github], skills: [] }), about);
    expect([fromCatalog.name.value, fromCatalog.description.value]).toEqual(["GitHub", about.github]);
    const custom = detailsFrom(NO_DETAILS, plugin({ skills: [] }), about);
    expect([custom.name.value, custom.description.value]).toEqual(["Docs", ""]);
  });

  it("keeps what the user wrote or emptied", () => {
    const typed = { name: { value: "Mine", typed: true }, description: { value: "", typed: true } };
    const next = detailsFrom(typed, plugin({ connectors: [] }), about);
    expect(next).toEqual(typed);
  });

  it("stays the same with several pieces and empties with none", () => {
    const one = detailsFrom(NO_DETAILS, plugin({ connectors: [] }), about);
    expect(detailsFrom(one, plugin(), about)).toBe(one);
    expect(detailsFrom(one, plugin({ connectors: [], skills: [] }), about)).toEqual(NO_DETAILS);
  });

  it("cuts a name that is longer than a plugin's", () => {
    const next = detailsFrom(NO_DETAILS, plugin({ connectors: [], skills: [skill({ title: "a".repeat(200) })] }), about);
    expect(next.name.value).toHaveLength(120);
  });
});

describe("pluginUsing", () => {
  const notes = plugin({ name: "Notes", connectors: [connector({ url: "https://Docs.example:443/mcp" })] });

  it("compares addresses without case or default port", () => {
    expect(pluginUsing("https://docs.example/mcp", [notes], "p2")).toBe("Notes");
    expect(pluginUsing("https://docs.example/other", [notes], "p2")).toBeNull();
    expect(pluginUsing("not a url", [notes], "p2")).toBeNull();
  });

  it("leaves out the plugin itself", () => {
    expect(pluginUsing("https://docs.example/mcp", [notes], ownerOf(notes))).toBeNull();
  });
});

const count = (...lists: Parameters<typeof workingIn>) => workingIn(...lists).length;

describe("the plugins that work", () => {
  it("leaves out those of a project that are not approved", () => {
    const [app, approved, waiting] = [plugin(), projectPlugin(), projectPlugin({ dir: "two", approval: "new" })];
    const projects = [{ project: "web", plugins: [approved, waiting], unreadable: [], error: null }];
    expect(usable({ plugins: [app], unreadable: [], projects })).toEqual([app, approved]);
  });

  it("counts those of the app that one of the project does not replace", () => {
    const app = [plugin(), plugin({ id: "p2", folder: "docs" }), plugin({ id: "p3", folder: "old", enabled: false })];
    expect(count(app, [])).toBe(2);
    expect(count(app, [projectPlugin()])).toBe(1);
    expect(count(app, [projectPlugin({ enabled: false })])).toBe(2);
    expect(count(app, [projectPlugin({ approval: "changed" })])).toBe(2);
  });
});
