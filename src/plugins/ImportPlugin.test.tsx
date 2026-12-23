import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { connector } from "../connectors/testData";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { invokedWith } from "../test/tauriMock";
import { fakeCore, type FakeCore } from "./fakeCore";
import type { LeftOut, Preview } from "./importing";
import { PluginsView } from "./PluginsView";
import { plugin, preview, PROJECTS, skill } from "./testData";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const field = (name: string | RegExp) => screen.getByLabelText<HTMLInputElement>(name);
const type = (name: string | RegExp, value: string) => fireEvent.change(field(name), { target: { value } });
const section = (name: string) => within(screen.getByRole("region", { name }));
/** The first of the two: the header comes before the list. */
const importHere = () => fireEvent.click(screen.getAllByRole("button", { name: "Importar" })[0]);

async function open(patch: Partial<FakeCore> = {}, handlers = {}): Promise<FakeCore> {
  const core = fakeCore(patch, handlers);
  writeProjects("nan", "ana", PROJECTS);
  render(
    <I18nProvider initial="es">
      <ProjectProvider profileId="nan" realm="ana">
        <PluginsView onUse={() => undefined} onTextUsed={() => undefined} onClose={() => undefined} onOpenProject={() => undefined} />
      </ProjectProvider>
    </I18nProvider>,
  );
  await waitFor(() => expect(screen.queryByText("Cargando…")).toBeNull());
  importHere();
  return core;
}

async function pick(picked: Preview, patch: Partial<FakeCore> = {}): Promise<FakeCore> {
  const core = await open({ picked, ...patch });
  click("Elegir carpeta");
  await screen.findByRole("heading", { name: `Importar «${picked.name}»` });
  return core;
}

