import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { connector } from "../connectors/testData";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { emit, invokedWith } from "../test/tauriMock";
import { PLUGINS_CHANGED_EVENT } from "./api";
import { fakeCore } from "./fakeCore";
import { PluginsView } from "./PluginsView";
import { plugin, PROJECTS, projectPlugin, skill } from "./testData";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

beforeEach(() => localStorage.clear());
afterEach(cleanup);

const waiting = connector({ id: "gh", name: "GitHub", auth: "automatic", status: { state: "needs_authorization" } });
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const confirm = (name: string) => fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name }));

function show(locale: "es" | "en" = "es", onClose = () => undefined, onOpenProject = (_id: string) => undefined): void {
  render(
    <I18nProvider initial={locale}>
      <ProjectProvider profileId="nan" realm="ana">
        <PluginsView onClose={onClose} onOpenProject={onOpenProject} />
      </ProjectProvider>
    </I18nProvider>,
  );
}

async function openDetail(name = "Issues"): Promise<void> {
  show();
  fireEvent.click(await screen.findByRole("button", { name }));
  await screen.findByRole("heading", { level: 1, name });
}

describe("the installed plugins", () => {
  it.each([
    ["es", "Aún no tienes plugins", "Crear plugin"],
    ["en", "You have no plugins yet", "Create plugin"],
  ] as const)("says there are none (%s)", async (locale, title, create) => {
    fakeCore();
    show(locale);
    expect(await screen.findByRole("heading", { name: title })).toBeTruthy();
    expect(screen.getAllByRole("button", { name: create }).length).toBeGreaterThan(0);
  });

  it("shows what each plugin has and its status in words", async () => {
    fakeCore({
      plugins: [
        plugin({ id: "a", name: "Docs" }),
        plugin({ id: "b", name: "Code", connectors: [waiting], skills: [] }),
        plugin({ id: "c", name: "Notes", connectors: [], skills: [skill(), skill({ name: "two" })] }),
        plugin({ id: "d", name: "Old", enabled: false }),
      ],
    });
    show();
    const row = async (name: string) => (await screen.findByRole("button", { name })).closest("li")?.textContent;
    expect(await row("Docs")).toContain("1 conector · 1 skillConectado");
    expect(await row("Code")).toContain("1 conectorFalta autorizar GitHub");
    expect(await row("Notes")).toMatch(/2 skills$/);
    expect(await row("Old")).toContain("Desactivado");
  });

  it("shows those of each project under its name", async () => {
    writeProjects("nan", "ana", PROJECTS);
    fakeCore({ plugins: [plugin(), projectPlugin({ name: "Deploys", approval: "changed" })] });
    const onOpenProject = vi.fn();
    show("es", undefined, onOpenProject);
    const web = within(await screen.findByRole("region", { name: "Web" }));
    expect(web.getByText("Deploys")).toBeTruthy();
    expect(web.queryByText("Issues")).toBeNull();
    expect(invokedWith("plugins_in_projects")[0]).toEqual({ request: { projects: ["web"] } });
    click("Abrir el proyecto Web");
    expect(onOpenProject).toHaveBeenCalledWith("web");
    click("Revisar Deploys");
    expect(await screen.findByRole("heading", { level: 1, name: "Revisar «Issues»" })).toBeTruthy();
  });

  it("turns a plugin off with a switch that carries its name", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    show();
    const control = await screen.findByRole("switch", { name: "Usar Issues" });
    fireEvent.click(control);
    await waitFor(() => expect(core.plugins[0].enabled).toBe(false));
    expect(await screen.findByText("Desactivado")).toBeTruthy();
  });

  it("follows changes made elsewhere", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    show();
    await screen.findByText("Issues");
    core.plugins = [plugin({ name: "Renamed" })];
    act(() => emit(PLUGINS_CHANGED_EVENT, null));
    expect(await screen.findByText("Renamed")).toBeTruthy();
  });

  it("authorizes a connector from the list, once", async () => {
    fakeCore({ plugins: [plugin({ connectors: [waiting] })] });
    show();
    fireEvent.click(await screen.findByRole("button", { name: "Autorizar GitHub" }));
    await waitFor(() => expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "gh" } }]));
  });

  it("offers only the folder and deleting for a plugin it cannot read", async () => {
    const core = fakeCore({ unreadable: [{ id: "x", dir: "broken", reason: { code: "missing_folder" } }] });
    show();
    const row = within((await screen.findByText("broken")).closest("li") as HTMLElement);
    expect(row.getByText("No se puede leer")).toBeTruthy();
    expect(row.getByText("Falta su carpeta.")).toBeTruthy();
    expect(row.queryByRole("switch")).toBeNull();
    fireEvent.click(row.getByRole("button", { name: "Mostrar en la carpeta" }));
    expect(invokedWith("plugins_reveal")).toEqual([{ request: { owner: { scope: "app", id: "x" } } }]);
    fireEvent.click(row.getByRole("button", { name: "Eliminar" }));
    expect(core.unreadable).toHaveLength(1);
    confirm("Eliminar");
    await waitFor(() => expect(core.unreadable).toEqual([]));
  });

  it("says once that the connectors and skills are plugins now", async () => {
    fakeCore({ plugins: [plugin()], migrated: true });
    show();
    const notice = "Tus conectores y skills ahora son plugins. Siguen funcionando igual.";
    expect(await screen.findByText(notice)).toBeTruthy();
    cleanup();
    show();
    await screen.findByRole("button", { name: "Issues" });
    expect(screen.queryByText(notice)).toBeNull();
  });

  it("lists what could not become a plugin, with the reason", async () => {
    fakeCore({
      failed: [
        { piece: "connector", id: "c1", name: "Linear", reason: { code: "vault" } },
        { piece: "skill", id: "s1", name: null, reason: { code: "io" } },
      ],
    });
    show();
    const rows = within(await screen.findByRole("list", { name: "En toda la app" })).getAllByRole("listitem");
    expect(rows).toHaveLength(2);
    expect(rows[0].textContent).toContain("Linear");
    expect(rows[0].textContent).toContain("llavero");
    expect(within(rows[1]).queryByRole("button")).toBeNull();
  });

  it("can try again when the plugins do not load", async () => {
    let broken = true;
    fakeCore({}, {
      plugins_list: () => {
        if (broken) throw { code: "io" };
        return { plugins: [plugin()], unreadable: [], failed: [], migrated: false, projects: [] };
      },
    });
    show();
    expect(await screen.findByRole("alert")).toBeTruthy();
    broken = false;
    click("Reintentar");
    expect(await screen.findByText("Issues")).toBeTruthy();
  });
});

