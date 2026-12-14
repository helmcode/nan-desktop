// @vitest-environment jsdom
// Editing a sent message over the mocked Tauri IPC: the Edit action, the
// in-place box and its keys, the once-per-conversation confirmation (with
// the actions the edit does not undo), the `chat_send` edit payload, what
// the user sees when the core refuses the edit or the reply fails after
// it, and edits that outlive their conversation on screen.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import App from "../App";
import { I18nProvider } from "../i18n";
import type { ChatMessageRow, MessageAttachment } from "../types";
import type { StageResult } from "../core";
import { MAX_TOTAL_BYTES } from "../chat/attachments";

function row(id: number, role: string, content: string, extra: Partial<ChatMessageRow> = {}): ChatMessageRow {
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
    ...extra,
  };
}

const PHOTO: MessageAttachment = { id: "a1", kind: "image", name: "foto.png", size: 10, path: "/p/a1.jpg", truncated: false };
const NOTES: MessageAttachment = { id: "d1", kind: "text", name: "notas.md", size: 5, path: null, truncated: false };

const PICKED: StageResult = {
  staged: [{ id: "n1", kind: "text", name: "extra.md", size: 12, preview_path: null }],
  rejected: [],
};

type Handler = (args: Record<string, unknown> | undefined) => unknown;

function handlers(rows: ChatMessageRow[], extra: Record<string, Handler> = {}): Record<string, Handler> {
  return {
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "nan",
    }),
    conversation_list: () => [{ id: 7, title: "Chat", updated_at: "", last_message: null }],
    messages_list: () => rows,
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash", "glm5.3"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    skills_list: () => [],
    attachments_pick: () => PICKED,
    attachment_read: () => new TextEncoder().encode("# Más").buffer,
    attachment_discard: () => undefined,
    attachments_set_accepting: () => undefined,
    attachments_internal_drag: () => undefined,
    message_edit_check: () => undefined,
    chat_send: () => undefined,
    ...extra,
  };
}

const TWO_TURNS = [row(1, "user", "hola"), row(2, "assistant", "¿Qué tal?"), row(3, "user", "adiós")];

function renderApp() {
  return render(
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
}

function editButtons(): HTMLElement[] {
  return screen.queryAllByRole("button", { name: "Edit this message" });
}

function editBox(): HTMLElement {
  return screen.getByRole("group", { name: "Edit message" });
}

function editInput(): HTMLTextAreaElement {
  return within(editBox()).getByRole("textbox", { name: "Edited message" }) as HTMLTextAreaElement;
}

function sendButton(): HTMLButtonElement {
  return within(editBox()).getByRole("button", { name: "Send" }) as HTMLButtonElement;
}

/// Opens the edit of the visible user message `index` and types `text`.
function typeEdit(index: number, text: string): void {
  fireEvent.click(editButtons()[index]);
  fireEvent.change(editInput(), { target: { value: text } });
}

beforeEach(() => window.localStorage.clear());
afterEach(cleanup);

describe("Edit on sent messages", () => {
  it("is offered on every stored user message and never on a reply", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("¿Qué tal?");
    expect(editButtons()).toHaveLength(2);
  });

  it("turns the message into a focused box pre-filled with its text", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    fireEvent.click(editButtons()[1]);
    expect(editInput().value).toBe("adiós");
    expect(document.activeElement).toBe(editInput());
    // Nothing changed yet: Send is off.
    expect(sendButton().disabled).toBe(true);
  });

  it("Esc and Cancel leave the conversation unchanged", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "otra cosa");
    fireEvent.keyDown(editInput(), { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Edit message" })).toBeNull();
    expect(screen.getByText("adiós")).toBeTruthy();
    expect(document.activeElement).toBe(screen.getAllByRole("button", { name: "Edit this message" })[1]);
    typeEdit(0, "x");
    fireEvent.click(within(editBox()).getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("hola")).toBeTruthy();
    expect(document.activeElement).toBe(screen.getAllByRole("button", { name: "Edit this message" })[0]);
    expect(invokedWith("chat_send")).toEqual([]);
  });

  it("edits one message at a time", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    fireEvent.click(editButtons()[0]);
    fireEvent.click(editButtons()[0]);
    expect(screen.getAllByRole("group", { name: "Edit message" })).toHaveLength(1);
    expect(editInput().value).toBe("adiós");
    expect(screen.getByText("hola")).toBeTruthy();
  });

  it("sends the last message's edit right away with Enter, replacing it on screen", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    fireEvent.keyDown(editInput(), { key: "Enter" });
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(invokedWith("chat_send")[0]).toMatchObject({
      conversationId: 7,
      content: "hasta luego",
      edit: { messageId: 3, keepAttachments: [] },
    });
    expect(invokedWith("message_edit_check")).toEqual([]);
    expect(screen.queryByText("adiós")).toBeNull();
    expect(screen.getByText("hasta luego")).toBeTruthy();
    expect(screen.queryByRole("group", { name: "Edit message" })).toBeNull();
    // A reply is now running: Edit is hidden.
    expect(editButtons()).toHaveLength(0);
  });

  it("Shift+Enter adds a line instead of sending", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "otra");
    fireEvent.keyDown(editInput(), { key: "Enter", shiftKey: true });
    expect(invokedWith("chat_send")).toEqual([]);
  });
});

