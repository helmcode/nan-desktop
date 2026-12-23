// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { meta, wireSkill } from "../test/teamMock";
import { SkillsView } from "./SkillsView";
import { EMPTY_VIEW, pickableTeamSkills, scopedTeamView, usableTeamSkills, type CacheView } from "./team";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

const report = meta("monthly", { title: "Report" });
const available = { ...EMPTY_VIEW, skills: [report] };
const cached = { ...available, adopted: [report.id], cached: { monthly: report.updated_at } };
const assigned = { ...cached, project_ids: { monthly: ["one"] } };
const projects = [{ id: "one", title: "Work", links: [] }, { id: "two", title: "Home", links: [] }];

beforeEach(() => {
  localStorage.clear();
  writeProjects("helmcode", "test:org", projects);
  resetTauri({
    skills_unreadable: () => [],
    skills_team_request: () => ({ status: 200, body: wireSkill(report) }),
    skills_team_use: () => assigned,
    skills_team_stop_using: () => available,
  });
});
afterEach(cleanup);

function setup(
  view: CacheView = available, activeProjectId: string | null = "one", orgId = "org", loading = false,
) {
  const team = {
    profileId: "helmcode", activeProjectId, sharing: true, state: { view, problem: null },
    onUse: vi.fn(), onState: vi.fn(), onSignIn: vi.fn(), onRetry: vi.fn(),
  };
  render(<I18nProvider initial="en">
    <ProjectProvider profileId="helmcode" realm="test" orgId={orgId} loading={loading}>
      <SkillsView skills={[]} form={null} loadError={false} onFormChange={vi.fn()} onSaved={vi.fn()}
        onDeleted={vi.fn()} onUpdated={vi.fn()} onBack={vi.fn()} onUse={vi.fn()} team={team} />
    </ProjectProvider>
  </I18nProvider>);
  fireEvent.click(screen.getByRole("tab", { name: "Team" }));
  return team;
}

const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const use = 'Use "Report" in the chat';
const change = 'Change scope for "Report"';

it("offers a chat only the skills that are on", () => {
  const view = { ...assigned, project_ids: {}, adopted: [report.id] };
  expect(pickableTeamSkills(view).map(({ title }) => title)).toEqual([report.title]);
  expect(pickableTeamSkills({ ...view, disconnected: [report.id] })).toEqual([]);
});

it("scopes adopted IDs for the composer without hiding library entries or promoting invalid assignments", () => {
  const view = {
    ...assigned, skills: [report, meta("global"), meta("empty"), meta("unused")],
    adopted: [report.id, "global", "empty"], project_ids: { monthly: ["one", "two"], empty: [] },
  };
  for (const id of ["one", "two"]) {
    expect(scopedTeamView(view, id).adopted).toEqual(["monthly", "global"]);
  }
  for (const id of ["three", null]) {
    expect(scopedTeamView(view, id).adopted).toEqual(["global"]);
    expect(usableTeamSkills(scopedTeamView(view, id))).toEqual([]);
  }
  expect(view.adopted).toEqual(["monthly", "global", "empty"]);
  expect(scopedTeamView(view, null).skills).toBe(view.skills);
  expect(scopedTeamView(cached, null).adopted).toEqual(["monthly"]);
});

it("cancels a scope choice without downloading or activating the skill", () => {
  const team = setup();
  click(use);
  expect(screen.getByRole("radio", { name: "Global" })).toBeTruthy();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(screen.queryByRole("radio")).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: use }));
  expect(team.onUse).not.toHaveBeenCalled();
  expect(invokedWith("skills_team_request")).toEqual([]);
});

it("chooses multiple projects without folders and uses the skill in the active one", async () => {
  const team = setup();
  click(use);
  expect((screen.getByLabelText("Work") as HTMLInputElement).checked).toBe(true);
  fireEvent.click(screen.getByLabelText("Home"));
  await act(async () => { click("Save scope"); });
  expect(invokedWith("skills_team_use")[0]).toMatchObject({
    request: { profile_id: "helmcode", skill: { id: report.id }, project_ids: ["one", "two"] },
  });
  expect(team.onUse).toHaveBeenCalledWith(report);
});

it("does not activate a skill assigned to a different project", async () => {
  const team = setup(available, null);
  click(use);
  fireEvent.click(screen.getByRole("radio", { name: "Projects" }));
  expect(screen.getByRole("button", { name: "Save scope" }).hasAttribute("disabled")).toBe(true);
  fireEvent.click(screen.getByLabelText("Work"));
  await act(async () => { click("Save scope"); });
  expect(team.onState).toHaveBeenCalledWith({ view: assigned, problem: null });
  expect(team.onUse).not.toHaveBeenCalled();
});

