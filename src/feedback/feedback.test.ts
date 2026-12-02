import { describe, expect, it } from "vitest";
import { STRINGS } from "../i18n";
import {
  MAX_SHOTS,
  addShots,
  asFeedbackError,
  feedbackErrorText,
  isFeedbackShortcut,
  messageProblem,
  pageFor,
  type Shot,
} from "./feedback";

const shot = (id: number): Shot => ({ id, mime: "image/png", base64: "", bytes: 1 });
const key = (over: Partial<{ key: string; metaKey: boolean; ctrlKey: boolean; shiftKey: boolean; altKey: boolean }>) => ({
  key: "f",
  metaKey: false,
  ctrlKey: false,
  shiftKey: true,
  altKey: false,
  ...over,
});

describe("feedback helpers", () => {
  it("counts message characters, not UTF-16 units", () => {
    expect(messageProblem("")).toBe("empty");
    expect(messageProblem("  \n ")).toBe("empty");
    expect(messageProblem("😀".repeat(4000))).toBeNull();
    expect(messageProblem("a".repeat(4001))).toBe("too_long");
  });

  it("caps the tray at 5 and reports the first problem", () => {
    const four = [1, 2, 3, 4].map(shot);
    const r = addShots(four, [shot(5), shot(6)]);
    expect(r.shots.map((s) => s.id)).toEqual([1, 2, 3, 4, 5]);
    expect(r.problem).toBe("too_many");
    expect(addShots([], ["too_large", shot(1)])).toEqual({ shots: [shot(1)], problem: "too_large" });
    expect(addShots([], Array.from({ length: MAX_SHOTS }, (_, i) => shot(i))).problem).toBeNull();
  });

  it("maps the view to a coarse page", () => {
    expect(pageFor("chat", null)).toBe("/chat");
    expect(pageFor("videos", "memory")).toBe("/videos");
    expect(pageFor("settings", "folders")).toBe("/settings/folders");
    expect(pageFor("settings", null)).toBe("/settings/account");
  });

  it("recognizes Cmd/Ctrl+Shift+F only", () => {
    expect(isFeedbackShortcut(key({ metaKey: true }))).toBe(true);
    expect(isFeedbackShortcut(key({ ctrlKey: true, key: "F" }))).toBe(true);
    expect(isFeedbackShortcut(key({}))).toBe(false);
    expect(isFeedbackShortcut(key({ metaKey: true, shiftKey: false }))).toBe(false);
    expect(isFeedbackShortcut(key({ metaKey: true, altKey: true }))).toBe(false);
    expect(isFeedbackShortcut(key({ metaKey: true, key: "g" }))).toBe(false);
  });

  it("always shows the app's own localized copy", () => {
    for (const locale of ["en", "es"] as const) {
      const t = STRINGS[locale];
      expect(feedbackErrorText(t, { kind: "rate_limited" })).toBe(t.feedback.errors.rate_limited);
      expect(feedbackErrorText(t, { kind: "server" })).toBe(t.feedback.errors.server);
    }
  });

  it("normalizes IPC failures and drops any server text", () => {
    expect(asFeedbackError("oops")).toEqual({ kind: "protocol" });
    expect(asFeedbackError({ kind: "network" })).toEqual({ kind: "network" });
    expect(asFeedbackError({ kind: "rate_limited", message: "Slow down." })).toEqual({ kind: "rate_limited" });
  });

  it("keeps the intro free of claims about what is sent", () => {
    expect(STRINGS.en.feedback.lede).toBe("Tell us what went wrong or what you would like.");
    expect(STRINGS.es.feedback.lede).toBe("Cuéntanos qué ha fallado o qué te gustaría.");
  });

  it("has every type and error in both languages", () => {
    for (const locale of ["en", "es"] as const) {
      const f = STRINGS[locale].feedback;
      expect(Object.keys(f.types).sort()).toEqual(["billing", "bug", "docs", "feature", "model_quality", "other"]);
      expect(Object.keys(f.errors)).toHaveLength(11);
    }
  });
});
