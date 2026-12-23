import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { Projects } from "../projects/Projects";
import { writeProjects } from "../projects/store";
import { invokedWith } from "../test/tauriMock";
import { fakeCore, type FakeCore } from "./fakeCore";
import { plugin, PROJECTS, projectPlugin, skill } from "./testData";

vi.mock("../flags", () => ({ PLUGINS_UI: true, VOICE_UI: false }));
vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

beforeEach(() => {
  localStorage.clear();
  writeProjects("nan", "ana", PROJECTS);
});
afterEach(cleanup);

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const section = () => screen.findByRole("region", { name: "Plugins de este proyecto" });
const confirm = (name: string) => fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name }));

function show(core: Partial<FakeCore>, project = "web") {
  const fake = fakeCore(core, { messages_list: () => [], video_list: () => [] });
  const onOpenPlugins = vi.fn();
  render(
    <I18nProvider initial="es">
      <Projects
        realm="ana"
        profileId="nan"
        chats={[]}
        activeChat={null}
        initialProjectId={project}
        onVideo={vi.fn()}
        onChat={vi.fn()}
        onClose={vi.fn()}
        onOpenPlugins={onOpenPlugins}
        onUseSkill={vi.fn()}
      />
    </I18nProvider>,
  );
  return { fake, onOpenPlugins };
}

