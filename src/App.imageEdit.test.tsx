// @vitest-environment jsdom
// Image editing happens IN THE CHAT, over the mocked Tauri IPC (spec):
// - every chat image (generated, edited, or attached) opens a menu with
//   Edit, Expand and Save; there is no Image Studio view any more;
// - Edit opens the edit mode above the composer: the base image with the
//   region tools, the images of the edit (base first, then references),
//   and an "Editing <image>" chip with a cancel X in the composer, whose
//   text is the instruction (Enter applies the edit);
// - "Edit images" (and "Add images") open the core's multi-select picker:
//   files from ANY folder, staged by the core; up to 5 images per edit, any
//   of them can become the base before sending;
// - the result lands in the same chat and becomes the next base;
// - Undo and Cmd/Ctrl+Z remove only the last mark; Esc or the chip's X
//   leave the edit mode; a marked edit sends the marked copy in the extra
//   wire slot (6 per request), with the region suffix.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());
// jsdom has no 2D canvas to rasterize with: the marked copy's PNG is stubbed
// (its painting is covered by the pure tests in imageEdit/annotate.test.ts).
const renderAnnotatedPng = vi.hoisted(() => vi.fn(async () => "UE5HbWFya2Vk"));
vi.mock("./imageEdit/annotate", async (original) => ({
  ...(await original<typeof import("./imageEdit/annotate")>()),
  renderAnnotatedPng,
}));

import { chooseFromAddMenu, openAddMenu } from "./test/composerAddMenu";
import App from "./App";
import { I18nProvider } from "./i18n";
import type { Locale } from "./i18n/locale";
import type { ChatMessageRow } from "./types";

const REGION_SUFFIX_EN =
  "Apply the change ONLY inside the area marked in magenta in the second image; do not modify anything outside it.";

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
/// What the next pick returns (file names; staged under /data/images/staged).
let nextPick: string[];
let rejectedPick: { name: string; kind: string }[];

const stagedPath = (name: string) => `/data/images/staged/${name}`;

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
    image_edit_drop_target: () => undefined,
    image_edit_pick: () => ({
      staged: nextPick.map((name) => ({ path: stagedPath(name), name })),
      rejected: rejectedPick,
    }),
    // The app's own images come back as they are; a user file is staged.
    image_edit_stage: (args: Record<string, unknown> | undefined) => {
      const path = String(args?.path);
      if (path.startsWith("/data/images/")) return { path, name: path.split("/").pop() };
      return { path: "/data/images/staged/s1.png", name: path.split("/").pop() };
    },
    image_edit_stage_annotation: () => ({ path: "/data/images/annotations/m1.png", name: "annotation.png" }),
    image_save_as: () => "/Users/ana/Desktop/fox.png",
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

const panel = () => screen.getByRole("region", { name: "Image editing" });
const queryPanel = () => screen.queryByRole("region", { name: "Image editing" });
const canvasImage = () => within(panel()).getByRole("img", { name: /^Image being edited: / }) as HTMLImageElement;
const instructionBox = () => screen.getByRole("textbox", { name: "What should change?" }) as HTMLTextAreaElement;
const applyButton = () => screen.getByRole("button", { name: "Apply edit" }) as HTMLButtonElement;
const tray = () => within(panel()).getByRole("list", { name: "Images in this edit" });
const trayNames = () =>
  within(tray())
    .getAllByRole("button")
    .filter((b) => !b.getAttribute("aria-label")?.startsWith("Remove") && !b.getAttribute("aria-label")?.startsWith("Add"))
    .map((b) => b.getAttribute("aria-label"));
const addImagesButton = () =>
  within(panel()).queryByRole("button", { name: "Add images from your computer (PNG, JPEG or WebP)" }) as HTMLButtonElement | null;

async function openMenu(alt: string): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: `Image options: ${alt}` }));
  return screen.getByRole("menu", { name: `Options for the image: ${alt}` });
}

async function editFromChat(alt = "a red fox"): Promise<void> {
  const menu = await openMenu(alt);
  await act(async () => {
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Edit" }));
  });
  await screen.findByRole("region", { name: "Image editing" });
  await waitFor(() => expect(within(panel()).queryByRole("img", { name: /^Image being edited: / })).not.toBeNull());
}

async function typeAndApply(text: string): Promise<void> {
  fireEvent.change(instructionBox(), { target: { value: text } });
  await act(async () => {
    fireEvent.keyDown(instructionBox(), { key: "Enter" });
  });
}

async function addFromComputer(): Promise<void> {
  await act(async () => {
    fireEvent.click(addImagesButton() as HTMLButtonElement);
  });
}

beforeEach(() => {
  window.localStorage.clear();
  renderAnnotatedPng.mockClear();
  nextPick = ["photo-1.jpg"];
  rejectedPick = [];
  rows = [row(1, "user", "hola"), row(2, "assistant", "a red fox", { media_path: "/data/images/r.png" })];
});
afterEach(cleanup);

describe("images in the chat", () => {
  it("every chat image opens Edit, Expand and Save; there is no Image Studio", async () => {
    rows.push(row(3, "assistant", "Here it is.", { artifacts: [{ path: "/data/images/t.png", kind: "image" }] }));
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Here it is.");
    expect(screen.queryByRole("button", { name: "Image Studio" })).toBeNull();
    expect(screen.getAllByRole("button", { name: /^Image options: / })).toHaveLength(2);
    const menu = await openMenu("a red fox");
    expect(within(menu).getAllByRole("menuitem").map((b) => b.textContent)).toEqual(["Edit", "Expand", "Save"]);
  });

  it("Expand shows the image large in a lightbox; Esc closes it", async () => {
    resetTauri(handlers());
    renderApp();
    const menu = await openMenu("a red fox");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Expand" }));
    const dialog = screen.getByRole("dialog", { name: "Image: a red fox" });
    expect(within(dialog).getByRole("img", { name: "a red fox" }).getAttribute("src")).toBe(
      "asset://localhost//data/images/r.png",
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Save saves exactly this image through the native dialog", async () => {
    resetTauri(handlers());
    renderApp();
    const menu = await openMenu("a red fox");
    await act(async () => {
      fireEvent.click(within(menu).getByRole("menuitem", { name: "Save" }));
    });
    expect(invokedWith("image_save_as")).toEqual([{ sourcePath: "/data/images/r.png" }]);
    expect(await screen.findByText("Image saved to /Users/ana/Desktop/fox.png")).toBeTruthy();
  });

  it("downloads the current base directly in the editor without opening a lightbox or leaving the edit", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await act(async () => {
      fireEvent.click(within(panel()).getByRole("button", { name: "Download image" }));
    });
    expect(invokedWith("image_save_as")).toEqual([{ sourcePath: "/data/images/r.png" }]);
    expect(await screen.findByText("Image saved to /Users/ana/Desktop/fox.png")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(canvasImage()).toBeTruthy();
  });

  it("downloads a generated image directly from its preview", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    await act(async () => {
      fireEvent.click(within(pane).getByRole("button", { name: "Download image" }));
    });
    expect(invokedWith("image_save_as")).toEqual([{ sourcePath: "/data/images/r.png" }]);
    expect(await screen.findByText("Image saved to /Users/ana/Desktop/fox.png")).toBeTruthy();
    expect(within(pane).getByRole("button", { name: "Add to project" })).toBeTruthy();
    expect(document.querySelector(".msg-image-wrap .project-trigger")).toBeNull();
  });

  it("an image the user attached gets the same menu and can be edited", async () => {
    const attached = "/data/images/attachments/0b8f.jpg";
    rows = [
      row(1, "user", "make it pop", {
        attachments: [{ id: "a1", kind: "image", name: "beach.jpg", size: 1000, path: attached, truncated: false }],
      }),
    ];
    resetTauri(handlers());
    renderApp();
    await editFromChat("beach.jpg");
    expect(invokedWith("image_edit_stage")).toEqual([{ profileId: "nan", path: attached }]);
    expect(canvasImage().getAttribute("src")).toBe(`asset://localhost/${attached}`);
    await typeAndApply("brighter");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(invokedWith("edit_images")[0]).toMatchObject({ parentMessageId: 1, sourcePaths: [attached] });
  });
});

