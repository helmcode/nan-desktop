// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within, waitFor } from "@testing-library/react";
import App from "./App";
import { I18nProvider } from "./i18n";
import { readProjects, writeProjects } from "./projects/store";
import { resetTauri, invokedWith } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

beforeEach(() => {
  localStorage.clear();
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: null }],
      active_profile: "nan", active_user: { email: "ana@example.com", realm: "ana" },
    }),
    conversation_create: () => 10,
    chat_send: () => undefined,
    conversation_list: () => [{ id: 8, title: "Marketing", last_message: null, updated_at: "" }],
    projects_resolve_folder: () => "g1",
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [{ id: "g1", profile_id: "nan", scope: "folder", canonical_path: "/work" }],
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
    fireEvent.click(await screen.findByRole("button", { name: "Lanzamiento" }));
    const page = within(screen.getByRole("region", { name: "Proyectos" }));
    expect(page.queryByRole("button", { name: /Vincular/ })).toBeNull();
    fireEvent.click(await page.findByRole("button", { name: "Marketing" }));
    const back = await screen.findByRole("button", { name: "Proyecto · Lanzamiento" });
    expect(screen.queryByRole("button", { name: "Añadir a proyecto" })).toBeNull();
    fireEvent.click(back);
    expect(await screen.findByRole("heading", { name: "Lanzamiento" })).toBeTruthy();
    expect(readProjects("nan", "ana")?.[0].conversationIds).toEqual([8]);
    view.unmount();
  }
});

it.each([0,5,6,12])("folds projects independently and persists the most recent of %i", async count => {
  writeProjects("nan", "ana", Array.from({ length: count }, (_, i) => ({
    id: String(i), title: "Work " + i, conversationIds: [],
  })));
  const view = render(<I18nProvider initial="es"><App /></I18nProvider>);
  const toggle = await screen.findByRole("button", { name: "Proyectos" });
  expect(screen.queryAllByRole("button", { name: /^Work / })).toHaveLength(Math.min(5, count));
  const more = screen.queryByText("Show More");
  expect(!!more).toBe(count > 5);
  fireEvent.click(toggle);
  expect(screen.queryAllByRole("button", { name: /^Work / })).toHaveLength(0);
  expect(screen.getByRole("button", { name: "Nuevo proyecto" })).toBeTruthy();
  expect(await screen.findByText("Marketing")).toBeTruthy();
  fireEvent.click(toggle);
  if (count > 5) {
    fireEvent.click(screen.getByText("Show More"));
    const all = screen.getAllByRole("button", { name: /^Work / });
    expect(all).toHaveLength(count);
    fireEvent.click(all[count-1]);
    expect(readProjects("nan", "ana")?.[0].title).toBe("Work " + (count-1));
    view.unmount();
    render(<I18nProvider initial="es"><App /></I18nProvider>);
    expect((await screen.findAllByRole("button", { name: /^Work / }))[0].textContent).toBe("Work " + (count-1));
  }
});

it("creates one chat on submit, with the project scope and without sharing drafts", async () => {
  writeProjects("nan", "ana", ["A","B"].map(id => ({
    id, title: "Work " + id, conversationIds: [], folderGrantId: "g1",
  })));
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  const click = async (name: string) => fireEvent.click(await screen.findByRole("button", { name }));
  const box = () => screen.getByPlaceholderText("¿En qué podemos trabajar?") as HTMLTextAreaElement;
  await click("Work A");
  expect(screen.queryByRole("button", { name: /dictar|voz/i })).toBeNull();
  fireEvent.keyDown(box(), { key: "Enter" });
  expect(invokedWith("conversation_create")).toHaveLength(0);
  fireEvent.change(box(), { target: { value: "Hello" } });
  await click("Work B");
  expect(box().value).toBe("");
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
});
