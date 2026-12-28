import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { invokedWith } from "../test/tauriMock";
import { fakeCore } from "./fakeCore";
import { PluginsView } from "./PluginsView";
import { plugin } from "./testData";
import type { SaveSkill } from "./types";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

afterEach(cleanup);

const button = (name: string | RegExp) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string | RegExp) => fireEvent.click(button(name));
const field = (name: string) => screen.getByLabelText<HTMLInputElement>(name);
const type = (name: string, value: string) => fireEvent.change(field(name), { target: { value } });
const dialog = () => within(screen.getByRole("dialog"));
const submit = (name: string) => fireEvent.click(dialog().getByRole("button", { name }));

async function open(): Promise<void> {
  render(
    <I18nProvider initial="es">
      <PluginsView onClose={() => undefined} onOpenProject={() => undefined} />
    </I18nProvider>,
  );
  await screen.findByRole("heading", { name: /Aún no tienes plugins|En toda la app/ });
  fireEvent.click(screen.getAllByRole("button", { name: "Crear plugin" })[0]);
  await screen.findByText("Piezas");
}

async function writeSkill(title = "Actas"): Promise<void> {
  click("Añadir skill");
  const { getByLabelText } = dialog();
  fireEvent.change(getByLabelText("Nombre"), { target: { value: title } });
  fireEvent.change(getByLabelText(/Cuándo usarla/), { target: { value: "Al acabar una reunión" } });
  fireEvent.change(getByLabelText("Instrucciones"), { target: { value: "Escribe el acta." } });
  submit("Añadir skill");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
}

async function customConnector(name = "Notas", url = "https://notas.example/mcp"): Promise<void> {
  click("Añadir conector");
  fireEvent.click(screen.getByRole("tab", { name: "Personalizado" }));
  fireEvent.change(dialog().getByLabelText("Nombre"), { target: { value: name } });
  fireEvent.change(dialog().getByLabelText(/URL/), { target: { value: url } });
}

