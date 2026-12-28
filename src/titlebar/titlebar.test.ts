// @vitest-environment jsdom
// The page-drawn title bar. On macOS, Windows and Linux the window's top
// strip is part of the page: the page marks the platform, moves the window
// when the strip is dragged and, on Windows and Linux, draws its own window
// buttons at the strip's right.
import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import {
  PLATFORM_CLASS,
  TITLEBAR_HEIGHT,
  installTitlebar,
  overlayPlatform,
  titlebarAction,
} from "./titlebar";

const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15";
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120";
const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko)";

/// A Windows checkout has CRLF line ends.
const read = (path: string) => readFileSync(path, "utf8").replaceAll("\r\n", "\n");

const css = read("src/titlebar/titlebar.css");
/// The declarations of the first block whose selector list starts `selector`
/// (a list may hold several selectors, e.g. :hover and :active).
const rule = (selector: string): string => {
  const start = css.indexOf(selector);
  if (start < 0) return "";
  const open = css.indexOf("{", start);
  return css.slice(open, css.indexOf("}", open));
};

function press(target: Element, init: { clientY?: number; button?: number; detail?: number } = {}) {
  return { target, clientY: init.clientY ?? 20, button: init.button ?? 0, detail: init.detail ?? 1 };
}

interface CssRule {
  selector: string;
  body: string;
}

/// The top-level rules of a stylesheet (an @media or @container block is one
/// rule whose body holds its nested rules; feed it back in for those).
function topRules(source: string): CssRule[] {
  const rules: CssRule[] = [];
  let selectorStart = 0;
  let selector = "";
  let bodyStart = 0;
  let depth = 0;
  for (let i = 0; i < source.length; ) {
    if (source.startsWith("/*", i)) {
      const end = source.indexOf("*/", i);
      i = end < 0 ? source.length : end + 2;
      continue;
    }
    if (source[i] === "{") {
      if (depth === 0) {
        selector = source.slice(selectorStart, i).trim();
        bodyStart = i + 1;
      }
      depth += 1;
    } else if (source[i] === "}") {
      depth -= 1;
      if (depth === 0) {
        rules.push({ selector, body: source.slice(bodyStart, i) });
        selectorStart = i + 1;
      }
    }
    i += 1;
  }
  return rules;
}

const rules = topRules(css);

afterEach(() => {
  document.body.replaceChildren();
  document.documentElement.className = "";
});

describe("overlay title bar", () => {
  it("knows each platform it draws for", () => {
    expect(overlayPlatform(MAC)).toBe("macos");
    expect(overlayPlatform(WINDOWS)).toBe("windows");
    expect(overlayPlatform(LINUX)).toBe("linux");
    expect(overlayPlatform("curl/8.5.0")).toBeNull();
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

  it("marks the page and wires the strip on every platform it draws for", () => {
    for (const [userAgent, platform] of [
      [MAC, "macos"],
      [WINDOWS, "windows"],
      [LINUX, "linux"],
    ] as const) {
      document.documentElement.className = "";
      const drag = vi.fn();
      const zoom = vi.fn();
      installTitlebar(document, userAgent, { drag, zoom });
      expect(document.documentElement.classList.contains("titlebar-overlay"), platform).toBe(true);
      expect(document.documentElement.classList.contains(PLATFORM_CLASS[platform]), platform).toBe(true);

      const header = document.createElement("header");
      document.body.append(header);
      header.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientY: 10, detail: 1 }));
      expect(drag, platform).toHaveBeenCalledTimes(1);
      header.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientY: 10, detail: 2 }));
      expect(zoom, platform).toHaveBeenCalledTimes(1);
      document.body.replaceChildren();
    }
  });

  it("does nothing on platforms without the overlay", () => {
    const drag = vi.fn();
    installTitlebar(document, "curl/8.5.0", { drag, zoom: vi.fn() });
    expect(document.documentElement.classList.contains("titlebar-overlay")).toBe(false);
    expect(document.documentElement.className).toBe("");
    document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, clientY: 10 }));
    expect(drag).not.toHaveBeenCalled();
  });
});

