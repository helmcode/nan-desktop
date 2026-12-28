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

function rank(id: string, intelligence: number) {
  return {
    id,
    display_name: null,
    mode: "chat",
    intelligence,
    vision: false,
    audio_input: null,
    function_calling: null,
    tool_choice: null,
    reasoning: null,
    response_schema: null,
    reasoning_effort_levels: null,
    context_window: null,
    max_output_tokens: null,
  };
}

const CATALOG = [rank("deepseek-v4-flash", 2), rank("glm5.3", 3), rank("glm5.3-flash", 1)];

function setup(extra: Record<string, () => unknown> = {}) {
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
    models_catalog: () => CATALOG,
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    artifacts_request: () => ({ status: 404, body: {} }),
    chat_send: () => undefined,
    ...extra,
  });
  render(
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
}

/**
 * Opens the slider and waits for the ranked models. Until they load it holds
 * only the headliner, which also reads "Medium", and End has nowhere to go.
 */
async function openLoadedSlider(): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: /Intelligence level/ }));
  const slider = screen.getByRole("slider", { name: "Intelligence level" });
  await waitFor(() => {
    expect(slider.getAttribute("aria-valuemax")).toBe("2");
    // The headliner stays the default: Medium, in the middle.
    expect(slider.getAttribute("aria-valuenow")).toBe("1");
    expect(slider.getAttribute("aria-valuetext")).toBe("Medium, deepseek-v4-flash");
  });
  return slider;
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
    const slider = await openLoadedSlider();
    fireEvent.keyDown(slider, { key: "End" });
    fireEvent.keyDown(slider, { key: "Escape" });
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "hello" } });
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")[0]?.model).toBe("glm5.3"));
  });

  it("orders the slider by the catalog's intelligence", async () => {
    setup({ models_catalog: () => [rank("glm5.3", 1), rank("deepseek-v4-flash", 2), rank("glm5.3-flash", 3)] });
    const slider = await openLoadedSlider();
    fireEvent.keyDown(slider, { key: "End" });
    await waitFor(() => expect(slider.getAttribute("aria-valuetext")).toBe("High, glm5.3-flash"));
    fireEvent.keyDown(slider, { key: "Home" });
    await waitFor(() => expect(slider.getAttribute("aria-valuetext")).toBe("Low, glm5.3"));
  });
});
