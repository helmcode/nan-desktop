// @vitest-environment jsdom
// Image Studio over the mocked Tauri IPC. Editing lives in its own view:
// - entry points: the "Edit image" action on a chat image, a VISIBLE
//   "Edit image" button in the preview pane (app images and editable user
//   files), and the sidebar "Image Studio" entry (start from a picked file);
// - the Studio opens pre-loaded (canvas, locked base, history), focuses the
//   instruction, caps the references per edit model (2 extra on the desktop
//   image model, on both profiles), keeps Apply disabled while
//   empty or running, records the lineage and lets a node become the base;
// - Esc returns to the previous view; the brush and rectangle mark a region
//   on an overlay (one tool at a time, cleared on a new base) and a marked
//   edit sends the base plus the marked copy with the region suffix;
// - results still land in the chat with the "Edited" badge.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());
// jsdom has no 2D canvas to rasterize with: the marked copy's PNG is stubbed
// (its painting is covered by the pure tests in studio/annotate.test.ts).
const renderAnnotatedPng = vi.hoisted(() => vi.fn(async () => "UE5HbWFya2Vk"));
vi.mock("./studio/annotate", async (original) => ({
  ...(await original<typeof import("./studio/annotate")>()),
  renderAnnotatedPng,
}));

import App from "./App";
import { I18nProvider } from "./i18n";
import type { Locale } from "./i18n/locale";
import type { ChatMessageRow } from "./types";

function signedIn(profile = "nan") {
  return {
    profiles: [{ id: profile, name: profile, has_key: true, key_mask: "sk-…abcd" }],
    active_profile: profile,
  };
}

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

let rows: ChatMessageRow[];
let picks: number;

function handlers(
  extra: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {},
  profile = "nan",
) {
  return {
    profiles_load: () => signedIn(profile),
    conversation_list: () => [{ id: 7, title: "Fox", updated_at: "", last_message: null }],
    conversation_create: () => 8,
    messages_list: () => rows,
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    chat_send: () => undefined,
    image_generate: () => undefined,
    edit_images: () => undefined,
    image_cancel: () => undefined,
    image_edit_pick: () => {
      picks += 1;
      return { path: `/data/images/staged/p${picks}.jpg`, name: `photo-${picks}.jpg` };
    },
    image_edit_stage: (args: Record<string, unknown> | undefined) => ({
      path: "/data/images/staged/s1.png",
      name: String(args?.path).split("/").pop(),
    }),
    image_edit_stage_annotation: () => ({ path: "/data/images/annotations/m1.png", name: "annotation.png" }),
    preview_read_file: () => {
      throw "unavailable";
    },
    tts_stop: () => undefined,
    update_check: () => null,
    ...extra,
  };
}

function renderApp(locale: Locale = "en") {
  return render(
    <I18nProvider initial={locale}>
      <App />
    </I18nProvider>,
  );
}

const studio = () => screen.findByRole("region", { name: "Image Studio" });
const queryStudio = () => screen.queryByRole("region", { name: "Image Studio" });
const canvasImage = () => within(screen.getByRole("region", { name: "Canvas" })).getByRole("img");
const instructionBox = () => screen.getByRole("textbox", { name: "What should change?" }) as HTMLTextAreaElement;
const applyButton = () => screen.getByRole("button", { name: "Apply edit" }) as HTMLButtonElement;
const history = () => screen.getByRole("navigation", { name: "Edit history" });
const addReferenceButton = () => screen.queryByRole("button", { name: "Add reference" }) as HTMLButtonElement | null;

async function openStudioFromChat(): Promise<HTMLElement> {
  await screen.findByText("a red fox");
  fireEvent.click(screen.getByRole("button", { name: "Edit image" }));
  const view = await studio();
  await screen.findByRole("region", { name: "Canvas" });
  return view;
}

async function apply(): Promise<void> {
  await act(async () => {
    fireEvent.click(applyButton());
  });
}

async function addReference(n: number): Promise<void> {
  await act(async () => {
    fireEvent.click(addReferenceButton() as HTMLButtonElement);
  });
  await screen.findByRole("img", { name: `photo-${n}.jpg` });
}

beforeEach(() => {
  window.localStorage.clear();
  renderAnnotatedPng.mockClear();
  picks = 0;
  rows = [row(1, "user", "hola"), row(2, "assistant", "a red fox", { media_path: "/data/images/r.png" })];
});
afterEach(cleanup);

