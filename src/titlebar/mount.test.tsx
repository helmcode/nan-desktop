// @vitest-environment jsdom
//
// The window buttons live on their OWN React root, a child of <body> outside
// the app tree: when the app crashes (the root boundary's recovery screen, the
// crash guard's `#crash-recovery` layer, or an empty #root while React retries)
// the window still has no native title, so its only close button must stay.
// They speak the language stored before the app mounts and follow a change.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import type { ReactNode } from "react";
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { startApp } from "../ErrorBoundary";
import { LOCALE_STORAGE_KEY, persistLocale } from "../i18n/locale";
import { mountWindowControls } from "./mount";
import type { WindowCommands } from "./titlebar";

function fakeCommands() {
  const commands: WindowCommands = {
    minimize: vi.fn(async () => {}),
    toggleMaximize: vi.fn(async () => {}),
    close: vi.fn(async () => {}),
    isMaximized: vi.fn(async () => false),
    onResized: vi.fn(async () => () => {}),
  };
  return commands;
}

let disposers: Array<() => void> = [];

function disposeAll(): void {
  for (const dispose of disposers.reverse()) dispose();
  disposers = [];
}

function controls(): HTMLElement {
  return screen.getByRole("group", { name: "Window controls" });
}

function mount(commands = fakeCommands()) {
  let dispose = () => {};
  act(() => {
    dispose = mountWindowControls({ doc: document, platform: "windows", commands });
  });
  disposers.push(dispose);
  return commands;
}

function appRoot(): HTMLElement {
  const root = document.createElement("div");
  root.id = "root";
  document.body.prepend(root);
  return root;
}

function mountApp(root: HTMLElement, render: () => ReactNode): void {
  let dispose = () => {};
  act(() => {
    dispose = startApp(root, render, { onReload: () => {} });
  });
  disposers.push(dispose);
}

let restoreConsole: () => void = () => {};

function tick(ms = 0): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
}

beforeEach(() => {
  window.localStorage.clear();
  const spy = vi.spyOn(console, "error").mockImplementation(() => {});
  restoreConsole = () => spy.mockRestore();
});

afterEach(() => {
  cleanup();
  disposeAll();
  document.body.replaceChildren();
  restoreConsole();
});

describe("window controls outside the app tree", () => {
  it("stays up when the app throws while rendering, and its buttons work", () => {
    const root = appRoot();
    const commands = mount();
    function Boom(): never {
      throw new Error("render boom");
    }
    mountApp(root, () => <Boom />);

    // The root boundary shows the recovery screen inside #root...
    expect(screen.getByRole("alert")).toBeTruthy();
    const group = controls();
    // ...and the buttons are a <body> child, not inside the crashed tree.
    expect(group.closest("#root")).toBeNull();
    expect(group.closest("#crash-recovery")).toBeNull();

    const [minimize, maximize, close] = within(group).getAllByRole("button");
    fireEvent.click(minimize);
    fireEvent.click(maximize);
    fireEvent.click(close);
    expect(commands.minimize).toHaveBeenCalledTimes(1);
    expect(commands.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(commands.close).toHaveBeenCalledTimes(1);
  });

  it("stays over the #crash-recovery layer and its buttons work", async () => {
    const root = appRoot();
    const commands = mount();
    mountApp(root, () => null);
    await act(async () => {
      window.dispatchEvent(
        Object.assign(new Event("unhandledrejection"), { reason: new Error("lost") }),
      );
      await tick();
    });
    const layer = document.getElementById("crash-recovery");
    expect(layer?.parentElement).toBe(document.body);
    expect(screen.getByText("Something went wrong")).toBeTruthy();

    const group = controls();
    expect(layer?.contains(group)).toBe(false);
    const [minimize, maximize, close] = within(group).getAllByRole("button");
    fireEvent.click(minimize);
    fireEvent.click(maximize);
    fireEvent.click(close);
    expect(commands.minimize).toHaveBeenCalledTimes(1);
    expect(commands.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(commands.close).toHaveBeenCalledTimes(1);
  });

  it("stays when #root is empty", () => {
    const root = appRoot();
    const commands = mount();
    mountApp(root, () => null);
    expect(root.childElementCount).toBe(0);
    expect(controls()).toBeTruthy();
    const [minimize, maximize, close] = within(controls()).getAllByRole("button");
    fireEvent.click(minimize);
    fireEvent.click(maximize);
    fireEvent.click(close);
    expect(commands.minimize).toHaveBeenCalledTimes(1);
    expect(commands.toggleMaximize).toHaveBeenCalledTimes(1);
    expect(commands.close).toHaveBeenCalledTimes(1);
  });

  it("mounts once, under <body>, outside startApp", () => {
    appRoot();
    mount();
    expect(controls().closest("#root")).toBeNull();
    expect(document.querySelectorAll(".window-controls")).toHaveLength(1);
  });

  it("is installed before the app starts, never inside startApp", () => {
    const main = readFileSync("src/main.tsx", "utf8").replaceAll("\r\n", "\n");
    const call = /^mountWindowControls\(\);\s*$/m.exec(main);
    expect(call).toBeTruthy();
    const start = main.indexOf("startApp(");
    expect(start).toBeGreaterThan(-1);
    // Removed, indented inside a callback, or moved after startApp: the only
    // close button of a window with no native title would go with it.
    expect(call?.index ?? Infinity).toBeLessThan(start);
    expect(main.slice(start)).not.toContain("mountWindowControls");
  });

  it("draws nothing on macOS", () => {
    let dispose = () => {};
    act(() => {
      dispose = mountWindowControls({ doc: document, platform: "macos", commands: fakeCommands() });
    });
    disposers.push(dispose);
    expect(screen.queryByRole("group", { name: "Window controls" })).toBeNull();
  });

  it("speaks the stored language and follows a later change", async () => {
    window.localStorage.setItem(LOCALE_STORAGE_KEY, "es");
    mount();
    expect(await screen.findByRole("group", { name: "Controles de la ventana" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cerrar ventana" })).toBeTruthy();

    act(() => persistLocale("en"));
    await waitFor(() => expect(screen.getByRole("group", { name: "Window controls" })).toBeTruthy());
    expect(screen.getByRole("button", { name: "Close window" })).toBeTruthy();
  });
});
