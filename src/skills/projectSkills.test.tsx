// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { I18nProvider } from "../i18n";
import { ProjectSkillReview } from "./ProjectSkillReview";
import { useProjectSkills, type ProjectSkill } from "./useProjectSkills";
import { SkillPicker } from "./SkillPicker";
import { SkillsSubmenu } from "./SkillsSubmenu";
import { EMPTY_VIEW } from "./team";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

const draft: ProjectSkill = {
  id: "project:one", title: "Reports", name: "reports", description: "Summarize.",
  instructions: "Review <strong>this</strong>.", references: [{ name: "notes.md", content: "Examples" }],
  files: [{ path: "scripts/help.py", bytes: 42, binary: false }], created_at: 1, updated_at: 1,
  approved: false, connected: true,
};
const request = { project_id: "a", grant_id: "g1" };
afterEach(cleanup);

it("hides stale responses across changes of grants, projects and missing context", async () => {
  let finish = (_skills: ProjectSkill[]) => {};
  const old = new Promise<ProjectSkill[]>(resolve => { finish = resolve; });
  resetTauri({ skills_project_list: vi.fn().mockReturnValueOnce(old)
    .mockReturnValueOnce([{ ...draft, approved: true }]).mockReturnValueOnce([]) });
  const { result, rerender } = renderHook(([project, grant]) => useProjectSkills(project, grant),
    { initialProps: ["a", "g1"] as (string | null)[] });
  rerender(["a", "g2"]);
  await waitFor(() => expect(result.current.skills).toHaveLength(1));
  rerender(["b", "g2"]);
  expect(result.current.skills).toEqual([]);
  await act(async () => finish([draft]));
  expect(result.current.pending).toEqual([]);
  rerender(["a", null]);
  rerender([null, "g1"]);
  expect(invokedWith("skills_project_list")).toHaveLength(3);
  expect(invokedWith("skills_project_list")[0]).toEqual({ request });
});

function Review() {
  const state = useProjectSkills("a", "g1");
  return <I18nProvider initial="en"><ProjectSkillReview {...state} /></I18nProvider>;
}

it("reviews plain instructions and resources before opt-in and toggles only the project binding", async () => {
  const list = vi.fn().mockReturnValueOnce([draft])
    .mockReturnValueOnce([{ ...draft, approved: true, connected: true }])
    .mockReturnValue([{ ...draft, approved: true, connected: false }]);
  resetTauri({ skills_project_list: list, skills_project_approve: () => null });
  render(<Review />);
  fireEvent.click(await screen.findByText("Reports"));
  expect(screen.getByText(draft.instructions)).toBeTruthy();
  expect(screen.getByText("scripts/help.py")).toBeTruthy();
  expect(screen.getByText(/notes.md/)).toBeTruthy();
  const auto = screen.getByRole("checkbox");
  expect((auto as HTMLInputElement).checked).toBe(false);
  fireEvent.click(auto);
  fireEvent.click(screen.getByRole("button", { name: "Approve skill" }));
  const toggle = await screen.findByRole("switch");
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  fireEvent.click(toggle);
  await waitFor(() => expect(screen.getByRole("switch").getAttribute("aria-checked")).toBe("false"));
  expect(invokedWith("skills_project_approve")).toEqual([true, false].map(connected =>
    ({ request: { ...request, id: draft.id, connected } })));
  expect(invokedWith("skills_set_connected")).toEqual([]);
});

it("offers retry after a list failure and keeps a refused skill out of the approved catalog", async () => {
  resetTauri({
    skills_project_list: vi.fn().mockRejectedValueOnce(Error("io")).mockReturnValue([draft]),
    skills_project_approve: () => { throw Error("changed"); },
  });
  render(<Review />);
  await screen.findByRole("alert");
  fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
  fireEvent.click(await screen.findByText("Reports"));
  fireEvent.click(screen.getByRole("button", { name: "Approve skill" }));
  await screen.findByRole("alert");
  expect(screen.queryByRole("switch")).toBeNull();
});

it("distinguishes a global and project skill with the same name in both chat menus", async () => {
  resetTauri();
  const items = [{ ...draft, id: "global" }, { ...draft, approved: true, connected: false }];
  const pick = vi.fn();
  const change = vi.fn().mockResolvedValue(undefined);
  render(<I18nProvider initial="es">
    <SkillPicker items={items} hasSkills activeIndex={0} onCreate={vi.fn()} onPick={pick} />
    <SkillsSubmenu skills={items} team={EMPTY_VIEW} onConnected={vi.fn()} onProjectConnected={change}
      onCreate={vi.fn()} onManage={vi.fn()} disabled={false} />
  </I18nProvider>);
  expect(screen.getByRole("option", { name: /Global/ })).toBeTruthy();
  fireEvent.click(screen.getByRole("option", { name: /Proyecto/ }));
  expect(pick).toHaveBeenCalledWith(items[1]);
  fireEvent.mouseEnter(screen.getByRole("menuitem", { name: "Ver skills" }).parentElement!);
  expect(screen.getByRole("menuitemcheckbox", { name: /Global/ })).toBeTruthy();
  await act(async () => fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /Proyecto/ })));
  expect(change).toHaveBeenCalledWith(draft.id, true);
  expect(invokedWith("skills_set_connected")).toEqual([]);
});

it("keeps a skill that requests manual use disconnected on first approval", async () => {
  resetTauri({
    skills_project_list: () => [{ ...draft, connected: false }],
    skills_project_approve: () => null,
  });
  render(<Review />);
  fireEvent.click(await screen.findByText("Reports"));
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(screen.getByText("Starts with manual use only")).toBeTruthy();
  await act(async () => fireEvent.click(screen.getByRole("button", { name: "Approve skill" })));
  expect(invokedWith("skills_project_approve")).toEqual([{ request: { ...request, id: draft.id, connected: false } }]);
});

it("explains how to discover project skills when the folder is not selected", () => {
  resetTauri();
  const { result } = renderHook(() => useProjectSkills("a", null));
  render(<I18nProvider initial="en"><ProjectSkillReview {...result.current} /></I18nProvider>);
  expect(screen.getByText(/Select the project folder/)).toBeTruthy();
  expect(invokedWith("skills_project_list")).toEqual([]);
});

it("exports only approved project copies with their current grant", async () => {
  resetTauri({
    skills_project_list: () => [draft, { ...draft, approved: true, id: "project:two", title: "Approved" }],
    skills_export: () => true,
  });
  render(<Review />);
  const button = await screen.findByRole("button", { name: 'Export "Approved" as .skill' });
  expect(screen.queryByRole("button", { name: 'Export "Reports" as .skill' })).toBeNull();
  await act(async () => fireEvent.click(button));
  expect(invokedWith("skills_export")).toEqual([{ request: { id: "project:two", project: request } }]);
});