describe("entry points", () => {
  it("every chat image offers Edit next to Download, tool images too", async () => {
    rows.push(row(3, "assistant", "Here it is.", { artifacts: [{ path: "/data/images/t.png", kind: "image" }] }));
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Here it is.");
    expect(screen.getAllByRole("button", { name: "Edit image" })).toHaveLength(2);
    expect(screen.getAllByRole("button", { name: "Download image" })).toHaveLength(2);
  });

  it("Edit on a chat image opens the Studio pre-loaded instead of a composer mode", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    expect(canvasImage().getAttribute("alt")).toBe("Image being edited: a red fox");
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
    // The base is pinned first in the tray, locked (it can only be removed
    // as a whole session, never swapped for a reference).
    expect(screen.getByRole("img", { name: "Base image (locked): a red fox" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Remove reference/ })).toBeNull();
    expect(within(history()).getByRole("button", { name: "Original: a red fox" })).toBeTruthy();
    // The chat (and its composer) is not on screen; focus is on the instruction.
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(instructionBox()));
    expect(instructionBox().maxLength).toBe(2000);
    // A chat image can be downloaded from the Studio.
    expect(screen.getByRole("button", { name: "Download the current image" })).toBeTruthy();
  });

  it("the preview pane shows a visible Edit image button on an app image", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    // A finished reply auto-opens its image in the preview pane.
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    const edit = within(pane).getByRole("button", { name: "Edit image" });
    expect(edit.textContent).toBe("Edit image");
    fireEvent.click(edit);
    await studio();
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
    // Linked to its chat message: the edit is a child of row 2.
    fireEvent.change(instructionBox(), { target: { value: "snow" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")[0]?.parentMessageId).toBe(2));
  });

  it("the preview pane stages an editable user file before opening it", async () => {
    rows.push(
      row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/cat.png", kind: "file" }] }),
    );
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    fireEvent.click(within(pane).getByRole("button", { name: "Edit image" }));
    await studio();
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/staged/s1.png"));
    expect(invokedWith("image_edit_stage")).toEqual([{ profileId: "nan", path: "/Users/ana/Photos/cat.png" }]);
    expect(canvasImage().getAttribute("alt")).toBe("Image being edited: cat.png");
    // A staged copy of the user's own file offers no download.
    expect(screen.queryByRole("button", { name: "Download the current image" })).toBeNull();
  });

  it("the preview pane offers no edit for files the editor cannot take", async () => {
    rows.push(row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/anim.gif", kind: "file" }] }));
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    expect(within(pane).queryByRole("button", { name: "Edit image" })).toBeNull();
  });

  it("a refused staging explains why and lets the user choose another image", async () => {
    rows.push(row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/cat.png", kind: "file" }] }));
    resetTauri(
      handlers({
        image_edit_stage: () => {
          throw "source_not_allowed";
        },
      }),
    );
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    fireEvent.click(within(pane).getByRole("button", { name: "Edit image" }));
    await studio();
    expect(
      await screen.findByText("Only images inside your working folders can be used. Add the folder in Settings first."),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Choose image" })).toBeTruthy();
  });

  it("the sidebar entry starts from a picked file in a conversation of its own", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    fireEvent.click(screen.getByRole("button", { name: "Image Studio" }));
    await studio();
    expect(screen.getByText("Get started: add an image or choose a file")).toBeTruthy();
    expect(applyButton().disabled).toBe(true);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Choose image" }));
    });
    await waitFor(() => expect(canvasImage().getAttribute("alt")).toBe("Image being edited: photo-1.jpg"));
    expect(invokedWith("image_edit_pick")).toEqual([{ profileId: "nan" }]);

    fireEvent.change(instructionBox(), { target: { value: "add a hat" } });
    await apply();
    await waitFor(() =>
      expect(invokedWith("edit_images")).toEqual([
        {
          conversationId: 8,
          parentMessageId: null,
          instruction: "add a hat",
          sourcePaths: ["/data/images/staged/p1.jpg"],
        },
      ]),
    );
    expect(invokedWith("conversation_create")).toEqual([{ profileId: "nan" }]);
  });

  it("is offered on both profiles (desktop-only server-side on both tenants)", async () => {
    for (const profile of ["nan", "helmcode"]) {
      resetTauri(handlers({}, profile));
      renderApp();
      await screen.findByText("a red fox");
      expect(screen.getByRole("button", { name: "Edit image" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Image Studio" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Download image" })).toBeTruthy();
      cleanup();
    }
  });

  it("the enterprise preview pane offers Edit image too", async () => {
    resetTauri(handlers({}, "helmcode"));
    renderApp();
    await screen.findByText("a red fox");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    expect(within(pane).getByRole("button", { name: "Edit image" })).toBeTruthy();
  });
});

describe("the reference tray", () => {
  it("adds picked files through the core, caps at 2 extra and removes them", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    expect(screen.getByText("0 of 2 references")).toBeTruthy();
    await addReference(1);
    await addReference(2);
    expect(screen.getByText("2 of 2 references")).toBeTruthy();
    expect(addReferenceButton()).toBeNull();
    expect(invokedWith("image_edit_pick")).toHaveLength(2);

    fireEvent.click(screen.getByRole("button", { name: "Remove reference photo-1.jpg" }));
    expect(screen.queryByRole("img", { name: "photo-1.jpg" })).toBeNull();
    expect(screen.getByRole("img", { name: "photo-2.jpg" })).toBeTruthy();
    expect(addReferenceButton()).toBeTruthy();
  });

  it("on the enterprise profile the base takes 2 references too and the edit sends all three", async () => {
    resetTauri(handlers({}, "helmcode"));
    renderApp();
    await openStudioFromChat();
    expect(screen.getByRole("img", { name: "Base image (locked): a red fox" })).toBeTruthy();
    expect(screen.queryByText("This editor works on the base image only.")).toBeNull();
    expect(screen.getByText("0 of 2 references")).toBeTruthy();
    await addReference(1);
    await addReference(2);
    expect(screen.getByText("2 of 2 references")).toBeTruthy();
    expect(addReferenceButton()).toBeNull();
    expect(invokedWith("image_edit_pick")).toEqual([{ profileId: "helmcode" }, { profileId: "helmcode" }]);
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await waitFor(() =>
      expect(invokedWith("edit_images")).toEqual([
        {
          conversationId: 7,
          parentMessageId: 2,
          instruction: "make it snowy",
          sourcePaths: ["/data/images/r.png", "/data/images/staged/p1.jpg", "/data/images/staged/p2.jpg"],
        },
      ]),
    );
  });

  it("a pick over the 20 MB input cap says so on Helmcode too and leaves the tray as it was", async () => {
    resetTauri(
      handlers(
        {
          image_edit_pick: () => {
            throw "image_too_large";
          },
        },
        "helmcode",
      ),
    );
    renderApp();
    await openStudioFromChat();
    await act(async () => {
      fireEvent.click(addReferenceButton() as HTMLButtonElement);
    });
    expect(
      await screen.findByText(
        "That image is larger than 20 MB, the editor's limit. Use a smaller image.",
      ),
    ).toBeTruthy();
    expect(screen.getByText("0 of 2 references")).toBeTruthy();
  });

  it("a pick over 50 megapixels gets its own message", async () => {
    resetTauri(
      handlers({
        image_edit_pick: () => {
          throw "image_too_many_pixels";
        },
      }),
    );
    renderApp();
    await openStudioFromChat();
    await act(async () => {
      fireEvent.click(addReferenceButton() as HTMLButtonElement);
    });
    expect(await screen.findByText("That image is too large to edit (over 20 MB or 50 megapixels).")).toBeTruthy();
    expect(screen.getByText("0 of 2 references")).toBeTruthy();
  });

  it("says the 20 MB cap in Spanish", async () => {
    resetTauri(
      handlers(
        {
          image_edit_pick: () => {
            throw "image_too_large";
          },
        },
        "helmcode",
      ),
    );
    renderApp("es");
    await screen.findByText("a red fox");
    fireEvent.click(screen.getByRole("button", { name: "Editar imagen" }));
    await screen.findByRole("region", { name: "Estudio de imagen" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Añadir referencia" }));
    });
    expect(
      await screen.findByText(
        "La imagen pesa más de 20 MB, el máximo para editar. Usa una imagen más pequeña.",
      ),
    ).toBeTruthy();
  });

  it("a refused pick shows the grant message and leaves the tray as it was", async () => {
    resetTauri(
      handlers({
        image_edit_pick: () => {
          throw "source_not_allowed";
        },
      }),
    );
    renderApp();
    await openStudioFromChat();
    await act(async () => {
      fireEvent.click(addReferenceButton() as HTMLButtonElement);
    });
    expect(
      await screen.findByText("Only images inside your working folders can be used. Add the folder in Settings first."),
    ).toBeTruthy();
    expect(screen.getByText("0 of 2 references")).toBeTruthy();
  });
});

