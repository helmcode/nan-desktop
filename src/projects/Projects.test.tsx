// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { emit, resetTauri, invokedWith } from "../test/tauriMock";
import { pageFor } from "../feedback/feedback";
import { I18nProvider } from "../i18n";
import App from "../App";
import { Projects } from "./Projects";
import { readProjects, writeProjects } from "./store";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

const chats = [{ id: 8, title: "Marketing", last_message: null, updated_at: "" }];
const openChat = vi.fn();
function setup(realm = "ana", profileId = "helmcode") {
  return render(<I18nProvider initial="en">
    <Projects realm={realm} profileId={profileId} orgId="org1" chats={chats}
      onChat={openChat} onClose={vi.fn()} onUseSkill={vi.fn()} />
  </I18nProvider>);
}

beforeEach(() => {
  localStorage.clear();
  resetTauri({
    projects_prepare_folder: () => grant,
    projects_bind_folder: () => null,
    projects_resolve_folder: () => grant.id,
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: null }],
      active_profile: "nan", active_user: { email: "ana@example.com", realm: "ana" },
    }),
    conversation_list: () => chats,
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    video_list: () => [{ id: "v1", title: "Ad" }],
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => {
  if (name === "All projects") return fireEvent.keyDown(window, { key: "Escape" });
  if (["Edit project", "Delete project", "Eliminar proyecto"].includes(name)) {
    const menu = screen.getByLabelText(name === "Eliminar proyecto" ? "Opciones del proyecto" : "Project options");
    fireEvent.click(menu);
  }
  fireEvent.click(button(name === "Edit project" ? "Rename" : name));
};
const nameProject = (name: string) => {
  fireEvent.change(screen.getByRole("textbox", { name: /Project name|Nombre del proyecto/ }), { target: { value: name } });
};
const create = async (name: string) => {
  click("New project");
  nameProject(name);
  click("Create project");
  await screen.findByLabelText("Project options");
};

it("opens from the NaN sidebar in Spanish and returns to chat", async () => {
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  fireEvent.click(await screen.findByRole("button", { name: "Proyectos" }));
  expect(await screen.findByRole("heading", { name: "Proyectos" })).toBeTruthy();
  click("Nuevo proyecto");
  expect(pageFor("projects", null)).toBe("/projects");
  click("Cancelar");
  click("Volver al chat");
  expect(screen.queryByRole("heading", { name: "Proyectos" })).toBeNull();
});

it("persists projects by profile and realm, rejects blank or duplicate names and edits projects in place", async () => {
  const view = setup();
  await create("Alpha");
  click("All projects");
  click("New project");
  nameProject(" ");
  expect((button("Create project") as HTMLButtonElement).disabled).toBe(true);
  nameProject(" alpha ");
  expect((button("Create project") as HTMLButtonElement).disabled).toBe(true);
  nameProject("Beta");
  click("Create project");
  await screen.findByLabelText("Project options");
  click("All projects");
  click("Alpha");
  click("Edit project");
  nameProject("Gamma");
  click("Save");
  view.unmount();
  expect(readProjects("nan", "ana:org1")).toEqual([]);
  expect(readProjects("helmcode", "bea:org1")).toEqual([]);
  setup();
  click("Gamma");
  click("Delete project");
  click("Cancel");
  click("Delete project");
  click("Delete");
  click("Beta");
  expect(screen.queryByRole("button", { name: "Gamma" })).toBeNull();
  expect(readProjects("helmcode", "ana:org1")).toMatchObject([{ title: "Beta", conversationIds: [] }]);
});

it("rejects canonically equivalent project names and keeps distinct accents", async () => {
  setup();
  await create("Café");
  click("All projects");
  click("New project");
  nameProject("Cafe\u0301");
  expect(button("Create project").hasAttribute("disabled")).toBe(true);
  expect(screen.getByRole("alert").textContent).toContain("already have a project");
  nameProject("Cafe");
  expect(button("Create project").hasAttribute("disabled")).toBe(false);
});

it("folds case when renaming a project and excludes its own title", async () => {
  setup();
  await create("Straße");
  click("All projects");
  await create("Beta");
  click("Edit project");
  nameProject(" STRASSE ");
  expect(button("Save").hasAttribute("disabled")).toBe(true);
  nameProject("BETA");
  expect(button("Save").hasAttribute("disabled")).toBe(false);
});

it("reports storage errors without pretending to save or overwriting unreadable projects", async () => {
  const view = setup();
  vi.spyOn(localStorage, "setItem").mockImplementation(() => { throw Error("full"); });
  click("New project");
  nameProject("Launch");
  click("Create project");
  await screen.findByRole("alert");
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(button("Create project")).toBeTruthy();
  view.unmount();
  vi.spyOn(localStorage, "getItem").mockReturnValue('[{"title":"broken"}]');
  setup();
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "New project" })).toBeNull();
});

