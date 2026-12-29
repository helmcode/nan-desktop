// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within, waitFor } from "@testing-library/react";
import App from "./App";
import { I18nProvider } from "./i18n";
import { readProjects, writeProjects } from "./projects/store";
import { resetTauri, invokedWith } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

const create = vi.fn<() => Promise<number>>();
let pick = 0;
beforeEach(() => {
  pick = 0;
  create.mockReset().mockResolvedValue(10);
  localStorage.clear();
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: null }],
      active_profile: "nan", active_user: { email: "ana@example.com", realm: "ana" },
    }),
    conversation_create: create,
    attachments_pick: () => ({ staged: [{ id: "img-" + ++pick, kind: "image", name: pick + ".png",
      size: 12, preview_path: "/image" + pick + ".png" }], rejected: [] }),
    chat_send: () => undefined,
    conversation_list: () => [{ id: 8, title: "Marketing", last_message: null, updated_at: "" }],
    projects_resolve_folder: () => "g1",
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [{ id: "g1", profile_id: "nan", scope: "folder", canonical_path: "/work" }],
    permissions_get_level: () => "automatic",
    tts_stop: () => undefined,
    video_list: () => [],
  });
});
afterEach(cleanup);

it("opens a migrated project conversation without manual linking controls", async () => {
  const links = ["chat", "project", "video", "image", "file", "chat"].map(kind => ({ kind, id: "8" }));
  localStorage.setItem("helmcode.projects.v1:nan:ana", JSON.stringify([
    { id: "p", title: "Lanzamiento", folderGrantId: "g1", links },
  ]));
  for (let launch = 0; launch < 3; launch++) {
    const view = render(<I18nProvider initial="es"><App /></I18nProvider>);
    fireEvent.click(await screen.findByRole("button", { name: "Proyectos" }));
    fireEvent.click(await screen.findByRole("button", { name: "Lanzamiento" }));
    const page = within(screen.getByRole("region", { name: "Proyectos" }));
    expect(page.queryByRole("button", { name: /Vincular/ })).toBeNull();
    expect(page.getByRole("button", { name: /inteligencia/i }).textContent).toContain("Inteligencia");
    expect(await page.findByRole("button", { name: /Automático/ })).toBeTruthy();
    fireEvent.click(await page.findByRole("button", { name: "Marketing" }));
    const back = await screen.findByRole("button", { name: "Proyecto · Lanzamiento" });
    expect(screen.queryByRole("button", { name: "Añadir a proyecto" })).toBeNull();
    expect(back.parentElement?.textContent).toContain("Lanzamiento / Marketing");
    fireEvent.click(back);
    expect(await screen.findByRole("heading", { name: "Lanzamiento" })).toBeTruthy();
    expect(readProjects("nan", "ana")?.[0].conversationIds).toEqual([8]);
    view.unmount();
  }
});

it.each([0,5,6,12])("opens all %i projects from one fixed shortcut", async count => {
  writeProjects("nan", "ana", Array.from({ length: count }, (_, i) => ({
    id: String(i), title: "Work " + i, conversationIds: [],
  })));
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  const link = await screen.findByRole("button", { name: "Proyectos" });
  expect(screen.queryByText("Show More")).toBeNull();
  expect(screen.queryAllByRole("button", { name: /^Work / })).toHaveLength(0);
  fireEvent.click(link);
  expect(await screen.findByRole("button", { name: "Nuevo proyecto" })).toBeTruthy();
  expect(screen.queryAllByRole("button", { name: /^Work / })).toHaveLength(count);
  expect(await screen.findByText("Marketing")).toBeTruthy();
});

it("creates one chat on submit, with the project scope and without sharing drafts", async () => {
  writeProjects("nan", "ana", ["A","B"].map(id => ({
    id, title: "Work " + id, conversationIds: [], folderGrantId: "g1",
  })));
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  const click = async (name: string) => fireEvent.click(await screen.findByRole("button", { name }));
  const box = () => screen.getByPlaceholderText("¿En qué podemos trabajar?") as HTMLTextAreaElement;
  await click("Proyectos");
  await click("Work A");
  expect(screen.queryByRole("button", { name: /dictar|voz/i })).toBeNull();
  fireEvent.keyDown(box(), { key: "Enter" });
  expect(invokedWith("conversation_create")).toHaveLength(0);
  fireEvent.change(box(), { target: { value: "Hello" } });
  await click("Proyectos");
  await click("Work B");
  expect(box().value).toBe("");
  await click("Proyectos");
  await click("Work A");
  expect(box().value).toBe("Hello");
  const rail = within(screen.getByLabelText("Recursos del proyecto"));
  fireEvent.click(rail.getByRole("button", { name: "Instrucciones" }));
  fireEvent.change(within(screen.getByRole("dialog")).getByRole("textbox"), { target: { value: "Use Spanish" } });
  await click("Guardar");
  expect(screen.queryByText("Use Spanish")).toBeNull();
  expect(readProjects("nan", "ana")?.find(p => p.id === "B")?.instructions).toBeUndefined();
  fireEvent.keyDown(box(), { key: "Enter" });
  fireEvent.keyDown(box(), { key: "Enter" });
  await waitFor(() => expect(invokedWith("chat_send")[0]).toMatchObject({
    conversationId: 10, content: "Hello", projectInstructions: "Use Spanish", projectScope: { project_id: "A", grant_id: "g1" },
  }));
  expect(invokedWith("conversation_create")).toHaveLength(1);
  expect(readProjects("nan", "ana")?.[0].conversationIds).toEqual([10]);
  const plus = document.querySelector(".composer-box .composer-add-btn");
  expect(plus).toBeTruthy();
  fireEvent.click(plus!);
  fireEvent.click(screen.getByRole("menuitem", { name: "Archivos del proyecto" }));
  expect(await screen.findByRole("dialog", { name: "Archivos del proyecto" })).toBeTruthy();
  await click("Cancelar");
  expect(await screen.findByRole("button", { name: "Proyecto · Work A" })).toBeTruthy();
  expect(document.activeElement).toBe(document.querySelector(".composer-box .composer-add-btn"));
});