describe("submitting an edit", () => {
  it("Apply is disabled while the instruction is empty and while the edit runs", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    expect(applyButton().disabled).toBe(true);
    fireEvent.change(instructionBox(), { target: { value: "   " } });
    expect(applyButton().disabled).toBe(true);
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    expect(applyButton().disabled).toBe(false);
    expect(screen.getByText("13 / 2000")).toBeTruthy();

    await apply();
    await act(async () => emit("images://started", { conversation_id: 7 }));
    const running = screen.getByRole("button", { name: "Editing…" }) as HTMLButtonElement;
    expect(running.disabled).toBe(true);
    // A second submit while running is ignored.
    fireEvent.keyDown(instructionBox(), { key: "Enter", metaKey: true });
    expect(invokedWith("edit_images")).toHaveLength(1);
    await act(async () => emit("images://progress", { conversation_id: 7, stage: "uploading" }));
    expect(screen.getAllByText("Sending the images…").length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
  });

  it("Cmd/Ctrl + Enter submits; plain Enter does not", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    fireEvent.keyDown(instructionBox(), { key: "Enter" });
    expect(invokedWith("edit_images")).toHaveLength(0);
    await act(async () => {
      fireEvent.keyDown(instructionBox(), { key: "Enter", ctrlKey: true });
    });
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
  });

  it("sends base + references, records the lineage and lets a node become the base", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    await addReference(1);
    fireEvent.change(instructionBox(), { target: { value: "  make it snowy " } });
    await apply();
    await waitFor(() =>
      expect(invokedWith("edit_images")).toEqual([
        {
          conversationId: 7,
          parentMessageId: 2,
          instruction: "make it snowy",
          sourcePaths: ["/data/images/r.png", "/data/images/staged/p1.jpg"],
        },
      ]),
    );
    await act(async () => emit("images://started", { conversation_id: 7 }));
    rows = [
      ...rows,
      row(3, "assistant", "make it snowy", {
        model: "qwen-image-3.0-pro",
        media_path: "/data/images/e.png",
        parent_message_id: 2,
      }),
    ];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));

    // The result is the new base, the history shows original → edit 1.
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/e.png"));
    const edit1 = within(history()).getByRole("button", { name: "Edit 1: make it snowy" });
    expect(edit1.getAttribute("aria-current")).toBe("true");
    expect(within(history()).getAllByRole("button")).toHaveLength(2);
    // The instruction clears; the staged reference stays for the next edit.
    expect(instructionBox().value).toBe("");
    expect(screen.getByRole("img", { name: "photo-1.jpg" })).toBeTruthy();

    // Chaining: the next edit is a child of the result, same reference.
    fireEvent.change(instructionBox(), { target: { value: "add a moon" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")[1]?.parentMessageId).toBe(3));
    expect(invokedWith("edit_images")[1]?.sourcePaths).toEqual(["/data/images/e.png", "/data/images/staged/p1.jpg"]);
    await act(async () => emit("images://stopped", { conversation_id: 7 }));

    // Clicking the original makes it the base again.
    fireEvent.click(within(history()).getByRole("button", { name: "Original: a red fox" }));
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
    fireEvent.change(instructionBox(), { target: { value: "make it night" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")[2]?.parentMessageId).toBe(2));
  });

  it("a staged original stays reusable for the whole Studio session", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    fireEvent.click(screen.getByRole("button", { name: "Image Studio" }));
    await studio();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Choose image" }));
    });
    await waitFor(() => expect(canvasImage()).toBeTruthy());
    fireEvent.change(instructionBox(), { target: { value: "add a hat" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    rows = [...rows, row(9, "assistant", "add a hat", { conversation_id: 8, media_path: "/data/images/h.png" })];
    await act(async () => emit("images://done", { conversation_id: 8, media_path: "/data/images/h.png" }));
    await within(history()).findByRole("button", { name: "Edit 1: add a hat" });
    // The download offers the (app-owned) result.
    expect(screen.getByRole("button", { name: "Download the current image" })).toBeTruthy();
    // The staged original is still a live node: it becomes the base again
    // and is sent as the source of the next edit (the core keeps the copy).
    const original = within(history()).getByRole("button", { name: "Original: photo-1.jpg" }) as HTMLButtonElement;
    expect(original.disabled).toBe(false);
    fireEvent.click(original);
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/staged/p1.jpg");
    fireEvent.change(instructionBox(), { target: { value: "add a scarf" } });
    await apply();
    await waitFor(() =>
      expect(invokedWith("edit_images")[1]).toEqual({
        conversationId: 8,
        parentMessageId: null,
        instruction: "add a scarf",
        sourcePaths: ["/data/images/staged/p1.jpg"],
      }),
    );
  });

  it("a platform error shows in the Studio, not twice in the chat", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await act(async () => emit("images://started", { conversation_id: 7 }));
    await act(async () => emit("images://error", { conversation_id: 7, kind: "tier_restricted" }));
    expect(await screen.findByText("Your plan does not include image editing.")).toBeTruthy();
    expect(instructionBox().value).toBe("make it snowy");
    expect(applyButton().disabled).toBe(false);
    fireEvent.keyDown(window, { key: "Escape" });
    await screen.findByRole("textbox", { name: "Message" });
    expect(screen.queryByText("Your plan does not include image editing.")).toBeNull();
  });

  it("a local validation refusal keeps the instruction and the tray", async () => {
    resetTauri(
      handlers({
        edit_images: () => {
          throw "image_too_large";
        },
      }),
    );
    renderApp();
    await openStudioFromChat();
    await addReference(1);
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    expect(
      await screen.findByText(
        "That image is larger than 20 MB, the editor's limit. Use a smaller image.",
      ),
    ).toBeTruthy();
    expect(instructionBox().value).toBe("make it snowy");
    expect(screen.getByRole("img", { name: "photo-1.jpg" })).toBeTruthy();
    expect(applyButton().disabled).toBe(false);
  });

  it("the edited result still renders in the chat with its lineage", async () => {
    rows.push(row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 }));
    resetTauri(handlers());
    renderApp();
    const caption = await screen.findByText("make it snowy", { selector: ".image-caption" });
    const article = caption.closest("article") as HTMLElement;
    expect(within(article).getByText("Edited")).toBeTruthy();
    const original = document.getElementById("msg-2") as HTMLElement;
    const scroll = vi.fn();
    original.scrollIntoView = scroll;
    fireEvent.click(within(article).getByRole("button", { name: "View original" }));
    expect(scroll).toHaveBeenCalledTimes(1);
  });

  it("an edited result whose original is gone keeps the badge without a link", async () => {
    rows = [row(5, "assistant", "brighter", { media_path: "/data/images/x.png", parent_message_id: 99 })];
    resetTauri(handlers());
    renderApp();
    const caption = await screen.findByText("brighter", { selector: ".image-caption" });
    const article = caption.closest("article") as HTMLElement;
    expect(within(article).getByText("Edited")).toBeTruthy();
    expect(within(article).queryByRole("button", { name: "View original" })).toBeNull();
  });
});