describe("window buttons (Windows, Linux)", () => {
  it("sit at the strip's right above every overlay", () => {
    const controls = rule(".window-controls");
    expect(controls).toMatch(/position: fixed;/);
    expect(controls).toMatch(/top: 0;/);
    expect(controls).toMatch(/right: 0;/);
    expect(controls).toMatch(/height: 52px;/);
    // The project picker is the highest sheet at 1100: a window with no
    // native title must never lose its only close button.
    expect(Number(/z-index:\s*(\d+)/.exec(controls)?.[1] ?? 0)).toBeGreaterThan(1100);
  });

  it("are 46px squares on Windows, with a hover and a red close", () => {
    expect(rule(".window-controls-windows .window-control")).toMatch(/width: 46px;/);
    expect(rule(".window-controls-windows .window-control")).toMatch(/height: 46px;/);
    // The 46px square is centred in the 52px strip; the hit area still
    // reaches the window's top and right edges when it is maximised.
    expect(rule(".window-controls-windows .window-control")).toMatch(/position: relative;/);
    expect(rule(".window-controls-windows .window-control::after")).toMatch(/inset: -3px 0;/);
    expect(rule(".window-controls-windows .window-control:hover")).toMatch(/background-color: rgba\(255, 255, 255/);
    expect(rule(".window-controls-windows .window-control-close:hover")).toMatch(
      /background-color: #c42b1c;/,
    );
    expect(rule(":root[data-theme=\"light\"] .window-controls-windows .window-control:not(.window-control-close):hover")).toMatch(
      /background-color: rgba\(0, 0, 0/,
    );
  });

  it("keeps only the bars that reach the strip clear of its left controls", () => {
    // A new top bar of the main column must be added here (and to the rule
    // in titlebar.css), or the toggle covers its first control. Gallery,
    // Projects and Settings start below the 52px band on Windows and Linux;
    // on macOS only the part that reaches the toggle gets room.
    const aligned = "padding-left: var(--titlebar-strip-start);";
    const shared = rules.find(
      (r) => r.body.includes(aligned) && !/titlebar-(windows|linux|macos)/.test(r.selector),
    );
    expect(shared).toBeTruthy();
    for (const bar of [".chat-header", ".video-editor-head"]) {
      expect(shared?.selector, bar).toContain(bar);
    }

    const windows = rules.find((r) => r.body.includes(aligned) && r.selector.includes(".titlebar-windows"));
    const linux = rules.find((r) => r.body.includes(aligned) && r.selector.includes(".titlebar-linux"));
    expect(windows).toBeTruthy();
    expect(linux).toBeTruthy();
    for (const bar of [".surface-header", ".banner", ".surface-fallback", ".chat-fallback"]) {
      expect(windows?.selector, bar).toContain(bar);
      expect(linux?.selector, bar).toContain(bar);
    }
    // None of these views reaches the strip: they start below the band.
    for (const bar of [".gallery", ".projects", ".settings", ".projects > button"]) {
      expect(shared?.selector, bar).not.toContain(bar);
      expect(windows?.selector, bar).not.toContain(bar);
      expect(linux?.selector, bar).not.toContain(bar);
    }
  });

  it("moves only the macOS views that reach the toggle, from the layout itself", () => {
    // Gallery's padding grows with the window: below the toggle's bottom edge
    // the max() adds the missing room and never shifts it at wide widths.
    expect(rule(".titlebar-overlay.titlebar-macos .shell.sidebar-collapsed .gallery")).toMatch(
      /padding-top: max\(clamp\(20px, 4vw, 56px\), var\(--titlebar-toggle-bottom\)\);/,
    );
    // Settings' header and body share the same left padding, so the whole
    // column moves together.
    for (const part of [".settings-header", ".settings-body"]) {
      expect(rule(`.titlebar-overlay.titlebar-macos .shell.sidebar-collapsed ${part}`)).toMatch(
        /padding-left: max\(1\.5rem, calc\(var\(--titlebar-strip-start\) - max\(0px, \(100% - 44rem\) \/ 2\)\)\);/,
      );
    }
    // Projects' body holds the header row and the content: one padding moves
    // them together.
    expect(rule(".titlebar-overlay.titlebar-macos .shell.sidebar-collapsed .projects-body")).toMatch(
      /padding-left: max\(0px, calc\(var\(--titlebar-strip-start\) - clamp\(20px, 4vw, 56px\) - max\(0px, \(100% - 900px\) \/ 2\)\)\);/,
    );
    expect(rule(".titlebar-overlay")).toMatch(/--titlebar-toggle-bottom: 42px;/);
  });

  it("reserves an opaque band above the views that scroll from the top edge, never on macOS", () => {
    // Gallery, Projects and Settings are their own scroll container and start
    // at y=0: their content would scroll under the window buttons. The band
    // is a margin above the scroller, so the page background (var(--bg)) shows
    // through it and a press there drags the window.
    const strip = rules.find((r) => r.body.includes("margin-top: var(--titlebar-scroll-strip);"));
    expect(strip).toBeTruthy();
    for (const view of [".gallery", ".projects", ".settings"]) {
      expect(strip?.selector, view).toContain(view);
    }
    expect(rule(".titlebar-overlay")).toMatch(/--titlebar-scroll-strip: 0px;/);
    expect(rule(".titlebar-overlay.titlebar-windows")).toMatch(/--titlebar-scroll-strip: 52px;/);
    expect(rule(".titlebar-overlay.titlebar-linux")).toMatch(/--titlebar-scroll-strip: 52px;/);
  });

  it("keeps the system hover colours above the theme and platform hovers", () => {
    const media = rules.find((r) => r.selector.includes("@media (forced-colors: active)"));
    expect(media).toBeTruthy();
    const hover = topRules(media?.body ?? "").find((r) => r.body.includes("background-color: Highlight;"));
    expect(hover?.selector).toContain(":root[data-theme] .window-controls .window-control:hover");
    expect(hover?.selector).toContain(":root[data-theme] .window-controls .window-control-close:hover");
    // 0,7,0: outranks the light theme's overlay hover (0,7,0), which is
    // further down the sheet only for the buttons it does not cover.
    expect(hover?.selector).toContain(":not(.window-control-close):not(:disabled)");
    expect(hover?.body).toContain("forced-color-adjust: none;");
  });

  it("puts the preview title beside the window buttons and every action below them in a narrow pane", () => {
    // display: contents keeps today's single row at wide sizes; when the pane
    // is narrow the header becomes a two-row grid whose first row holds the
    // title, which alone keeps clear of the window buttons.
    expect(css).toMatch(/\.preview-head-main,\n\.preview-head-tools \{/);
    const base = rules.find((r) => r.selector.includes(".preview-head-main") && r.body.includes("display: contents;"));
    expect(base).toBeTruthy();
    const container = rules.find(
      (r) => r.selector.includes(".titlebar-windows .preview-head,") && r.body.includes("container-type: inline-size;"),
    );
    expect(container).toBeTruthy();
    // Never the whole pane: older engines would trap the full screen video in it.
    expect(rules.some((r) => /\.preview-pane\b/.test(r.selector) && r.body.includes("container-type"))).toBe(false);
    const narrow = rules.find((r) => r.selector.includes("@container (max-width: 760px)"));
    expect(narrow).toBeTruthy();
    const inner = topRules(narrow?.body ?? "");
    const placement = (selector: string) =>
      inner.find((r) => r.selector.includes(selector) && r.body.includes("grid-row:"))?.body ?? "";
    expect(placement(".preview-head-main")).toMatch(/grid-row: 1;/);
    expect(placement(".preview-head-main")).toMatch(/margin-right: var\(--titlebar-controls\);/);
    expect(placement(".preview-end-actions")).toMatch(/grid-row: 2;/);
    expect(placement(".preview-head-tools")).toMatch(/grid-row: 2;/);
    expect(inner.find((r) => r.selector.includes(".preview-header"))?.body).toMatch(/display: grid;[^]*padding-right: 0\.6rem;/);
    // A video's "Edit video" keeps only its icon, so the action row is the
    // second and last one; its name and title stay on the button.
    const label = inner.find((r) => r.selector.includes(".preview-edit-video-label"));
    expect(label?.selector).toContain(".titlebar-windows");
    expect(label?.selector).toContain(".titlebar-linux");
    expect(label?.body).toContain("display: none;");
  });

  it("are round on Linux, in both themes", () => {
    expect(rule(".window-controls-linux .window-control")).toMatch(/border-radius: 50%;/);
    expect(rule(".window-controls-linux .window-control")).toMatch(/width: 26px;/);
    expect(rule(":root[data-theme=\"light\"] .window-controls-linux .window-control:not(.window-control-close):hover")).toMatch(
      /background-color: rgba\(0, 0, 0/,
    );
    expect(rule(".window-controls-linux .window-control-close:hover")).toMatch(
      /background-color: #c42b1c;/,
    );
  });

  it("keep the close button red in the light theme", () => {
    // A light-theme selector outranks the plain red one, so none may match it.
    const light = [...css.matchAll(/:root\[data-theme="light"\][^{}]*\.window-control[^{}]*:(?:hover|active) \{/g)];
    expect(light.length).toBeGreaterThan(3);
    for (const [selector] of light) expect(selector).toContain(":not(.window-control-close)");
  });

  it("keep a visible focus ring, also in forced colours", () => {
    expect(rule(".window-control:focus-visible")).toMatch(/outline: 2px solid/);
    expect(css).toMatch(/@media \(forced-colors: active\) \{/);
    expect(css).toMatch(/@media \(forced-colors: active\) \{[\s\S]*\.window-control:focus-visible \{[\s\S]*outline: 2px solid Highlight;/);
  });

  it("reserve the strip's right edge in the bars that reach it", () => {
    expect(rule(".titlebar-overlay .chat-header")).toMatch(
      /padding-right: calc\(1rem \+ var\(--titlebar-controls\)\);/,
    );
    expect(rule(".titlebar-overlay .preview-header")).toMatch(
      /padding-right: calc\(0.6rem \+ var\(--titlebar-controls\)\);/,
    );
    expect(rule(".titlebar-overlay .video-editor-head")).toMatch(
      /padding-right: calc\(1rem \+ var\(--titlebar-controls\)\);/,
    );
    expect(rule(".titlebar-overlay .surface-header")).toMatch(
      /padding-right: calc\(1rem \+ var\(--titlebar-controls\)\);/,
    );
    expect(rule(".titlebar-overlay .lightbox-bar")).toMatch(
      /padding-right: calc\(0.9rem \+ var\(--titlebar-controls\)\);/,
    );
    expect(rule(".titlebar-overlay .gallery header")).toMatch(
      /padding-right: var\(--titlebar-controls\);/,
    );
  });

  it("turn light over the dark overlays while the light theme is on", () => {
    expect(
      rule(
        ':root[data-theme="light"]:has(.modal-backdrop, .notify-backdrop, .lightbox) .window-controls',
      ),
    ).toMatch(/color: rgba\(255, 255, 255/);
  });

  it("step aside while a video plays fullscreen", () => {
    expect(rule("html:has(.video-player.fullscreen) .window-controls")).toMatch(/display: none;/);
  });

  it("sizes the reserved room per platform", () => {
    expect(rule(".titlebar-overlay")).toMatch(/--titlebar-controls: 0px;/);
    expect(rule(".titlebar-overlay.titlebar-windows")).toMatch(/--titlebar-controls: 138px;/);
    expect(rule(".titlebar-overlay.titlebar-linux")).toMatch(/--titlebar-controls: 102px;/);
    expect(rule(".titlebar-overlay.titlebar-windows")).toMatch(/--titlebar-strip-start: 52px;/);
    expect(rule(".titlebar-overlay.titlebar-linux")).toMatch(/--titlebar-strip-start: 52px;/);
  });

  it("hides the whole sidebar when collapsed and keeps the toggle in place", () => {
    expect(rule(".titlebar-overlay .sidebar-toggle")).toMatch(/position: fixed;/);
    expect(rule(".titlebar-overlay .sidebar-toggle")).toMatch(/left: var\(--titlebar-toggle-left\);/);
    expect(rule(".titlebar-overlay .shell.sidebar-collapsed")).toMatch(
      /grid-template-columns: 0 1fr;/,
    );
    expect(rule(".titlebar-overlay .sidebar.collapsed")).toMatch(/visibility: hidden;/);
    expect(rule(".titlebar-overlay .chat-header")).toMatch(/border-bottom: 0;/);
    expect(css).not.toMatch(/\.sidebar-brand/);
  });

  it("keeps the traffic lights at the left on macOS and the toggle elsewhere", () => {
    expect(rule(".titlebar-overlay .sidebar-toggle")).toMatch(
      /left: var\(--titlebar-toggle-left\);/,
    );
    expect(rule(".titlebar-overlay")).toMatch(/--titlebar-toggle-left: 78px;/);
    expect(rule(".titlebar-overlay.titlebar-windows")).toMatch(/--titlebar-toggle-left: 10px;/);
    expect(rule(".titlebar-overlay.titlebar-linux")).toMatch(/--titlebar-toggle-left: 10px;/);
  });
});

describe("the window's own chrome", () => {
  const caps = JSON.parse(read("src-tauri/capabilities/default.json")) as {
    windows: string[];
    permissions: string[];
  };
  const rust = read("src-tauri/src/lib.rs");

  it("grants the window commands the buttons use, on the main window only", () => {
    expect(caps.windows).toEqual(["main"]);
    // Nothing broader: exactly the window commands the strip calls.
    expect(caps.permissions.filter((p) => p.startsWith("core:window:")).sort()).toEqual([
      "core:window:allow-close",
      "core:window:allow-minimize",
      "core:window:allow-start-dragging",
      "core:window:allow-toggle-maximize",
    ]);
  });

  it("closes through the window's close path, never window.destroy", () => {
    const api = read("src/titlebar/api.ts");
    expect(api).toMatch(/\.close\(\)/);
    expect(api).not.toMatch(/\.destroy\(/);
  });

  it("draws no native title on any platform it covers", () => {
    expect(rust).toMatch(/#\[cfg\(any\(target_os = "windows", target_os = "linux"\)\)\]\n\s*let main = main\.decorations\(false\);/);
    expect(rust).toMatch(/TitleBarStyle::Overlay/);
    expect(rust).toMatch(/\.hidden_title\(true\)/);
    expect(rust).toMatch(/\.traffic_light_position\(/);
  });
});
