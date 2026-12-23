// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import App from "./App";
import { I18nProvider } from "./i18n";
import { fakeCore } from "./plugins/fakeCore";
import { plugin } from "./plugins/testData";

const flags = vi.hoisted(() => ({ PLUGINS_UI: true, VOICE_UI: false }));
vi.mock("./flags", () => flags);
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
  skills_list: () => [],
  video_list: () => [],
};
const show = () => render(<I18nProvider initial="es"><App /></I18nProvider>);
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => localStorage.clear());
afterEach(cleanup);

it("has no Plugins link while the flag is off", async () => {
  flags.PLUGINS_UI = false;
  fakeCore({}, app);
  show();
  expect(await screen.findByRole("button", { name: "Proyectos" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Plugins" })).toBeNull();
});

it("asks before leaving a plugin being created with pieces, from any link", async () => {
  flags.PLUGINS_UI = true;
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