describe("the edit mode in the chat", () => {
  it("Edit opens the edit mode above the composer with a clear chip; the composer is the instruction", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    expect(canvasImage().getAttribute("alt")).toBe("Image being edited: a red fox");
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
    expect(screen.getByText("Editing a red fox")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Stop editing" })).toBeTruthy();
    expect(instructionBox().placeholder).toBe("Describe the change…");
    expect(instructionBox().maxLength).toBe(2000);
    // The chat stays on screen; the composer's + menu steps aside.
    expect(screen.getByText("a red fox", { selector: ".image-caption" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Add files and more" })).toBeNull();
    expect(applyButton().disabled).toBe(true);
    // The image being edited is outlined in the chat.
    expect(screen.getByRole("button", { name: "Image options: a red fox" }).className).toContain("selected");
    // The base is first in the tray.
    expect(trayNames()).toEqual(["Base image: a red fox"]);
    expect(within(panel()).getByText("1 of 5 images")).toBeTruthy();
  });

  it("Enter applies the edit; the result lands in the chat and becomes the next base", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(invokedWith("edit_images")[0]).toEqual({
      conversationId: 7,
      parentMessageId: 2,
      instruction: "make it snowy",
      sourcePaths: ["/data/images/r.png"],
    });
    // Running: the composer and Apply wait, the chat says it is editing.
    expect(instructionBox().disabled).toBe(true);
    expect(screen.getByText("Editing the image. It usually takes about a minute")).toBeTruthy();
    expect(within(panel()).getByText("Editing…")).toBeTruthy();
    await act(async () => emit("images://progress", { conversation_id: 7, stage: "uploading" }));
    expect(within(panel()).getByText("Sending the images…")).toBeTruthy();

    rows = [...rows, row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await screen.findByText("Edited");
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/e.png"));
    expect(screen.getByText("Editing make it snowy")).toBeTruthy();
    expect(instructionBox().value).toBe("");
    // A second iteration downloads the new base, not the original.
    await act(async () => {
      fireEvent.click(within(panel()).getByRole("button", { name: "Download image" }));
    });
    expect(invokedWith("image_save_as")).toEqual([{ sourcePath: "/data/images/e.png" }]);
    // The next edit iterates on the result, as its child.
    await typeAndApply("add a fox");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(2));
    expect(invokedWith("edit_images")[1]).toMatchObject({ parentMessageId: 3, sourcePaths: ["/data/images/e.png"] });
  });

  it("a platform error shows once in the chat and keeps the edit mode and the instruction", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await act(async () => emit("images://error", { conversation_id: 7, kind: "server" }));
    expect(screen.getAllByText("The image editor had a problem. Try again.")).toHaveLength(1);
    expect(queryPanel()).not.toBeNull();
    expect(instructionBox().value).toBe("make it snowy");
    expect(instructionBox().disabled).toBe(false);
  });

  it("a local refusal shows in the edit panel and keeps everything for a retry", async () => {
    resetTauri(
      handlers({
        edit_images: () => {
          throw "too_many_images";
        },
      }),
    );
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    expect(
      await within(panel()).findByText("Too many images for one edit (up to 5). Remove one and try again."),
    ).toBeTruthy();
    expect(instructionBox().value).toBe("make it snowy");
    expect(applyButton().disabled).toBe(false);
  });

  it("Esc and the chip's X leave the edit mode; not while an edit runs", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message" })).toBeTruthy();

    await editFromChat();
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(queryPanel()).toBeNull();

    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).not.toBeNull();
    expect((screen.getByRole("button", { name: "Stop editing" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("opening the menu over the edit mode: Esc closes the menu first", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await openMenu("a red fox");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(queryPanel()).not.toBeNull();
  });

  it("switching to another chat leaves the edit mode", async () => {
    resetTauri(
      handlers({
        conversation_list: () => [
          { id: 7, title: "Fox", updated_at: "", last_message: null },
          { id: 9, title: "Other", updated_at: "", last_message: null },
        ],
      }),
    );
    renderApp();
    await editFromChat();
    fireEvent.click(screen.getByRole("button", { name: "Other" }));
    await waitFor(() => expect(queryPanel()).toBeNull());
  });

  it("is offered on the enterprise profile too, with the same caps", async () => {
    nextPick = ["a.png", "b.png", "c.png", "d.png"];
    resetTauri(handlers({}, "helmcode"));
    renderApp();
    await editFromChat();
    await act(async () => {
      fireEvent.click(addImagesButton() as HTMLButtonElement);
    });
    await waitFor(() => expect(within(panel()).getByText("5 of 5 images")).toBeTruthy());
    await typeAndApply("mix them");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(invokedWith("edit_images")[0]?.sourcePaths).toEqual([
      "/data/images/r.png",
      stagedPath("a.png"),
      stagedPath("b.png"),
      stagedPath("c.png"),
      stagedPath("d.png"),
    ]);
  });

  it("names everything in Spanish", async () => {
    resetTauri(handlers());
    renderApp("es");
    const menu = await screen.findByRole("button", { name: "Opciones de imagen: a red fox" });
    fireEvent.click(menu);
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Editar" }));
    });
    expect(await screen.findByRole("region", { name: "Edición de imagen" })).toBeTruthy();
    expect(screen.getByText("Editando a red fox")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Dejar de editar" })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "¿Qué quieres cambiar?" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Aplicar edición" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Deshacer la última marca (Cmd o Ctrl + Z)" })).toBeTruthy();
  });
});

describe("adding images from the computer", () => {
  it("the composer has no Edit images button; the edit's + opens the core's picker for several files", async () => {
    nextPick = ["beach.jpg", "sky.png", "logo.webp"];
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    expect(screen.queryByRole("button", { name: "Choose images from your computer to edit" })).toBeNull();
    await editFromChat();
    await addFromComputer();
    // The core stages at most what the edit still takes.
    expect(invokedWith("image_edit_pick")).toEqual([{ profileId: "nan", room: 4 }]);
    expect(trayNames()).toEqual([
      "Base image: a red fox",
      "Use beach.jpg as the base",
      "Use sky.png as the base",
      "Use logo.webp as the base",
    ]);
    expect(screen.getByText("3 references")).toBeTruthy();
  });

  it("any image can become the base before sending; the edit sends that order", async () => {
    nextPick = ["beach.jpg", "sky.png"];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await addFromComputer();
    fireEvent.click(within(tray()).getByRole("button", { name: "Use sky.png as the base" }));
    expect(trayNames()[0]).toBe("Base image: sky.png");
    expect(canvasImage().getAttribute("alt")).toBe("Image being edited: sky.png");
    expect(within(panel()).queryByRole("button", { name: "Download image" })).toBeNull();
    await typeAndApply("put the fox on the sky");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    const sent = invokedWith("edit_images")[0] as { sourcePaths: string[] };
    expect(sent.sourcePaths[0]).toBe(stagedPath("sky.png"));
    expect([...sent.sourcePaths].sort()).toEqual(
      ["/data/images/r.png", stagedPath("beach.jpg"), stagedPath("sky.png")].sort(),
    );
  });

  it("caps an edit at 5 images and says what was left out", async () => {
    nextPick = ["1.png", "2.png", "3.png", "4.png"];
    rejectedPick = [{ name: "5.png", kind: "too_many_images" }];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await addFromComputer();
    expect(trayNames()).toHaveLength(5);
    expect(within(panel()).getByText("5 of 5 images")).toBeTruthy();
    expect(within(panel()).getByText("Up to 5 images per edit. The rest were left out.")).toBeTruthy();
    // Full: no Add button.
    expect(addImagesButton()).toBeNull();
    // Removing one makes room again.
    fireEvent.click(within(tray()).getByRole("button", { name: "Remove 3.png from the edit" }));
    expect(trayNames()).toHaveLength(4);
    expect(addImagesButton()).not.toBeNull();
  });

  it("images added to a chat image's edit beyond the cap are left out too", async () => {
    nextPick = ["1.png", "2.png", "3.png", "4.png", "5.png"];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await addFromComputer();
    expect(trayNames()).toHaveLength(5);
    expect(trayNames()[0]).toBe("Base image: a red fox");
    expect(within(panel()).getByText("Up to 5 images per edit. The rest were left out.")).toBeTruthy();
  });

  it("says why a chosen file could not be used", async () => {
    nextPick = ["ok.png"];
    rejectedPick = [
      { name: "id_rsa.png", kind: "source_not_allowed" },
      { name: "scan.png", kind: "unsupported_image" },
      { name: "huge.jpg", kind: "image_too_large" },
    ];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await addFromComputer();
    const alert = within(panel()).getByRole("alert");
    expect(within(alert).getByText("id_rsa.png: it is in a protected location (passwords, keys or app data).")).toBeTruthy();
    expect(within(alert).getByText("scan.png: Use a PNG, JPEG or WebP image.")).toBeTruthy();
    expect(
      within(alert).getByText("huge.jpg: That image is larger than 20 MB, the editor's limit. Use a smaller image."),
    ).toBeTruthy();
    fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));
    expect(within(panel()).queryByRole("alert")).toBeNull();
    expect(trayNames()).toEqual(["Base image: a red fox", "Use ok.png as the base"]);
  });

  it("files dropped on the chat while editing join the edit (staged by the core)", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    expect(invokedWith("image_edit_drop_target").at(-1)).toMatchObject({ accepting: false });
    await editFromChat();
    // On, with the room the tray has left (5 minus the base).
    await waitFor(() => expect(invokedWith("image_edit_drop_target").at(-1)).toEqual({ accepting: true, room: 4 }));
    await act(async () =>
      emit("image_edit://dropped", {
        staged: [{ path: stagedPath("drop.png"), name: "drop.png" }],
        rejected: [],
      }),
    );
    expect(trayNames()).toEqual(["Base image: a red fox", "Use drop.png as the base"]);
    await waitFor(() => expect(invokedWith("image_edit_drop_target").at(-1)).toEqual({ accepting: true, room: 3 }));
    // With a reference, the first Esc asks; the second one leaves.
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(invokedWith("image_edit_drop_target").at(-1)).toMatchObject({ accepting: false }));
  });

  it("does not offer to save an imported working-folder copy through the chat image export", async () => {
    rows.push(row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/cat.png", kind: "file" }] }));
    resetTauri(handlers());
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    fireEvent.click(within(pane).getByRole("button", { name: "Edit image" }));
    await screen.findByRole("img", { name: "Image being edited: cat.png" });
    expect(screen.queryByRole("button", { name: "Download image" })).toBeNull();
  });

  it("a user file the chat shows is staged through the folder grants; a refusal offers Settings", async () => {
    rows.push(row(3, "assistant", "Saved.", { artifacts: [{ path: "/Users/ana/Photos/cat.png", kind: "file" }] }));
    resetTauri(
      handlers({
        image_edit_stage: () => {
          throw "source_not_allowed";
        },
        tools_settings_get: () => ({ tools_allow_run_command: true }),
        memory_settings_get: () => ({ mode: "remote" }),
        app_info: () => ({ version: "0.2.0" }),
      }),
    );
    renderApp();
    await screen.findByText("Saved.");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    await act(async () => {
      fireEvent.click(within(pane).getByRole("button", { name: "Edit image" }));
    });
    expect(invokedWith("image_edit_stage")).toEqual([{ profileId: "nan", path: "/Users/ana/Photos/cat.png" }]);
    const alert = await within(panel()).findByRole("alert");
    expect(
      within(alert).getByText("Only images inside your working folders can be used. Add the folder in Settings first."),
    ).toBeTruthy();
    fireEvent.click(within(alert).getByRole("button", { name: "Open Settings to add a working folder" }));
    expect(await screen.findByRole("heading", { name: "Working folders" })).toBeTruthy();
  });

  it("the preview pane's Edit image opens the edit mode on the image it shows", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    const pane = await screen.findByRole("complementary", { name: "Preview" });
    await act(async () => {
      fireEvent.click(within(pane).getByRole("button", { name: "Edit image" }));
    });
    await screen.findByRole("region", { name: "Image editing" });
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png"));
    expect(within(pane).queryByRole("button", { name: "Download image" })).toBeNull();
    expect(within(pane).queryByRole("button", { name: "Edit image" })).toBeNull();
    expect(within(panel()).getByRole("button", { name: "Download image" })).toBeTruthy();
    expect(within(panel()).getByRole("button", { name: "Add to project" })).toBeTruthy();
    await typeAndApply("snow");
    await waitFor(() => expect(invokedWith("edit_images")[0]?.parentMessageId).toBe(2));
  });
});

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

  const toolbar = () => within(panel()).getByRole("toolbar", { name: "Editing tools" });
  const brushTool = () => within(toolbar()).getByRole("button", { name: "Brush" });
  const rectTool = () => within(toolbar()).getByRole("button", { name: "Rectangle" });
  const undoButton = () =>
    within(toolbar()).getByRole("button", { name: "Undo the last mark (Cmd or Ctrl + Z)" }) as HTMLButtonElement;
  const clearButton = () => within(panel()).queryByRole("button", { name: "Clear marks" });

  /// The base loads at 1000x500 and shows at 200x100 (5 image px per screen px).
  async function loadImage(): Promise<HTMLElement> {
    const img = canvasImage();
    Object.defineProperty(img, "naturalWidth", { configurable: true, value: 1000 });
    Object.defineProperty(img, "naturalHeight", { configurable: true, value: 500 });
    fireEvent.load(img);
    const overlay = await screen.findByTestId("edit-overlay");
    overlay.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100 }) as DOMRect;
    return overlay;
  }

  function drag(overlay: HTMLElement, from: [number, number], to: [number, number]): void {
    fireEvent.pointerDown(overlay, { clientX: from[0], clientY: from[1], button: 0, pointerId: 1 });
    fireEvent.pointerMove(overlay, { clientX: to[0], clientY: to[1], pointerId: 1 });
    fireEvent.pointerUp(overlay, { clientX: to[0], clientY: to[1], pointerId: 1 });
  }

  it("brush and rectangle: one active at a time, with a hint", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    expect(brushTool().getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(brushTool());
    expect(brushTool().getAttribute("aria-pressed")).toBe("true");
    expect(within(toolbar()).getByText("Paint over the area to change.")).toBeTruthy();
    fireEvent.click(rectTool());
    expect(brushTool().getAttribute("aria-pressed")).toBe("false");
    expect(rectTool().getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(rectTool());
    expect(rectTool().getAttribute("aria-pressed")).toBe("false");
    // Nothing marked: Undo is off and there is no "Clear marks".
    expect(undoButton().disabled).toBe(true);
    expect(clearButton()).toBeNull();
  });

  it("the brush paints on the overlay, never on the image", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    const overlay = await loadImage();
    const src = canvasImage().getAttribute("src");
    // Without a tool the overlay draws nothing.
    drag(overlay, [10, 10], [40, 30]);
    expect(undoButton().disabled).toBe(true);
    fireEvent.click(brushTool());
    painted = [];
    drag(overlay, [10, 10], [40, 30]);
    expect(painted).toContain("stroke");
    expect(overlay.getAttribute("width")).toBe("1000");
    expect(canvasImage().getAttribute("src")).toBe(src);
    expect(within(panel()).getByText("Only the marked area will change.")).toBeTruthy();
    // The instruction cap makes room for the region suffix.
    expect(instructionBox().maxLength).toBe(2000 - (REGION_SUFFIX_EN.length + 2));
  });

  it("Undo and Cmd/Ctrl+Z remove ONLY the last mark; Clear marks removes them all", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [40, 30]);
    drag(overlay, [50, 50], [60, 60]);
    fireEvent.click(rectTool());
    drag(overlay, [20, 20], [60, 50]);
    renderAnnotatedPng.mockClear();

    // Cmd+Z (macOS): the rectangle goes, both strokes stay.
    painted = [];
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    expect(painted).toContain("stroke");
    expect(painted).not.toContain("strokeRect");
    // Ctrl+Z (Windows/Linux): one more stroke goes; one mark is left.
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(undoButton().disabled).toBe(false);
    expect(clearButton()).not.toBeNull();
    // Inside the composer Cmd+Z stays the text field's own undo.
    fireEvent.keyDown(instructionBox(), { key: "z", metaKey: true });
    expect(undoButton().disabled).toBe(false);
    // The Undo button removes the last one.
    fireEvent.click(undoButton());
    expect(undoButton().disabled).toBe(true);
    expect(clearButton()).toBeNull();
    expect(within(panel()).queryByText("Only the marked area will change.")).toBeNull();

    drag(overlay, [20, 20], [60, 50]);
    drag(overlay, [30, 30], [70, 60]);
    fireEvent.click(clearButton() as HTMLElement);
    expect(clearButton()).toBeNull();
    // The tool stays active after clearing.
    expect(rectTool().getAttribute("aria-pressed")).toBe("true");
    // One Undo brings every cleared mark back.
    expect(undoButton().disabled).toBe(false);
    fireEvent.click(undoButton());
    expect(clearButton()).not.toBeNull();
    fireEvent.click(undoButton());
    fireEvent.click(undoButton());
    expect(undoButton().disabled).toBe(true);
  });

  it("a marked edit sends the base, the marked copy and up to 4 references, with the region suffix", async () => {
    nextPick = ["a.png", "b.png", "c.png", "d.png"];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await act(async () => {
      fireEvent.click(addImagesButton() as HTMLButtonElement);
    });
    const overlay = await loadImage();
    fireEvent.click(rectTool());
    drag(overlay, [20, 20], [60, 50]);
    await typeAndApply("make the door red");

    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(renderAnnotatedPng).toHaveBeenCalledWith("asset://localhost//data/images/r.png", { width: 1000, height: 500 }, [
      { kind: "rect", x: 100, y: 100, w: 200, h: 150, width: 15 },
    ]);
    expect(invokedWith("image_edit_stage_annotation")).toEqual([{ profileId: "nan", pngBase64: "UE5HbWFya2Vk" }]);
    expect(invokedWith("edit_images")).toEqual([
      {
        conversationId: 7,
        parentMessageId: 2,
        instruction: `make the door red\n\n${REGION_SUFFIX_EN}`,
        // All five user images: the marked copy rides in the sixth slot.
        sourcePaths: ["/data/images/r.png", stagedPath("a.png"), stagedPath("b.png"), stagedPath("c.png"), stagedPath("d.png")],
        annotationPath: "/data/images/annotations/m1.png",
      },
    ]);

    rows = [...rows, row(3, "assistant", "make the door red", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    // A new base starts unmarked; the references stay for the next round.
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/e.png"));
    expect(undoButton().disabled).toBe(true);
    expect(trayNames()).toHaveLength(5);
  });

  it("a tool with nothing marked edits exactly like before (no marked copy, no suffix)", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await loadImage();
    fireEvent.click(brushTool());
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    const args = invokedWith("edit_images")[0] ?? {};
    expect(args).toEqual({
      conversationId: 7,
      parentMessageId: 2,
      instruction: "make it snowy",
      sourcePaths: ["/data/images/r.png"],
    });
    expect(renderAnnotatedPng).not.toHaveBeenCalled();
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
    await editFromChat();
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [40, 30]);
    await typeAndApply("make it red");
    expect(
      await within(panel()).findByText("That image is larger than 20 MB, the editor's limit. Use a smaller image."),
    ).toBeTruthy();
    expect(invokedWith("edit_images")).toHaveLength(0);
    expect(undoButton().disabled).toBe(false);
    expect(instructionBox().value).toBe("make it red");
  });

  it("making another image the base clears the marks", async () => {
    nextPick = ["a.png"];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await act(async () => {
      fireEvent.click(addImagesButton() as HTMLButtonElement);
    });
    const overlay = await loadImage();
    fireEvent.click(brushTool());
    drag(overlay, [10, 10], [40, 30]);
    fireEvent.click(within(tray()).getByRole("button", { name: "Use a.png as the base" }));
    expect(undoButton().disabled).toBe(true);
  });
});

