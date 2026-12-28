import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { invokedWith } from "../test/tauriMock";
import { ExportButton } from "./ExportButton";
import { fakeCore } from "./fakeCore";
import { PluginsView } from "./PluginsView";
import { plugin, PROJECTS, projectPlugin, skill } from "./testData";
import { ownerOf, type PluginView } from "./types";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

beforeEach(() => {
  localStorage.clear();
  writeProjects("nan", "ana", PROJECTS);
});
afterEach(cleanup);

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));

async function open(shown: PluginView, locale: "es" | "en" = "es"): Promise<void> {
  render(
    <I18nProvider initial={locale}>
      <ProjectProvider profileId="nan" realm="ana">
        <PluginsView onClose={() => undefined} onOpenProject={() => undefined} />
      </ProjectProvider>
    </I18nProvider>,
  );
  fireEvent.click(await screen.findByRole("button", { name: shown.name }));
  await screen.findByRole("heading", { level: 1, name: shown.name });
}

describe("exporting", () => {
  it("saves the plugin that is on screen, or one of its skills", async () => {
    const shown = plugin({ skills: [skill({ name: "triage", title: "Triage" })] });
    fakeCore({ plugins: [shown] });
    await open(shown);
    const asked = { owner: ownerOf(shown), base: shown.base };
    click("Exportar");
    expect((await screen.findByText("Exportado")).getAttribute("role")).toBe("status");
    expect(invokedWith("plugins_export")).toEqual([{ request: { ...asked, skill: null } }]);
    click("Exportar la skill Triage");
    await waitFor(() => expect(screen.getAllByText("Exportado")).toHaveLength(2));
    expect(invokedWith("plugins_export")[1]).toEqual({ request: { ...asked, skill: "triage" } });
  });

  it("says nothing when the user closes the dialog", async () => {
    const shown = plugin();
    fakeCore({ plugins: [shown], exported: false });
    await open(shown);
    click("Exportar");
    await waitFor(() => expect(invokedWith("plugins_export")).toHaveLength(1));
    await waitFor(() => expect(button("Exportar").disabled).toBe(false));
    expect(screen.queryByText("Exportado")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([
    [{ code: "secret_detected", path: "plugin.json" }, /«plugin\.json» contiene/],
    [{ code: "invalid", field: "destination", reason: "refused" }, /No se puede guardar ahí/],
  ])("says why it was refused", async (refusal, text) => {
    const shown = plugin();
    fakeCore({ plugins: [shown] }, {
      plugins_export: () => {
        throw refusal;
      },
    });
    await open(shown);
    click("Exportar");
    expect((await screen.findByRole("alert")).textContent).toMatch(text);
  });

  it("asks once while it is saving, and only speaks of the version on screen", async () => {
    const answers: ((saved: boolean) => void)[] = [];
    fakeCore({}, { plugins_export: () => new Promise<boolean>((resolve) => answers.push(resolve)) });
    const shown = plugin();
    const at = (base: string) => (
      <I18nProvider initial="es">
        <ExportButton plugin={{ ...shown, base }} />
      </I18nProvider>
    );
    const view = render(at("one"));
    click("Exportar");
    click("Exportar");
    expect(invokedWith("plugins_export")).toHaveLength(1);
    expect(button("Exportar").disabled).toBe(true);
    answers[0](true);
    await screen.findByText("Exportado");
    view.rerender(at("two"));
    expect(screen.queryByText("Exportado")).toBeNull();

    click("Exportar");
    view.rerender(at("three"));
    answers[1](true);
    await waitFor(() => expect(button("Exportar").disabled).toBe(false));
    expect(screen.queryByText("Exportado")).toBeNull();
  });
});

describe("copying to a project", () => {
  it("goes to one with a folder and opens the copy", async () => {
    const shown = plugin();
    fakeCore({ plugins: [shown] });
    await open(shown);
    click("Copiar a un proyecto");
    const dialog = within(screen.getByRole("dialog", { name: "Copiar «Issues» a un proyecto" }));
    expect(dialog.getByRole<HTMLSelectElement>("combobox", { name: "Proyecto" }).value).toBe("web");
    expect(dialog.getByRole<HTMLOptionElement>("option", { name: /Loose/ }).disabled).toBe(true);
    fireEvent.click(dialog.getByRole("button", { name: "Copiar" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(invokedWith("plugins_copy_to_project")).toEqual([
      { request: { owner: ownerOf(shown), base: shown.base, project: "web" } },
    ]);
    await waitFor(() =>
      expect(invokedWith("plugins_get").pop()).toEqual({ owner: { scope: "project", project: "web", dir: "a-copy" } }),
    );
  });

  it("does not offer the project it is already in", async () => {
    const shown = projectPlugin({ name: "Deploys" });
    writeProjects("nan", "ana", PROJECTS.slice(0, 1));
    fakeCore({ plugins: [shown] });
    await open(shown, "en");
    click("Copy to a project");
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.getByText("You have no other project to copy it to.")).toBeTruthy();
    expect(dialog.getByRole<HTMLButtonElement>("button", { name: "Copy" }).disabled).toBe(true);
  });

  it("stays open and says why it was refused", async () => {
    const shown = plugin();
    fakeCore({ plugins: [shown] }, {
      plugins_copy_to_project: () => {
        throw { code: "read_only" };
      },
    });
    await open(shown);
    click("Copiar a un proyecto");
    const dialog = within(screen.getByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Copiar" }));
    expect((await dialog.findByRole("alert")).textContent).toMatch(/carpeta del proyecto/);
    expect(dialog.getByRole<HTMLButtonElement>("button", { name: "Copiar" }).disabled).toBe(false);
  });
});