describe("an installed plugin", () => {
  it("changes its name and description", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Editar");
    fireEvent.change(screen.getByLabelText("Nombre"), { target: { value: " Tareas " } });
    click("Guardar");
    expect(await screen.findByRole("heading", { level: 1, name: "Tareas" })).toBeTruthy();
    expect(core.plugins[0].name).toBe("Tareas");
    expect(invokedWith("plugins_update")[0]?.request).toMatchObject({ owner: { scope: "app", id: "p1" }, base: "b1", name: "Tareas" });
  });

  it("keeps what was typed when the plugin changed on disk", async () => {
    fakeCore({ plugins: [plugin()] }, {
      plugins_update: () => {
        throw { code: "stale" };
      },
    });
    await openDetail();
    click("Editar");
    fireEvent.change(screen.getByLabelText("Nombre"), { target: { value: "Tareas" } });
    click("Guardar");
    expect((await screen.findByRole("alert")).textContent).toBe("El plugin ha cambiado. Revísalo otra vez.");
    expect(screen.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Tareas");
  });

  const save = () => fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Guardar" }));
  it.each([
    ["the details", "plugins_update", () => click("Editar"), () => click("Guardar")],
    ["a connector", "plugins_connector_save", () => click("Editar Docs"), save],
    ["a skill", "plugins_skill_save", () => click("Editar Minutes"), save],
    ["a removal", "plugins_piece_remove", () => click("Quitar Minutes"), () => confirm("Quitar")],
  ])("saves %s over the version that was on screen when it began", async (_, command, begin, end) => {
    const core = fakeCore({ plugins: [plugin({ connectors: [connector({ id: "c1", name: "Docs" })] })] });
    await openDetail();
    begin();
    core.plugins = [plugin({ ...core.plugins[0], base: "b2", description: "Changed elsewhere" })];
    await act(async () => emit(PLUGINS_CHANGED_EVENT, null));
    await waitFor(() => expect(invokedWith("plugins_get").length).toBeGreaterThan(1));
    end();
    await waitFor(() => expect(invokedWith(command)[0]?.request).toMatchObject({ base: "b1" }));
  });

  it.each([
    ["the details", "plugins_update", () => click("Editar"), () => click("Guardar")],
    ["a skill", "plugins_skill_save", () => click("Editar Minutes"), save],
  ])("saves %s over the change once the user was told of it", async (_, command, begin, end) => {
    const refuse = () => {
      throw { code: "stale" };
    };
    const core = fakeCore({ plugins: [plugin()] }, { [command]: refuse });
    await openDetail();
    begin();
    core.plugins = [plugin({ base: "b2" })];
    end();
    await screen.findByText("El plugin ha cambiado. Revísalo otra vez.");
    await waitFor(() => {
      end();
      expect(invokedWith(command).at(-1)?.request).toMatchObject({ base: "b2" });
    });
    expect(invokedWith(command)[0]?.request).toMatchObject({ base: "b1" });
  });

  it("does not let the pieces change while the details are being edited", async () => {
    fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Editar");
    expect(button("Añadir skill").matches(":disabled")).toBe(true);
    click("Cancelar");
    expect(button("Añadir skill").matches(":disabled")).toBe(false);
  });

  it("waits for the attached files and keeps the fields still while saving", async () => {
    let finish = (_: unknown): void => undefined;
    fakeCore({ plugins: [plugin()] }, { plugins_skill_save: () => new Promise((resolve) => (finish = resolve)) });
    await openDetail();
    click("Editar Minutes");
    const dialog = within(screen.getByRole("dialog"));
    const submit = dialog.getByRole<HTMLButtonElement>("button", { name: "Guardar" });
    const text = dialog.getByLabelText<HTMLTextAreaElement>("Instrucciones");
    const file = new File(["text"], "notes.md");
    fireEvent.change(dialog.getByLabelText("Añadir archivos"), { target: { files: [file] } });
    expect(submit.disabled).toBe(true);
    if (submit.form) fireEvent.submit(submit.form);
    expect(invokedWith("plugins_skill_save")).toEqual([]);
    await dialog.findByText("notes.md");
    expect(submit.disabled).toBe(false);
    fireEvent.click(submit);
    expect(text.matches(":disabled")).toBe(true);
    expect(invokedWith("plugins_skill_save")[0]?.request).toMatchObject({ skill: { added: [{ name: "notes.md" }] } });
    await act(async () => finish(null));
    expect(text.matches(":disabled")).toBe(false);
  });

  it("asks before removing a piece, and offers to delete the plugin instead of removing the last one", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Quitar Minutes");
    expect(core.plugins[0].skills).toHaveLength(1);
    confirm("Quitar");
    await waitFor(() => expect(core.plugins[0].skills).toEqual([]));
    await waitFor(() => expect(button("Quitar Docs").disabled).toBe(false));
    click("Quitar Docs");
    expect(core.plugins[0].connectors).toHaveLength(1);
    confirm("Eliminar");
    await waitFor(() => expect(core.plugins).toEqual([]));
    expect(invokedWith("plugins_piece_remove")).toHaveLength(1);
  });

  it.each([
    ["the skill", "Editar Minutes", "Instrucciones"],
    ["the connector", "Editar Docs", "Nombre"],
  ])("asks before closing the dialog of %s with something written", async (_, edit, field) => {
    fakeCore({ plugins: [plugin({ connectors: [connector({ id: "c1", name: "Docs" })] })] });
    await openDetail();
    const escape = () => fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    click(edit);
    escape();
    expect(screen.queryByRole("dialog")).toBeNull();
    click(edit);
    const box = () => within(screen.getByRole("dialog")).getByLabelText<HTMLInputElement>(field);
    fireEvent.change(box(), { target: { value: "Mine" } });
    escape();
    expect(screen.getByRole("alertdialog", { name: "¿Cerrar sin guardar?" })).toBeTruthy();
    confirm("Cancelar");
    expect(box().value).toBe("Mine");
    fireEvent.click(within(screen.getByRole("dialog")).getAllByRole("button", { name: "Cancelar" })[0]);
    confirm("Cerrar");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("lets a connector keep its schemas in every reply", async () => {
    fakeCore({ plugins: [plugin({ connectors: [connector()] })] });
    await openDetail();
    fireEvent.click(screen.getByRole("switch", { name: "Cargar siempre", hidden: true }));
    expect(invokedWith("connectors_change")[0]).toEqual({
      change: { kind: "set_always_load", id: "c1", enabled: true },
    });
  });

  it("switches a tool by name, and not while the plugin is off", async () => {
    const tool = { name: "search", title: "Search", description: null, enabled: true };
    fakeCore({ plugins: [plugin({ connectors: [connector({ tools: [tool] })] })] });
    await openDetail();
    const control = () => screen.getByRole<HTMLInputElement>("switch", { name: /Search/, hidden: true });
    fireEvent.click(control());
    expect(invokedWith("connectors_change")[0]).toEqual({
      change: { kind: "set_tool", id: "c1", tool: "search", enabled: false },
    });
    await waitFor(() => expect(control().disabled).toBe(false));
    fireEvent.click(screen.getByRole("switch", { name: "Usar Issues" }));
    await waitFor(() => expect(control().disabled).toBe(true));
    expect(control().checked).toBe(true);
  });

  it("edits a skill in place", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Editar Minutes");
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.getByLabelText<HTMLTextAreaElement>("Instrucciones").value).toBe("Write the minutes.");
    fireEvent.change(dialog.getByLabelText("Instrucciones"), { target: { value: "Be brief." } });
    fireEvent.click(dialog.getByRole("button", { name: "Guardar" }));
    await waitFor(() => expect(core.plugins[0].skills).toMatchObject([{ name: "minutes", instructions: "Be brief." }]));
  });

  it("is deleted after saying what goes with it", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Eliminar plugin");
    expect(
      screen.getByText("Se eliminarán su conector, con las credenciales guardadas, y su skill. No se puede deshacer."),
    ).toBeTruthy();
    confirm("Eliminar");
    expect(await screen.findByText("Aún no tienes plugins")).toBeTruthy();
    expect(core.plugins).toEqual([]);
  });

  it("stays on the screen until it is deleted", async () => {
    let finish = (_: unknown): void => undefined;
    fakeCore({ plugins: [plugin()] }, { plugins_delete: () => new Promise((resolve) => (finish = resolve)) });
    await openDetail();
    const back = screen.getAllByRole("button")[0];
    click("Eliminar plugin");
    confirm("Eliminar");
    fireEvent.click(back);
    expect(back.isConnected).toBe(true);
    await act(async () => finish(null));
    expect(back.isConnected).toBe(false);
  });

  it("keeps what was typed while the plugin cannot be read", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Editar");
    fireEvent.change(screen.getByLabelText("Nombre"), { target: { value: "Tareas" } });
    const before = core.plugins;
    core.plugins = [];
    act(() => emit(PLUGINS_CHANGED_EVENT, null));
    expect((await screen.findByRole("alert")).textContent).toContain("No se puede abrir este plugin");
    expect(screen.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Tareas");
    core.plugins = before;
    act(() => emit(PLUGINS_CHANGED_EVENT, null));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Tareas");
  });

  it("asks before leaving with the details half written", async () => {
    fakeCore({ plugins: [plugin()] });
    await openDetail();
    click("Editar");
    fireEvent.change(screen.getByLabelText("Nombre"), { target: { value: "Tareas" } });
    click("Volver");
    confirm("Cancelar");
    expect(screen.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Tareas");
    click("Volver");
    confirm("Salir");
    expect(await screen.findByRole("button", { name: "Issues" })).toBeTruthy();
  });

  it("goes back to the list when it no longer exists", async () => {
    const core = fakeCore({ plugins: [plugin()] });
    await openDetail();
    core.plugins = [];
    act(() => emit(PLUGINS_CHANGED_EVENT, null));
    expect((await screen.findByRole("alert")).textContent).toContain("No se puede abrir este plugin");
    click("Volver");
    expect(await screen.findByText("Aún no tienes plugins")).toBeTruthy();
  });
});
