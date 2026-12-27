// @vitest-environment jsdom
// The divider between the chat and the preview pane: default share, drag,
// keyboard, reset and persistence.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import App from "../App";
import { I18nProvider } from "../i18n";
import { PREVIEW_WIDTH_STORAGE_KEY } from "./previewWidth";

const SIGNED_IN = {
  profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
  active_profile: "nan",
};

function handlers() {
  return {
    profiles_load: () => SIGNED_IN,
    conversation_list: () => [{ id: 7, title: "Report", updated_at: "", last_message: null }],
    messages_list: () => [
      {
        id: 1,
        conversation_id: 7,
        role: "assistant",
        content: "See [the site](https://example.com/page).",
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
    web_preview_fetch: () => ({ title: "Example", text: "Body of the page." }),
  };
}

async function openWebPreview(): Promise<HTMLElement> {
  render(
    <I18nProvider initial="en">
      <App />
    </I18nProvider>,
  );
  fireEvent.click(await screen.findByRole("link", { name: /the site/ }));
  await screen.findByRole("complementary", { name: "Preview" });
  return screen.getByRole("separator", { name: "Resize preview" });
}

function chatArea(): HTMLElement {
  const area = document.querySelector<HTMLElement>(".chat-area");
  if (!area) throw new Error("no chat area");
  return area;
}

function ratio(): number {
  return Number(chatArea().style.getPropertyValue("--preview-ratio"));
}

beforeEach(() => {
  window.localStorage.clear();
  resetTauri(handlers());
});

afterEach(cleanup);

describe("preview pane divider", () => {
  it("is only there while the pane is open", async () => {
    const divider = await openWebPreview();
    expect(divider.getAttribute("aria-orientation")).toBe("vertical");
    const pane = screen.getByRole("complementary", { name: "Preview" });
    fireEvent.click(within(pane).getByRole("button", { name: "Close preview" }));
    expect(screen.queryByRole("separator", { name: "Resize preview" })).toBeNull();
  });

  it("gives the pane 65% of the chat area by default", async () => {
    const divider = await openWebPreview();
    expect(ratio()).toBeCloseTo(0.65);
    expect(divider.getAttribute("aria-valuenow")).toBe("65");
  });

  it("follows the pointer while dragging and remembers the width", async () => {
    const divider = await openWebPreview();
    chatArea().getBoundingClientRect = () => ({ left: 200, width: 1000, top: 0, height: 800 }) as DOMRect;

    fireEvent.pointerDown(divider, { clientX: 550, button: 0, pointerId: 1 });
    expect(chatArea().classList.contains("is-resizing")).toBe(true);
    fireEvent.pointerMove(divider, { clientX: 700, pointerId: 1 });
    expect(ratio()).toBeCloseTo(0.5);
    fireEvent.pointerUp(divider, { clientX: 700, pointerId: 1 });

    expect(chatArea().classList.contains("is-resizing")).toBe(false);
    expect(divider.getAttribute("aria-valuenow")).toBe("50");
    expect(window.localStorage.getItem(PREVIEW_WIDTH_STORAGE_KEY)).toBe("0.5");
  });

  it("ends the drag when Escape closes the preview and ignores hover after reopening", async () => {
    const divider = await openWebPreview();
    chatArea().getBoundingClientRect = () => ({ left: 0, width: 1000 }) as DOMRect;
    fireEvent.pointerDown(divider, { clientX: 350, button: 0, pointerId: 1 });
    fireEvent.pointerMove(divider, { clientX: 500, buttons: 1, pointerId: 1 });
    expect(ratio()).toBeCloseTo(0.5);

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("separator", { name: "Resize preview" })).toBeNull();
    expect(chatArea().classList.contains("is-resizing")).toBe(false);
    fireEvent.pointerUp(chatArea(), { pointerId: 1 });
    fireEvent.click(screen.getByRole("link", { name: /the site/ }));
    const reopened = await screen.findByRole("separator", { name: "Resize preview" });
    fireEvent.pointerMove(reopened, { clientX: 600, buttons: 0, pointerId: 1 });
    expect(ratio()).toBeCloseTo(0.5);
    expect(reopened.getAttribute("aria-valuenow")).toBe("50");

    fireEvent.pointerDown(reopened, { button: 0, pointerId: 1 });
    fireEvent.pointerMove(reopened, { clientX: 600, buttons: 1, pointerId: 1 });
    fireEvent.pointerUp(reopened, { pointerId: 1 });
    expect(ratio()).toBeCloseTo(0.4);
  });

  it("stops at the minimum widths of the chat and the pane", async () => {
    const divider = await openWebPreview();
    chatArea().getBoundingClientRect = () => ({ left: 0, width: 1000, top: 0, height: 800 }) as DOMRect;

    fireEvent.pointerDown(divider, { clientX: 350, button: 0, pointerId: 1 });
    fireEvent.pointerMove(divider, { clientX: 10, pointerId: 1 });
    expect(ratio()).toBeCloseTo(0.64);
    fireEvent.pointerMove(divider, { clientX: 990, pointerId: 1 });
    expect(ratio()).toBeCloseTo(0.32);
    fireEvent.pointerUp(divider, { clientX: 990, pointerId: 1 });
  });

  it("moves with the arrow keys", async () => {
    const divider = await openWebPreview();
    chatArea().getBoundingClientRect = () => ({ left: 0, width: 1000, top: 0, height: 800 }) as DOMRect;

    fireEvent.keyDown(divider, { key: "ArrowRight" });
    expect(divider.getAttribute("aria-valuenow")).toBe("63");
    fireEvent.keyDown(divider, { key: "ArrowLeft", shiftKey: true });
    expect(divider.getAttribute("aria-valuenow")).toBe("64");
  });

  it("goes back to the default share on double-click", async () => {
    window.localStorage.setItem(PREVIEW_WIDTH_STORAGE_KEY, "0.4");
    const divider = await openWebPreview();
    expect(ratio()).toBeCloseTo(0.4);
    fireEvent.doubleClick(divider);
    expect(ratio()).toBeCloseTo(0.65);
    expect(window.localStorage.getItem(PREVIEW_WIDTH_STORAGE_KEY)).toBe("0.65");
  });
});