describe("leaving and coming back", () => {
  it("Esc returns to the chat; the sidebar entry resumes the session", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByRole("textbox", { name: "Message" })).toBeTruthy();
    expect(queryStudio()).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Image Studio" }));
    await studio();
    expect(instructionBox().value).toBe("make it snowy");
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
  });

  it("the Back button returns too, and an edit left running shows in the chat", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await act(async () => emit("images://started", { conversation_id: 7 }));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByText("Editing the image. It usually takes about a minute.")).toBeTruthy();
  });
});

describe("while a Studio edit runs", () => {
  const twoChats = () =>
    handlers({
      conversation_list: () => [
        { id: 7, title: "Fox", updated_at: "", last_message: null },
        { id: 9, title: "Other", updated_at: "", last_message: null },
      ],
    });
  const chatSwitch = (title: string) => screen.getByRole("button", { name: title });
  const newChatButton = () => screen.getByRole("button", { name: "New chat" });
  const blocked = "Wait for the image edit to finish before switching chats";

  it("pauses chat switches with a tooltip, keeps the Studio, and re-enables them after", async () => {
    resetTauri(twoChats());
    renderApp();
    await openStudioFromChat();
    expect(chatSwitch("Other").getAttribute("aria-disabled")).toBeNull();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await act(async () => emit("images://started", { conversation_id: 7 }));

    // The running chat's own entry reads "Fox Replying" (live indicator).
    const fox = screen.getByRole("button", { name: /^Fox\b/ });
    for (const button of [chatSwitch("Other"), fox, newChatButton()]) {
      expect(button.getAttribute("aria-disabled")).toBe("true");
      expect(button.getAttribute("title")).toBe(blocked);
    }
    const loads = invokedWith("messages_list").length;
    fireEvent.click(chatSwitch("Other"));
    fireEvent.click(newChatButton());
    // Nothing switched: the Studio is still the view, with its edit running.
    expect(queryStudio()).toBeTruthy();
    expect(screen.getByRole("button", { name: "Editing…" })).toBeTruthy();
    expect(invokedWith("messages_list")).toHaveLength(loads);

    // The error lands in the open Studio, and switching works again.
    await act(async () => emit("images://error", { conversation_id: 7, kind: "server" }));
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(chatSwitch("Other").getAttribute("aria-disabled")).toBeNull();
    expect(chatSwitch("Other").getAttribute("title")).toBe("Other");
    fireEvent.click(chatSwitch("Other"));
    expect(await screen.findByRole("textbox", { name: "Message" })).toBeTruthy();
    expect(queryStudio()).toBeNull();
  });

  it("disables deleting the conversation the edit writes to, and re-enables it after", async () => {
    resetTauri(twoChats());
    renderApp();
    await openStudioFromChat();
    // Round 17 (S4): Delete lives in the row menu (three dots).
    const deleteItem = (title: string) => {
      const menu = screen.getByRole("button", { name: `Options for "${title}"` });
      if (menu.getAttribute("aria-expanded") !== "true") fireEvent.click(menu);
      return screen.getByRole("menuitem", { name: `Delete chat "${title}"` });
    };
    const deleteFox = () => deleteItem("Fox");
    expect(deleteFox().getAttribute("aria-disabled")).toBeNull();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await act(async () => emit("images://started", { conversation_id: 7 }));

    expect(deleteFox().getAttribute("aria-disabled")).toBe("true");
    expect(deleteFox().getAttribute("title")).toBe(blocked);
    // Clicking does nothing: it neither arms nor deletes.
    fireEvent.click(deleteFox());
    fireEvent.click(deleteFox());
    expect(deleteFox()).toBeTruthy();
    expect(invokedWith("conversation_delete")).toHaveLength(0);
    // Another conversation stays deletable.
    expect(deleteItem("Other").getAttribute("aria-disabled")).toBeNull();

    rows = [...rows, row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await within(history()).findByRole("button", { name: "Edit 1: make it snowy" });
    expect(deleteFox().getAttribute("aria-disabled")).toBeNull();
    expect(deleteFox().getAttribute("title")).toBe("Delete");
  });

  it("an Edit action elsewhere resumes the running session instead of replacing it", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await act(async () => emit("images://started", { conversation_id: 7 }));
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await screen.findByRole("textbox", { name: "Message" });
    fireEvent.click(screen.getByRole("button", { name: "Edit image" }));
    await studio();
    // Same session: the edit is still running and its instruction is kept.
    expect(screen.getByRole("button", { name: "Editing…" })).toBeTruthy();
    expect(instructionBox().value).toBe("make it snowy");
    rows = [...rows, row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await within(history()).findByRole("button", { name: "Edit 1: make it snowy" });
    expect(newChatButton().getAttribute("aria-disabled")).toBeNull();
  });
});

const REGION_SUFFIX_EN =
  "Apply the change ONLY inside the area marked in magenta in the second image; do not modify anything outside it.";

describe("region tools", () => {
  // The overlay's 2D context: records what was painted on it.
  let painted: string[];
  let getContext: { mockRestore: () => void };
  beforeEach(() => {
    painted = [];
    const record = (op: string) => () => {
      painted.push(op);
    };
    const ctx = {
      globalAlpha: 1,
      strokeStyle: "",
      lineWidth: 1,
      lineCap: "butt",
      lineJoin: "miter",
      save: () => undefined,
      restore: () => undefined,
      clearRect: record("clearRect"),
      beginPath: () => undefined,
      moveTo: () => undefined,
      lineTo: () => undefined,
      stroke: record("stroke"),
      strokeRect: record("strokeRect"),
      drawImage: record("drawImage"),
    };
    getContext = vi
      .spyOn(HTMLCanvasElement.prototype, "getContext")
      .mockImplementation((() => ctx) as unknown as HTMLCanvasElement["getContext"]);
  });
  afterEach(() => getContext.mockRestore());

  const toolbar = () => screen.getByRole("toolbar", { name: "Editing tools" });
  const brushTool = () => within(toolbar()).getByRole("button", { name: "Brush" });
  const rectTool = () => within(toolbar()).getByRole("button", { name: "Rectangle" });
  const clearButton = () => screen.queryByRole("button", { name: "Clear marks" });

  /// The base loads at 1000x500 and shows at 200x100 (5 image px per screen px).
  async function loadImage(): Promise<HTMLElement> {
    const img = canvasImage() as HTMLImageElement;
    Object.defineProperty(img, "naturalWidth", { configurable: true, value: 1000 });
    Object.defineProperty(img, "naturalHeight", { configurable: true, value: 500 });
    fireEvent.load(img);
    const overlay = await screen.findByTestId("studio-overlay");
    overlay.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100 }) as DOMRect;
    return overlay;
  }

  function drag(overlay: HTMLElement, from: [number, number], to: [number, number]): void {
    fireEvent.pointerDown(overlay, { clientX: from[0], clientY: from[1], button: 0, pointerId: 1 });
    fireEvent.pointerMove(overlay, { clientX: to[0], clientY: to[1], pointerId: 1 });
    fireEvent.pointerUp(overlay, { clientX: to[0], clientY: to[1], pointerId: 1 });
  }

  it("brush and rectangle are real tools, one active at a time, no 'soon' chip", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    expect(within(toolbar()).queryByText("Soon")).toBeNull();
    expect(brushTool().getAttribute("aria-pressed")).toBe("false");
    expect(rectTool().getAttribute("aria-pressed")).toBe("false");
    // The zoom stays a view-only control next to them.
    expect(within(toolbar()).getByRole("button", { name: "Fit to view" })).toBeTruthy();

    fireEvent.click(brushTool());
    expect(brushTool().getAttribute("aria-pressed")).toBe("true");
    expect(within(toolbar()).getByText("Paint over the area to change.")).toBeTruthy();
    fireEvent.click(rectTool());
    expect(brushTool().getAttribute("aria-pressed")).toBe("false");
    expect(rectTool().getAttribute("aria-pressed")).toBe("true");
    expect(within(toolbar()).getByText("Drag a box around the area to change.")).toBeTruthy();
    fireEvent.click(rectTool());
    expect(rectTool().getAttribute("aria-pressed")).toBe("false");
    // No marks, no "Clear marks".
    expect(clearButton()).toBeNull();
  });

  it("the brush paints on the overlay, never on the image; Clear marks removes it", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    const overlay = await loadImage();
    const src = canvasImage().getAttribute("src");
    // Without a tool the overlay draws nothing.
    drag(overlay, [10, 10], [40, 30]);
    expect(clearButton()).toBeNull();

    fireEvent.click(brushTool());
    painted = [];
    drag(overlay, [10, 10], [40, 30]);
    expect(painted).toContain("stroke");
    expect(overlay.getAttribute("width")).toBe("1000");
    expect(overlay.getAttribute("height")).toBe("500");
    expect(canvasImage().getAttribute("src")).toBe(src);
    expect(screen.getByText("Only the marked area will change.")).toBeTruthy();
    // The instruction cap makes room for the region suffix.
    expect(screen.getByText(`0 / ${2000 - (REGION_SUFFIX_EN.length + 2)}`)).toBeTruthy();

    fireEvent.click(clearButton() as HTMLElement);
    expect(clearButton()).toBeNull();
    expect(screen.queryByText("Only the marked area will change.")).toBeNull();
    expect(screen.getByText("0 / 2000")).toBeTruthy();
    // The tool stays active after clearing.
    expect(brushTool().getAttribute("aria-pressed")).toBe("true");
  });

  it("a marked edit sends the base plus the marked copy and the region suffix; the copy never joins the history", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    const overlay = await loadImage();
    fireEvent.click(rectTool());
    drag(overlay, [10, 10], [50, 40]);
    // A second drag replaces the first rectangle.
    drag(overlay, [20, 20], [60, 50]);
    fireEvent.change(instructionBox(), { target: { value: "make the door red" } });
    await apply();

    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(renderAnnotatedPng).toHaveBeenCalledTimes(1);
    expect(renderAnnotatedPng).toHaveBeenCalledWith("asset://localhost//data/images/r.png", { width: 1000, height: 500 }, {
      strokes: [],
      rect: { x: 100, y: 100, w: 200, h: 150, width: 15 },
    });
    expect(invokedWith("image_edit_stage_annotation")).toEqual([{ profileId: "nan", pngBase64: "UE5HbWFya2Vk" }]);
    expect(invokedWith("edit_images")).toEqual([
      {
        conversationId: 7,
        parentMessageId: 2,
        instruction: `make the door red\n\n${REGION_SUFFIX_EN}`,
        sourcePaths: ["/data/images/r.png"],
        annotationPath: "/data/images/annotations/m1.png",
      },
    ]);

    rows = [...rows, row(3, "assistant", "make the door red", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await within(history()).findByRole("button", { name: "Edit 1: make the door red" });
    // Original + the result: the marked copy is not a history image.
    expect(within(history()).getAllByRole("button")).toHaveLength(2);
    expect(within(history()).queryByRole("img", { name: /annotation/ })).toBeNull();
    // A new base starts unmarked, with no tool active.
    expect(clearButton()).toBeNull();
    expect(rectTool().getAttribute("aria-pressed")).toBe("false");
  });

  it("a tool with nothing marked edits exactly like before (one image, no suffix)", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    await loadImage();
    fireEvent.click(brushTool());
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    const args = invokedWith("edit_images")[0] ?? {};
    expect(args).toEqual({
      conversationId: 7,
      parentMessageId: 2,
      instruction: "make it snowy",
      sourcePaths: ["/data/images/r.png"],
    });
    expect("annotationPath" in args).toBe(false);
    expect(invokedWith("image_edit_stage_annotation")).toHaveLength(0);
    expect(renderAnnotatedPng).not.toHaveBeenCalled();
  });

  it("with marks, the marked copy takes one reference slot", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    await addReference(1);
    await addReference(2);
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [20, 20]);
    expect(screen.getByRole("img", { name: "photo-2.jpg" }).getAttribute("title")).toBe(
      "photo-2.jpg: not sent while an area is marked",
    );
    fireEvent.change(instructionBox(), { target: { value: "blend" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(invokedWith("edit_images")[0]?.sourcePaths).toEqual(["/data/images/r.png", "/data/images/staged/p1.jpg"]);
    expect(invokedWith("edit_images")[0]?.annotationPath).toBe("/data/images/annotations/m1.png");
  });

  it("a refused marked copy keeps the marks and the instruction for a retry", async () => {
    resetTauri(
      handlers({
        image_edit_stage_annotation: () => {
          throw "image_too_large";
        },
      }),
    );
    renderApp();
    await openStudioFromChat();
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [20, 20]);
    fireEvent.change(instructionBox(), { target: { value: "make it red" } });
    await apply();
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(invokedWith("edit_images")).toHaveLength(0);
    expect(clearButton()).toBeTruthy();
    expect(instructionBox().value).toBe("make it red");
    expect(applyButton().disabled).toBe(false);
  });

  it("picking another history node clears the marks", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    rows = [...rows, row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await within(history()).findByRole("button", { name: "Edit 1: make it snowy" });
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [20, 20]);
    expect(clearButton()).toBeTruthy();
    fireEvent.click(within(history()).getByRole("button", { name: "Original: a red fox" }));
    await waitFor(() => expect(clearButton()).toBeNull());
    expect(brushTool().getAttribute("aria-pressed")).toBe("false");
  });

  it("on the enterprise profile the region tools work and a marked edit sends the marked copy", async () => {
    resetTauri(handlers({}, "helmcode"));
    renderApp();
    await openStudioFromChat();
    expect(within(toolbar()).queryByRole("button", { name: /not available with this image model/ })).toBeNull();
    for (const tool of [brushTool(), rectTool()]) {
      expect((tool as HTMLButtonElement).disabled).toBe(false);
      expect(tool.getAttribute("aria-pressed")).toBe("false");
    }
    await addReference(1);
    const overlay = await loadImage();
    fireEvent.click(rectTool());
    expect(rectTool().getAttribute("aria-pressed")).toBe("true");
    drag(overlay, [10, 10], [50, 40]);
    fireEvent.change(instructionBox(), { target: { value: "make the door red" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(invokedWith("image_edit_stage_annotation")).toEqual([{ profileId: "helmcode", pngBase64: "UE5HbWFya2Vk" }]);
    expect(invokedWith("edit_images")).toEqual([
      {
        conversationId: 7,
        parentMessageId: 2,
        instruction: `make the door red\n\n${REGION_SUFFIX_EN}`,
        sourcePaths: ["/data/images/r.png", "/data/images/staged/p1.jpg"],
        annotationPath: "/data/images/annotations/m1.png",
      },
    ]);
  });

  it("a refused marked copy on Helmcode names the limit and keeps the marks", async () => {
    resetTauri(
      handlers(
        {
          image_edit_stage_annotation: () => {
            throw "image_too_large";
          },
        },
        "helmcode",
      ),
    );
    renderApp();
    await openStudioFromChat();
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [20, 20]);
    fireEvent.change(instructionBox(), { target: { value: "make it red" } });
    await apply();
    expect(
      await screen.findByText(
        "That image is larger than 20 MB, the editor's limit. Use a smaller image.",
      ),
    ).toBeTruthy();
    expect(invokedWith("edit_images")).toHaveLength(0);
    expect(clearButton()).toBeTruthy();
  });
});