describe("removing later messages", () => {
  it("sends right away, without asking, and removes every later message", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("hola");
    typeEdit(0, "hola de nuevo");
    fireEvent.click(sendButton());
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(invokedWith("message_edit_check")).toEqual([]);
    expect(invokedWith("chat_send")[0]).toMatchObject({ content: "hola de nuevo", edit: { messageId: 1, keepAttachments: [] } });
    expect(screen.queryByText("¿Qué tal?")).toBeNull();
    expect(screen.queryByText("adiós")).toBeNull();
  });
});

describe("attachments while editing", () => {
  const WITH_FILES = [row(1, "user", "mira", { attachments: [PHOTO, NOTES] }), row(2, "assistant", "Vale")];

  it("keeps, removes and adds files", async () => {
    resetTauri(handlers(WITH_FILES));
    renderApp();
    await screen.findByText("Vale");
    fireEvent.click(editButtons()[0]);
    const box = editBox();
    expect(within(box).getByText("foto.png")).toBeTruthy();
    expect(within(box).getByText("notas.md")).toBeTruthy();
    fireEvent.click(within(box).getByRole("button", { name: "Remove foto.png" }));
    // Removing a kept file is a change: Send turns on with the same text.
    expect(sendButton().disabled).toBe(false);
    fireEvent.click(within(box).getByRole("button", { name: "Attach files" }));
    await within(box).findByText("extra.md");
    await waitFor(() => expect(sendButton().disabled).toBe(false));
    fireEvent.click(sendButton());
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(invokedWith("chat_send")[0]).toMatchObject({
      content: "mira",
      attachments: [{ id: "n1", text: "# Más" }],
      edit: { messageId: 1, keepAttachments: ["d1"] },
    });
    // The removed original is not discarded (it belongs to the stored message).
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("refuses files that make the edit too large together", async () => {
    resetTauri(
      handlers(WITH_FILES, {
        attachments_pick: () => ({
          staged: [{ id: "big", kind: "text", name: "big.md", size: MAX_TOTAL_BYTES, preview_path: null }],
          rejected: [],
        }),
      }),
    );
    renderApp();
    await screen.findByText("Vale");
    fireEvent.click(editButtons()[0]);
    fireEvent.click(within(editBox()).getByRole("button", { name: "Attach files" }));
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("too large together");
    expect(within(editBox()).queryByText("big.md")).toBeNull();
    await waitFor(() => expect(invokedWith("attachment_discard")).toEqual([{ id: "big" }]));
  });

  it("discards files added to an edit that is cancelled", async () => {
    resetTauri(handlers(WITH_FILES));
    renderApp();
    await screen.findByText("Vale");
    fireEvent.click(editButtons()[0]);
    fireEvent.click(within(editBox()).getByRole("button", { name: "Attach files" }));
    await within(editBox()).findByText("extra.md");
    fireEvent.click(within(editBox()).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(invokedWith("attachment_discard")).toEqual([{ id: "n1" }]));
    expect(invokedWith("chat_send")).toEqual([]);
  });

  it("discards files added to an edit left open when the window's chat goes away", async () => {
    resetTauri(handlers(WITH_FILES));
    const view = renderApp();
    await screen.findByText("Vale");
    fireEvent.click(editButtons()[0]);
    fireEvent.click(within(editBox()).getByRole("button", { name: "Attach files" }));
    await within(editBox()).findByText("extra.md");
    view.unmount();
    await waitFor(() => expect(invokedWith("attachment_discard")).toEqual([{ id: "n1" }]));
  });
});

describe("a refused edit", () => {
  it("keeps the box open, explains it and reloads the conversation", async () => {
    resetTauri(
      handlers(TWO_TURNS, {
        chat_send: () => {
          throw "msgedit:save";
        },
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    const loadsBefore = invokedWith("messages_list").length;
    typeEdit(1, "hasta luego");
    await act(async () => {
      fireEvent.click(sendButton());
    });
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("The edit could not be saved");
    expect(editInput().value).toBe("hasta luego");
    await waitFor(() => expect(invokedWith("messages_list").length).toBeGreaterThan(loadsBefore));
    expect(await screen.findByText("¿Qué tal?")).toBeTruthy();
  });

  it("says a reply is running when the core refuses it as busy", async () => {
    resetTauri(
      handlers(TWO_TURNS, {
        chat_send: () => {
          throw "msgedit:busy";
        },
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    await act(async () => {
      fireEvent.click(sendButton());
    });
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("Wait for the reply to finish");
  });

  it("sends the revision seen at draft start and keeps the text on a same-ID conflict", async () => {
    const original = { ...row(3, "user", "original"), sync_revision: 4 };
    const revised = { ...original, content: "remote edit", sync_revision: 5 };
    let updated = false;
    resetTauri(handlers([original], {
      messages_list: () => updated ? [revised, row(4, "assistant", "new reply")] : [original],
      chat_send: () => {
        updated = true;
        throw "msgedit:not_found";
      },
    }));
    renderApp();
    await screen.findByText("original");
    typeEdit(0, "my draft");
    fireEvent.click(sendButton());
    await screen.findByText("new reply");
    expect(invokedWith("chat_send")[0]).toMatchObject({ edit: { messageId: 3, revision: 4 } });
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("changed on another device");
    expect(editInput().value).toBe("my draft");
    expect(sendButton().disabled).toBe(true);
    fireEvent.click(within(editBox()).getByRole("button", { name: "Cancel" }));
    expect(screen.getByText("remote edit")).toBeTruthy();
  });

  it("keeps the text on screen when the message is gone from the conversation", async () => {
    // Another device rewrote the conversation: every row has a new id.
    const REWRITTEN = [row(11, "user", "hola"), row(12, "assistant", "¿Qué tal?"), row(13, "user", "adiós")];
    let rewritten = false;
    resetTauri(
      handlers(TWO_TURNS, {
        messages_list: () => (rewritten ? REWRITTEN : TWO_TURNS),
        chat_send: () => {
          rewritten = true;
          throw "msgedit:not_found";
        },
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    await act(async () => {
      fireEvent.click(sendButton());
    });
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("changed on another device");
    await waitFor(() => expect(screen.getByText("adiós")).toBeTruthy());
    expect(editInput().value).toBe("hasta luego");
    expect(sendButton().disabled).toBe(true);
    fireEvent.click(within(editBox()).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("group", { name: "Edit message" })).toBeNull();
  });
});

describe("a failure after the edit was saved", () => {
  it("closes the box and shows the normal send error when the original is gone", async () => {
    resetTauri(
      handlers(TWO_TURNS, {
        chat_send: () => {
          throw "stream: could not start";
        },
        message_edit_check: () => {
          throw "msgedit:not_found";
        },
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    await act(async () => {
      fireEvent.click(sendButton());
    });
    await waitFor(() => expect(invokedWith("message_edit_check")).toHaveLength(1));
    expect(await screen.findByText("Could not send the message. Try again.")).toBeTruthy();
    await waitFor(() => expect(screen.queryByRole("group", { name: "Edit message" })).toBeNull());
  });

  it("keeps the box and says the edit was not saved when the original is still there", async () => {
    resetTauri(
      handlers(TWO_TURNS, {
        chat_send: () => {
          throw "stream: could not start";
        },
        message_edit_check: () => undefined,
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    await act(async () => {
      fireEvent.click(sendButton());
    });
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("The edit could not be saved");
    expect(invokedWith("message_edit_check")).toEqual([{ conversationId: 7, messageId: 3 }]);
  });

  it("keeps the box and says the edit may have been saved when that cannot be checked", async () => {
    resetTauri(
      handlers(TWO_TURNS, {
        chat_send: () => {
          throw "stream: could not start";
        },
        message_edit_check: () => {
          throw "db: locked";
        },
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    await act(async () => {
      fireEvent.click(sendButton());
    });
    expect((await within(editBox()).findByRole("alert")).textContent).toContain("may not have been saved");
    fireEvent.change(editInput(), { target: { value: "hasta pronto" } });
    expect(within(editBox()).queryByRole("alert")).toBeNull();
  });
});

describe("what an edit is sent with", () => {
  it("uses the model selected now, not the original message's", async () => {
    resetTauri(handlers([row(1, "user", "hola", { model: "deepseek-v4-flash" }), row(2, "assistant", "¿Qué tal?")]));
    renderApp();
    await screen.findByText("¿Qué tal?");
    fireEvent.click(screen.getByRole("button", { name: /Intelligence level/ }));
    fireEvent.keyDown(screen.getByRole("slider", { name: "Intelligence level" }), { key: "End" });
    fireEvent.keyDown(window, { key: "Escape" });
    typeEdit(0, "hola de nuevo");
    fireEvent.click(sendButton());
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(invokedWith("chat_send")[0]).toMatchObject({ model: "glm5.3", content: "hola de nuevo" });
  });
});

describe("an edit and another conversation", () => {
  const OTHER = [
    row(21, "user", "otra charla", { conversation_id: 8 }),
    row(22, "assistant", "Respuesta B", { conversation_id: 8 }),
  ];

  it("a send that ends after another conversation opened leaves that conversation alone", async () => {
    let refuse: (reason: unknown) => void = () => {};
    resetTauri(
      handlers(TWO_TURNS, {
        conversation_list: () => [
          { id: 7, title: "Chat", updated_at: "", last_message: null },
          { id: 8, title: "Other chat", updated_at: "", last_message: null },
        ],
        messages_list: (args) => (args?.conversationId === 8 ? OTHER : TWO_TURNS),
        chat_send: () =>
          new Promise((_, reject) => {
            refuse = reject;
          }),
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    fireEvent.keyDown(editInput(), { key: "Enter" });
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Other chat" }));
    await screen.findByText("Respuesta B");
    const loads = invokedWith("messages_list").length;
    await act(async () => {
      refuse("msgedit:save");
    });
    expect(screen.getByText("Respuesta B")).toBeTruthy();
    expect(screen.queryByText("adiós")).toBeNull();
    expect(screen.queryByRole("group", { name: "Edit message" })).toBeNull();
    expect(invokedWith("messages_list")).toHaveLength(loads);
  });

  it("the Edit button takes the focus back only right after a cancel", async () => {
    resetTauri(
      handlers(TWO_TURNS, {
        conversation_list: () => [
          { id: 7, title: "Chat", updated_at: "", last_message: null },
          { id: 8, title: "Other chat", updated_at: "", last_message: null },
        ],
        messages_list: (args) => (args?.conversationId === 8 ? OTHER : TWO_TURNS),
      }),
    );
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    fireEvent.keyDown(editInput(), { key: "Escape" });
    expect(document.activeElement).toBe(screen.getAllByRole("button", { name: "Edit this message" })[1]);
    fireEvent.click(screen.getByRole("button", { name: "Other chat" }));
    await screen.findByText("Respuesta B");
    fireEvent.click(screen.getByRole("button", { name: "Chat" }));
    await screen.findByText("adiós");
    expect(screen.getAllByRole("button", { name: "Edit this message" })).not.toContain(document.activeElement);
  });

  it("New chat ends the edit and leaves no box behind", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    typeEdit(1, "hasta luego");
    fireEvent.click(screen.getByRole("button", { name: "New chat" }));
    await waitFor(() => expect(screen.queryByRole("group", { name: "Edit message" })).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Message" }));
    expect(invokedWith("chat_send")).toEqual([]);
  });
});

describe("Actions under a sent message", () => {
  let writeText: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  });

  function copyButtons(): HTMLElement[] {
    return screen.queryAllByRole("button", { name: "Copy this message" });
  }

  it("sit in a row under the bubble, Copy before Edit", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    expect(copyButtons()).toHaveLength(2);
    const bubble = screen.getByText("adiós").closest(".msg-user");
    const row = copyButtons()[1].parentElement;
    expect(row?.className).toBe("msg-user-actions");
    expect(bubble?.contains(row ?? null)).toBe(false);
    expect(within(row as HTMLElement).getAllByRole("button").map((b) => b.getAttribute("aria-label"))).toEqual([
      "Copy this message",
      "Edit this message",
    ]);
  });

  it("Copy puts the message text on the clipboard and says it was copied", async () => {
    resetTauri(handlers(TWO_TURNS));
    renderApp();
    await screen.findByText("adiós");
    await act(async () => {
      fireEvent.click(copyButtons()[1]);
    });
    expect(writeText).toHaveBeenCalledWith("adiós");
    expect(screen.getByRole("button", { name: "Copied" })).toBeTruthy();
  });

  it("Copy is not offered on a message with only attachments", async () => {
    resetTauri(handlers([row(1, "user", "", { attachments: [PHOTO] }), row(2, "assistant", "Vale")]));
    renderApp();
    await screen.findByText("Vale");
    expect(copyButtons()).toHaveLength(0);
    expect(editButtons()).toHaveLength(1);
  });
});
