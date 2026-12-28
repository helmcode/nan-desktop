// @vitest-environment jsdom
// #121 + round 3: a conversation deleted on another device disappears here
// too, also when it is the one on screen, and the composer never writes into
// an id that is gone. The core reports the deleted ids (memory://deleted)
// instead of the renderer comparing lists: another reply can refresh the list
// during the same sync. What was never sent (text, queued messages, files)
// moves to a new unsent chat with a notice; a conversation still replying is
// removed when the reply ends.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { chooseFromAddMenu } from "./test/composerAddMenu";
import App from "./App";
import { I18nProvider } from "./i18n";
import type { ChatMessageRow } from "./types";

const IMAGE_PATH = "/Users/ana/Library/Application Support/app/images/attachments/aaaa.jpg";
const MOVED =
  "Esta conversación se borró en otro dispositivo. Tu texto sin enviar está en un chat nuevo.";
const DELETED = "Esta conversación se borró en otro dispositivo.";

const SIGNED_IN = {
  profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
  active_profile: "nan",
};

type Chat = { id: number; title: string; updated_at: string; last_message: null };

let chats: Chat[];
let rows: ChatMessageRow[];

function row(id: number, role: string, content: string, conversationId = 7): ChatMessageRow {
  return {
    id,
    conversation_id: conversationId,
    role,
    content,
    model: null,
    created_at: "",
    partial: false,
    media_path: null,
    sources: [],
  };
}

function handlers(extra: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {}) {
  return {
    profiles_load: () => SIGNED_IN,
    conversation_list: () => chats,
    messages_list: (args: Record<string, unknown> | undefined) =>
      args?.conversationId === 7 ? rows : [],
    memory_sync: () => false,
    conversation_create: () => 9,
    chat_send: () => undefined,
    chat_stop: () => undefined,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    permissions_get_level: () => "automatic",
    tts_stop: () => undefined,
    attachments_pick: () => ({
      staged: [{ id: "img-1", kind: "image", name: "plano.png", size: 10, preview_path: IMAGE_PATH }],
      rejected: [],
    }),
    attachments_set_accepting: () => undefined,
    attachments_internal_drag: () => undefined,
    attachment_discard: () => undefined,
    ...extra,
  };
}

function renderApp() {
  return render(
    <I18nProvider initial="es">
      <App />
    </I18nProvider>,
  );
}

const composer = () => screen.getByRole("textbox", { name: "Mensaje" }) as HTMLTextAreaElement;

beforeEach(() => {
  window.localStorage.clear();
  chats = [{ id: 7, title: "Informe", updated_at: "", last_message: null }];
  rows = [row(1, "user", "Hola")];
});

afterEach(cleanup);

describe("a conversation deleted on another device (#121)", () => {
  it("closes it even when another reply refreshed the list during the sync", async () => {
    // The exact order of the bug: the reply refreshes the list (7 is gone),
    // the sync then reports the id, and comparing the old list would find
    // nothing to forget.
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");

    // The reply ends and refreshes the list (7 is gone from the account),
    // then the same sync reports 7 deleted: comparing the list would find
    // nothing left to forget.
    chats = [];
    await act(async () => {
      emit("chat://done", { conversation_id: 7, reason: "completed", error_kind: null });
    });
    expect(invokedWith("conversation_list").length).toBeGreaterThan(1);
    await act(async () => {
      emit("memory://deleted", { conversation_id: 7 });
    });
    await waitFor(() => expect(screen.queryByText("Hola")).toBeNull());

    // The composer starts a new conversation: the gone id is never written.
    fireEvent.change(composer(), { target: { value: "Nueva" } });
    await act(async () => {
      fireEvent.keyDown(composer(), { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")[0]?.conversationId).toBe(9));
    expect(invokedWith("chat_send").some((args) => args?.conversationId === 7)).toBe(false);
  });

  it("moves the text of a closed conversation to an unsaved draft and says so", async () => {
    chats = [...chats, { id: 9, title: "Notas", updated_at: "", last_message: null }];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    fireEvent.click(await screen.findByRole("button", { name: "Notas" }));
    fireEvent.change(composer(), { target: { value: "borrador mío" } });
    fireEvent.click(await screen.findByRole("button", { name: "Informe" }));

    const informe = screen.getByRole("button", { name: "Informe" });
    informe.focus();
    await act(async () => {
      emit("memory://deleted", { conversation_id: 9 });
    });

    const notice = await screen.findByText(MOVED);
    expect(notice.closest('[role="status"]')).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Notas" })).toBeNull();
    // Never steals the focus from where the user was.
    expect(document.activeElement).toBe(informe);

    // The draft shows in Recents once the user is on another chat.
    fireEvent.click(await screen.findByRole("button", { name: "Informe" }));
    expect(await screen.findByText(/Borrador · borrador mío/)).toBeTruthy();
  });

  it("creates no draft when the deleted conversation had nothing unsent", async () => {
    chats = [...chats, { id: 9, title: "Notas", updated_at: "", last_message: null }];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    await act(async () => {
      emit("memory://deleted", { conversation_id: 9 });
    });
    expect(await screen.findByText(DELETED)).toBeTruthy();
    expect(screen.queryByText(/Borrador ·/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Notas" })).toBeNull();
  });

  it("moves the open chat's text, queue and files and never sends the queue", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    fireEvent.change(composer(), { target: { value: "primera" } });
    fireEvent.keyDown(composer(), { key: "Enter" });
    await screen.findByRole("button", { name: "Detener" });

    // A file and a message while the reply runs: they queue.
    chooseFromAddMenu("Subir imagen o archivo", "Añadir archivos y más");
    await screen.findByText("plano.png");
    fireEvent.change(composer(), { target: { value: "mira esto" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Enviar cuando termine" }));
    });
    const queue = screen.getByRole("region", { name: "Mensajes en cola" });
    expect(within(queue).getByText("mira esto")).toBeTruthy();
    expect(invokedWith("chat_send")).toHaveLength(1);

    // Still writing: it does not go before the reply ends.
    fireEvent.change(composer(), { target: { value: "no enviado" } });
    await act(async () => {
      emit("memory://deleted", { conversation_id: 7 });
    });
    expect(screen.getByText("Hola")).toBeTruthy();

    await act(async () => {
      emit("chat://done", { conversation_id: 7, reason: "user_stop", error_kind: null });
    });
    await waitFor(() => expect(screen.queryByText("Hola")).toBeNull());
    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(composer().value).toBe("no enviado\n\nmira esto");
    expect(document.activeElement).toBe(composer());
    expect(screen.getByText("plano.png")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Mensajes en cola" })).toBeNull();
    // The queued message was not sent by itself, here or in the new chat.
    expect(invokedWith("chat_send")).toHaveLength(1);
    expect(within(screen.getByRole("navigation", { name: "Historial" })).queryByText("Informe")).toBeNull();
  });

});
