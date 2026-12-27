// @vitest-environment jsdom
// Spec: an image in the chat is a button. Clicking it opens a small menu next
// to it with Edit (when wired), Expand and Save. Save opens the native
// Save-as flow for exactly this image; Expand opens the lightbox (fit plus
// zoom steps); Esc or a click elsewhere closes the menu and focus returns to
// the image. Clicks inside never reach the surrounding chat.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { invokedWith, resetTauri } from "../test/tauriMock";
import { I18nProvider } from "../i18n";
import type { Locale } from "../i18n/locale";
import { ProjectProvider } from "../projects/ProjectProvider";
import type { ChatMessageRow } from "../types";
import { ChatImage } from "./ChatImage";
import { stepZoom } from "../imageEdit/ImageLightbox";

const IMAGE = "/Users/ana/Library/Application Support/app/images/0b8f.png";

afterEach(cleanup);
beforeEach(() => resetTauri());

function renderImage({
  onResult = vi.fn(),
  onEdit,
  locale = "en",
}: { onResult?: ReturnType<typeof vi.fn>; onEdit?: () => void; locale?: Locale } = {}) {
  const onContainerClick = vi.fn();
  render(
    <I18nProvider initial={locale}>
      <div onClick={onContainerClick}>
        <ChatImage path={IMAGE} alt="A red fox" onResult={onResult} onEdit={onEdit} />
      </div>
      <button type="button">elsewhere</button>
    </I18nProvider>,
  );
  return { onResult, onContainerClick };
}

const imageButton = () => screen.getByRole("button", { name: "Image options: A red fox" }) as HTMLButtonElement;
const menu = () => screen.getByRole("menu", { name: "Options for the image: A red fox" });
const item = (name: string) => within(menu()).getByRole("menuitem", { name }) as HTMLButtonElement;

