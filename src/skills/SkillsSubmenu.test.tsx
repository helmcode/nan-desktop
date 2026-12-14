// @vitest-environment jsdom
// The "View skills" entry of the composer's "+" menu: hovering it lists the
// user's skills and the team skills in use, each with a switch that
// connects or disconnects it, then "New skill" and "Manage skills".

import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import { I18nProvider, type Lang } from "../i18n";
import { SkillsSubmenu, type SkillsMenu } from "./SkillsSubmenu";
import type { Skill } from "./skills";
import { EMPTY_VIEW, type CacheView, type TeamMeta } from "./team";

function local(id: string, title: string, connected?: boolean): Skill {
  return {
    id,
    name: title.toLowerCase(),
    title,
    description: `${title}. Use when: ${title}.`,
    instructions: "Step one.",
    references: [],
    created_at: 1,
    updated_at: 1,
    connected,
  };
}

const META: TeamMeta = {
  id: "sk_org1",
  name: "release-notes",
  title: "Release notes",
  description: "Writes them.",
  status: "approved",
  featured: false,
  author_name: "Eve",
  updated_at: "2026-01-01T00:00:00Z",
  bundle_bytes: 10,
};

function teamView(disconnected: string[] = []): CacheView {
  return {
    ...EMPTY_VIEW,
    skills: [META, { ...META, id: "sk_unused", title: "Not adopted" }],
    cached: { sk_org1: META.updated_at, sk_unused: META.updated_at },
    adopted: [META.id],
    disconnected,
  };
}

function setup(over: Partial<SkillsMenu> = {}, lang: Lang = "en", disabled = false) {
  const menu: SkillsMenu = {
    skills: [local("a".repeat(32), "Weekly"), local("b".repeat(32), "Invoices", false)],
    team: teamView(),
    onConnected: vi.fn(),
    onCreate: vi.fn(),
    onManage: vi.fn(),
    ...over,
  };
  render(
    <I18nProvider initial={lang}>
      <div role="menu">
        <SkillsSubmenu {...menu} disabled={disabled} />
      </div>
    </I18nProvider>,
  );
  return menu;
}

const entry = (name = "View skills") => screen.getByRole("menuitem", { name });
const hover = (name?: string) => fireEvent.mouseEnter(entry(name).parentElement as HTMLElement);
const row = (name: RegExp) => screen.getByRole("menuitemcheckbox", { name });

afterEach(cleanup);

describe("SkillsSubmenu", () => {
  it("hover lists my skills and the team skills in use, each with its connected state", () => {
    resetTauri();
    setup();
    expect(screen.queryByRole("menuitemcheckbox")).toBeNull();
    hover();
    const rows = screen.getAllByRole("menuitemcheckbox");
    expect(rows.map((r) => r.querySelector(".submenu-label")?.textContent)).toEqual([
      "Weekly",
      "Invoices",
      "Release notes",
    ]);
    expect(rows.map((r) => r.getAttribute("aria-checked"))).toEqual(["true", "false", "true"]);
    // Team skills say where they come from; a team skill not in use is not listed.
    expect(row(/Release notes/).textContent).toContain("Team");
    expect(row(/^Weekly$/).textContent).not.toContain("Team");
    expect(screen.queryByText("Not adopted")).toBeNull();
  });

  it("distinguishes same-title switches by slug and toggles only the selected skill", async () => {
    resetTauri({ skills_set_connected: () => null });
    const scripts = { ...local("a".repeat(32), "Scripts"), name: "scripts" };
    const repeat = { ...local("b".repeat(32), "Scripts"), name: "repeat" };
    const menu = setup({ skills: [scripts, repeat] });
    hover();
    expect(row(/^Scripts repeat$/).textContent).toContain("repeat");
    const target = row(/^Scripts scripts$/);
    expect(target.textContent).toContain("scripts");
    await act(async () => {
      fireEvent.click(target);
    });
    expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: scripts.id, connected: false } }]);
    expect(menu.onConnected).toHaveBeenCalledWith(scripts.id, false);
  });

  it("a switch disconnects a local skill in the core and reports it", async () => {
    resetTauri({ skills_set_connected: () => null });
    const menu = setup();
    hover();
    await act(async () => {
      fireEvent.click(row(/Weekly/));
    });
    expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: "a".repeat(32), connected: false } }]);
    expect(menu.onConnected).toHaveBeenCalledWith("a".repeat(32), false);
  });

  it("a switch connects a disconnected team skill by its team id", async () => {
    resetTauri({ skills_set_connected: () => null });
    const menu = setup({ team: teamView([META.id]) });
    hover();
    expect(row(/Release notes/).getAttribute("aria-checked")).toBe("false");
    await act(async () => {
      fireEvent.click(row(/Release notes/));
    });
    expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: "team:sk_org1", connected: true } }]);
    expect(menu.onConnected).toHaveBeenCalledWith("team:sk_org1", true);
  });

  it("a refused switch keeps its state and says it could not change", async () => {
    resetTauri({
      skills_set_connected: () => {
        throw new Error("io");
      },
    });
    const menu = setup();
    hover();
    await act(async () => {
      fireEvent.click(row(/Weekly/));
    });
    expect(menu.onConnected).not.toHaveBeenCalled();
    expect(row(/Weekly/).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("note").textContent).toBe("Could not change the switch. Try again.");
  });

  it("New skill and Manage skills run their actions", () => {
    resetTauri();
    const menu = setup();
    hover();
    fireEvent.click(screen.getByRole("menuitem", { name: "New skill" }));
    expect(menu.onCreate).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("menuitem", { name: "Manage skills" }));
    expect(menu.onManage).toHaveBeenCalledTimes(1);
  });

  it("with no skills it says so, and the keyboard lands on New skill", () => {
    resetTauri();
    setup({ skills: [], team: EMPTY_VIEW }, "es");
    entry("Ver skills").focus();
    fireEvent.keyDown(entry("Ver skills"), { key: "ArrowRight" });
    expect(screen.getByText("Todavía no tienes skills")).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Nueva skill" }));
    expect(screen.getByRole("menuitem", { name: "Gestionar skills" })).toBeTruthy();
  });

  it("the keyboard lands on the first skill when there is one", () => {
    resetTauri();
    setup();
    entry().focus();
    fireEvent.keyDown(entry(), { key: "ArrowRight" });
    expect(document.activeElement).toBe(row(/Weekly/));
  });

  it("a disabled entry does not open", () => {
    resetTauri();
    setup({}, "en", true);
    expect((entry() as HTMLButtonElement).disabled).toBe(true);
    hover();
    expect(screen.queryByRole("menuitemcheckbox")).toBeNull();
  });
});