describe("toolbar", () => {

  it("zoom switches between fit and actual size", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    const fit = screen.getByRole("button", { name: "Fit to view" });
    const actual = screen.getByRole("button", { name: "Actual size" });
    expect(fit.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(actual);
    expect(actual.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("region", { name: "Canvas" }).classList.contains("actual")).toBe(true);
  });
});

describe("Spanish", () => {
  it("names the Studio in Spanish", async () => {
    resetTauri(handlers());
    renderApp("es");
    await screen.findByText("a red fox");
    expect(screen.getByRole("button", { name: "Estudio de imagen" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Editar imagen" }));
    await screen.findByRole("region", { name: "Estudio de imagen" });
    expect(screen.getByRole("textbox", { name: "¿Qué quieres cambiar?" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Aplicar edición" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Añadir referencia" })).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Historial de ediciones" })).toBeTruthy();
    const toolbar = screen.getByRole("toolbar", { name: "Herramientas de edición" });
    expect(within(toolbar).queryByText("Próximamente")).toBeNull();
    fireEvent.click(within(toolbar).getByRole("button", { name: "Pincel" }));
    expect(within(toolbar).getByRole("button", { name: "Pincel" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(toolbar).getByText("Pinta sobre la zona que quieres cambiar.")).toBeTruthy();
    expect(within(toolbar).getByRole("button", { name: "Rectángulo" })).toBeTruthy();
  });
});

describe("removing the base image", () => {
  const removeBaseButton = (label: string) =>
    screen.getByRole("button", { name: `Remove base image ${label} and start over` }) as HTMLButtonElement;
  const canvas = () => screen.getByRole("region", { name: "Canvas" });

  it("the X on the base starts a fresh session: empty canvas, tray and history; the chat stays as it was", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    await addReference(1);
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    rows = [...rows, row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await within(history()).findByRole("button", { name: "Edit 1: make it snowy" });
    // A mark on the result, so the tool state has something to reset.
    fireEvent.click(screen.getByRole("button", { name: "Brush" }));
    expect(screen.getByRole("button", { name: "Brush" }).getAttribute("aria-pressed")).toBe("true");

    fireEvent.click(removeBaseButton("make it snowy"));

    // The canvas shows the empty state with the file picker, focused.
    expect(within(canvas()).queryByRole("img")).toBeNull();
    expect(within(canvas()).getByText("Get started: add an image or choose a file")).toBeTruthy();
    expect(within(canvas()).getByText(/pick a chat in the sidebar and use Edit image/)).toBeTruthy();
    const choose = within(canvas()).getByRole("button", { name: "Choose image" });
    await waitFor(() => expect(document.activeElement).toBe(choose));
    // Tray and history are empty; the tools are off and disabled.
    expect(screen.queryByRole("img", { name: /Base image \(locked\)/ })).toBeNull();
    expect(screen.queryByRole("img", { name: "photo-1.jpg" })).toBeNull();
    expect(screen.getByText("0 of 2 references")).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Edit history" })).toBeNull();
    const brush = screen.getByRole("button", { name: "Brush" }) as HTMLButtonElement;
    expect(brush.disabled).toBe(true);
    expect(brush.getAttribute("aria-pressed")).toBe("false");
    expect(applyButton().disabled).toBe(true);
    // Nothing in the chat is touched (no delete, no message change).
    expect(invokedWith("conversation_delete")).toEqual([]);

    // The next base opens a new session: its edit creates its own conversation.
    await act(async () => {
      fireEvent.click(choose);
    });
    await waitFor(() => expect(canvasImage().getAttribute("alt")).toBe("Image being edited: photo-2.jpg"));
    expect(within(history()).getAllByRole("button")).toHaveLength(1);
    fireEvent.change(instructionBox(), { target: { value: "add a hat" } });
    await apply();
    await waitFor(() =>
      expect(invokedWith("edit_images")[1]).toEqual({
        conversationId: 8,
        parentMessageId: null,
        instruction: "add a hat",
        sourcePaths: ["/data/images/staged/p2.jpg"],
      }),
    );
    expect(invokedWith("conversation_create")).toEqual([{ profileId: "nan" }]);
  });

  it("the X is disabled while an edit runs (the result must land in this session)", async () => {
    resetTauri(handlers());
    renderApp();
    await openStudioFromChat();
    expect(removeBaseButton("a red fox").disabled).toBe(false);
    fireEvent.change(instructionBox(), { target: { value: "make it snowy" } });
    await apply();
    await act(async () => emit("images://started", { conversation_id: 7 }));
    expect(removeBaseButton("a red fox").disabled).toBe(true);
    fireEvent.click(removeBaseButton("a red fox"));
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
  });

  it("is labelled in Spanish", async () => {
    resetTauri(handlers());
    renderApp("es");
    await screen.findByText("a red fox");
    fireEvent.click(screen.getByRole("button", { name: "Editar imagen" }));
    await screen.findByRole("region", { name: "Estudio de imagen" });
    fireEvent.click(screen.getByRole("button", { name: "Quitar la imagen base a red fox y empezar de nuevo" }));
    expect(screen.getByText("Empieza: añade una imagen o elige un fichero")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Elegir imagen" })).toBeTruthy();
  });
});

describe("removing an image from the preview pane", () => {
  it("the X on an app image takes it out of the preview, never deleting anything", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    const remove = within(pane).getByRole("button", { name: "Remove from preview" });
    expect(remove.getAttribute("title")).toBe("Remove from preview");
    const calls = invokedWith("conversation_delete").length;
    fireEvent.click(remove);
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Preview" })).toBeNull());
    // Forgotten, not just hidden: no reopen toggle for the removed image.
    expect(screen.queryByRole("button", { name: "Open preview" })).toBeNull();
    expect(invokedWith("conversation_delete")).toHaveLength(calls);
    // The chat image is still there, and another image can be opened.
    expect(screen.getByRole("button", { name: "Edit image" })).toBeTruthy();
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByRole("complementary", { name: "Preview" })).toBeTruthy();
  });

  it("a user image file gets the X too; other previews keep only the pane close", async () => {
    rows.push(row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/cat.png", kind: "file" }] }));
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    expect(within(pane).getByRole("button", { name: "Remove from preview" })).toBeTruthy();
    cleanup();

    rows = [row(1, "user", "hola"), row(4, "assistant", "Done.", { artifacts: [{ path: "/Users/ana/data.csv", kind: "file" }] })];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Done.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const csvPane = await screen.findByRole("complementary", { name: "Preview" });
    expect(within(csvPane).queryByRole("button", { name: "Remove from preview" })).toBeNull();
    expect(within(csvPane).getByRole("button", { name: "Close preview" })).toBeTruthy();
  });

  it("is labelled in Spanish", async () => {
    resetTauri(handlers());
    renderApp("es");
    await screen.findByText("a red fox");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Vista previa" });
    expect(within(pane).getByRole("button", { name: "Quitar de la vista previa" })).toBeTruthy();
  });
});

describe("the folder-grant refusal opens Settings", () => {
  const settingsHandlers = {
    tools_settings_get: () => ({ tools_allow_run_command: true }),
    memory_settings_get: () => ({ mode: "remote" }),
    app_info: () => ({ version: "0.2.0" }),
  };
  const refused = () => {
    throw "source_not_allowed";
  };

  it("keeps the message and adds Open Settings on the folders section; Back returns to the Studio", async () => {
    const scrolled: Element[] = [];
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled.push(this);
    };
    try {
      resetTauri(handlers({ ...settingsHandlers, image_edit_pick: refused }));
      renderApp();
      await openStudioFromChat();
      await act(async () => {
        fireEvent.click(addReferenceButton() as HTMLButtonElement);
      });
      const alert = await screen.findByRole("alert");
      expect(
        within(alert).getByText(
          "Only images inside your working folders can be used. Add the folder in Settings first.",
        ),
      ).toBeTruthy();
      const open = within(alert).getByRole("button", { name: "Open Settings to add a working folder" });
      expect(open.textContent).toBe("Open Settings");

      fireEvent.click(open);
      expect(await screen.findByRole("heading", { name: "Working folders" })).toBeTruthy();
      expect(queryStudio()).toBeNull();
      await waitFor(() =>
        expect(scrolled.some((el) => el.getAttribute("aria-labelledby") === "ws-title")).toBe(true),
      );

      // Back returns to the same Studio session (base and tray intact).
      fireEvent.click(screen.getByRole("button", { name: "Back to the Image Studio" }));
      await studio();
      expect(canvasImage().getAttribute("alt")).toBe("Image being edited: a red fox");
      expect(screen.queryByRole("heading", { name: "Settings" })).toBeNull();
    } finally {
      Element.prototype.scrollIntoView = original;
    }
  });

  it("works from the empty Studio when staging a preview file is refused", async () => {
    rows.push(row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/cat.png", kind: "file" }] }));
    resetTauri(handlers({ ...settingsHandlers, image_edit_stage: refused }));
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    fireEvent.click(within(pane).getByRole("button", { name: "Edit image" }));
    await studio();
    fireEvent.click(await screen.findByRole("button", { name: "Open Settings to add a working folder" }));
    expect(await screen.findByRole("heading", { name: "Working folders" })).toBeTruthy();
  });

  it("other errors stay a plain message with no Settings action", async () => {
    resetTauri(
      handlers({
        image_edit_pick: () => {
          throw "unsupported_image";
        },
      }),
    );
    renderApp();
    await openStudioFromChat();
    await act(async () => {
      fireEvent.click(addReferenceButton() as HTMLButtonElement);
    });
    expect(await screen.findByText("Use a PNG, JPEG or WebP image.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Open Settings/ })).toBeNull();
  });

  it("reads Abrir Ajustes in Spanish, with the same message", async () => {
    resetTauri(handlers({ ...settingsHandlers, image_edit_pick: refused }));
    renderApp("es");
    await screen.findByText("a red fox");
    fireEvent.click(screen.getByRole("button", { name: "Editar imagen" }));
    await screen.findByRole("region", { name: "Estudio de imagen" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Añadir referencia" }));
    });
    expect(
      await screen.findByText(
        "Solo puedes usar imágenes de tus carpetas de trabajo. Añade la carpeta en Ajustes primero.",
      ),
    ).toBeTruthy();
    const open = screen.getByRole("button", { name: "Abrir Ajustes para añadir una carpeta de trabajo" });
    expect(open.textContent).toBe("Abrir Ajustes");
  });
});
