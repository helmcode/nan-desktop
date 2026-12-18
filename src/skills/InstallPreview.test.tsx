import { StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { SkillsView } from "./SkillsView";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

const draft = {
  draft_id: "preview", name: "notes", title: "Notes", description: "Summarize notes",
  instructions: "<a>Review the notes</a>", files: [], connected: true,
};
const saved = { ...draft, id: "project:one", created_at: 4, updated_at: 4, references: [] };

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function show(overrides = {}, activeProjectId: string | null = null) {
  resetTauri({
    skills_prepare_install: () => draft,
    skills_confirm_install: () => saved,
    skills_discard_install: () => undefined,
    ...overrides,
  });
  const projects = [
    { id: "alpha", title: "Alpha", links: [], folderGrantId: "grant-a" },
    { id: "beta", title: "Beta", links: [], folderGrantId: "grant-b" },
    { id: "empty", title: "No folder", links: [] },
  ];
  writeProjects("nan", "test", projects);
  const onSaved = vi.fn(), onProjectInstalled = vi.fn();
  const view = render(<StrictMode><I18nProvider initial="en">
    <ProjectProvider profileId="nan" realm="test">
      <SkillsView skills={[]} form={null} loadError={false} activeProjectId={activeProjectId}
        onSaved={onSaved} onProjectInstalled={onProjectInstalled} onFormChange={vi.fn()}
        onUpdated={vi.fn()} onDeleted={vi.fn()} onBack={vi.fn()} onUse={vi.fn()} />
    </ProjectProvider>
  </I18nProvider></StrictMode>);
  return { ...view, onSaved, onProjectInstalled };
}

async function click(name: string, role = "button") {
  await act(async () => { fireEvent.click(screen.getByRole(role, { name })); });
}

it("reviews a ZIP as plain text and installs it only in the selected authorized project", async () => {
  const view = show({}, "alpha");
  await click("Import ZIP or .skill");
  expect(screen.getByText(draft.instructions)).toBeTruthy();
  expect((screen.getByRole("radio", { name: "Alpha" }) as HTMLInputElement).checked).toBe(true);
  expect(screen.queryByRole("radio", { name: "No folder" })).toBeNull();
  await click("Beta", "radio");
  await click("Allow automatic use", "checkbox");
  await click("Install");
  expect(invokedWith("skills_confirm_install")).toEqual([{ request: {
    draft_id: "preview", rename: null, connected: false, project: { project_id: "beta", grant_id: "grant-b" }, replace_id: null,
  } }]);
  expect(view.onSaved).not.toHaveBeenCalled();
  expect(view.onProjectInstalled).toHaveBeenCalledWith(saved, "beta");
  expect(invokedWith("skills_discard_install")).toEqual([]);
});

it("requires a fresh explicit replacement after switching destinations and keeps the full version token", async () => {
  let n = 0;
  show({ skills_confirm_install: () => {
    if (++n <= 2) throw "conflict:project:one";
    return saved;
  } });
  await click("Import folder");
  await click("Install");
  expect(screen.getByRole("alert").textContent).toContain("replace all");
  await click("Projects", "radio");
  await click("Alpha", "radio");
  await click("Install");
  expect((screen.getByRole("button", { name: "Replace skill" }) as HTMLButtonElement).disabled).toBe(true);
  await click("Remove the previous version and all its files", "checkbox");
  await click("Replace skill");
  expect(invokedWith("skills_confirm_install").map(args => (args?.request as { replace_id: string | null }).replace_id))
    .toEqual([null, null, "project:one"]);
});

it("protects unmanaged folders, validates renames and keeps manual-only bundles disconnected", async () => {
  show({
    skills_prepare_install: () => ({ ...draft, connected: false }),
    skills_confirm_install: vi.fn().mockRejectedValueOnce("unmanaged").mockResolvedValue(saved),
  });
  await click("Import folder");
  const auto = screen.getByRole("checkbox", { name: "Allow automatic use" }) as HTMLInputElement;
  expect(auto.checked).toBe(false);
  expect(auto.disabled).toBe(true);
  await click("Install");
  expect(screen.getByRole("alert").textContent).toContain("different folder name");
  expect(screen.queryByRole("button", { name: "Replace skill" })).toBeNull();
  const name = screen.getByRole("textbox", { name: "Folder name" });
  fireEvent.change(name, { target: { value: "../escape" } });
  expect((screen.getByRole("button", { name: "Install" }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.change(name, { target: { value: "private-notes" } });
  await click("Install");
  expect(invokedWith("skills_confirm_install")[1]?.request).toMatchObject({
    rename: "private-notes", replace_id: null, connected: false,
  });
});

it("forgets a stale replacement and discards the original draft once on Escape", async () => {
  show({ skills_confirm_install: vi.fn().mockRejectedValueOnce("conflict:id").mockRejectedValueOnce("stale") });
  await click("Import folder");
  await click("Install");
  expect((screen.getByRole("button", { name: "Replace skill" }) as HTMLButtonElement).disabled).toBe(true);
  await click("Remove the previous version and all its files", "checkbox");
  await click("Replace skill");
  expect(screen.getByRole("alert").textContent).toContain("changed");
  expect(screen.queryByRole("button", { name: "Replace skill" })).toBeNull();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "preview" } }]);
  expect(screen.getByRole("button", { name: "Import folder" })).toBeTruthy();
});