it("can move an existing assignment to global without starting a chat", async () => {
  const team = setup(assigned);
  expect(screen.getByText("Projects · Work")).toBeTruthy();
  click(change);
  fireEvent.click(screen.getByRole("radio", { name: "Global" }));
  await act(async () => { click("Save scope"); });
  expect(invokedWith("skills_team_use")[0]).toMatchObject({ request: { project_ids: null } });
  expect(team.onUse).not.toHaveBeenCalled();
});

it("removing the final project stops use instead of making it global", async () => {
  const team = setup(assigned);
  click(change);
  fireEvent.click(screen.getByLabelText("Work"));
  await act(async () => { click("Stop using"); });
  expect(invokedWith("skills_team_stop_using")).toEqual([{ request: { profile_id: "helmcode", id: report.id } }]);
  expect(invokedWith("skills_team_use")).toEqual([]);
  expect(team.onState).toHaveBeenCalledWith({ view: available, problem: null });
});

it("cannot use a skill outside its assigned projects without explicitly changing its scope", () => {
  const team = setup(assigned, "two");
  click(use);
  expect((screen.getByLabelText("Work") as HTMLInputElement).checked).toBe(true);
  expect((screen.getByLabelText("Home") as HTMLInputElement).checked).toBe(false);
  click("Cancel");
  expect(team.onUse).not.toHaveBeenCalled();
  expect(team.onState).not.toHaveBeenCalled();
});

it("reports failed scope edits without discarding the selection", async () => {
  resetTauri({
    skills_unreadable: () => [],
    skills_team_request: () => ({ status: 200, body: wireSkill(report) }),
    skills_team_use: () => { throw { code: "offline" }; },
  });
  const team = setup(assigned);
  click(change);
  fireEvent.click(screen.getByLabelText("Home"));
  await act(async () => { click("Save scope"); });
  expect(screen.getByRole("alert")).toBeTruthy();
  expect((screen.getByLabelText("Home") as HTMLInputElement).checked).toBe(true);
  expect(team.onUse).not.toHaveBeenCalled();
  expect(team.onState).not.toHaveBeenCalled();
});

it.each(["loading", "unverified", "read error"])("requires an explicit global choice when projects are %s", async state => {
  if (state === "read error") localStorage.setItem("helmcode.projects.v1:helmcode:test:org", "malformed");
  const team = setup(available, null, state === "unverified" ? "" : "org", state === "loading");
  await act(async () => { click(use); });
  expect(invokedWith("skills_team_use")).toEqual([]);
  expect(team.onUse).not.toHaveBeenCalled();
  expect(screen.getByText("Projects are unavailable. You can install globally or try again later.")).toBeTruthy();
  expect((screen.getByRole("radio", { name: "Global" }) as HTMLInputElement).checked).toBe(true);
  await act(async () => { click("Save scope"); });
  expect(invokedWith("skills_team_use")[0]).toMatchObject({ request: { project_ids: null } });
});

it("uses the only available scope directly when the confirmed library is empty", async () => {
  writeProjects("helmcode", "test:org", []);
  setup(available, null);
  await act(async () => { click(use); });
  expect(invokedWith("skills_team_use")[0]).toMatchObject({ request: { project_ids: null } });
});

it("explains an unchanged scope that excludes the current chat without downloading again", async () => {
  const team = setup(assigned, "two");
  click(use);
  await act(async () => { click("Save scope"); });
  expect(screen.getByRole("status").textContent).toContain("This skill is unavailable in this chat");
  expect(invokedWith("skills_team_request")).toEqual([]);
  expect(invokedWith("skills_team_use")).toEqual([]);
  expect(team.onUse).not.toHaveBeenCalled();
});

it("shows saving while editing an assignment", async () => {
  let finish!: () => void;
  const pending = new Promise<void>(resolve => { finish = resolve; });
  resetTauri({
    skills_unreadable: () => [],
    skills_team_request: () => ({ status: 200, body: wireSkill(report) }),
    skills_team_use: async () => { await pending; return assigned; },
  });
  setup(assigned);
  click(change);
  fireEvent.click(screen.getByLabelText("Home"));
  await act(async () => { click("Save scope"); });
  expect(screen.getByRole("button", { name: "Saving scope…" })).toBeTruthy();
  await act(async () => { finish(); await pending; });
  expect(screen.getByRole("button", { name: change })).toBeTruthy();
});

it("releases the Use button when activation fails", async () => {
  resetTauri({ skills_unreadable: () => [], skills_team_cache_get: () => wireSkill(report) });
  const team = setup(cached);
  team.onUse.mockImplementationOnce(() => { throw Error("offline"); });
  await act(async () => { click(use); });
  expect(team.onUse).toHaveBeenCalledWith(report);
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(screen.getByRole("button", { name: use }).getAttribute("aria-busy")).toBe("false");
});
