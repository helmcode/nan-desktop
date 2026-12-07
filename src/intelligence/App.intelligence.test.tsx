// @vitest-environment jsdom
// The chat picks its model from the composer's "Intelligence level" slider;
// the chat header no longer carries a model dropdown.
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import App from "../App";
import { I18nProvider } from "../i18n";

function setup() {
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "helmcode", name: "Helmcode", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "helmcode",
      active_user: { email: "ana@example.com", realm: "realm-ana" },
    }),
    conversation_list: () => [{ id: 7, title: "Report", updated_at: "", last_message: null }],
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash", "glm5.3", "glm5.3-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    skills_list: () => [],
    artifacts_request: () => ({ status: 404, body: {} }),
    chat_send: () => undefined,
  });
  render(
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
}

afterEach(() => cleanup());

describe("intelligence level in the chat", () => {
  it("replaces the header's model dropdown with a composer button", async () => {
    setup();
    const open = await screen.findByRole("button", { name: /Intelligence level/ });
    expect(open.closest(".composer")).not.toBeNull();
    expect(screen.queryByRole("combobox", { name: "Assistant model" })).toBeNull();
  });

  it("sends with the model the slider picks", async () => {
    setup();
    fireEvent.click(await screen.findByRole("button", { name: /Intelligence level/ }));
    const slider = screen.getByRole("slider", { name: "Intelligence level" }) as HTMLInputElement;
    // The headliner stays the default: Medium, in the middle.
    await waitFor(() => expect(slider.getAttribute("aria-valuetext")).toBe("Medium, deepseek-v4-flash"));
    fireEvent.change(slider, { target: { value: "2" } });
    fireEvent.keyDown(slider, { key: "Escape" });
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "hello" } });
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")[0]?.model).toBe("glm5.3"));
  });
});