it("can cancel creation and immediately open it again", async () => {
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  fireEvent.click(await screen.findByRole("button", { name: "Proyectos" }));
  for (let n = 0; n < 2; n++) {
    fireEvent.click(await screen.findByRole("button", { name: "Nuevo proyecto" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.querySelector('[data-slot="dialog-footer"] button:disabled')).toBeTruthy();
    fireEvent.click(within(dialog).getByText("Opciones avanzadas"));
    fireEvent.change(within(dialog).getAllByRole("textbox")[0], { target: { value: "Sample" } });
    expect(dialog.querySelector('[data-slot="dialog-footer"] button:disabled')).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  }
});

it("never takes a different project's message attachments during slow chat creation", async () => {
  let resume = (_id: number) => {};
  create.mockReturnValueOnce(new Promise<number>(resolve => { resume = resolve; }));
  writeProjects("nan", "ana", ["A","B"].map(id => ({
    id, title: "Work " + id, conversationIds: [], folderGrantId: "g1",
  })));
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  const click = async (name: string) => fireEvent.click(await screen.findByRole("button", { name }));
  const attach = async (n: number) => {
    fireEvent.click(screen.getByLabelText("Adjuntar o usar un plugin"));
    await click("Adjuntar a este mensaje");
    await waitFor(() => expect(invokedWith("attachments_pick")).toHaveLength(n));
  };
  await click("Proyectos");
  await click("Work A");
  await attach(1);
  fireEvent.keyDown(screen.getByPlaceholderText("¿En qué podemos trabajar?"), { key: "Enter" });
  await waitFor(() => expect(create).toHaveBeenCalledOnce());
  await click("Proyectos");
  await click("Work B");
  await attach(2);
  await act(async () => resume(10));
  expect(invokedWith("chat_send")).toHaveLength(0);
  await click("Proyectos");
  await click("Work A");
  fireEvent.keyDown(screen.getByPlaceholderText("¿En qué podemos trabajar?"), { key: "Enter" });
  await waitFor(() => expect(invokedWith("chat_send")[0]).toMatchObject({
    attachments: [{ id: "img-1" }], projectScope: { project_id: "A" },
  }));
  expect(create).toHaveBeenCalledOnce();
});

it("moves one existing chat between projects without copying messages", async () => {
  writeProjects("nan", "ana", ["Source", "Target"].map(title => ({
    id: title, title, conversationIds: title === "Source" ? [8] : [], folderGrantId: "g1",
  })));
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  async function move() {
    fireEvent.click(await screen.findByRole("button", { name: "Opciones de «Marketing»" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Mover a proyecto" }));
    return within(screen.getByRole("dialog"));
  }
  fireEvent.click((await move()).getByText("Cancelar"));
  expect(readProjects("nan", "ana")?.[0].conversationIds).toEqual([8]);
  fireEvent.click((await move()).getByText("Target"));
  const projects = readProjects("nan", "ana");
  expect(projects?.find(p => p.id === "Source")?.conversationIds).toEqual([]);
  expect(projects?.find(p => p.id === "Target")?.conversationIds).toEqual([8]);
  fireEvent.click(screen.getByRole("button", { name: "Marketing" }));
  fireEvent.click(await screen.findByRole("button", { name: "Proyecto · Target" }));
  const page = within(await screen.findByRole("region", { name: "Proyectos" }));
  fireEvent.click(await page.findByRole("button", { name: "Marketing" }));
  expect(await screen.findByRole("button", { name: "Proyecto · Target" })).toBeTruthy();
  expect(create).not.toHaveBeenCalled();
});

it("can start project creation from the project home menu", async () => {
  writeProjects("nan","ana",[{id:"p",title:"Example",conversationIds:[],folderGrantId:"g1"}]);
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  fireEvent.click(await screen.findByRole("button", { name: "Proyectos" }));
  fireEvent.click(await screen.findByRole("button", { name: "Example" }));
  fireEvent.click(screen.getByLabelText("Opciones del proyecto"));
  fireEvent.click(screen.getByRole("button", { name: "Nuevo proyecto" }));
  expect(await screen.findByRole("dialog", { name: "Nuevo proyecto" })).toBeTruthy();
});