it("discards a draft arriving after the view was closed", async () => {
  let finish!: (value: typeof draft) => void;
  const pending = new Promise<typeof draft>(resolve => { finish = resolve; });
  const view = show({ skills_prepare_install: () => pending });
  await click("Import folder");
  view.unmount();
  await act(async () => { finish(draft); await pending; });
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "preview" } }]);
  expect(invokedWith("skills_confirm_install")).toEqual([]);
});

it("explains reserved folder names that pass the basic syntax check", async () => {
  show({ skills_confirm_install: vi.fn().mockRejectedValue("invalid_name") });
  await click("Import folder");
  await click("Install");
  expect(screen.getByRole("alert").textContent).toContain("reserved");
});

it("requires a fresh preview after expiry even after changing options", async () => {
  show({ skills_confirm_install: vi.fn().mockRejectedValue("expired") });
  await click("Import folder");
  await click("Install");
  expect(screen.getByRole("alert").textContent).toContain("expired");
  await click("Projects", "radio");
  await click("Alpha", "radio");
  expect((screen.getByRole("button", { name: "Install" }) as HTMLButtonElement).disabled).toBe(true);
  await click("Cancel");
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "preview" } }]);
});

it("ignores Escape and repeat submissions during installation", async () => {
  let finish!: (value: typeof saved) => void;
  const pending = new Promise<typeof saved>(resolve => { finish = resolve; });
  const view = show({ skills_confirm_install: () => pending });
  await click("Import folder");
  await click("Install");
  await click("Installing…");
  fireEvent.keyDown(window, { key: "Escape" });
  expect(invokedWith("skills_discard_install")).toEqual([]);
  expect(invokedWith("skills_confirm_install")).toHaveLength(1);
  await act(async () => { finish(saved); await pending; });
  expect(view.onSaved).toHaveBeenCalledTimes(1);
});

it("does not save a new form after the user leaves it during preparation", async () => {
  let finish!: (value: typeof draft) => void;
  const pending = new Promise<typeof draft>(resolve => { finish = resolve; });
  resetTauri({ skills_prepare_install: () => pending, skills_discard_install: () => undefined });
  const props = {
    skills: [], loadError: false, onFormChange: vi.fn(), onSaved: vi.fn(),
    onUpdated: vi.fn(), onDeleted: vi.fn(), onBack: vi.fn(), onUse: vi.fn(),
  };
  const form = { ...draft, id: null, references: [], fromChat: true };
  const view = render(<I18nProvider initial="en"><SkillsView {...props} form={form} /></I18nProvider>);
  await click("Review installation");
  await click("Cancel");
  expect(props.onFormChange).toHaveBeenCalledWith(null);
  view.rerender(<I18nProvider initial="en"><SkillsView {...props} form={null} /></I18nProvider>);
  await act(async () => { finish(draft); await pending; });
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "preview" } }]);
  expect(screen.queryByRole("button", { name: "Install" })).toBeNull();
});
