// @vitest-environment jsdom
// The composer is one row, like a search bar: the + on the left, the
// message box, the working folder, the intelligence level and Send on the
// right. The box starts one line tall and grows with what is typed.
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { resetTauri } from "../test/tauriMock";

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
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
}

afterEach(() => cleanup());

describe("one-row composer", () => {
  it("puts the +, the message box, the folder, the level and Send in one row, in that order", async () => {
    setup();
    const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
    const row = box.parentElement as HTMLElement;
    expect(row.classList.contains("composer-bar")).toBe(true);
    const order = [
      screen.getByRole("button", { name: "Add files and more" }),
      box,
      screen.getByTitle("Where the assistant can work"),
      screen.getByRole("button", { name: /^Intelligence level/ }),
      screen.getByRole("button", { name: "Send" }),
    ];
    for (const el of order) expect(row.contains(el)).toBe(true);
    for (let i = 1; i < order.length; i++) {
      expect(order[i - 1].compareDocumentPosition(order[i]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    expect(box.rows).toBe(1);
  });

  it("grows the message box with its text", async () => {
    setup();
    const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
    Object.defineProperty(box, "scrollHeight", { configurable: true, get: () => 72 });
    fireEvent.change(box, { target: { value: "one\ntwo\nthree" } });
    expect(box.style.height).toBe("72px");
  });

  it("keeps the box's own rounded corners and the buttons at the bottom of a tall row", () => {
    const css = readFileSync("src/App.css", "utf8");
    const rule = (name: string): string => css.match(new RegExp(`\\n${name} \\{([^}]*)\\}`))?.[1] ?? "";
    expect(rule("\\.composer-box")).toContain("border-radius: var(--radius-lg)");
    expect(rule("\\.composer-bar")).toContain("align-items: flex-end");
  });
});
