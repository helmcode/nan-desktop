// @vitest-environment jsdom
// The composer: a box with only the message and Send, and under it, outside
// the box, the +, the working folder and the permission level on the left
// and the intelligence level on the right. The box starts one line tall and grows with its text.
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
    permissions_get_level: () => "automatic",
    tts_stop: () => undefined,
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
  it("keeps only the message and Send in the box; the +, folder and level go under it", async () => {
    setup();
    const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
    const frame = box.closest(".composer-box") as HTMLElement;
    const send = screen.getByRole("button", { name: "Send" });
    expect(box.parentElement?.classList.contains("composer-bar")).toBe(true);
    expect(frame.contains(send)).toBe(true);
    expect(box.compareDocumentPosition(send) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(box.rows).toBe(1);

    const under = frame.nextElementSibling as HTMLElement;
    expect(under.classList.contains("composer-under")).toBe(true);
    const start = under.querySelector(".composer-under-start") as HTMLElement;
    const end = under.querySelector(".composer-under-end") as HTMLElement;
    const plus = screen.getByRole("button", { name: "Add files and more" });
    const folder = screen.getByTitle("Where the assistant can work");
    const level = screen.getByRole("button", { name: /^Intelligence level/ });
    for (const el of [plus, folder, level]) expect(frame.contains(el)).toBe(false);
    expect(start.contains(plus) && start.contains(folder)).toBe(true);
    expect(plus.compareDocumentPosition(folder) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(end.contains(level)).toBe(true);
  });

  it("puts the permission level to the right of the working folder", async () => {
    setup();
    const chip = await screen.findByRole("button", { name: "Permission level: Automatic" });
    const folder = screen.getByTitle("Where the assistant can work");
    const start = document.querySelector(".composer-under-start") as HTMLElement;
    expect(start.contains(chip)).toBe(true);
    expect(folder.compareDocumentPosition(chip) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("grows the message box with its text", async () => {
    setup();
    const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
    Object.defineProperty(box, "scrollHeight", { configurable: true, get: () => 72 });
    fireEvent.change(box, { target: { value: "one\ntwo\nthree" } });
    expect(box.style.height).toBe("72px");
  });

  it("keeps the box's own rounded corners, Send at the bottom of a tall box, the row under split to both ends", () => {
    const css = readFileSync("src/App.css", "utf8");
    const rule = (name: string): string => css.match(new RegExp(`\\n${name} \\{([^}]*)\\}`))?.[1] ?? "";
    expect(rule("\\.composer-box")).toContain("border-radius: var(--radius-lg)");
    expect(rule("\\.composer-bar")).toContain("align-items: flex-end");
    const under = readFileSync("src/composer/composer.css", "utf8");
    expect(under).toMatch(/\.composer-under \{[^}]*justify-content: space-between/);
  });

  it("keeps the same border on the writing box whether or not it has focus", () => {
    expect(readFileSync("src/App.css", "utf8")).not.toMatch(/\.composer-box:focus/);
    expect(readFileSync("src/projects/home.css", "utf8")).not.toMatch(/\.home-box:focus/);
  });
});