describe("errors, races and running edits (review round)", () => {
  const twoChats = {
    conversation_list: () => [
      { id: 7, title: "Fox", updated_at: "", last_message: null },
      { id: 9, title: "Other", updated_at: "", last_message: null },
    ],
  };

  it("a 400 on more than 3 images says to use fewer, in the panel, and keeps the edit", async () => {
    nextPick = ["a.png", "b.png", "c.png"];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await act(async () => {
      fireEvent.click(addImagesButton() as HTMLButtonElement);
    });
    await typeAndApply("mix them");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect((invokedWith("edit_images")[0]?.sourcePaths as string[]).length).toBe(4);
    await act(async () => emit("images://error", { conversation_id: 7, kind: "invalid_request" }));
    const text =
      "The image service accepts up to 3 images right now (the marks count as one). Remove some and try again.";
    expect(within(panel()).getByRole("alert").textContent).toContain(text);
    // Shown once: not repeated as the chat's generic message.
    expect(screen.getAllByText(text)).toHaveLength(1);
    expect(screen.queryByText("The image could not be edited. Try another instruction or image.")).toBeNull();
    // Everything stays for the retry with fewer images.
    expect(trayNames()).toHaveLength(4);
    expect(instructionBox().value).toBe("mix them");
    fireEvent.click(within(tray()).getByRole("button", { name: "Remove c.png from the edit" }));
    fireEvent.click(within(tray()).getByRole("button", { name: "Remove b.png from the edit" }));
    await act(async () => {
      fireEvent.click(applyButton());
    });
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(2));
    expect(invokedWith("edit_images")[1]?.sourcePaths).toEqual(["/data/images/r.png", stagedPath("a.png")]);
  });

  it("a 400 on 3 images or fewer keeps the usual message, in the panel", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("snow");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await act(async () => emit("images://error", { conversation_id: 7, kind: "invalid_request" }));
    expect(within(panel()).getByRole("alert").textContent).toBe(
      "The image could not be edited. Try another instruction or image.",
    );
    expect(screen.getAllByText("The image could not be edited. Try another instruction or image.")).toHaveLength(1);
  });

  it("switching chat while the edit is still starting never starts it, and the next chat can edit", async () => {
    let stageMarked: (value: { path: string; name: string }) => void = () => {};
    resetTauri(
      handlers({
        ...twoChats,
        image_edit_stage_annotation: () =>
          new Promise<{ path: string; name: string }>((resolve) => (stageMarked = resolve)),
      }),
    );
    const getContext = vi
      .spyOn(HTMLCanvasElement.prototype, "getContext")
      .mockImplementation((() => ({
        save: () => undefined,
        restore: () => undefined,
        clearRect: () => undefined,
        beginPath: () => undefined,
        moveTo: () => undefined,
        lineTo: () => undefined,
        stroke: () => undefined,
        strokeRect: () => undefined,
      })) as unknown as HTMLCanvasElement["getContext"]);
    try {
      renderApp();
      await editFromChat();
      const img = canvasImage();
      Object.defineProperty(img, "naturalWidth", { configurable: true, value: 1000 });
      Object.defineProperty(img, "naturalHeight", { configurable: true, value: 500 });
      fireEvent.load(img);
      const overlay = await screen.findByTestId("edit-overlay");
      overlay.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100 }) as DOMRect;
      fireEvent.click(within(panel()).getByRole("button", { name: "Brush" }));
      fireEvent.pointerDown(overlay, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
      fireEvent.pointerUp(overlay, { pointerId: 1 });
      await typeAndApply("make it red");
      await waitFor(() => expect(invokedWith("image_edit_stage_annotation")).toHaveLength(1));
      // The user leaves for chat B while the marked copy is being stored.
      fireEvent.click(screen.getByRole("button", { name: "Other" }));
      await waitFor(() => expect(queryPanel()).toBeNull());
      await act(async () => stageMarked({ path: "/data/images/annotations/m1.png", name: "annotation.png" }));
      // A's edit never starts...
      expect(invokedWith("edit_images")).toHaveLength(0);
      // ...and B edits right away.
      await editFromChat();
      await typeAndApply("snow");
      await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
      expect(invokedWith("edit_images")[0]).toMatchObject({ conversationId: 9, instruction: "snow" });
    } finally {
      getContext.mockRestore();
    }
  });

  it("switching chat while an edit runs: the result lands in A, B stays clean and can edit at the same time", async () => {
    resetTauri(handlers(twoChats));
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    fireEvent.click(screen.getByRole("button", { name: "Other" }));
    await waitFor(() => expect(queryPanel()).toBeNull());
    // B shows no running edit and its composer works.
    expect(screen.queryByText("Editing the image. It usually takes about a minute")).toBeNull();
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).disabled).toBe(false);
    // A second edit, in B, while A's runs.
    await editFromChat();
    await typeAndApply("add a hat");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(2));
    expect(invokedWith("edit_images")[1]).toMatchObject({ conversationId: 9 });
    // A finishes: B's edit mode is untouched (same base, still running).
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/a-result.png" }));
    expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/r.png");
    expect(within(panel()).getByText("Editing…")).toBeTruthy();
    expect(instructionBox().value).toBe("add a hat");
    // B finishes: its own result becomes its base.
    await act(async () => emit("images://done", { conversation_id: 9, media_path: "/data/images/b-result.png" }));
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/b-result.png"));
  });

  it("Stop during an edit unlocks the panel; Esc and the X work again", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect((screen.getByRole("button", { name: "Stop editing" }) as HTMLButtonElement).disabled).toBe(true);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    });
    expect(invokedWith("image_cancel")).toEqual([{ conversationId: 7 }]);
    await act(async () => emit("images://stopped", { conversation_id: 7 }));
    expect(within(panel()).queryByText("Editing…")).toBeNull();
    expect(instructionBox().disabled).toBe(false);
    expect((screen.getByRole("button", { name: "Stop editing" }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).toBeNull();
  });

  it("a chat whose edit runs cannot be deleted until it ends", async () => {
    resetTauri(handlers({ conversation_delete: () => undefined }));
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    fireEvent.click(await screen.findByRole("button", { name: 'Options for "Fox"' }));
    const del = screen.getByRole("menuitem", { name: 'Delete chat "Fox"' });
    expect(del.getAttribute("aria-disabled")).toBe("true");
    expect(del.getAttribute("title")).toBe("Wait for the image to finish before deleting this chat");
    fireEvent.click(del);
    fireEvent.click(del);
    expect(invokedWith("conversation_delete")).toEqual([]);
    // Once it ends, the usual two-step delete works.
    rows = [...rows, row(3, "assistant", "make it snowy", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    // (The menu is still open: the locked item did nothing.)
    await waitFor(() =>
      expect(screen.getByRole("menuitem", { name: 'Delete chat "Fox"' }).getAttribute("aria-disabled")).toBeNull(),
    );
  });

  it("files dropped while an edit runs join the next one", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await act(async () =>
      emit("image_edit://dropped", { staged: [{ path: stagedPath("late.png"), name: "late.png" }], rejected: [] }),
    );
    expect(trayNames()).toEqual(["Base image: a red fox", "Use late.png as the base"]);
    // The running edit sent only what was there at Apply.
    expect(invokedWith("edit_images")[0]?.sourcePaths).toEqual(["/data/images/r.png"]);
  });
});