describe("importing a plugin", () => {
  it("is offered with no plugins, next to creating one", async () => {
    fakeCore();
    await open();
    expect(screen.getByRole("heading", { name: "Importar plugin" })).toBeTruthy();
    click("Volver");
    await screen.findByText("Aún no tienes plugins");
    expect(screen.getAllByRole("button", { name: "Importar" })).toHaveLength(2);
  });

  it("shows what is added and installs it with the texts of the user", async () => {
    await pick(preview({ name: "Kit" }));
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Importar «Kit»" }));
    expect(screen.getByText("Es un plugin de Claude Code. Esto es lo que se puede usar en NaN Desktop.")).toBeTruthy();
    expect(section("Se añadirá").getByText("https://mcp.linear.app/mcp")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "No se añadirá" })).toBeNull();
    type("Nombre", " Kit de lanzamiento ");
    type(/Descripción/, "Para salir a tiempo");
    fireEvent.click(screen.getByRole("radio", { name: /En un proyecto/ }));
    click("Importar plugin");
    await screen.findByText(/«Kit de lanzamiento» ya se puede usar en el proyecto/);
    expect(invokedWith("plugins_import_commit")).toEqual([
      {
        request: {
          id: "i1",
          name: "Kit de lanzamiento",
          description: "Para salir a tiempo",
          when: {},
          project: PROJECTS[0].id,
        },
      },
    ]);
  });

  it("asks when to use a skill that does not say it", async () => {
    await pick(preview({ skills: [skill({ name: "notes", title: "Notas", description: "" })], undescribed: ["notes"] }));
    expect(button("Importar plugin").disabled).toBe(true);
    type(/Cuándo usar «Notas»/, "  ");
    expect(button("Importar plugin").disabled).toBe(true);
    type(/Cuándo usar «Notas»/, "Al publicar");
    click("Importar plugin");
    await waitFor(() => expect(invokedWith("plugins_import_commit")).toHaveLength(1));
    expect(invokedWith("plugins_import_commit")[0]).toMatchObject({ request: { when: { notes: "Al publicar" } } });
  });

  it("says what is not added and why", async () => {
    const left_out: LeftOut[] = [
      { kind: "part", part: "commands", count: 2 },
      { kind: "server", name: "files", reason: "local" },
      { kind: "part", part: "agents", count: 1 },
      { kind: "part", part: "hooks", count: 1 },
      { kind: "server", name: "extra", reason: "too_many" },
      { kind: "skill", name: "broken", error: { code: "path_invalid", path: "SKILL.md" } },
      { kind: "too_many_skills", names: ["last"] },
      { kind: "files", skill: "notes", paths: ["LICENSE", "a/b.txt"] },
      { kind: "settings", names: ["region"] },
      { kind: "dependencies", names: ["other"] },
      { kind: "path", path: "../up", reason: "outside" },
    ];
    await pick(preview({ left_out }));
    const rows = section("No se añadirá").getAllByRole("listitem").map((row) => row.textContent ?? "");
    expect(rows).toHaveLength(9);
    expect(rows[0]).toBe("2 comandos, 1 agente y acciones automáticas (hooks)NaN Desktop no los admite");
    expect(rows[1]).toBe("Conector «files»Es un servidor local");
    expect(rows[2]).toContain("como máximo 10 conectores");
    expect(rows[3]).toContain("Skill «broken»");
    expect(rows[4]).toContain("como máximo 20 skills");
    expect(rows[5]).toContain("LICENSE, a/b.txt");
    expect(rows[6]).toContain("region");
    expect(rows[7]).toContain("other");
    expect(rows[8]).toBe("../upEstá fuera de la carpeta del plugin");
  });

  it("warns about a piece that may not work and an address in use", async () => {
    const notices = [
      { kind: "skill_needs_more", skill: skill().name },
      { kind: "sign_in", connector: "Linear" },
    ] as const;
    await pick(preview({ notices: [...notices] }), {
      plugins: [plugin({ name: "Mí\u202eo", connectors: [connector({ url: "https://mcp.linear.app/mcp" })] })],
    });
    expect(screen.getByText(/Puede que no funcione del todo/)).toBeTruthy();
    expect(screen.getByText("Parte de su forma de iniciar sesión no se añade.")).toBeTruthy();
    expect(screen.getByText(/Ya usas esta dirección en el plugin «Mí\[U\+202E\]o»/)).toBeTruthy();
  });

  it("has no button to install when nothing can be used", async () => {
    const left_out: LeftOut[] = [{ kind: "part", part: "commands", count: 1 }];
    await pick(preview({ id: null, connectors: {}, skills: [], files: [], left_out }));
    expect(screen.getByText("Este plugin no tiene nada que se pueda usar en NaN Desktop.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Importar plugin" })).toBeNull();
    expect(screen.queryByLabelText("Nombre")).toBeNull();
    expect(section("No se añadirá").getByText("1 comando")).toBeTruthy();
  });

  it("shows the characters that hide in a text", async () => {
    await pick(preview({ connectors: { x: { name: "Li\u202enear", url: "https://x.example/mcp", auth: "none" } } }));
    expect(section("Se añadirá").getByText("Li[U+202E]near")).toBeTruthy();
    cleanup();
    await open({ picked: preview({ name: "K\u202eit", skills: [skill({ name: "one", title: "O\u202ene" })], undescribed: ["one"] }) });
    click("Elegir carpeta");
    expect(await screen.findByRole("heading", { name: "Importar «K[U+202E]it»" })).toBeTruthy();
    expect(screen.getByLabelText(/O\[U\+202E\]ne/)).toBeTruthy();
  });

  it("shows the manifest that will be installed", async () => {
    const text = '{ "format": 1, "unknown": "kept" }';
    await pick(preview({ files: [{ path: "plugin.json", role: "manifest", bytes: text.length, text }] }));
    expect(section("Se añadirá").getByText("plugin.json")).toBeTruthy();
    expect(section("Se añadirá").getByText(/"unknown": "kept"/)).toBeTruthy();
  });

  it.each([
    [{ code: "invalid", field: "source", reason: "catalog" }, "Esto es un catálogo de plugins. Elige la carpeta de uno."],
    [{ code: "invalid", field: "source", reason: "nothing" }, "No hemos encontrado ningún plugin aquí."],
    [{ code: "newer_format" }, "Se hizo con una versión más nueva de la app. Actualiza la app para usarlo."],
    [{ code: "path_invalid", path: "a:b" }, "«a:b» no puede formar parte de un plugin."],
    [{ code: "path_invalid", path: "a\u202eb" }, "«a[U+202E]b» no puede formar parte de un plugin."],
  ])("says why it cannot be read: %o", async (error, text) => {
    await open({}, { plugins_import_pick: () => { throw error; } });
    click("Elegir zip");
    expect((await screen.findByRole("alert")).textContent).toBe(text);
    expect(invokedWith("plugins_import_pick")).toEqual([{ request: { source: "file" } }]);
    expect(button("Elegir zip").disabled).toBe(false);
  });

  it("stays when the dialog is closed, and asks to pick again after the limit", async () => {
    const core = await open({ picked: null });
    click("Elegir carpeta");
    await waitFor(() => expect(button("Elegir carpeta").disabled).toBe(false));
    expect(screen.queryByRole("alert")).toBeNull();
    core.picked = preview();
    click("Elegir carpeta");
    await screen.findByRole("heading", { name: /Importar «/ });
    core.picked = null;
    click("Importar plugin");
    expect((await screen.findByRole("alert")).textContent).toBe("Ha pasado demasiado tiempo. Vuelve a elegir el plugin.");
    expect(button("Elegir carpeta")).toBeTruthy();
  });

  it("asks before losing what was written, and only then", async () => {
    await pick(preview());
    type("Nombre", "Otro");
    click("Cancelar");
    expect(screen.getByRole("alertdialog", { name: "¿Salir sin importar el plugin?" })).toBeTruthy();
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Salir" }));
    await screen.findByText("Aún no tienes plugins");
    importHere();
    click("Elegir carpeta");
    await screen.findByRole("heading", { name: /Importar «/ });
    click("Cancelar");
    await screen.findByText("Aún no tienes plugins");
  });
});
