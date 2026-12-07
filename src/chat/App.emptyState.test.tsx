// @vitest-environment jsdom
// The empty chat: the brand mark and the greeting, with no keyboard hint
// under it, and a composer that invites asking Helmcode.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import App from "../App";
import { I18nProvider, type Lang } from "../i18n";

function setup(lang: Lang) {
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "helmcode", name: "Helmcode", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "helmcode",
      active_user: { email: "ana@example.com", realm: "realm-ana" },
    }),
    conversation_list: () => [],
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    skills_list: () => [],
    artifacts_request: () => ({ status: 404, body: {} }),
  });
  render(
    <I18nProvider initial={lang}>
      <App />
    </I18nProvider>,
  );
}

afterEach(() => cleanup());

describe("empty chat", () => {
  it("greets without the Enter / Shift + Enter hint", async () => {
    setup("en");
    expect(await screen.findByText("How can I help?")).toBeTruthy();
    expect(screen.queryByText(/Enter sends/)).toBeNull();
  });

  it("greets without the hint in Spanish too", async () => {
    setup("es");
    expect(await screen.findByText("¿En qué puedo ayudarte?")).toBeTruthy();
    expect(screen.queryByText(/Intro envía/)).toBeNull();
  });

  it("invites asking Helmcode in the message box", async () => {
    setup("en");
    const box = await screen.findByRole("textbox", { name: "Message" });
    expect(box.getAttribute("placeholder")).toBe("Ask Helmcode");
  });

  it("invites asking Helmcode in Spanish too", async () => {
    setup("es");
    const box = await screen.findByRole("textbox", { name: "Mensaje" });
    expect(box.getAttribute("placeholder")).toBe("Preguntar a Helmcode");
  });
});
