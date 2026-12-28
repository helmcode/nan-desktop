// @vitest-environment jsdom
// The page-drawn window buttons: real buttons with the platform's labels,
// the maximize button following the window's state (also when it changes
// from outside), and close going through the window's close path.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { I18nProvider, type Locale } from "../i18n";
import { WindowControls } from "./WindowControls";
import type { OverlayPlatform, WindowCommands } from "./titlebar";

function fakeCommands(maximized = false) {
  const state = { maximized, listener: null as (() => void) | null };
  const commands: WindowCommands = {
    minimize: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {}),
    close: vi.fn(async () => {}),
    isMaximized: vi.fn(async () => state.maximized),
    onResized: vi.fn(async (changed: () => void) => {
      state.listener = changed;
      return () => {
        if (state.listener === changed) state.listener = null;
      };
    }),
  };
  return { commands, state };
}

function mount(platform: OverlayPlatform | null, commands: WindowCommands, locale: Locale = "en") {
  return render(
    <I18nProvider initial={locale}>
      <WindowControls platform={platform} commands={commands} />
    </I18nProvider>,
  );
}

afterEach(cleanup);

describe("window controls", () => {
  it("draws nothing on macOS or where the native title bar stays", () => {
    mount("macos", fakeCommands().commands);
    mount(null, fakeCommands().commands);
    expect(screen.queryAllByRole("button")).toEqual([]);
  });

  it("draws minimize, maximize and close on Windows, in that order", async () => {
    mount("windows", fakeCommands().commands);
    expect(
      (await screen.findAllByRole("button")).map((button) => button.getAttribute("aria-label")),
    ).toEqual(["Minimize", "Maximize", "Close window"]);
    expect(screen.getByRole("group", { name: "Window controls" }).classList).toContain(
      "window-controls-windows",
    );
  });

  it("uses real buttons, reachable with the keyboard", async () => {
    mount("linux", fakeCommands().commands);
    for (const button of await screen.findAllByRole("button")) {
      expect(button.tagName).toBe("BUTTON");
      expect(button.getAttribute("type")).toBe("button");
      expect(button.hasAttribute("aria-label")).toBe(true);
    }
  });

  it("keeps the focus where it was when a button is pressed", async () => {
    const { commands } = fakeCommands();
    mount("windows", commands);
    const field = document.createElement("input");
    document.body.append(field);
    field.focus();

    for (const button of await screen.findAllByRole("button")) {
      // The press must not take the focus: typing keeps going to the field,
      // and the space bar cannot press the button a second time.
      expect(fireEvent.mouseDown(button), button.getAttribute("aria-label") ?? "").toBe(false);
      expect(document.activeElement).toBe(field);
    }
    // Tab still reaches them: they stay ordinary buttons.
    for (const button of screen.getAllByRole("button")) expect(button.hasAttribute("tabindex")).toBe(false);
  });

  it("minimizes, toggles maximize and closes through the window commands", async () => {
    const { commands } = fakeCommands();
    mount("windows", commands);
    const [minimize, maximize, close] = await screen.findAllByRole("button");
    minimize.click();
    maximize.click();
    close.click();
    expect(commands.minimize).toHaveBeenCalledTimes(1);
    expect(commands.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(commands.close).toHaveBeenCalledTimes(1);
  });

  it("reads the window's state when it mounts", async () => {
    mount("windows", fakeCommands(true).commands);
    expect(await screen.findByRole("button", { name: "Restore" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Maximize" })).toBeNull();
  });

  it("follows the state when the window changes from outside", async () => {
    const { commands, state } = fakeCommands(false);
    mount("windows", commands);
    const maximize = await screen.findByRole("button", { name: "Maximize" });

    state.maximized = true;
    act(() => state.listener?.());
    expect(await screen.findByRole("button", { name: "Restore" })).toBe(maximize);

    state.maximized = false;
    act(() => state.listener?.());
    expect(await screen.findByRole("button", { name: "Maximize" })).toBe(maximize);
  });

  it("stops listening when it unmounts", async () => {
    const { commands, state } = fakeCommands();
    const { unmount } = mount("windows", commands);
    await waitFor(() => expect(commands.onResized).toHaveBeenCalledTimes(1));
    unmount();
    expect(state.listener).toBeNull();
  });

  it("speaks the interface language", async () => {
    mount("linux", fakeCommands().commands, "es");
    expect(await screen.findByRole("group", { name: "Controles de la ventana" })).toBeTruthy();
    expect(
      (await screen.findAllByRole("button")).map((button) => button.getAttribute("aria-label")),
    ).toEqual(["Minimizar", "Maximizar", "Cerrar ventana"]);
  });

  it("closes the window through its close path, never window.destroy", () => {
    const api = readFileSync("src/titlebar/api.ts", "utf8");
    expect(api).toMatch(/close: \(\) => getCurrentWindow\(\)\.close\(\)/);
    expect(api).not.toMatch(/\.destroy\(/);
  });
});
