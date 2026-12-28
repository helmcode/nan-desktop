// Creating a plugin that starts with a skill of a chat, and using one there.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { invokedWith } from "../test/tauriMock";
import { fakeCore } from "./fakeCore";
import { PluginsView } from "./PluginsView";
import { plugin, projectPlugin, PROJECTS, skill } from "./testData";
import type { Seed } from "./types";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

beforeEach(() => localStorage.clear());
afterEach(cleanup);

const card: Seed = { kind: "chat", conversation_id: 7, message_id: 2, path: "/work/minutes/SKILL.md" };
const text: Seed = { kind: "text", title: "Actas", description: "Al acabar una reunión", instructions: "Escribe el acta.", hint: null };
const onUse = vi.fn();
const onTextUsed = vi.fn();

function create(seed: Seed): void {
  render(
    <StrictMode>
      <I18nProvider initial="es">
        <PluginsView
          initial={{ kind: "create", project: null, seed }}
          onClose={() => undefined}
          onOpenProject={() => undefined}
          onUse={onUse}
          onTextUsed={onTextUsed}
        />
      </I18nProvider>
    </StrictMode>,
  );
}

it("starts with the skill of a card, which the core reads again", async () => {
  fakeCore();
  create(card);
  expect(await screen.findByText("Picked")).toBeTruthy();
  expect(invokedWith("plugins_skill_save").at(-1)).toMatchObject({ request: { owner: { scope: "draft" }, skill: card } });
  await waitFor(() => expect(screen.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Picked"));
  expect(invokedWith("plugins_draft_commit")).toEqual([]);
});

it.each([
  ["not_found", "La skill del chat ha cambiado o ya no está. Puedes añadirla desde sus archivos."],
  ["io", /./],
])("says why the skill of a card is missing (%s)", async (code, said) => {
  fakeCore({}, {
    plugins_skill_save: () => {
      throw { code };
    },
  });
  create(card);
  const alert = await screen.findByRole("alert");
  expect(within(alert).getByText(said)).toBeTruthy();
  expect(screen.getByText("Añade al menos un conector o una skill.")).toBeTruthy();
});

it("starts with a complete text of a chat", async () => {
  fakeCore();
  create(text);
  expect(await screen.findByText("Actas")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("opens a text that still lacks something, to finish it, and forgets it when it is closed", async () => {
  fakeCore();
  create({ ...text, description: "", hint: "Revísala." });
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByText("Revísala.")).toBeTruthy();
  expect(dialog.getByLabelText<HTMLInputElement>("Nombre").value).toBe("Actas");
  fireEvent.change(dialog.getByLabelText(/Cuándo usarla/), { target: { value: "Siempre" } });
  fireEvent.click(dialog.getByRole("button", { name: "Añadir skill" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(await screen.findByText("Actas")).toBeTruthy();
});

it("keeps the text that the core refused, with the reason", async () => {
  fakeCore({}, {
    plugins_skill_save: () => {
      throw { code: "secret_detected", path: "SKILL.md" };
    },
  });
  create(text);
  const dialog = within(await screen.findByRole("dialog"));
  expect(dialog.getByLabelText<HTMLTextAreaElement>("Instrucciones").value).toBe("Escribe el acta.");
  expect(dialog.getByRole("alert").textContent).not.toBe("");
});

it("uses a skill in a chat of the project that its plugin is in", async () => {
  writeProjects("nan", "ana", PROJECTS);
  fakeCore({ plugins: [plugin({ name: "App", skills: [skill({ title: "Actas" })] }), projectPlugin({ name: "Web plugin", skills: [skill({ id: "s2", title: "Deploy" })] })] });
  render(
    <I18nProvider initial="es">
      <ProjectProvider profileId="nan" realm="ana">
        <PluginsView onClose={() => undefined} onOpenProject={() => undefined} onUse={onUse} onTextUsed={onTextUsed} />
      </ProjectProvider>
    </I18nProvider>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "App" }));
  // The project has a plugin in a folder with the same name.
  expect(await screen.findByText("En «Web» se usa la versión del proyecto.")).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", { name: "Usar Actas en un chat" }));
  expect(onUse).toHaveBeenLastCalledWith("s1", null);
  fireEvent.click(screen.getByRole("button", { name: "Volver" }));
  fireEvent.click(await screen.findByRole("button", { name: "Web plugin" }));
  fireEvent.click(await screen.findByRole("button", { name: "Usar Deploy en un chat" }));
  expect(onUse).toHaveBeenLastCalledWith("s2", PROJECTS[0]);
});
