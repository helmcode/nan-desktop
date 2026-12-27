// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import App from "./App";
import { I18nProvider } from "./i18n";
import { invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());
afterEach(cleanup);

function setup(fail = false) {
  localStorage.clear();
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "helmcode", name: "Helmcode", has_key: true, key_mask: null }],
      active_profile: "helmcode", active_user: { email: "ana@example.com", realm: "ana" },
    }),
    artifacts_request: () => ({ status: 200, body: { orgId: "12345678-0000-0000-0000-000000000001", orgName: "Studio" } }),
    conversation_list: () => [8, 7].map(id => ({ id, title: "Chat " + id, last_message: null, updated_at: "" })),
    messages_list: args => args?.conversationId === 7 ? [{
      id: 1, conversation_id: 7, role: "assistant", content: "Kit", media_path: null,
      sources: [], artifacts: [{ path: "/docs/kit.html", kind: "file" }],
    }] : [],
    gallery_list: () => {
      if (fail) { fail = false; throw Error("private"); }
      return [{ id: 9, conversation_id: 7, media_path: null, artifacts: [{ path: "/docs/kit.html", kind: "file" }] },
        { id: 1, conversation_id: 7, media_path: "/images/cat.jpg", artifacts: [
        { path: "/docs/kit.html", kind: "file" }, { path: "/docs/report.pdf", kind: "file" },
      ] }];
    },
    memory_sync: () => false, models_list: () => ["deepseek-v4-flash"], tools_grant_list: () => [],
    tts_stop: () => undefined, skills_list: () => [],
    video_list: () => [{ id: "v", title: "Trailer", updated_ms: 100, aspect: "16:9" }],
  });
  render(<I18nProvider initial="es"><App /></I18nProvider>);
}

it("shows the organization and explains how to change accounts", async () => {
  setup();
  const org = await screen.findByText("Studio");
  fireEvent.click(org);
  expect(await screen.findByText(/Para cambiar de cuenta/)).toBeTruthy();
});

it("filters results, keeps the source chat and opens its preview without reading every transcript", async () => {
  setup();
  const nav = await screen.findByRole("button", { name: "Galería" });
  expect(invokedWith("gallery_list")).toHaveLength(0);
  fireEvent.click(nav);
  const gallery = within(await screen.findByRole("region", { name: "Galería" }));
  await gallery.findByText("kit.html");
  expect(gallery.getByText("report.pdf")).toBeTruthy();
  expect(gallery.getByText("pdf")).toBeTruthy();
  expect(gallery.getByText("Trailer")).toBeTruthy();
  expect(gallery.getByText("cat.jpg")).toBeTruthy();
  expect(invokedWith("messages_list")).not.toContainEqual({ conversationId: 7 });
  const search = gallery.getByRole("searchbox");
  fireEvent.change(search, { target: { value: "nonexistent" } });
  expect(gallery.queryByText("kit.html")).toBeNull();
  fireEvent.keyDown(screen.getByRole("searchbox", { name: "Buscar conversación" }), { key: "Escape" });
  expect(gallery.queryByText("kit.html")).toBeNull();
  fireEvent.keyDown(search, { key: "Escape" });
  expect(gallery.getByText("kit.html")).toBeTruthy();
  fireEvent.click(gallery.getByRole("button", { name: "Webs" }));
  expect(gallery.queryByText("cat.jpg")).toBeNull();
  expect(gallery.getByRole("button", { name: "Añadir a proyecto" })).toBeTruthy();
  fireEvent.click(gallery.getByText("kit.html"));
  const pane = await screen.findByRole("complementary", { name: "Vista previa" });
  fireEvent.click(await within(pane).findByRole("button", { name: "Añadir a proyecto" }));
  fireEvent.change(screen.getByLabelText("Nombre del proyecto"), { target: { value: "Launch" } });
  fireEvent.click(screen.getByRole("button", { name: "Crear y añadir" }));
  fireEvent.click(nav);
  const reopened = within(await screen.findByRole("region", { name: "Galería" }));
  expect(await reopened.findByRole("button", { name: /Gestionar proyectos, Launch/ })).toBeTruthy();
  expect(reopened.getAllByText("kit.html")).toHaveLength(1);
  expect(invokedWith("messages_list")).toContainEqual({ conversationId: 7 });
});

it("keeps the video library usable on a gallery error and retries locally", async () => {
  setup(true);
  // Wait for the source chat so a list refresh cannot trigger a second gallery request.
  await screen.findByRole("button", { name: "Chat 7" });
  fireEvent.click(screen.getByRole("button", { name: "Galería" }));
  expect(await screen.findByText("Trailer")).toBeTruthy();
  expect(screen.queryByText("kit.html")).toBeNull();
  fireEvent.click(await screen.findByRole("button", { name: "Volver a intentarlo" }));
  expect(await screen.findByText("kit.html")).toBeTruthy();
});