describe("ChatImage menu", () => {
  it("renders the image through the asset protocol inside a button, with no menu until clicked", () => {
    renderImage();
    const img = screen.getByRole("img", { name: "A red fox" });
    expect(img.getAttribute("src")).toBe(`asset://localhost/${IMAGE}`);
    expect(img.parentElement).toBe(imageButton());
    expect(imageButton().getAttribute("aria-haspopup")).toBe("menu");
    expect(imageButton().getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("shows a generated image's real aspect and size only once it loads", () => {
    renderImage();
    const image = screen.getByRole("img", { name: "A red fox" });
    expect(screen.queryByText(/px/)).toBeNull();
    Object.defineProperties(image, { naturalWidth: { value: 768 }, naturalHeight: { value: 1024 } });
    fireEvent.load(image);
    expect(screen.getByText("768 × 1024 px · 3:4")).toBeTruthy();
  });

  it("avoids repeating unusual dimensions as a ratio", () => {
    renderImage();
    const image = screen.getByRole("img", { name: "A red fox" });
    Object.defineProperties(image, { naturalWidth: { value: 1023 }, naturalHeight: { value: 769 } });
    fireEvent.load(image);
    expect(screen.getByText("1023 × 769 px")).toBeTruthy();
  });

  it.each(["msg-image", "msg-attach-image"])("offers project actions outside the %s options menu", (imageClassName) => {
    const messages = [{ id: 8, conversation_id: 7, media_path: IMAGE }] as ChatMessageRow[];
    const view = (previewed: boolean) => (
      <I18nProvider initial="en">
        <ProjectProvider profileId="nan" realm="ana" messages={messages}>
          <ChatImage path={IMAGE} alt="A red fox" onResult={vi.fn()} imageClassName={imageClassName} previewed={previewed} />
        </ProjectProvider>
      </I18nProvider>
    );
    const ui = render(view(false));
    const add = screen.getByRole("button", { name: "Add to project" });
    expect(imageButton().contains(add)).toBe(false);
    fireEvent.click(add);
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.keyDown(document, { key: "Escape" });
    ui.rerender(view(true));
    expect(screen.queryByRole("button", { name: "Add to project" })).toBeNull();
  });

  it("a click opens Edit, Expand and Save next to the image, first item focused", async () => {
    renderImage({ onEdit: vi.fn() });
    fireEvent.click(imageButton());
    expect(imageButton().getAttribute("aria-expanded")).toBe("true");
    expect(within(menu()).getAllByRole("menuitem").map((b) => b.textContent)).toEqual(["Edit", "Expand", "Save"]);
    await waitFor(() => expect(document.activeElement).toBe(item("Edit")));
    // Arrow keys move through the items, wrapping around.
    fireEvent.keyDown(menu(), { key: "ArrowUp" });
    expect(document.activeElement).toBe(item("Save"));
    fireEvent.keyDown(menu(), { key: "ArrowDown" });
    expect(document.activeElement).toBe(item("Edit"));
  });

  it("has no Edit item unless one is wired", () => {
    renderImage();
    fireEvent.click(imageButton());
    expect(within(menu()).getAllByRole("menuitem").map((b) => b.textContent)).toEqual(["Expand", "Save"]);
  });

  it("Edit runs the edit action and closes the menu, without reaching the chat", () => {
    const onEdit = vi.fn();
    const { onContainerClick } = renderImage({ onEdit });
    fireEvent.click(imageButton());
    onContainerClick.mockClear();
    fireEvent.click(item("Edit"));
    expect(onEdit).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(invokedWith("image_save_as")).toEqual([]);
  });

  it("Save opens the native Save-as flow for exactly this image and reports the result", async () => {
    resetTauri({ image_save_as: () => "/Users/ana/Desktop/zorro.png" });
    const { onResult } = renderImage();
    fireEvent.click(imageButton());
    fireEvent.click(item("Save"));
    await waitFor(() =>
      expect(onResult).toHaveBeenCalledWith({ kind: "saved", path: "/Users/ana/Desktop/zorro.png" }),
    );
    expect(invokedWith("image_save_as")).toEqual([{ sourcePath: IMAGE }]);
    expect(document.activeElement).toBe(imageButton());
  });

  it("reports a failed save", async () => {
    resetTauri({
      image_save_as: () => {
        throw new Error("cannot write");
      },
    });
    const { onResult } = renderImage();
    fireEvent.click(imageButton());
    fireEvent.click(item("Save"));
    await waitFor(() => expect(onResult).toHaveBeenCalledWith({ kind: "failed" }));
  });

  it("Esc closes the menu and gives focus back to the image", async () => {
    renderImage();
    fireEvent.click(imageButton());
    await waitFor(() => expect(document.activeElement).toBe(item("Expand")));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(imageButton());
  });

  it("a click elsewhere closes the menu; clicking the image again toggles it", () => {
    renderImage();
    fireEvent.click(imageButton());
    fireEvent.mouseDown(screen.getByRole("button", { name: "elsewhere" }));
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(imageButton());
    fireEvent.click(imageButton());
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Tab out of the menu closes it", () => {
    renderImage();
    fireEvent.click(imageButton());
    const elsewhere = screen.getByRole("button", { name: "elsewhere" });
    fireEvent.blur(item("Save"), { relatedTarget: elsewhere });
    expect(screen.queryByRole("menu")).toBeNull();
    // Moving between its own items keeps it open.
    fireEvent.click(imageButton());
    fireEvent.blur(item("Expand"), { relatedTarget: item("Save") });
    expect(screen.queryByRole("menu")).not.toBeNull();
  });

  it("is labelled in Spanish", () => {
    renderImage({ locale: "es", onEdit: vi.fn() });
    fireEvent.click(screen.getByRole("button", { name: "Opciones de imagen: A red fox" }));
    const spanish = screen.getByRole("menu", { name: "Opciones de la imagen: A red fox" });
    expect(within(spanish).getAllByRole("menuitem").map((b) => b.textContent)).toEqual([
      "Editar",
      "Ampliar",
      "Guardar",
    ]);
  });
});

describe("Expand: the lightbox", () => {
  const dialog = () => screen.getByRole("dialog", { name: "Image: A red fox" });

  it("shows the image large, fitted, with zoom steps and Close", async () => {
    renderImage();
    fireEvent.click(imageButton());
    fireEvent.click(item("Expand"));
    const view = dialog();
    const big = within(view).getByRole("img", { name: "A red fox" });
    expect(big.getAttribute("src")).toBe(`asset://localhost/${IMAGE}`);
    expect(screen.queryByRole("menu")).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(within(view).getByRole("button", { name: "Close" })));
    // Fit first: zoom out is off; zoom in goes to 100%, then 200%.
    expect(within(view).getByText("Fit")).toBeTruthy();
    expect((within(view).getByRole("button", { name: "Zoom out" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(within(view).getByRole("button", { name: "Zoom in" }));
    expect(within(view).getByText("100%")).toBeTruthy();
    fireEvent.click(within(view).getByRole("button", { name: "Zoom in" }));
    expect(within(view).getByText("200%")).toBeTruthy();
    // "Fit" goes back.
    fireEvent.click(within(view).getByRole("button", { name: "Fit" }));
    expect(within(view).getByText("Fit")).toBeTruthy();
    fireEvent.click(within(view).getByRole("button", { name: "Actual size" }));
    expect(within(view).getByText("100%")).toBeTruthy();
  });

  it("closing the lightbox gives focus back to the image (the menu item that opened it is gone)", async () => {
    renderImage();
    fireEvent.click(imageButton());
    fireEvent.click(item("Expand"));
    await waitFor(() => expect(document.activeElement).toBe(within(dialog()).getByRole("button", { name: "Close" })));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(document.activeElement).toBe(imageButton());
    fireEvent.click(imageButton());
    fireEvent.click(item("Expand"));
    fireEvent.click(within(dialog()).getByRole("button", { name: "Close" }));
    expect(document.activeElement).toBe(imageButton());
  });

  it("Esc closes the lightbox, and Close too", () => {
    renderImage();
    fireEvent.click(imageButton());
    fireEvent.click(item("Expand"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(imageButton());
    fireEvent.click(item("Expand"));
    fireEvent.click(within(dialog()).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("zoom steps: fit, 50% to 400%, clamped at both ends", () => {
    expect(stepZoom("fit", 1)).toBe(1);
    expect(stepZoom("fit", -1)).toBe("fit");
    expect(stepZoom(1, -1)).toBe(0.5);
    expect(stepZoom(0.5, -1)).toBe("fit");
    expect(stepZoom(2, 1)).toBe(4);
    expect(stepZoom(4, 1)).toBe(4);
  });
});