describe("the composer's attachments in edit mode (review round)", () => {
  const attachHandlers = {
    attachments_pick: () => ({
      staged: [
        { id: "i1", kind: "image", name: "beach.jpg", size: 1000, preview_path: "/data/images/attachments/i1.jpg" },
        { id: "d1", kind: "text", name: "notes.txt", size: 10, preview_path: null },
      ],
      rejected: [],
    }),
    attachment_read: () => new Uint8Array([104, 105]),
    attachments_stage_bytes: () => ({
      id: "p1",
      kind: "image",
      name: "Pasted image.png",
      size: 500,
      preview_path: "/data/images/attachments/p1.jpg",
    }),
    attachment_discard: () => undefined,
  };

  it("image chips in the tray join the edit as references; documents stay with a note", async () => {
    resetTauri(handlers(attachHandlers));
    renderApp();
    await screen.findByText("a red fox");
    openAddMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Upload image or file" }));
    });
    await screen.findByText("beach.jpg");
    await editFromChat();
    await waitFor(() =>
      expect(trayNames()).toEqual(["Base image: a red fox", "Use beach.jpg as the base"]),
    );
    expect(screen.getByText("1 reference")).toBeTruthy();
    // The image left the attachment tray without its file being deleted.
    expect(invokedWith("attachment_discard")).toEqual([]);
    expect(screen.getByText("notes.txt")).toBeTruthy();
    expect(
      screen.getByText("These files are not part of the edit. They stay attached for your next message."),
    ).toBeTruthy();
    await typeAndApply("put the fox on the beach");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    expect(invokedWith("edit_images")[0]?.sourcePaths).toEqual([
      "/data/images/r.png",
      "/data/images/attachments/i1.jpg",
    ]);
  });

  it("an image pasted while editing joins the edit, not the next message", async () => {
    resetTauri(handlers(attachHandlers));
    renderApp();
    await editFromChat();
    const file = new File([new Uint8Array([1, 2, 3])], "clip.png", { type: "image/png" });
    await act(async () => {
      fireEvent.paste(instructionBox(), {
        clipboardData: { files: [file], getData: () => "" },
      });
    });
    await waitFor(() =>
      expect(trayNames()).toEqual(["Base image: a red fox", "Use Pasted image.png as the base"]),
    );
    expect(screen.queryByText("These files are not part of the edit. They stay attached for your next message.")).toBeNull();
  });
});

