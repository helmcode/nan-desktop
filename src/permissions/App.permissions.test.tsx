// @vitest-environment jsdom
// The permission level from Settings and from the composer chip (one state),
// and "Allow in this chat" on an approval card.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import App from "../App";
import { APPROVAL_REQUEST_EVENT, APPROVAL_RESOLVED_EVENT, type ApprovalRequest } from "../core";
import { I18nProvider } from "../i18n";

type Handler = (args: Record<string, unknown> | undefined) => unknown;

function setup(extra: Record<string, Handler> = {}) {
  let level = "automatic";
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "nan",
    }),
    conversation_list: () => [{ id: 7, title: "Report", updated_at: "", last_message: null }],
    messages_list: () => [
      {
        id: 1,
        conversation_id: 7,
        role: "user",
        content: "Write notes.txt",
        model: null,
        created_at: "",
        partial: false,
        media_path: null,
        sources: [],
      },
    ],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tools_settings_get: () => ({ tools_allow_run_command: true, browser_backend: "in_app" }),
    memory_settings_get: () => ({ mode: "remote" }),
    app_info: () => ({ version: "0.2.14" }),
    tts_stop: () => undefined,
    tools_approval_respond: () => undefined,
    permissions_get_level: () => level,
    // A cancelled Full access confirmation: the core keeps the level.
    permissions_set_level: (args) => {
      if (args?.level !== "full") level = String(args?.level);
      return level;
    },
    ...extra,
  });
  render(
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
}

/// The exact `tools://approval-request` payload the core emits.
function approval(overrides: Partial<ApprovalRequest> = {}): ApprovalRequest {
  return {
    approval_id: "pa-1",
    conversation_id: 7,
    action: "write_file",
    title: "Write",
    text: "Write notes.txt?",
    summary: "write_file /Users/ana/Proyecto/notes.txt",
    path: "/Users/ana/Proyecto/notes.txt",
    dest_path: null,
    command: null,
    diff_preview: null,
    permanent: false,
    expires_in_secs: 300,
    allow_in_chat: true,
    ...overrides,
  };
}

async function openSettings(): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: /Account menu/ }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "Settings" }));
  return screen.findByRole("navigation", { name: "Settings sections" });
}

afterEach(cleanup);

describe("permission level", () => {
  it("lists Permissions first among the Settings sections", async () => {
    setup();
    const nav = await openSettings();
    expect(within(nav).getAllByRole("button")[0]?.textContent).toBe("Permissions");
  });

  it("keeps Settings and the composer chip on the same level", async () => {
    setup();
    expect(await screen.findByRole("button", { name: "Permission level: Automatic" })).toBeTruthy();
    const nav = await openSettings();
    fireEvent.click(within(nav).getByRole("button", { name: "Permissions" }));
    const group = await screen.findByRole("radiogroup", { name: "When the assistant asks" });
    fireEvent.click(within(group).getByRole("radio", { name: "Ask" }));
    await waitFor(() => expect(invokedWith("permissions_set_level")).toEqual([{ level: "ask" }]));
    await waitFor(() =>
      expect(within(group).getByRole("radio", { name: "Ask" }).getAttribute("aria-checked")).toBe("true"),
    );
    const aside = screen.getByRole("complementary", { name: "Settings sections" });
    fireEvent.click(within(aside).getByRole("button", { name: "Back to chat" }));
    expect(await screen.findByRole("button", { name: "Permission level: Ask" })).toBeTruthy();
  });

  it("keeps Automatic when the Full access confirmation is cancelled", async () => {
    setup();
    fireEvent.click(await screen.findByRole("button", { name: "Permission level: Automatic" }));
    const dialog = await screen.findByRole("dialog", { name: "Permission level" });
    fireEvent.click(within(dialog).getByRole("radio", { name: "Full access" }));
    await waitFor(() => expect(invokedWith("permissions_set_level")).toEqual([{ level: "full" }]));
    expect(await screen.findByRole("button", { name: "Permission level: Automatic" })).toBeTruthy();
  });
});

describe("Allow in this chat", () => {
  it("answers the card through the core and keeps naming the scope", async () => {
    setup({ permissions_allow_in_chat: () => undefined });
    await screen.findByText("Write notes.txt");
    act(() => emit(APPROVAL_REQUEST_EVENT, approval()));
    fireEvent.click(await screen.findByRole("button", { name: "Allow in this chat" }));
    await waitFor(() => expect(invokedWith("permissions_allow_in_chat")).toEqual([{ approvalId: "pa-1" }]));
    expect(await screen.findByText(/Allowed in this chat: Write a file/)).toBeTruthy();
    act(() => emit(APPROVAL_RESOLVED_EVENT, { approval_id: "pa-1", granted: true }));
    expect(screen.getByText(/Allowed in this chat: Write a file/)).toBeTruthy();
    expect(invokedWith("tools_approval_respond")).toEqual([]);
  });

  it("shows the card as denied when the request went stale", async () => {
    setup({
      permissions_allow_in_chat: () => {
        throw { kind: "stale_approval", message: "stale" };
      },
    });
    await screen.findByText("Write notes.txt");
    act(() => emit(APPROVAL_REQUEST_EVENT, approval()));
    fireEvent.click(await screen.findByRole("button", { name: "Allow in this chat" }));
    expect(await screen.findByText(/Denied: Write a file/)).toBeTruthy();
  });

  it("offers no in-chat grant on a delete", async () => {
    setup();
    await screen.findByText("Write notes.txt");
    act(() =>
      emit(
        APPROVAL_REQUEST_EVENT,
        approval({
          approval_id: "pa-2",
          action: "delete_path",
          summary: "delete_path /Users/ana/Proyecto/old.txt (to trash)",
          path: "/Users/ana/Proyecto/old.txt",
          allow_in_chat: false,
        }),
      ),
    );
    await screen.findByRole("button", { name: "Deny" });
    expect(screen.queryByRole("button", { name: "Allow in this chat" })).toBeNull();
  });
});
