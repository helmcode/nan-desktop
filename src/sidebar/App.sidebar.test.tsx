// @vitest-environment jsdom
// The chat sidebar: a collapse toggle that leaves an icon rail, "New chat"
// styled as a sidebar entry, and the chats under a foldable "Recents".
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import App from "../App";
import { I18nProvider } from "../i18n";
import { SIDEBAR_STORAGE_KEY } from "./sidebarPrefs";
import { readFileSync } from "node:fs";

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

const sidebar = () => screen.getByRole("complementary", { name: "Conversations" });

beforeEach(() => window.localStorage.clear());
afterEach(() => cleanup());

describe("chat sidebar", () => {
  it("keeps the account chip's chevron on the collapsed rail, with no avatar", () => {
    const css = readFileSync("src/sidebar/sidebar.css", "utf8");
    expect(css).toMatch(/\.sidebar\.collapsed \.user-chip-name \{\s*display: none;/);
    expect(css).not.toMatch(/\.sidebar\.collapsed \.user-chip > svg/);
    expect(readFileSync("src/App.css", "utf8")).not.toMatch(/^\.avatar \{/m);
  });

  it("puts the collapse toggle at the far right of the header, after the brand", async () => {
    setup();
    await screen.findByRole("button", { name: "Report" });
    const toggle = screen.getByRole("button", { name: "Collapse sidebar" });
    const head = toggle.parentElement;
    expect(head?.classList.contains("sidebar-head")).toBe(true);
    expect(head?.lastElementChild).toBe(toggle);
    expect(head?.firstElementChild?.classList.contains("sidebar-brand")).toBe(true);
    const css = readFileSync("src/sidebar/sidebar.css", "utf8");
    expect(css).toMatch(/\.sidebar-head \{[^}]*justify-content: space-between;/);
  });

  it("collapses to a rail and expands back, remembering the choice", async () => {
    setup();
    await screen.findByRole("button", { name: "Report" });
    const collapse = screen.getByRole("button", { name: "Collapse sidebar" });
    expect(collapse.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(collapse);
    expect(sidebar().classList.contains("collapsed")).toBe(true);
    // The rail keeps "New chat" reachable; the chat list is gone.
    expect(screen.getByRole("button", { name: "New chat" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Report" })).toBeNull();
    expect(JSON.parse(window.localStorage.getItem(SIDEBAR_STORAGE_KEY) ?? "{}").collapsed).toBe(true);
    const expand = screen.getByRole("button", { name: "Expand sidebar" });
    expect(expand.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(expand);
    expect(sidebar().classList.contains("collapsed")).toBe(false);
    expect(screen.getByRole("button", { name: "Report" })).toBeTruthy();
  });

  it("starts collapsed when that was the last choice", async () => {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, JSON.stringify({ collapsed: true, recentsOpen: true }));
    setup();
    await screen.findByRole("button", { name: "Expand sidebar" });
    expect(sidebar().classList.contains("collapsed")).toBe(true);
  });

  it("shows New chat as a highlighted sidebar entry, not a primary button", async () => {
    setup();
    const newChat = await screen.findByRole("button", { name: "New chat" });
    expect(newChat.classList.contains("sidebar-link")).toBe(true);
    expect(newChat.classList.contains("sidebar-link-new")).toBe(true);
    expect(newChat.classList.contains("btn-primary")).toBe(false);
  });

  it("lists the chats under a foldable Recents heading", async () => {
    setup();
    await screen.findByRole("button", { name: "Report" });
    const recents = screen.getByRole("button", { name: "Recents" });
    expect(recents.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(recents);
    expect(recents.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("button", { name: "Report" })).toBeNull();
    expect(JSON.parse(window.localStorage.getItem(SIDEBAR_STORAGE_KEY) ?? "{}").recentsOpen).toBe(false);
    fireEvent.click(recents);
    expect(screen.getByRole("button", { name: "Report" })).toBeTruthy();
  });

  it("in Settings, offers Back to chat right above Account", async () => {
    setup();
    await screen.findByRole("button", { name: "Report" });
    fireEvent.click(screen.getByRole("button", { name: /Account menu/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Settings" }));
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const aside = screen.getByRole("complementary", { name: "Settings sections" });
    const back = within(aside).getByRole("button", { name: "Back to chat" });
    expect(back.classList.contains("sidebar-link")).toBe(true);
    const account = within(nav).getByRole("button", { name: "Account" });
    expect(back.compareDocumentPosition(account) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(back);
    expect(await screen.findByRole("button", { name: "Report" })).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
  });
});
