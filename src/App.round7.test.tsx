// @vitest-environment jsdom
// The composer's image mode: "Create an image" in the + menu turns it on,
// the placeholder asks for the image to create and a chip turns it off.
// Also: images in the chat carry Save in their menu.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import App from "./App";
import { I18nProvider } from "./i18n";
import type { Locale } from "./i18n/locale";
import { IconImage } from "./icons";
import type { ChatMessageRow } from "./types";

const SIGNED_IN = {
  profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
  active_profile: "nan",
};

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

function handlers(extra: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {}) {
  return {
    profiles_load: () => SIGNED_IN,
    conversation_list: () => [{ id: 7, title: "Report", updated_at: "", last_message: null }],
    messages_list: () => rows,
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    chat_send: () => undefined,
    image_generate: () => undefined,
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

/// The inner markup of an icon, to compare which glyph a button shows.
function glyph(node: Element | null): string {
  return node?.querySelector("svg")?.innerHTML ?? "";
}
function iconGlyph(el: ReactElement): string {
  const host = document.createElement("div");
  host.innerHTML = renderToStaticMarkup(el);
  return glyph(host);
}

beforeEach(() => {
  window.localStorage.clear();
  rows = [row(1, "user", "hola")];
});
afterEach(cleanup);

describe("composer image mode from the + menu", () => {
  it("'Create an image' in the + menu uses the picture icon and turns the mode on", async () => {
    resetTauri(handlers());
    renderApp();
    await screen.findByText("hola");
    const box = screen.getByRole("textbox", { name: "Message" });
    expect(box.getAttribute("placeholder")).toBe("Ask Helmcode");
    fireEvent.click(screen.getByRole("button", { name: "Add files and more" }));
    const item = screen.getByRole("menuitemcheckbox", { name: "Create an image" });
    expect(glyph(item)).toBe(iconGlyph(<IconImage />));
    expect(item.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(item);

    const imageBox = screen.getByRole("textbox", { name: "Image description" });
    expect(imageBox.getAttribute("placeholder")).toBe("Describe the image to create…");
    expect(imageBox.closest(".composer-box")?.classList.contains("image-mode")).toBe(true);
    // A chip next to the + shows the mode and turns it off.
    const chip = screen.getByRole("button", { name: "Back to messages" });
    expect(chip.textContent).toBe("Create image");
    fireEvent.click(chip);
    expect(screen.getByRole("textbox", { name: "Message" }).getAttribute("placeholder")).toBe("Ask Helmcode");
    expect(screen.queryByRole("button", { name: "Back to messages" })).toBeNull();
  });

  it("speaks Spanish", async () => {
    resetTauri(handlers());
    renderApp("es");
    await screen.findByText("hola");
    fireEvent.click(screen.getByRole("button", { name: "Añadir archivos y más" }));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: "Crear una imagen" }));
    expect(screen.getByRole("textbox", { name: "Descripción de la imagen" }).getAttribute("placeholder")).toBe(
      "Describe la imagen que quieres crear…",
    );
    expect(screen.getByRole("button", { name: "Volver a los mensajes" }).textContent).toBe("Crear imagen");
  });
});

describe("chat images offer Save from their menu (round 7, now the image menu)", () => {
  it("an image-mode result and a tool image both carry it, wired to Save-as", async () => {
    rows = [
      row(1, "user", "hola"),
      row(2, "assistant", "a red fox", { media_path: "/data/images/r.png" }),
      row(3, "assistant", "Here it is.", { artifacts: [{ path: "/data/images/t.png", kind: "image" }] }),
    ];
    resetTauri(handlers({ image_save_as: () => null }));
    renderApp();
    await screen.findByText("Here it is.");
    const images = screen.getAllByRole("button", { name: /^Image options: / });
    expect(images).toHaveLength(2);
    // No second "Save as…" under the images: the menu has Save.
    expect(screen.queryByRole("button", { name: "Save as…" })).toBeNull();
    fireEvent.click(images[1]);
    fireEvent.click(screen.getByRole("menuitem", { name: "Save" }));
    await waitFor(() => expect(invokedWith("image_save_as")).toEqual([{ sourcePath: "/data/images/t.png" }]));
  });
});