describe("Esc and Cmd+Z never throw work away by surprise (review round)", () => {
  let getContext: { mockRestore: () => void };
  beforeEach(() => {
    getContext = vi
      .spyOn(HTMLCanvasElement.prototype, "getContext")
      .mockImplementation((() => ({
        save: () => undefined,
        restore: () => undefined,
        clearRect: () => undefined,
        beginPath: () => undefined,
        moveTo: () => undefined,
        lineTo: () => undefined,
        stroke: () => undefined,
        strokeRect: () => undefined,
      })) as unknown as HTMLCanvasElement["getContext"]);
  });
  afterEach(() => getContext.mockRestore());

  const undoButton = () =>
    within(panel()).getByRole("button", { name: "Undo the last mark (Cmd or Ctrl + Z)" }) as HTMLButtonElement;

  async function markOnce(): Promise<void> {
    const img = canvasImage();
    Object.defineProperty(img, "naturalWidth", { configurable: true, value: 1000 });
    Object.defineProperty(img, "naturalHeight", { configurable: true, value: 500 });
    fireEvent.load(img);
    const overlay = await screen.findByTestId("edit-overlay");
    overlay.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 100 }) as DOMRect;
    fireEvent.click(within(panel()).getByRole("button", { name: "Brush" }));
    fireEvent.pointerDown(overlay, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    fireEvent.pointerUp(overlay, { pointerId: 1 });
  }

  it("Esc with marks clears the marks first; the next Esc leaves", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await markOnce();
    expect(undoButton().disabled).toBe(false);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).not.toBeNull();
    expect(within(panel()).queryByRole("button", { name: "Clear marks" })).toBeNull();
    // A stray Esc is undoable: Cmd+Z brings the marks back.
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    expect(within(panel()).getByRole("button", { name: "Clear marks" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).toBeNull();
  });

  it("Esc with references asks for a second Esc", async () => {
    nextPick = ["a.png"];
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await act(async () => {
      fireEvent.click(addImagesButton() as HTMLButtonElement);
    });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).not.toBeNull();
    expect(
      within(panel()).getByText(
        "Press Esc again to stop editing. Marks and references will be cleared; images you had attached go back to your message if you did not use them.",
      ),
    ).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(queryPanel()).toBeNull();
  });

  it("Cmd+Z does not reach the marks under an open lightbox; Esc closes the lightbox only", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await markOnce();
    const menu = await openMenu("a red fox");
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Expand" }));
    expect(screen.getByRole("dialog", { name: "Image: a red fox" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "z", metaKey: true });
    expect(undoButton().disabled).toBe(false);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(undoButton().disabled).toBe(false);
    // Focus is back on the image, not lost.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Image options: a red fox" }));
  });
});