describe("the plugins of a project", () => {
  it("lists its own and counts those of the app that work there", async () => {
    const { onOpenPlugins } = show({
      plugins: [plugin(), plugin({ id: "p2", folder: "docs" }), projectPlugin({ name: "Deploys" })],
    });
    expect(await screen.findByRole("button", { name: "Deploys" })).toBeTruthy();
    // The project's takes the place of the app's in the same folder.
    click("Aquí también funciona el plugin que tienes activo en toda la app.");
    expect(onOpenPlugins).toHaveBeenCalledOnce();
  });

  it("asks for a folder before adding any", async () => {
    show({}, "loose");
    expect(within(await section()).getByText("Elige una carpeta para añadir plugins")).toBeTruthy();
    expect(button("Añadir plugin").disabled).toBe(true);
    expect(invokedWith("plugins_in_projects")).toEqual([]);
  });

  it("says that the folder cannot be read", async () => {
    show({ damaged: { project: "web", error: { code: "io" } } });
    expect(await screen.findByText("No se puede leer la carpeta del proyecto.")).toBeTruthy();
  });

  it("offers only the folder of a plugin that cannot be read", async () => {
    show({ damaged: { project: "web", unreadable: [{ dir: "broken", reason: { code: "missing_folder" } }] } });
    const row = within((await screen.findByText("broken")).closest("li")!);
    expect(row.getAllByRole("button").map((one) => one.textContent)).toEqual(["Mostrar en la carpeta"]);
    fireEvent.click(row.getByRole("button"));
    await waitFor(() =>
      expect(invokedWith("plugins_reveal")).toEqual([
        { request: { owner: { scope: "project", project: "web", dir: "broken" } } },
      ]),
    );
  });

  it("goes from the review to the approved plugin and back to the project", async () => {
    show({ plugins: [projectPlugin({ approval: "new" })] });
    await screen.findByText("Por revisar");
    expect(screen.queryByRole("switch")).toBeNull();
    click("Revisar Issues");
    await screen.findByRole("heading", { level: 1, name: "Revisar «Issues»" });
    click("Aprobar plugin");
    await screen.findByRole("heading", { level: 1, name: "Issues" });
    click("Web");
    expect(await screen.findByRole("switch", { name: "Usar Issues" })).toBeTruthy();
  });

  it("installs an available one in the project it was opened from", async () => {
    show({});
    await section();
    click("Añadir plugin");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Ver disponibles" }));
    fireEvent.click(await screen.findByRole("button", { name: "Instalar Linear" }));
    expect(screen.getByLabelText<HTMLSelectElement>("Proyecto").value).toBe("web");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Instalar" }));
    await screen.findByRole("heading", { level: 1, name: "Linear" });
    expect(invokedWith("plugins_draft_commit")).toMatchObject([{ request: { project: "web", name: "Linear" } }]);
  });

  it("imports a plugin into the project it was opened from", async () => {
    show({});
    await section();
    click("Añadir plugin");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Importar plugin" }));
    click("Elegir carpeta");
    await screen.findByRole("heading", { name: /Importar «/ });
    click("Importar plugin");
    await waitFor(() => expect(invokedWith("plugins_import_commit")).toMatchObject([{ request: { project: "web" } }]));
    await section();
  });

  it("creates a plugin in the project it was opened from", async () => {
    show({});
    await section();
    click("Añadir plugin");
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Crear plugin" }));
    await screen.findByText("Piezas");
    expect(screen.getByRole<HTMLInputElement>("radio", { name: /En un proyecto/ }).checked).toBe(true);
    expect(screen.getByLabelText<HTMLSelectElement>("Proyecto").value).toBe("web");
    click("Añadir skill");
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.click(dialog.getByRole("tab", { name: "Importar archivo" }));
    fireEvent.click(dialog.getByRole("button", { name: /carpeta/i }));
    await waitFor(() => expect(button("Crear plugin").disabled).toBe(false));
    click("Crear plugin");
    expect((await screen.findByText(/Web/, { selector: "[role=status]" })).textContent).toContain("Picked");
    expect(invokedWith("plugins_draft_commit")).toMatchObject([{ request: { name: "Picked", project: "web" } }]);
  });

  it("deletes only the version that was on screen when it asked", async () => {
    const seen = projectPlugin({ base: "h1" });
    const { fake } = show({ plugins: [seen] });
    fireEvent.click(await screen.findByRole("button", { name: "Issues" }));
    await screen.findByRole("heading", { level: 1, name: "Issues" });
    click("Eliminar plugin");
    fake.plugins = [{ ...seen, base: "h2", name: "Issues 2" }];
    fireEvent.focus(window);
    await screen.findByRole("heading", { level: 1, name: "Issues 2" });
    confirm("Eliminar");
    await waitFor(() => expect(invokedWith("plugins_delete")).toHaveLength(1));
    expect(invokedWith("plugins_delete")).toMatchObject([{ request: { base: "h1" } }]);
  });

  it("deletes one after saying that it is shared", async () => {
    const { fake } = show({ plugins: [projectPlugin()] });
    fireEvent.click(await screen.findByRole("button", { name: "Issues" }));
    await screen.findByRole("heading", { level: 1, name: "Issues" });
    click("Eliminar plugin");
    expect(screen.getByRole("alertdialog").textContent).toContain(
      "Se borrará de la carpeta del proyecto, también para quien la comparta.",
    );
    confirm("Eliminar");
    await section();
    expect(fake.plugins).toEqual([]);
  });

  it("asks before the first edit of one that older versions read", async () => {
    show({ plugins: [projectPlugin({ legacy: true, connectors: [], skills: [skill()] })] });
    fireEvent.click(await screen.findByRole("button", { name: "Issues" }));
    await screen.findByRole("heading", { level: 1, name: "Issues" });
    for (const edit of ["Editar", "Editar Minutes", "Añadir conector"]) {
      click(edit);
      expect(screen.getByRole("alertdialog", { name: "¿Editar este plugin?" })).toBeTruthy();
      confirm("Cancelar");
      expect(screen.queryByRole("dialog")).toBeNull();
    }
    click("Editar");
    confirm("Editar");
    expect(screen.getByLabelText("Nombre")).toBeTruthy();
  });

  it("only offers the review of one that is not approved", async () => {
    const { fake } = show({ plugins: [projectPlugin()] });
    const row = await screen.findByRole("button", { name: "Issues" });
    // It changes after the list was read.
    fake.plugins = [projectPlugin({ approval: "changed" })];
    fireEvent.click(row);
    expect(await screen.findByRole("button", { name: "Revisar" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Editar" })).toBeNull();
  });

  it("offers the review and keeps what was written when the plugin changes while it is open", async () => {
    const { fake } = show({ plugins: [projectPlugin()] });
    fireEvent.click(await screen.findByRole("button", { name: "Issues" }));
    fireEvent.click(await screen.findByRole("button", { name: "Editar" }));
    fireEvent.change(screen.getByLabelText("Nombre"), { target: { value: "Half written" } });
    fake.plugins = [projectPlugin({ approval: "changed" })];
    fireEvent.focus(window);
    const review = await screen.findByRole("button", { name: "Revisar" });
    expect(screen.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Half written");
    fireEvent.click(review);
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Salir" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Revisar «Issues»" })).toBeTruthy();
  });

  it("leaves the project page with Escape only when no plugin is open", async () => {
    show({ plugins: [projectPlugin()] });
    fireEvent.click(await screen.findByRole("button", { name: "Issues" }));
    await screen.findByRole("heading", { level: 1, name: "Issues" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("heading", { level: 1, name: "Issues" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: PROJECTS[0].title }));
    await screen.findByRole("button", { name: "Issues" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: "Issues" })).toBeNull();
  });
});
