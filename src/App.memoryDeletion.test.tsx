// @vitest-environment jsdom
// #121: a conversation deleted on another device must disappear here too,
// also when it is the one on screen, and the composer must never write into
// an id that is gone.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import App from "./App";
import { I18nProvider } from "./i18n";
import type { ChatMessageRow } from "./types";

const SIGNED_IN = {
  profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
  active_profile: "nan",
};

function row(id: number, role: string, content: string): ChatMessageRow {
  return {
    id,
    conversation_id: 7,
    role,
    content,
    model: null,
    created_at: "",
    partial: false,
    media_path: null,
    sources: [],
  };
}

beforeEach(() => {
  window.localStorage.clear();
});

afterEach(cleanup);

describe("account memory (#121)", () => {
  it("closes the open conversation another device deleted", async () => {
    let deleted = false;
    resetTauri({
      profiles_load: () => SIGNED_IN,
      conversation_list: () =>
        deleted ? [] : [{ id: 7, title: "Report", updated_at: "", last_message: null }],
      messages_list: () => [row(1, "user", "Hola")],
      memory_sync: () => deleted,
      conversation_create: () => 9,
      chat_send: () => undefined,
      models_list: () => ["deepseek-v4-flash"],
      tools_grant_list: () => [],
      permissions_get_level: () => "automatic",
      tts_stop: () => undefined,
    });
    render(
      <I18nProvider initial="es">
        <App />
      </I18nProvider>,
    );
    await screen.findByText("Hola");

    // The next sync (a turn ended, as after every reply) learns the account
    // no longer has this conversation.
    deleted = true;
    await act(async () => {
      emit("chat://done", { conversation_id: 7, reason: "completed", error_kind: null });
    });
    await waitFor(() => expect(screen.queryByText("Hola")).toBeNull());

    // The composer starts a new conversation: the gone id is never written.
    const box = await screen.findByRole("textbox", { name: "Mensaje" });
    fireEvent.change(box, { target: { value: "Nueva" } });
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")[0]?.conversationId).toBe(9));
    expect(invokedWith("chat_send").some((args) => args?.conversationId === 7)).toBe(false);
  });
});