describe("review round 2", () => {
  const twoChats = {
    conversation_list: () => [
      { id: 7, title: "Fox", updated_at: "", last_message: null },
      { id: 9, title: "Other", updated_at: "", last_message: null },
    ],
  };

  it("an edit left running, then reopened, still reports its error (in the chat)", async () => {
    resetTauri(handlers(twoChats));
    renderApp();
    await editFromChat();
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    // Leave A, come back while it runs, open the edit mode again.
    fireEvent.click(screen.getByRole("button", { name: "Other" }));
    await waitFor(() => expect(queryPanel()).toBeNull());
    // (A still runs: its row reads "Fox Replying".)
    fireEvent.click(screen.getByRole("button", { name: /^Fox/ }));
    await editFromChat();
    await act(async () => emit("images://error", { conversation_id: 7, kind: "server" }));
    // Not the edit mode's job: the chat says it, once.
    expect(screen.getAllByText("The image editor had a problem. Try again.")).toHaveLength(1);
    expect(within(panel()).queryByRole("alert")).toBeNull();
  });

  it("an image being created while the edit mode opens reports its own error in the chat", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    chooseFromAddMenu("Create an image");
    fireEvent.change(screen.getByRole("textbox", { name: "Image description" }), { target: { value: "a cat" } });
    await act(async () => {
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Image description" }), { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("image_generate")).toHaveLength(1));
    await editFromChat();
    await act(async () => emit("images://error", { conversation_id: 7, kind: "rate_limited" }));
    expect(screen.getByText("You reached this month's image limit. It renews next month.")).toBeTruthy();
    expect(within(panel()).queryByRole("alert")).toBeNull();
  });

  it("the panel's error sits above the canvas, so it shows even when the panel scrolls", async () => {
    resetTauri(
      handlers({
        edit_images: () => {
          throw "image_too_large";
        },
      }),
    );
    renderApp();
    await editFromChat();
    await typeAndApply("snow");
    const alert = await within(panel()).findByRole("alert");
    const toolbar = within(panel()).getByRole("toolbar", { name: "Editing tools" });
    expect(alert.compareDocumentPosition(toolbar) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("the delete lock's reason is announced, not only shown on hover", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("snow");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    fireEvent.click(await screen.findByRole("button", { name: 'Options for "Fox"' }));
    const del = screen.getByRole("menuitem", { name: 'Delete chat "Fox"' });
    const reason = document.getElementById(del.getAttribute("aria-describedby") ?? "");
    expect(reason?.textContent).toBe("Wait for the image to finish before deleting this chat");
  });
});

describe("images lent by the composer's tray (review round 2)", () => {
  const attachHandlers = {
    attachments_pick: () => ({
      staged: [
        { id: "i1", kind: "image", name: "beach.jpg", size: 1000, preview_path: "/data/images/attachments/i1.jpg" },
      ],
      rejected: [],
    }),
    attachment_discard: () => undefined,
  };

  async function attachBeach(): Promise<void> {
    await screen.findByText("a red fox");
    openAddMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Upload image or file" }));
    });
    await screen.findByText("beach.jpg");
  }

  it("go back to the tray when the edit mode closes with the X", async () => {
    resetTauri(handlers(attachHandlers));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    expect(screen.queryByText("beach.jpg", { selector: ".attach-name" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(queryPanel()).toBeNull();
    expect(await screen.findByText("beach.jpg", { selector: ".attach-name" })).toBeTruthy();
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("go back to their chat's tray when the user switches chat", async () => {
    resetTauri(
      handlers({
        ...attachHandlers,
        conversation_list: () => [
          { id: 7, title: "Fox", updated_at: "", last_message: null },
          { id: 9, title: "Other", updated_at: "", last_message: null },
        ],
      }),
    );
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Other" }));
    await waitFor(() => expect(queryPanel()).toBeNull());
    expect(screen.queryByText("beach.jpg", { selector: ".attach-name" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Fox" }));
    expect(await screen.findByText("beach.jpg", { selector: ".attach-name" })).toBeTruthy();
  });

  it("keeps a draft's image when returning from another chat's image editor", async () => {
    resetTauri(handlers(attachHandlers));
    renderApp();
    await screen.findByText("a red fox");
    fireEvent.click(screen.getByRole("button", { name: "New chat" }));
    chooseFromAddMenu("Upload image or file");
    await screen.findByText("beach.jpg");
    fireEvent.click(screen.getByRole("button", { name: "Fox" }));
    await editFromChat();

    fireEvent.click(screen.getByRole("button", { name: /Draft.*beach.jpg/ }));
    expect(queryPanel()).toBeNull();
    expect(screen.queryByText("beach.jpg", { selector: ".attach-name" })).toBeTruthy();
  });

  it("an edit whose conversation is gone moves its images to the unsent draft", async () => {
    resetTauri(
      handlers({
        ...attachHandlers,
        edit_images: () => {
          throw "conversation_gone";
        },
      }),
    );
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    await typeAndApply("make it snowy");
    // The edit mode ends with no error of its own: the conversation is gone
    // and what the user had goes to the unsent draft the deletion opens.
    expect(
      await screen.findByText(
        "This conversation was deleted on another device. Your unsent text is in a new chat.",
      ),
    ).toBeTruthy();
    expect(queryPanel()).toBeNull();
    expect(
      (screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value,
    ).toBe("make it snowy");
    // The lent image went back to the draft, never discarded.
    expect(await screen.findByText("beach.jpg", { selector: ".attach-name" })).toBeTruthy();
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("no tray note or chip flickers while the base is still loading", async () => {
    let ready: (value: { path: string; name: string }) => void = () => {};
    resetTauri(
      handlers({
        ...attachHandlers,
        image_edit_stage: () => new Promise<{ path: string; name: string }>((resolve) => (ready = resolve)),
      }),
    );
    renderApp();
    await attachBeach();
    const menu = await openMenu("a red fox");
    await act(async () => {
      fireEvent.click(within(menu).getByRole("menuitem", { name: "Edit" }));
    });
    expect(within(panel()).getByText("Preparing the image…")).toBeTruthy();
    expect(screen.queryByText("These files are not part of the edit. They stay attached for your next message.")).toBeNull();
    expect(screen.queryByText("beach.jpg", { selector: ".attach-name" })).toBeNull();
    await act(async () => ready({ path: "/data/images/r.png", name: "r.png" }));
    await waitFor(() => expect(trayNames()).toEqual(["Base image: a red fox", "Use beach.jpg as the base"]));
  });
});

describe("which attached images go back to the message (review round 3)", () => {
  const handlersWithAttach = {
    attachments_pick: () => ({
      staged: [
        { id: "i1", kind: "image", name: "beach.jpg", size: 1000, preview_path: "/data/images/attachments/i1.jpg" },
      ],
      rejected: [],
    }),
    attachments_stage_bytes: () => ({
      id: "p1",
      kind: "image",
      name: "Pasted image.png",
      size: 500,
      preview_path: "/data/images/attachments/p1.jpg",
    }),
    attachment_discard: () => undefined,
  };
  const chip = (name: string) => screen.queryByText(name, { selector: ".attach-name" });

  async function attachBeach(): Promise<void> {
    await screen.findByText("a red fox");
    openAddMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Upload image or file" }));
    });
    await screen.findByText("beach.jpg");
  }

  async function finishEdit(id: number, path: string): Promise<void> {
    rows = [...rows, row(id, "assistant", "done", { media_path: path, parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: path }));
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe(`asset://localhost/${path}`));
  }

  it("an image pasted during the edit, then used, never comes back to the message", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await editFromChat();
    const file = new File([new Uint8Array([1, 2, 3])], "clip.png", { type: "image/png" });
    await act(async () => {
      fireEvent.paste(instructionBox(), { clipboardData: { files: [file], getData: () => "" } });
    });
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    await typeAndApply("use the clip");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await finishEdit(3, "/data/images/e1.png");
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(queryPanel()).toBeNull();
    expect(chip("Pasted image.png")).toBeNull();
  });

  it("an image pasted during the edit and never used does not come back either (its file is discarded)", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await editFromChat();
    const file = new File([new Uint8Array([1, 2, 3])], "clip.png", { type: "image/png" });
    await act(async () => {
      fireEvent.paste(instructionBox(), { clipboardData: { files: [file], getData: () => "" } });
    });
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(chip("Pasted image.png")).toBeNull();
    expect(invokedWith("attachment_discard")).toEqual([{ id: "p1" }]);
  });

  it("a chip attached before the edit comes back when no edit ran", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(await screen.findByText("beach.jpg", { selector: ".attach-name" })).toBeTruthy();
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("a chip attached before the edit does not come back once an edit used it", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    await typeAndApply("put the fox on the beach");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await finishEdit(3, "/data/images/e1.png");
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(queryPanel()).toBeNull();
    expect(chip("beach.jpg")).toBeNull();
    // Its file is kept (an edit used it); the 24 h sweep removes it.
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("an attached image removed from the edit with its X is dropped, not returned", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    fireEvent.click(within(tray()).getByRole("button", { name: "Remove beach.jpg from the edit" }));
    expect(invokedWith("attachment_discard")).toEqual([{ id: "i1" }]);
    // It does not come back into the edit, nor to the message on close.
    expect(trayNames()).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(chip("beach.jpg")).toBeNull();
  });
});

describe("final polish (review round 4)", () => {
  const pane = () => screen.queryByRole("complementary", { name: "Preview" });

  it("an edit result does not pop the preview pane open while the edit mode shows it", async () => {
    resetTauri(handlers());
    renderApp();
    await editFromChat();
    await typeAndApply("snow");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    rows = [...rows, row(3, "assistant", "snow", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await waitFor(() => expect(canvasImage().getAttribute("src")).toBe("asset://localhost//data/images/e.png"));
    await screen.findByText("Edited");
    expect(pane()).toBeNull();
  });

  it("an already open preview pane switches to the edit result", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    // The finished reply opens r.png in the pane.
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    await screen.findByRole("complementary", { name: "Preview" });
    await editFromChat();
    await typeAndApply("snow");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    rows = [...rows, row(3, "assistant", "snow", { media_path: "/data/images/e.png", parent_message_id: 2 })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/e.png" }));
    await waitFor(() =>
      expect(
        within(pane() as HTMLElement)
          .getAllByRole("img")
          .some((img) => img.getAttribute("src") === "asset://localhost//data/images/e.png"),
      ).toBe(true),
    );
  });

  it("without the edit mode, a finished image still opens the pane as before", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("a red fox");
    rows = [...rows, row(3, "assistant", "a cat", { media_path: "/data/images/c.png" })];
    await act(async () => emit("images://done", { conversation_id: 7, media_path: "/data/images/c.png" }));
    expect(await screen.findByRole("complementary", { name: "Preview" })).toBeTruthy();
  });

  it("a failed edit does not count as using the attached images: they still go back", async () => {
    resetTauri(
      handlers({
        attachments_pick: () => ({
          staged: [
            { id: "i1", kind: "image", name: "beach.jpg", size: 1000, preview_path: "/data/images/attachments/i1.jpg" },
          ],
          rejected: [],
        }),
        attachment_discard: () => undefined,
      }),
    );
    renderApp();
    await screen.findByText("a red fox");
    openAddMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Upload image or file" }));
    });
    await screen.findByText("beach.jpg");
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    await typeAndApply("put the fox on the beach");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    await act(async () => emit("images://error", { conversation_id: 7, kind: "server" }));
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));
    expect(await screen.findByText("beach.jpg", { selector: ".attach-name" })).toBeTruthy();
  });
});

describe("a deletion from another device while the image edit is open (review round 6)", () => {
  const MOVED =
    "This conversation was deleted on another device. Your unsent text is in a new chat.";
  const handlersWithAttach = {
    attachments_pick: () => ({
      staged: [
        { id: "i1", kind: "image", name: "beach.jpg", size: 1000, preview_path: "/data/images/attachments/i1.jpg" },
      ],
      rejected: [],
    }),
    attachment_discard: () => undefined,
  };

  async function attachBeach(): Promise<void> {
    await screen.findByText("a red fox");
    openAddMenu();
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Upload image or file" }));
    });
    await screen.findByText("beach.jpg");
  }

  /// The core's one event per sync: the local ids the account no longer has.
  async function deleted(entries: Array<{ id: number; title: string }>): Promise<void> {
    await act(async () => {
      emit("memory://deleted", {
        profile_id: "nan",
        conversations: entries.map((entry) => ({ conversation_id: entry.id, title: entry.title })),
      });
    });
  }

  const chip = (name: string) => screen.queryAllByText(name, { selector: ".attach-name" });
  const composer = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;

  it("moves the borrowed image to the unsent draft, with the composer's text", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    fireEvent.change(instructionBox(), { target: { value: "keep this" } });

    await deleted([{ id: 7, title: "Fox" }]);

    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(queryPanel()).toBeNull();
    expect(composer().value).toBe("keep this");
    // Exactly once: neither dropped nor put back a second time.
    expect(chip("beach.jpg")).toHaveLength(1);
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("moves the borrowed image alone and says the file moved", async () => {
    resetTauri(handlers(handlersWithAttach));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));

    await deleted([{ id: 7, title: "Fox" }]);

    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(queryPanel()).toBeNull();
    expect(chip("beach.jpg")).toHaveLength(1);
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("waits for a running edit and then moves the borrowed image once", async () => {
    // The account no longer lists it once the deletion is reported.
    let chats = [{ id: 7, title: "Fox", updated_at: "", last_message: null }];
    resetTauri(handlers({ ...handlersWithAttach, conversation_list: () => chats }));
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));

    // The edit still writes into it: the deletion waits for the end.
    chats = [];
    await deleted([{ id: 7, title: "Fox" }]);
    expect(panel()).toBeTruthy();

    rows = [...rows, row(3, "assistant", "done", { media_path: "/data/images/e1.png", parent_message_id: 2 })];
    await act(async () => {
      emit("images://done", { conversation_id: 7, media_path: "/data/images/e1.png" });
    });

    expect(await screen.findByText(MOVED)).toBeTruthy();
    expect(queryPanel()).toBeNull();
    expect(chip("beach.jpg")).toHaveLength(1);
    expect(invokedWith("attachment_discard")).toEqual([]);
  });

  it("never moves an image that belonged to an earlier edit of another chat", async () => {
    resetTauri(
      handlers({
        ...handlersWithAttach,
        conversation_list: () => [
          { id: 7, title: "Fox", updated_at: "", last_message: null },
          { id: 8, title: "Owl", updated_at: "", last_message: null },
        ],
      }),
    );
    renderApp();
    await attachBeach();
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(2));
    // The attached image becomes the base and the finished edit replaces it.
    fireEvent.click(within(tray()).getByRole("button", { name: "Use beach.jpg as the base" }));
    await typeAndApply("make it snowy");
    await waitFor(() => expect(invokedWith("edit_images")).toHaveLength(1));
    rows = [...rows, row(3, "assistant", "done", { media_path: "/data/images/e1.png", parent_message_id: 2 })];
    await act(async () => {
      emit("images://done", { conversation_id: 7, media_path: "/data/images/e1.png" });
    });
    await waitFor(() => expect(trayNames().join()).not.toContain("beach.jpg"));
    fireEvent.click(screen.getByRole("button", { name: "Stop editing" }));

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Owl" }));
    });
    await editFromChat();
    await waitFor(() => expect(trayNames()).toHaveLength(1));

    await deleted([{ id: 8, title: "Owl" }]);

    // Nothing was unsent there: no file appears and the notice claims none.
    expect(await screen.findByText("This conversation was deleted on another device.")).toBeTruthy();
    expect(queryPanel()).toBeNull();
    expect(chip("beach.jpg")).toHaveLength(0);
  });
});
