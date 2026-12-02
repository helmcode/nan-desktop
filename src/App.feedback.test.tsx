// @vitest-environment jsdom
// F3 "Send feedback": the account menu entry and Cmd/Ctrl+Shift+F open the
// modal; a sent report closes it and the localized thank-you is the toast
// (never the server's text);
// the page sent is the coarse view, never a conversation id or a path.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import App from "./App";
import { I18nProvider } from "./i18n";

const THANKS = "Thanks for your feedback! Our team reviews every report.";

beforeEach(() => {
  window.localStorage.clear();
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "nan",
    }),
    conversation_list: () => [{ id: 7, title: "Report", updated_at: "", last_message: null }],
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    feedback_set_accepting: () => undefined,
    feedback_send: () => null,
  });
});

afterEach(cleanup);

function renderApp() {
  return render(
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
}

describe("Send feedback in the app", () => {
  it("opens from the account menu and shows the localized thank-you as a toast", async () => {
    renderApp();
    fireEvent.click(await screen.findByRole("button", { name: /Account menu/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: /Send feedback/ }));
    const dialog = screen.getByRole("dialog", { name: "Send feedback" });
    fireEvent.change(within(dialog).getByRole("combobox", { name: "Type" }), { target: { value: "bug" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: /Message/ }), {
      target: { value: "Export does nothing." },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Send feedback" })).toBeNull());
    expect(screen.getByText(THANKS).closest(".toast-success")).toBeTruthy();
    const [args] = invokedWith("feedback_send");
    expect((args as { draft: { page: string } }).draft.page).toBe("/chat");
  });

  it("opens with Cmd/Ctrl+Shift+F and keeps the draft when closed", async () => {
    renderApp();
    await screen.findByRole("button", { name: /Account menu/ });
    fireEvent.keyDown(window, { key: "F", ctrlKey: true, shiftKey: true });
    const dialog = screen.getByRole("dialog", { name: "Send feedback" });
    fireEvent.change(within(dialog).getByRole("textbox", { name: /Message/ }), { target: { value: "Half written" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true });
    const again = screen.getByRole("dialog", { name: "Send feedback" });
    expect((within(again).getByRole("textbox", { name: /Message/ }) as HTMLTextAreaElement).value).toBe("Half written");
  });

  it("reopens empty after a sent report", async () => {
    renderApp();
    await screen.findByRole("button", { name: /Account menu/ });
    fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true });
    const dialog = screen.getByRole("dialog", { name: "Send feedback" });
    fireEvent.change(within(dialog).getByRole("combobox", { name: "Type" }), { target: { value: "docs" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: /Message/ }), { target: { value: "Typo." } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Send" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Send feedback" })).toBeNull());
    fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true });
    const again = screen.getByRole("dialog", { name: "Send feedback" });
    expect((within(again).getByRole("textbox", { name: /Message/ }) as HTMLTextAreaElement).value).toBe("");
    expect((within(again).getByRole("combobox", { name: "Type" }) as HTMLSelectElement).value).toBe("");
  });

  it("the shortcut does nothing while another modal dialog is open", async () => {
    renderApp();
    await screen.findByRole("button", { name: /Account menu/ });
    const other = document.createElement("div");
    other.setAttribute("role", "dialog");
    other.setAttribute("aria-modal", "true");
    document.body.appendChild(other);
    try {
      fireEvent.keyDown(window, { key: "f", ctrlKey: true, shiftKey: true });
      expect(screen.queryByRole("dialog", { name: "Send feedback" })).toBeNull();
    } finally {
      other.remove();
    }
  });
});