it("separates the same Helmcode account's projects by current organization even with sharing disabled", async () => {
  function signIn(orgId?: string) {
    resetTauri({
      projects_prepare_folder: () => grant,
    projects_bind_folder: () => null,
    projects_resolve_folder: () => grant.id,
    profiles_load: () => ({
        profiles: [{ id: "helmcode", name: "Helmcode", has_key: true, key_mask: null }],
        active_profile: "helmcode", active_user: { email: "ana@example.com", realm: "ana" },
      }),
      artifacts_request: () => ({ status: 200, body: { orgId, artifacts: false } }),
      conversation_list: () => [],
      video_list: () => [],
    });
    return render(<I18nProvider initial="en"><App /></I18nProvider>);
  }
  const first = signIn("d904d133-a4c4-48ac-9af7-10e369fbc098");
  fireEvent.click(await screen.findByRole("button", { name: "Projects" }));
  await screen.findByRole("button", { name: "New project" });
  click("New project");
  nameProject("Private campaign");
  click("Create project");
  await screen.findByRole("heading", { name: "Private campaign" });
  first.unmount();
  const second = signIn("ec72c2ff-b7bc-4fb9-abb7-83742e2712b2");
  fireEvent.click(await screen.findByRole("button", { name: "Projects" }));
  await screen.findByRole("button", { name: "New project" });
  expect(screen.queryByText("Private campaign")).toBeNull();
  second.unmount();
  signIn("00000000-0000-0000-0000-000000000000");
  fireEvent.click(await screen.findByRole("button", { name: "Projects" }));
  await screen.findByRole("button", { name: "Try again" });
  expect(screen.queryByRole("button", { name: "New project" })).toBeNull();
  expect(screen.queryByText("Private campaign")).toBeNull();
  resetTauri({ artifacts_request: () => ({ status: 200, body: { orgId: "d904d133-a4c4-48ac-9af7-10e369fbc098" } }) });
  click("Try again");
  expect((await screen.findAllByText("Private campaign")).length).toBeGreaterThan(0);
});

const grant = { id: "g1", granted_at: "", profile_id: "nan", canonical_path: "/work/campaign", scope: "folder" } as const;


it("stages a native folder only until creation and keeps the title on cancel", async () => {
  resetTauri({
    projects_pick_folder: () => ({ token: "pending", path: grant.canonical_path }),
    projects_prepare_folder: () => grant,
    projects_resolve_folder: () => grant.id,
  });
  setup();
  click("New project");
  nameProject("Work");
  fireEvent.click(screen.getByText("Advanced options"));
  click("Choose folder…");
  await screen.findByText(grant.canonical_path);
  expect(invokedWith("projects_prepare_folder")).toEqual([]);
  expect(screen.getByDisplayValue("Work")).toBeTruthy();
  click("Create project");
  await screen.findByLabelText("Project options");
  expect(invokedWith("projects_prepare_folder")[0]).toMatchObject({ title: "Work", token: "pending" });
  expect(readProjects("helmcode", "ana:org1")?.[0].folderGrantId).toBe("g1");
  expect(JSON.stringify(readProjects("helmcode", "ana:org1"))).not.toContain(grant.canonical_path);
});

it("retains the form on failure and retries without duplicating a project", async () => {
  const prepare = vi.fn().mockRejectedValueOnce(Error("full")).mockResolvedValue(grant);
  resetTauri({ projects_prepare_folder: prepare, projects_resolve_folder: () => grant.id });
  setup();
  click("New project");
  nameProject("Work");
  click("Create project");
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.getByDisplayValue("Work")).toBeTruthy();
  expect(readProjects("helmcode","ana:org1")).toEqual([]);
  click("Create project");
  await screen.findByLabelText("Project options");
  expect(readProjects("helmcode","ana:org1")).toHaveLength(1);
});

it("rolls back a binding if storage rejects the project", async () => {
  const bind = vi.fn().mockResolvedValue(undefined);
  render(<I18nProvider initial="en"><Projects realm="ana" profileId="nan" chats={chats}
    onBindFolder={bind} onChat={openChat} onClose={vi.fn()} onUseSkill={vi.fn()} /></I18nProvider>);
  vi.spyOn(localStorage, "setItem").mockImplementation(() => { throw Error("full"); });
  click("New project");
  nameProject("Launch");
  click("Create project");
  await screen.findByRole("alert");
  expect(bind.mock.calls).toEqual([[expect.any(String), grant.id], [expect.any(String), null]]);
  expect(readProjects("nan", "ana")).toEqual([]);
});