describe("creating a plugin", () => {
  it("focuses the name and returns to the exact create button after cancel", async () => {
    fakeCore();
    await open();
    expect(document.activeElement).toBe(field("Nombre"));
    click("Cancelar");
    await screen.findByText("Aún no tienes plugins");
    expect(document.activeElement).toBe(screen.getAllByRole("button", { name: "Crear plugin" })[0]);
  });

  it("associates the visible panel with only the active connector tab", async () => {
    fakeCore();
    await open();
    await customConnector();
    const panel = dialog().getByRole("tabpanel");
    const active = dialog().getByRole("tab", { selected: true });
    expect(active.textContent).toBe("Personalizado");
    expect(panel.getAttribute("aria-labelledby")).toBe(active.id);
    expect(dialog().getByRole("tab", { selected: false }).getAttribute("aria-controls")).not.toBe(panel.id);
  });

  it("flags another connector in this draft and clears the warning for a different URL", async () => {
    fakeCore();
    await open();
    await customConnector();
    submit("Añadir");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await customConnector("Otra", "https://NOTAS.example:443/mcp");
    expect(dialog().getByRole("note").textContent).toContain("Notas");
    fireEvent.change(dialog().getByLabelText(/URL/), { target: { value: "https://notas.example/other" } });
    expect(dialog().queryByRole("note")).toBeNull();
  });

  it("cannot be created without a name and a piece", async () => {
    fakeCore();
    await open();
    expect(screen.getByText("Añade al menos un conector o una skill.")).toBeTruthy();
    type("Nombre", "Reuniones");
    expect(button("Crear plugin").disabled).toBe(true);
    await writeSkill();
    expect(button("Crear plugin").disabled).toBe(false);
    type("Nombre", "  ");
    expect(button("Crear plugin").disabled).toBe(true);
  });

  it("is created with only a skill, named after it", async () => {
    const core = fakeCore();
    await open();
    await writeSkill();
    expect(screen.queryByRole("button", { name: /^Exportar/ })).toBeNull();
    await waitFor(() => expect(field("Nombre").value).toBe("Actas"));
    expect(field("Descripción (opcional)").value).toBe("Al acabar una reunión");
    expect(screen.getByText("Lo hemos tomado de la pieza que has añadido. Puedes cambiarlo.")).toBeTruthy();
    click("Crear plugin");
    expect(await screen.findByText("«Actas» ya se puede usar en tus chats.")).toBeTruthy();
    expect(core.plugins).toHaveLength(1);
    expect(await screen.findByText("1 skill")).toBeTruthy();
  });

  it("is created with a connector and a skill, keeping the name the user wrote", async () => {
    const core = fakeCore();
    await open();
    type("Nombre", "Mi plugin");
    await customConnector();
    submit("Añadir");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await writeSkill();
    expect(field("Nombre").value).toBe("Mi plugin");
    click("Crear plugin");
    expect(await screen.findByText("1 conector · 1 skill")).toBeTruthy();
    expect(core.plugins[0].name).toBe("Mi plugin");
  });

  it("adds a service of the catalog at once and authorizes it", async () => {
    fakeCore({ test: { state: "needs_authorization" } });
    await open();
    click("Añadir conector");
    fireEvent.click(dialog().getByRole("button", { name: "Añadir Linear" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c-Linear" } }]));
    await waitFor(() => expect(field("Nombre").value).toBe("Linear"));
    expect(await screen.findByRole("button", { name: "Autorizar Linear" })).toBeTruthy();
  });

  it("asks for the client ID of a service that needs one", async () => {
    fakeCore();
    await open();
    click("Añadir conector");
    fireEvent.click(dialog().getByRole("button", { name: "Añadir GitHub" }));
    expect(invokedWith("plugins_connector_save")).toEqual([]);
    expect(dialog().getByLabelText<HTMLInputElement>("Nombre").value).toBe("GitHub");
    expect(dialog().getByRole("group", { hidden: true, name: "" }).hasAttribute("open")).toBe(true);
  });

  it("asks for the client ID when a new connector turns out to need one", async () => {
    fakeCore({ test: { state: "needs_authorization" } }, { connectors_authorize: () => ({ result: "no_registration" }) });
    await open();
    await customConnector();
    submit("Añadir");
    await waitFor(() => expect(screen.getByRole("dialog").textContent).toContain("Editar conector"));
    expect(dialog().getByLabelText<HTMLInputElement>("Nombre").value).toBe("Notas");
  });

  it("keeps a connector that does not connect only if the user insists", async () => {
    const core = fakeCore({ test: { state: "failed", reason: "unreachable" } });
    await open();
    await customConnector();
    submit("Añadir");
    expect((await screen.findByRole("alert")).textContent).toContain("No se");
    expect(core.draft?.connectors).toEqual([]);
    submit("Añadir igualmente");
    await waitFor(() => expect(core.draft?.connectors).toHaveLength(1));
  });

  it("warns about a repeated address without blocking it", async () => {
    const core = fakeCore({ plugins: [plugin({ name: "Notas internas" })] });
    await open();
    await customConnector("Otra", "https://DOCS.example:443/mcp");
    expect(dialog().getByLabelText(/URL/).getAttribute("aria-describedby")).toContain(dialog().getByRole("note").id);
    expect(dialog().getByRole("note").textContent).toBe(
      "Ya usas esta dirección en el plugin «Notas internas». Puedes añadirla, pero tendrás que autorizarla otra vez.",
    );
    submit("Añadir");
    await waitFor(() => expect(core.draft?.connectors).toHaveLength(1));
  });

  it("removes a piece without asking and empties the name taken from it", async () => {
    fakeCore();
    await open();
    await writeSkill();
    await waitFor(() => expect(field("Nombre").value).toBe("Actas"));
    click("Quitar Actas");
    await waitFor(() => expect(field("Nombre").value).toBe(""));
    expect(screen.queryByRole("button", { name: "Quitar Actas" })).toBeNull();
  });

  it("imports a skill and explains when the file is a whole plugin", async () => {
    const core = fakeCore({}, {
      plugins_skill_save: () => {
        throw { code: "path_invalid", path: "plugin.json" };
      },
    });
    await open();
    click("Añadir skill");
    fireEvent.click(screen.getByRole("tab", { name: "Importar archivo" }));
    submit("Elegir archivo");
    expect((await screen.findByRole("alert")).textContent).toBe("Esto es un plugin completo. Impórtalo desde Plugins.");
    const [call] = invokedWith("plugins_skill_save");
    expect((call?.request as SaveSkill).skill).toEqual({ kind: "pick", source: "file" });
    expect(core.draft?.skills).toEqual([]);
  });

  it("forgets the draft on cancel, asking first when it has pieces", async () => {
    const core = fakeCore();
    await open();
    await writeSkill();
    click("Cancelar");
    const ask = within(screen.getByRole("alertdialog"));
    expect(ask.getByText("Se perderán las piezas que has añadido.")).toBeTruthy();
    fireEvent.click(ask.getByRole("button", { name: "Cancelar" }));
    expect(core.draft).not.toBeNull();
    click("Volver");
    click("Salir");
    await waitFor(() => expect(core.draft).toBeNull());
    expect(core.plugins).toEqual([]);
  });

  it("leaves without asking when there is nothing to lose", async () => {
    const core = fakeCore();
    await open();
    click("Cancelar");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await waitFor(() => expect(core.draft).toBeNull());
  });

  it("stays on the screen while the plugin is being saved", async () => {
    let finish = (_: PluginView): void => undefined;
    fakeCore({}, { plugins_draft_commit: () => new Promise<PluginView>((done) => (finish = done)) });
    await open();
    await writeSkill();
    await waitFor(() => expect(button("Crear plugin").disabled).toBe(false));
    click("Crear plugin");
    await waitFor(() => expect(invokedWith("plugins_draft_commit")).toHaveLength(1));
    click("Volver");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("heading", { level: 1, name: "Crear plugin" })).toBeTruthy();
    await act(async () => finish(plugin()));
    expect(screen.queryByRole("heading", { level: 1, name: "Crear plugin" })).toBeNull();
  });

  it("discards every draft it opened except the created one", async () => {
    let next = 0;
    const discarded: unknown[] = [];
    const draft = (n: number) => ({ ...plugin(), scope: "draft", id: `d${n}` });
    fakeCore({}, {
      plugins_draft_open: () => draft(++next),
      plugins_get: () => draft(next),
      plugins_draft_discard: (args) => void discarded.push(args?.request),
    });
    const { CreatePlugin } = await import("./CreatePlugin");
    const view = render(
      <StrictMode>
        <I18nProvider initial="es">
          <CreatePlugin plugins={[]} projects={[]} project={null} onCreated={() => undefined} onCancel={() => undefined} />
        </I18nProvider>
      </StrictMode>,
    );
    await screen.findByText("Piezas");
    view.unmount();
    await waitFor(() => expect(discarded).toEqual([{ id: "d1" }, { id: "d2" }]));
  });

  it("keeps the focus in the dialog and gives it back", async () => {
    fakeCore();
    await open();
    button("Añadir skill").focus();
    click("Añadir skill");
    const box = screen.getByRole("dialog");
    expect(box.contains(document.activeElement)).toBe(true);
    const last = dialog().getByRole("button", { name: "Añadir skill" });
    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(document.activeElement).toBe(within(box).getAllByRole("button")[0]);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(button("Añadir skill"));
  });
});
