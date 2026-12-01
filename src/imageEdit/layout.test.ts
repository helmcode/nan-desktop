// The edit mode at the minimum window size (820x560): the panel must never
// push the composer's Apply / Cancel off screen (the body does not scroll).
// jsdom has no layout, so the rules that guarantee it are pinned here, and
// the arithmetic below is the budget they encode.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(join("src", "App.css"), "utf8");

function rule(selector: string): string {
  const at = css.indexOf(`\n${selector} {`);
  expect(at, selector).toBeGreaterThanOrEqual(0);
  return css.slice(at, css.indexOf("}", at));
}

describe("edit mode layout at the minimum window", () => {
  it("the panel is capped by the window height and scrolls inside itself", () => {
    const panel = rule(".edit-panel");
    expect(panel).toContain("max-height: calc(100vh - 280px)");
    expect(panel).toContain("overflow-y: auto");
    // As wide as the composer box, centered.
    expect(panel).toContain("max-width: 46rem");
    expect(rule(".composer-box")).toContain("max-width: 46rem");
  });

  it("with the composer's tray and note below, the panel leaves them room", () => {
    expect(rule(".edit-panel.tray-shown")).toContain("max-height: calc(100vh - 360px)");
    // Measured in review round 2: tray row + note add about 80px to the
    // composer (the send button reached y=574 with the 280px cap).
    const windowHeight = 560;
    expect(58 + (windowHeight - 360) + 165 + 80).toBeLessThanOrEqual(windowHeight);
  });

  it("the panel's messages stay in view while it scrolls (sticky at its top)", () => {
    const messages = rule(".edit-messages");
    expect(messages).toContain("position: sticky");
    expect(messages).toMatch(/top: -?[0-9.]+rem/);
    expect(messages).toContain("background-color: var(--surface)");
  });

  it("the canvas follows the window height, from 80px up to 420px", () => {
    const canvas = rule(".edit-canvas");
    expect(canvas).toContain("height: clamp(80px, calc(100vh - 470px), 420px)");
    expect(canvas).toContain("flex: none");
  });

  it("at 820x560 the header, the capped panel and the composer fit the window", () => {
    const windowHeight = 560;
    const chatHeader = 58; // measured: the chat header ends at y=58
    const panelMax = windowHeight - 280; // .edit-panel max-height
    // Composer: chip (~30) + 2-row textarea (~56) + bar (~44) + borders and
    // the footer's bottom padding (20): the review measured 165 with it.
    const composer = 165;
    expect(chatHeader + panelMax + composer).toBeLessThanOrEqual(windowHeight);
    // The canvas alone leaves room for the toolbar, tray and gaps inside
    // the panel (~170 px), so at this size the panel rarely needs to scroll.
    const canvas = Math.min(Math.max(80, windowHeight - 470), 420);
    expect(canvas).toBe(90);
    expect(canvas + 170).toBeLessThanOrEqual(panelMax);
  });
});
