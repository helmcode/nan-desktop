// @vitest-environment jsdom
// #121 + rounds 3-4: a conversation deleted on another device disappears here
// too, also when it is the one on screen, and the composer never writes into
// an id that is gone. The core reports the deleted ids of a whole sync
// (memory://deleted), with the profile they belong to: another reply can
// refresh the list during the same sync, so the renderer never compares
// lists. What was never sent (text, queued messages, files) moves to a new
// unsent chat with a notice; a conversation still replying is removed when
// the reply ends.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { chooseFromAddMenu } from "./test/composerAddMenu";
import App from "./App";
import { I18nProvider } from "./i18n";
import type { ChatMessageRow, MessageAttachment } from "./types";

const IMAGE_PATH = "/Users/ana/Library/Application Support/app/images/attachments/aaaa.jpg";
const MOVED =
  "Esta conversación se borró en otro dispositivo. Tu texto sin enviar está en un chat nuevo.";
const NOTAS_MOVED =
  "La conversación «Notas» se borró en otro dispositivo. Tu texto sin enviar está en un chat nuevo.";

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

/// The core's one event per sync: local ids and titles of the profile.
function deleted(entries: Array<{ id: number; title: string }>, profileId = "nan"): void {
  emit("memory://deleted", {
    profile_id: profileId,
    conversations: entries.map((entry) => ({ conversation_id: entry.id, title: entry.title })),
  });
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
      deleted([{ id: 7, title: "Informe" }]);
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

  it("names a closed conversation and moves its text to an unsaved draft", async () => {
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
      deleted([{ id: 9, title: "Notas" }]);
    });

    const notice = await screen.findByText(NOTAS_MOVED);
    expect(notice.closest('[role="status"]')).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Notas" })).toBeNull();
    // Never steals the focus from where the user was.
    expect(document.activeElement).toBe(informe);

    // The draft shows in Recents once the user is on another chat.
    fireEvent.click(await screen.findByRole("button", { name: "Informe" }));
    expect(await screen.findByText(/Borrador · borrador mío/)).toBeTruthy();
  });

  it("cuts a long title in the notice", async () => {
    const long = "Una conversación con un título larguísimo que no cabe entero en el aviso";
    chats = [...chats, { id: 9, title: long, updated_at: "", last_message: null }];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    await act(async () => {
      deleted([{ id: 9, title: long }]);
    });
    const cut = Array.from(long).slice(0, 48).join("").trimEnd();
    const notice = await screen.findByText(
      `La conversación «${cut}…» se borró en otro dispositivo.`,
    );
    expect(notice.closest('[role="status"]')).toBeTruthy();
    expect(screen.queryByText(long)).toBeNull();
  });

  it("creates no draft when the deleted conversation had nothing unsent", async () => {
    chats = [...chats, { id: 9, title: "Notas", updated_at: "", last_message: null }];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    await act(async () => {
      deleted([{ id: 9, title: "Notas" }]);
    });
    expect(
      await screen.findByText("La conversación «Notas» se borró en otro dispositivo."),
    ).toBeTruthy();
    expect(screen.queryByText(/Borrador ·/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Notas" })).toBeNull();
  });

  it("says several deletions once and says the text moved", async () => {
    chats = [
      ...chats,
      { id: 8, title: "Cuentas", updated_at: "", last_message: null },
      { id: 9, title: "Notas", updated_at: "", last_message: null },
    ];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    fireEvent.click(await screen.findByRole("button", { name: "Notas" }));
    fireEvent.change(composer(), { target: { value: "borrador mío" } });
    fireEvent.click(await screen.findByRole("button", { name: "Informe" }));

    await act(async () => {
      deleted([
        { id: 8, title: "Cuentas" },
        { id: 9, title: "Notas" },
      ]);
    });
    const text =
      "Se han borrado 2 conversaciones en otro dispositivo. Tu texto sin enviar está en chats nuevos.";
    expect(screen.getAllByText(text)).toHaveLength(1);
    expect(screen.getByText(text).closest('[role="status"]')).toBeTruthy();
    expect(screen.queryByText(NOTAS_MOVED)).toBeNull();
    expect(screen.queryByRole("button", { name: "Cuentas" })).toBeNull();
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
      deleted([{ id: 7, title: "Informe" }]);
    });
    expect(screen.getByText("Hola")).toBeTruthy();

    // The core emits chat://stopped when a deletion aborts a turn; a turn
    // that ends on its own says done. Either way the parked deletion goes.
    await act(async () => {
      emit("chat://stopped", { conversation_id: 7, reason: "user_stop", error_kind: null });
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

  it("keeps the files past the tray limit in another draft, in order", async () => {
    let call = 0;
    const batch = () => {
      const from = call * 6;
      call += 1;
      return {
        staged: Array.from({ length: 6 }, (_, i) => ({
          id: `f${from + i}`,
          kind: "image",
          name: `f${from + i}.png`,
          size: 10,
          preview_path: `/data/images/f${from + i}.png`,
        })),
        rejected: [],
      };
    };
    resetTauri(handlers({ attachments_pick: batch }));
    renderApp();
    await screen.findByText("Hola");
    fireEvent.change(composer(), { target: { value: "primera" } });
    fireEvent.keyDown(composer(), { key: "Enter" });
    await screen.findByRole("button", { name: "Detener" });

    chooseFromAddMenu("Subir imagen o archivo", "Añadir archivos y más");
    await screen.findByText("f0.png");
    fireEvent.change(composer(), { target: { value: "uno" } });
    fireEvent.click(screen.getByRole("button", { name: "Enviar cuando termine" }));
    chooseFromAddMenu("Subir imagen o archivo", "Añadir archivos y más");
    await screen.findByText("f6.png");
    fireEvent.change(composer(), { target: { value: "dos" } });
    fireEvent.click(screen.getByRole("button", { name: "Enviar cuando termine" }));

    await act(async () => {
      deleted([{ id: 7, title: "Informe" }]);
      emit("chat://stopped", { conversation_id: 7, reason: "user_stop", error_kind: null });
    });

    // Ten in the kept draft on screen, the next two in another one.
    for (let i = 0; i < 10; i += 1) expect(screen.getByText(`f${i}.png`)).toBeTruthy();
    expect(screen.queryByText("f10.png")).toBeNull();
    expect(await screen.findByText(/Borrador · f10\.png/)).toBeTruthy();
  });

  it("keeps a typed send whose conversation is gone, with the moved notice", async () => {
    resetTauri(
      handlers({
        chat_send: () => Promise.reject("conversation_gone"),
      }),
    );
    renderApp();
    await screen.findByText("Hola");
    chats = [];
    fireEvent.change(composer(), { target: { value: "no se pierde" } });
    await act(async () => {
      fireEvent.keyDown(composer(), { key: "Enter" });
    });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Informe" })).toBeNull());
    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(composer().value).toBe("no se pierde");
    expect(invokedWith("chat_send")).toHaveLength(1);
  });

  it("keeps an image request whose conversation is gone as an unsent draft", async () => {
    resetTauri(
      handlers({
        image_generate: () => Promise.reject("conversation_gone"),
      }),
    );
    renderApp();
    await screen.findByText("Hola");
    chats = [];
    chooseFromAddMenu("Crear una imagen", "Añadir archivos y más");
    const prompt = screen.getByRole("textbox", { name: "Descripción de la imagen" });
    fireEvent.change(prompt, { target: { value: "un gato" } });
    await act(async () => {
      fireEvent.keyDown(prompt, { key: "Enter" });
    });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Informe" })).toBeNull());
    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(composer().value).toBe("un gato");
  });

  it("moves an open message edit's text and added files to the unsent draft", async () => {
    const stored: MessageAttachment = {
      id: "a1",
      kind: "image",
      name: "foto.png",
      size: 10,
      path: "/p/a1.jpg",
      truncated: false,
    };
    rows = [{ ...row(1, "user", "Hola"), attachments: [stored] }];
    resetTauri(
      handlers({
        attachments_pick: () => ({
          staged: [{ id: "n1", kind: "text", name: "extra.md", size: 12, preview_path: null }],
          rejected: [],
        }),
        attachment_read: () => new TextEncoder().encode("# Más").buffer,
      }),
    );
    renderApp();
    await screen.findByText("Hola");
    fireEvent.click(screen.getByRole("button", { name: "Editar este mensaje" }));
    const box = screen.getByRole("group", { name: "Editar mensaje" });
    const input = within(box).getByRole("textbox", { name: "Mensaje editado" }) as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "Hola editado" } });
    await act(async () => {
      fireEvent.click(within(box).getByRole("button", { name: "Adjuntar archivos" }));
    });
    await within(box).findByText("extra.md");
    // The stored message's own attachment belongs to it, not to the draft.
    expect(within(box).getByText("foto.png")).toBeTruthy();

    await act(async () => {
      deleted([{ id: 7, title: "Informe" }]);
    });
    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(screen.queryByRole("group", { name: "Editar mensaje" })).toBeNull();
    expect(composer().value).toBe("Hola editado");
    expect(screen.getByText("extra.md", { selector: ".attach-name" })).toBeTruthy();
    expect(screen.queryByText("foto.png", { selector: ".attach-name" })).toBeNull();
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("reads in the new draft a document the edit box was still reading", async () => {
    const reads: Array<(bytes: ArrayBuffer) => void> = [];
    resetTauri(
      handlers({
        attachments_pick: () => ({
          staged: [{ id: "n1", kind: "text", name: "extra.md", size: 12, preview_path: null }],
          rejected: [],
        }),
        attachment_read: () => {
          const read = Promise.withResolvers<ArrayBuffer>();
          reads.push(read.resolve);
          return read.promise;
        },
      }),
    );
    renderApp();
    await screen.findByText("Hola");
    fireEvent.click(screen.getByRole("button", { name: "Editar este mensaje" }));
    const box = screen.getByRole("group", { name: "Editar mensaje" });
    fireEvent.change(within(box).getByRole("textbox", { name: "Mensaje editado" }), {
      target: { value: "Hola editado" },
    });
    await act(async () => {
      fireEvent.click(within(box).getByRole("button", { name: "Adjuntar archivos" }));
    });
    const chip = () => screen.getByText("extra.md", { selector: ".attach-name" }).closest("li");
    await waitFor(() => expect(chip()?.getAttribute("aria-busy")).toBe("true"));

    await act(async () => {
      deleted([{ id: 7, title: "Informe" }]);
    });
    expect(await screen.findByText(MOVED)).toBeTruthy();
    // The file arrives with its text unread (the box's reader dropped its
    // result when the edit ended): the draft reads it again.
    expect(chip()?.getAttribute("aria-busy")).toBe("true");
    fireEvent.change(composer(), { target: { value: "mira esto" } });
    await act(async () => {
      fireEvent.keyDown(composer(), { key: "Enter" });
    });
    expect(invokedWith("chat_send")).toHaveLength(0);

    await act(async () => {
      for (const resolve of reads) resolve(new TextEncoder().encode("# Más").buffer);
    });
    await waitFor(() => expect(chip()?.getAttribute("aria-busy")).toBe("false"));
    await act(async () => {
      fireEvent.keyDown(composer(), { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(invokedWith("chat_send")[0]).toMatchObject({
      conversationId: 9,
      content: "mira esto",
      attachments: [{ id: "n1", text: "# Más" }],
    });
  });

  it("drops a document the new draft could not read and still sends the text", async () => {
    const failures: Array<(err: unknown) => void> = [];
    resetTauri(
      handlers({
        attachments_pick: () => ({
          staged: [{ id: "n1", kind: "text", name: "extra.md", size: 12, preview_path: null }],
          rejected: [],
        }),
        attachment_read: () => {
          const read = Promise.withResolvers<ArrayBuffer>();
          failures.push(read.reject);
          return read.promise;
        },
      }),
    );
    renderApp();
    await screen.findByText("Hola");
    fireEvent.click(screen.getByRole("button", { name: "Editar este mensaje" }));
    const box = screen.getByRole("group", { name: "Editar mensaje" });
    fireEvent.change(within(box).getByRole("textbox", { name: "Mensaje editado" }), {
      target: { value: "Hola editado" },
    });
    await act(async () => {
      fireEvent.click(within(box).getByRole("button", { name: "Adjuntar archivos" }));
    });
    await waitFor(() => expect(screen.getByText("extra.md", { selector: ".attach-name" })).toBeTruthy());

    await act(async () => {
      deleted([{ id: 7, title: "Informe" }]);
    });
    expect(await screen.findByText(MOVED)).toBeTruthy();
    await act(async () => {
      for (const fail of failures) fail("read_failed");
    });
    expect((await screen.findByRole("alert")).textContent).toBe("No se pudo leer el texto de «extra.md».");
    expect(screen.queryByText("extra.md", { selector: ".attach-name" })).toBeNull();
    expect(invokedWith("attachment_discard")).toEqual([{ id: "n1" }]);

    await act(async () => {
      fireEvent.keyDown(composer(), { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(invokedWith("chat_send")[0]).toMatchObject({ conversationId: 9, content: "Hola editado" });
    expect(invokedWith("chat_send")[0]).not.toHaveProperty("attachments");
  });

  it("does not move an edit left open unchanged", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    fireEvent.click(screen.getByRole("button", { name: "Editar este mensaje" }));
    expect(screen.getByRole("group", { name: "Editar mensaje" })).toBeTruthy();
    await act(async () => {
      deleted([{ id: 7, title: "Informe" }]);
    });
    expect(await screen.findByText("Esta conversación se borró en otro dispositivo.")).toBeTruthy();
    expect(screen.queryByText(MOVED)).toBeNull();
    expect(composer().value).toBe("");
  });

  it.each([
    ["chat://stopped", { conversation_id: 7, reason: "user_stop", error_kind: null }],
    ["chat://error", { conversation_id: 7, kind: "server" }],
    ["images://error", { conversation_id: 7, kind: "server" }],
    ["images://stopped", { conversation_id: 7 }],
  ])("syncs the account after %s", async (event, payload) => {
    // A turn that ends releases the deletion the account reported while it
    // ran: every end must ask for a sync, so the parked deletion applies.
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    await waitFor(() => expect(invokedWith("memory_sync").length).toBeGreaterThan(0));
    const before = invokedWith("memory_sync").length;
    await act(async () => {
      emit(event, payload);
    });
    await waitFor(() => expect(invokedWith("memory_sync").length).toBe(before + 1));
  });

  it("ignores a deletion reported for another profile", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Hola");
    await act(async () => {
      deleted([{ id: 7, title: "Informe" }], "helmcode");
    });
    expect(screen.getByText("Hola")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Informe" })).toBeTruthy();
  });
});