it("copies native selections only when confirmed and keeps removal local to the list", async () => {
  const files = vi.fn().mockResolvedValue([]);
  resetTauri({
    projects_prepare_folder: () => grant,
    projects_resolve_folder: () => grant.id,
    projects_pick_files: () => [{ token: "native", name: "notes.txt", size: 12 }],
    projects_files: files,
  });
  setup();
  click("New project");
  nameProject("Launch");
  click("Choose files");
  expect(await screen.findByText("notes.txt")).toBeTruthy();
  expect(files).not.toHaveBeenCalled();
  click("Create project");
  await screen.findByLabelText("Project options");
  expect(files.mock.calls[0][0]).toMatchObject({ tokens: ["native"], request: { grant_id: "g1" } });
  click("Project files");
  click("Remove notes.txt");
  click("Cancel");
  expect(readProjects("helmcode", "ana:org1")?.[0].files).toEqual([{ name: "notes.txt", size: 12 }]);
  click("Project files");
  click("Remove notes.txt");
  click("Save");
  await vi.waitFor(() => expect(readProjects("helmcode","ana:org1")?.[0].files).toEqual([]));
});

it.each([0,1,14])("changes folders only after confirmation for %i attachments", async n => {
  const bind = vi.fn().mockResolvedValue(undefined);
  const old = { id: "p", title: "Work", instructions: "English", folderGrantId: grant.id, conversationIds: [8],
    files: Array.from({length: n}, (_,i) => ({ name: i + ".txt", size: 12 })) };
  writeProjects("nan", "ana", [old]);
  resetTauri({
    projects_resolve_folder: () => grant.id,
    projects_pick_folder: () => ({ path: "/other", token: "native" }),
    projects_prepare_folder: () => ({ ...grant, id: "g2", canonical_path: "/other" }),
  });
  render(<I18nProvider initial="en"><Projects realm="ana" profileId="nan" initialProjectId="p"
    folders={[grant]} chats={chats} onBindFolder={bind} onChat={openChat} onClose={vi.fn()} onUseSkill={vi.fn()} /></I18nProvider>);
  for (const confirm of [false, true]) {
    fireEvent.click(within(screen.getByLabelText("Project resources")).getByRole("button", { name: "Folder" }));
    click("Choose folder…");
    await screen.findByText("/other");
    expect(!!screen.queryByText(/will stay in the previous folder/)).toBe(n > 0);
    if (n) expect(screen.getByText(/will stay in the previous folder/).textContent).toContain(n === 1 ? "1 file " : "14 files ");
    click(confirm ? "Change folder" : "Cancel");
    if (!confirm) {
      expect(bind).not.toHaveBeenCalled();
      expect(invokedWith("projects_prepare_folder")).toEqual([]);
      expect(readProjects("nan", "ana")).toEqual([old]);
    }
  }
  await vi.waitFor(() => expect(readProjects("nan","ana")).toEqual([{ ...old, folderGrantId: "g2", files: [] }]));
  expect(bind).toHaveBeenCalledWith("p", "g2");
});

it("opens files for native drops and leaves both disk and project alone on cancel", async () => {
  let id = "";
  resetTauri({
    projects_resolve_folder: () => grant.id,
    projects_drop_target: args => { id = (args?.target as { id: string } | null)?.id ?? ""; },
  });
  const old = { id: "p", title: "Work", folderGrantId: grant.id, conversationIds: [8] };
  writeProjects("nan", "ana", [old]);
  render(<I18nProvider initial="en"><Projects realm="ana" profileId="nan" initialProjectId="p"
    folders={[grant]} chats={chats} onChat={openChat} onClose={vi.fn()} onUseSkill={vi.fn()} /></I18nProvider>);
  expect(id).toBeTruthy();
  act(() => emit("projects://files", [id, [{ token:"dropped", name:"report.txt", size:11 }]]));
  expect(await screen.findByText("report.txt")).toBeTruthy();
  fireEvent.keyDown(window, {key:"Escape"});
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(invokedWith("projects_files")).toEqual([]);
  expect(readProjects("nan","ana")).toEqual([old]);
});

it("does not copy until metadata fits and retries a rejected copy with a clean library", async () => {
  const snapshots: unknown[] = [];
  const files = vi.fn().mockImplementationOnce(async () => {
    snapshots.push(readProjects("helmcode", "ana:org1"));
    throw "copy_failed";
  }).mockResolvedValue([]);
  resetTauri({
    projects_prepare_folder: () => grant,
    projects_resolve_folder: () => grant.id,
    projects_pick_files: () => [{token: "local", name: "work.txt", size: 12}],
    projects_files: files,
  });
  setup();
  click("New project");
  nameProject("Work");
  click("Choose files");
  await screen.findByText("work.txt");
  vi.spyOn(localStorage, "setItem").mockImplementationOnce(() => { throw Error("full"); });
  click("Create project");
  await screen.findByRole("alert");
  expect(files).not.toHaveBeenCalled();
  click("Create project");
  await screen.findByText(/Could not copy/);
  expect(snapshots).toEqual([[]]);
  expect(readProjects("helmcode", "ana:org1")).toEqual([]);
  click("Create project");
  await screen.findByLabelText("Project options");
  expect(readProjects("helmcode", "ana:org1")).toHaveLength(1);
  expect(files).toHaveBeenCalledTimes(2);
});
