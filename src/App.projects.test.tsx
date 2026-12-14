// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import App from "./App";
import { I18nProvider } from "./i18n";
import { readProjects } from "./projects/store";
import { resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

beforeEach(() => {
  localStorage.clear();
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: null }],
      active_profile: "nan", active_user: { email: "ana@example.com", realm: "ana" },
    }),
    conversation_list: () => [{ id: 8, title: "Marketing", last_message: null, updated_at: "" }],
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    skills_list: () => [],
    video_list: () => [],
  });
});
afterEach(cleanup);

it("creates and unlinks projects from chat, reflecting changes made in Projects in Recents immediately", async () => {
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  fireEvent.click(await screen.findByRole("button", { name: "Marketing" }));
  const trigger = await screen.findByRole("button", { name: "Añadir a proyecto" });
  fireEvent.click(trigger);
  fireEvent.change(screen.getByLabelText("Nombre del proyecto"), { target: { value: "  Lanzamiento  " } });
  click("Crear y añadir");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(within(screen.getByRole("complementary")).getByText("Lanzamiento")).toBeTruthy();
  expect(readProjects("nan", "ana")).toMatchObject([{ title: "Lanzamiento", links: [{ kind: "chat", id: "8" }] }]);
  click("Proyectos");
  click("Lanzamiento");
  click("Desvincular Marketing");
  expect(within(screen.getByRole("complementary")).queryByText("Lanzamiento")).toBeNull();
  click("Marketing");
  click("Añadir a proyecto");
  click("Lanzamiento");
  click("Gestionar proyectos, Lanzamiento");
  expect(screen.getByRole("button", { name: "Lanzamiento" }).getAttribute("aria-pressed")).toBe("true");
  click("Lanzamiento");
  expect(readProjects("nan", "ana")?.[0].links).toEqual([]);
  expect(screen.getByRole("button", { name: "Marketing" })).toBeTruthy();
});
