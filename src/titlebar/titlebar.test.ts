// @vitest-environment jsdom
// The macOS title bar: the window's top strip is part of the page, so the
// page marks the platform and moves the window when the strip is dragged.
import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { TITLEBAR_HEIGHT, installTitlebar, titlebarAction, usesOverlayTitlebar } from "./titlebar";

const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15";
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120";

function press(target: Element, init: { clientY?: number; button?: number; detail?: number } = {}) {
  return { target, clientY: init.clientY ?? 20, button: init.button ?? 0, detail: init.detail ?? 1 };
}

afterEach(() => {
  document.body.replaceChildren();
  document.documentElement.className = "";
});

describe("overlay title bar", () => {
  it("is used on macOS only", () => {
    expect(usesOverlayTitlebar(MAC)).toBe(true);
    expect(usesOverlayTitlebar(WINDOWS)).toBe(false);
    expect(usesOverlayTitlebar("Mozilla/5.0 (X11; Linux x86_64)")).toBe(false);
  });

  it("drags the window from plain parts of the top strip", () => {
    const header = document.createElement("header");
    document.body.append(header);
    expect(titlebarAction(press(header))).toBe("drag");
    expect(titlebarAction(press(header, { clientY: TITLEBAR_HEIGHT - 1 }))).toBe("drag");
  });

  it("zooms the window on a double click in the strip", () => {
    const header = document.createElement("header");
    document.body.append(header);
    expect(titlebarAction(press(header, { detail: 2 }))).toBe("zoom");
  });

  it("leaves presses below the strip and other buttons alone", () => {
    const header = document.createElement("header");
    document.body.append(header);
    expect(titlebarAction(press(header, { clientY: TITLEBAR_HEIGHT }))).toBeNull();
    expect(titlebarAction(press(header, { button: 2 }))).toBeNull();
  });

  it("never drags from controls, text fields, frames or dialogs", () => {
    const controls = [
      "<button><svg><path></path></svg></button>",
      "<a href='#'>link</a>",
      "<input />",
      "<textarea></textarea>",
      "<select></select>",
      "<div role='separator' tabindex='0'></div>",
      "<div role='dialog'><p>text</p></div>",
      "<div class='modal-backdrop'></div>",
      "<div contenteditable='true'></div>",
    ];
    for (const html of controls) {
      document.body.replaceChildren();
      document.body.insertAdjacentHTML("beforeend", html);
      const deepest = document.body.querySelector("path, p") ?? document.body.firstElementChild;
      expect(titlebarAction(press(deepest as Element)), html).toBeNull();
    }
  });

  it("marks the page and wires the strip on macOS", () => {
    const drag = vi.fn();
    const zoom = vi.fn();
    installTitlebar(document, MAC, { drag, zoom });
    expect(document.documentElement.classList.contains("titlebar-overlay")).toBe(true);

    const header = document.createElement("header");
    document.body.append(header);
    header.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientY: 10, detail: 1 }));
    expect(drag).toHaveBeenCalledTimes(1);
    header.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientY: 10, detail: 2 }));
    expect(zoom).toHaveBeenCalledTimes(1);
  });

  it("does nothing on other platforms", () => {
    const drag = vi.fn();
    installTitlebar(document, WINDOWS, { drag, zoom: vi.fn() });
    expect(document.documentElement.classList.contains("titlebar-overlay")).toBe(false);
    document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientY: 10 }));
    expect(drag).not.toHaveBeenCalled();
  });

  it("lets the chat window move and zoom itself", () => {
    const caps = JSON.parse(readFileSync("src-tauri/capabilities/default.json", "utf8")) as {
      permissions: string[];
    };
    expect(caps.permissions).toContain("core:window:allow-start-dragging");
    expect(caps.permissions).toContain("core:window:allow-toggle-maximize");
  });

  it("hides the whole sidebar when collapsed and keeps the toggle in place", () => {
    const css = readFileSync("src/titlebar/titlebar.css", "utf8");
    expect(css).toMatch(/\.titlebar-overlay \.sidebar-toggle \{[^}]*position: fixed;/);
    expect(css).toMatch(/\.titlebar-overlay \.shell\.sidebar-collapsed \{\s*grid-template-columns: 0 1fr;/);
    expect(css).toMatch(/\.titlebar-overlay \.sidebar\.collapsed \{[^}]*visibility: hidden;/);
    expect(css).toMatch(/\.titlebar-overlay \.chat-header \{[^}]*border-bottom: 0;/);
    expect(css).not.toMatch(/\.sidebar-brand/);
  });

  it("hides the native title and places the traffic lights in the strip", () => {
    const rust = readFileSync("src-tauri/src/lib.rs", "utf8");
    expect(rust).toMatch(/TitleBarStyle::Overlay/);
    expect(rust).toMatch(/\.hidden_title\(true\)/);
    expect(rust).toMatch(/\.traffic_light_position\(/);
  });
});
