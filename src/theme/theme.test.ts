// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  applyPreference,
  applyTheme,
  persistPreference,
  resolveTheme,
  storedPreference,
  systemTheme,
  THEME_STORAGE_KEY,
  watchSystemTheme,
} from "./theme";

type Listener = (e: { matches: boolean }) => void;

/// A matchMedia stand-in whose "prefers light" answer can be flipped.
function fakeMedia(light: boolean) {
  const state = { light, listeners: [] as Listener[] };
  const matchMedia = vi.fn(() => ({
    get matches() {
      return state.light;
    },
    addEventListener: (_type: string, fn: Listener) => state.listeners.push(fn),
    removeEventListener: (_type: string, fn: Listener) => {
      state.listeners = state.listeners.filter((l) => l !== fn);
    },
  }));
  const flip = (next: boolean) => {
    state.light = next;
    for (const l of state.listeners) l({ matches: next });
  };
  return { matchMedia, flip, state };
}

afterEach(() => {
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.style.colorScheme = "";
  vi.unstubAllGlobals();
});

describe("theme preference", () => {
  it("follows the system when nothing is stored", () => {
    expect(storedPreference()).toBe("system");
  });

  it("reads a stored choice", () => {
    window.localStorage.setItem(THEME_STORAGE_KEY, "light");
    expect(storedPreference()).toBe("light");
    window.localStorage.setItem(THEME_STORAGE_KEY, "dark");
    expect(storedPreference()).toBe("dark");
  });

  it("falls back to the system on a corrupted value or broken storage", () => {
    window.localStorage.setItem(THEME_STORAGE_KEY, "sepia");
    expect(storedPreference()).toBe("system");
    const broken = {
      getItem: () => {
        throw new Error("denied");
      },
    };
    expect(storedPreference(broken)).toBe("system");
  });

  it("persists the choice", () => {
    persistPreference("dark");
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe("dark");
  });
});

describe("resolving the theme", () => {
  it("uses the system theme only for the system preference", () => {
    expect(resolveTheme("system", "light")).toBe("light");
    expect(resolveTheme("system", "dark")).toBe("dark");
    expect(resolveTheme("light", "dark")).toBe("light");
    expect(resolveTheme("dark", "light")).toBe("dark");
  });

  it("reads the system theme from prefers-color-scheme", () => {
    vi.stubGlobal("matchMedia", fakeMedia(true).matchMedia);
    expect(systemTheme()).toBe("light");
    vi.stubGlobal("matchMedia", fakeMedia(false).matchMedia);
    expect(systemTheme()).toBe("dark");
  });

  it("assumes dark when the system cannot be asked", () => {
    vi.stubGlobal("matchMedia", undefined);
    expect(systemTheme()).toBe("dark");
  });
});

describe("applying the theme", () => {
  it("marks the document with the theme and its color scheme", () => {
    applyTheme("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.documentElement.style.colorScheme).toBe("light");
    applyTheme("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.style.colorScheme).toBe("dark");
  });

  it("applies the system theme for the system preference", () => {
    vi.stubGlobal("matchMedia", fakeMedia(true).matchMedia);
    applyPreference("system");
    expect(document.documentElement.dataset.theme).toBe("light");
  });

  it("follows system changes while the preference is system", () => {
    const media = fakeMedia(false);
    vi.stubGlobal("matchMedia", media.matchMedia);
    applyPreference("system");
    const stop = watchSystemTheme();
    media.flip(true);
    expect(document.documentElement.dataset.theme).toBe("light");
    media.flip(false);
    expect(document.documentElement.dataset.theme).toBe("dark");
    stop();
    expect(media.state.listeners).toHaveLength(0);
  });

  it("ignores system changes once a theme is chosen", () => {
    const media = fakeMedia(false);
    vi.stubGlobal("matchMedia", media.matchMedia);
    persistPreference("dark");
    applyPreference("dark");
    const stop = watchSystemTheme();
    media.flip(true);
    expect(document.documentElement.dataset.theme).toBe("dark");
    stop();
  });
});

describe("light stylesheet", () => {
  // Read from disk: CSS imports come back empty under Vitest.
  const app = readFileSync("src/App.css", "utf8");
  const light = readFileSync("src/theme/theme.css", "utf8");
  const rootBlock = app.slice(app.indexOf(":root {"), app.indexOf("}", app.indexOf(":root {")));
  const colorVars = [...rootBlock.matchAll(/(--[a-z0-9-]+):\s*(#|rgba?\()/g)].map((m) => m[1]);

  it("overrides every color token of the dark palette", () => {
    expect(colorVars.length).toBeGreaterThan(10);
    const lightBlock = light.slice(light.indexOf(':root[data-theme="light"] {'));
    for (const name of colorVars) {
      expect(lightBlock, name).toContain(`${name}:`);
    }
  });
});
