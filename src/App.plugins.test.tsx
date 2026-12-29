// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import App from "./App";
import { I18nProvider } from "./i18n";
import { fakeCore } from "./plugins/fakeCore";
import { plugin, PROJECTS, projectPlugin } from "./plugins/testData";
import { writeProjects } from "./projects/store";
import { invokedWith } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

const app = {
  profiles_load: () => ({
    profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: null }],
    active_profile: "nan",
    active_user: { email: "ana@example.com", realm: "ana" },
  }),
  conversation_list: () => [],
  messages_list: () => [],
  memory_sync: () => false,
  models_list: () => ["deepseek-v4-flash"],
  tools_grant_list: () => [],
  tts_stop: () => undefined,
  video_list: () => [],
};
const show = () => render(<I18nProvider initial="es"><App /></I18nProvider>);
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

async function openSettings() {
  fireEvent.click(await screen.findByRole("button", { name: /Menú de la cuenta/ }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "Ajustes" }));
}

beforeEach(() => localStorage.clear());
afterEach(cleanup);

it("asks before leaving a plugin being created with pieces, from any link", async () => {
  const draft = { ...plugin(), scope: "draft" as const, id: "d1" };
  const core = fakeCore({ draft }, { ...app, plugins_draft_open: () => draft });
  show();
  fireEvent.click(await screen.findByRole("button", { name: "Plugins" }));
  await screen.findByText("Aún no tienes plugins");
  fireEvent.click(screen.getAllByRole("button", { name: "Crear plugin" })[0]);
  await screen.findByText("Minutes");
  click("Proyectos");
  expect(screen.getByRole("alertdialog", { name: "¿Salir sin crear el plugin?" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Plugins" }).getAttribute("aria-current")).toBe("page");
  click("Salir");
  await waitFor(() => expect(core.draft).toBeNull());
  expect(screen.getByRole("button", { name: "Plugins" }).getAttribute("aria-current")).toBeNull();
});

it("goes to the list from any screen of Plugins", async () => {
  fakeCore({ plugins: [plugin()] }, app);
  show();
  fireEvent.click(await screen.findByRole("button", { name: "Plugins" }));
  fireEvent.click(await screen.findByRole("button", { name: /^Issues/ }));
  await screen.findByRole("heading", { level: 1, name: "Issues" });
  click("Plugins");
  expect(await screen.findByRole("switch", { name: "Usar Issues" })).toBeTruthy();
  expect(screen.queryByRole("heading", { level: 1, name: "Issues" })).toBeNull();
});

it("has one section in Settings instead of Skills and Connectors, that leads to Plugins", async () => {
  fakeCore({ plugins: [plugin()] }, app);
  show();
  await openSettings();
  const sections = within(screen.getByRole("navigation", { name: "Secciones de ajustes" }));
  expect(sections.queryByRole("button", { name: "Skills" })).toBeNull();
  expect(sections.queryByRole("button", { name: "Conectores" })).toBeNull();
  fireEvent.click(sections.getByRole("button", { name: "Plugins" }));
  expect(await screen.findByText("1 plugin instalado")).toBeTruthy();
  click("Abrir Plugins");
  expect(await screen.findByRole("switch", { name: "Usar Issues" })).toBeTruthy();
});

it("picks the skills of the plugins with a slash", async () => {
  fakeCore({ plugins: [plugin()] }, app);
  show();
  const composer = await screen.findByRole("textbox");
  fireEvent.change(composer, { target: { value: "/issu" } });
  const options = within(await screen.findByRole("group", { name: "Issues" }));
  expect(options.getByRole("option", { name: /Minutes/ })).toBeTruthy();
});

it("creates a plugin from the slash when there is nothing to pick", async () => {
  fakeCore({}, app);
  show();
  fireEvent.change(await screen.findByRole("textbox"), { target: { value: "/" } });
  click("Crear plugin");
  expect(await screen.findByText("Piezas")).toBeTruthy();
});

it("uses a skill of a plugin in a new chat", async () => {
  fakeCore({ plugins: [plugin()] }, app);
  show();
  fireEvent.click(await screen.findByRole("button", { name: "Plugins" }));
  fireEvent.click(await screen.findByRole("button", { name: /^Issues/ }));
  fireEvent.click(await screen.findByRole("button", { name: "Usar Minutes en un chat" }));
  expect(await screen.findByText("Usando: Minutes")).toBeTruthy();
});

async function openProject(name: string) {
  fireEvent.click(await screen.findByRole("button", { name: "Proyectos" }));
  fireEvent.click(await screen.findByRole("button", { name }));
}

it("uses a skill of a project plugin in a new chat of the project", async () => {
  writeProjects("nan", "ana", PROJECTS);
  const chat = { id: 7, title: "", created_at: "", updated_at: "" };
  fakeCore({ plugins: [projectPlugin()] }, {
    ...app,
    conversation_create: () => 7,
    conversation_list: () => [chat],
    projects_resolve_folder: () => "g1",
    tools_grant_list: () => [{ id: "g1", profile_id: "nan", scope: "folder", canonical_path: "/web" }],
  });
  show();
  await openProject("Web");
  fireEvent.click(within(screen.getByLabelText("Recursos del proyecto")).getByRole("button", { name: "Plugins del proyecto" }));
  fireEvent.click(screen.getByRole("tab", { name: "Instalados" }));
  fireEvent.click(await screen.findByRole("button", { name: "Issues" }));
  fireEvent.click(await screen.findByRole("button", { name: "Usar Minutes en un chat" }));
  expect(await screen.findByText("Usando: Minutes")).toBeTruthy();
  expect(invokedWith("conversation_create")).toHaveLength(1);
});

it("forgets the plugins of a project that is deleted", async () => {
  writeProjects("nan", "ana", PROJECTS);
  fakeCore({}, app);
  show();
  await openProject("Loose");
  fireEvent.click(screen.getByLabelText("Opciones del proyecto"));
  click("Eliminar proyecto");
  click("Eliminar");
  await waitFor(() => expect(invokedWith("plugins_forget_project")).toEqual([{ request: { project: "loose" } }]));
});

it("tells the core what the servers of the catalog are for, and that no project is open", async () => {
  fakeCore({}, app);
  show();
  await waitFor(() => expect(invokedWith("plugins_describe")).toHaveLength(1));
  expect(invokedWith("plugins_describe")[0]).toMatchObject({
    request: { descriptions: { "https://mcp.linear.app/mcp": expect.any(String) } },
  });
  await waitFor(() => expect(invokedWith("plugins_show_projects")).toEqual([{ request: { projects: [] } }]));
});

it("stages only project switches and keeps pending plugins blocked", async () => {
  writeProjects("nan", "ana", PROJECTS);
  fakeCore({ plugins: [projectPlugin(), projectPlugin({ dir: "review", name: "Review me", approval: "changed" })] },
    { ...app, projects_resolve_folder: () => "g1" });
  show();
  await openProject("Web");
  const rail = within(screen.getByLabelText("Recursos del proyecto"));
  expect(await rail.findByText("1 plugin")).toBeTruthy();
  const open = () => {
    fireEvent.click(within(screen.getByLabelText("Recursos del proyecto")).getByRole("button", { name: "Plugins del proyecto" }));
    fireEvent.click(screen.getByRole("tab", { name: "Instalados" }));
  };
  open();
  fireEvent.click(await screen.findByRole("switch", { name: /Issues/ }));
  expect(screen.queryByRole("switch", { name: /Review me/ })).toBeNull();
  expect(screen.getByRole("button", { name: /Revisar.*Review me/ })).toBeTruthy();
  click("Cancelar");
  expect(invokedWith("plugins_set_enabled")).toEqual([]);
  open();
  fireEvent.click(await screen.findByRole("switch", { name: /Issues/ }));
  click("Guardar");
  await waitFor(() => expect(invokedWith("plugins_set_enabled")).toEqual([
    { request: { owner: { scope: "project", project: "web", dir: "issues" }, enabled: false } },
  ]));
});
