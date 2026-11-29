import { describe, expect, it } from "vitest";
import {
  DESKTOP_IMAGE_MODEL,
  MAX_EDIT_IMAGES,
  MAX_EDIT_INSTRUCTION,
  addReference,
  afterEdit,
  canSubmit,
  clearedSession,
  editModelFor,
  needsFolderGrant,
  editSources,
  instructionLength,
  isEditableImagePath,
  maxEditImageBytes,
  maxEditImageMb,
  maxEditImages,
  maxReferences,
  removeReference,
  type HistoryNode,
  type StudioImage,
} from "./studio";

const REFS = maxReferences(DESKTOP_IMAGE_MODEL);
const ONE_IMAGE_MODEL = "something-new";

const chat = (name: string, messageId: number): StudioImage => ({
  path: `/data/images/${name}.png`,
  label: name,
  messageId,
  staged: false,
});
const staged = (name: string): StudioImage => ({
  path: `/data/images/staged/${name}.jpg`,
  label: `${name}.jpg`,
  messageId: null,
  staged: true,
});

describe("the edit model and its cap", () => {
  it("is the desktop image model on both tenants", () => {
    expect(DESKTOP_IMAGE_MODEL).toBe("gemini-nano-banana-2.1");
    expect(editModelFor("nan")).toBe(DESKTOP_IMAGE_MODEL);
    expect(editModelFor("helmcode")).toBe(DESKTOP_IMAGE_MODEL);
    expect(editModelFor("unknown")).toBe("");
  });

  it("takes three images (base + 2) on both tenants, unknown models the strictest", () => {
    expect(MAX_EDIT_IMAGES).toBe(3);
    for (const profile of ["nan", "helmcode"]) {
      expect(maxEditImages(editModelFor(profile))).toBe(3);
      expect(maxReferences(editModelFor(profile))).toBe(2);
    }
    expect(maxEditImages("flux-3-image-klein")).toBe(1);
    expect(maxEditImages(ONE_IMAGE_MODEL)).toBe(1);
    expect(maxReferences(ONE_IMAGE_MODEL)).toBe(0);
    expect(maxReferences(editModelFor("unknown"))).toBe(0);
  });

  it("caps each image at 20 MB on the community and 10 MB on Helmcode", () => {
    expect(maxEditImageBytes("nan")).toBe(20 * 1024 * 1024);
    expect(maxEditImageBytes("helmcode")).toBe(10 * 1024 * 1024);
    // An unknown profile gets the strictest cap.
    expect(maxEditImageBytes("unknown")).toBe(10 * 1024 * 1024);
    expect(maxEditImageMb("nan")).toBe(20);
    expect(maxEditImageMb("helmcode")).toBe(10);
  });
});

describe("the reference tray", () => {
  it("holds the base plus at most two references (three images per edit)", () => {
    expect(REFS).toBe(2);
    const base = chat("fox", 2);
    let refs = addReference([], base, staged("a"), REFS);
    refs = addReference(refs, base, staged("b"), REFS);
    expect(refs.map((r) => r.label)).toEqual(["a.jpg", "b.jpg"]);
    expect(addReference(refs, base, staged("c"), REFS)).toEqual(refs);
  });

  it("takes no reference at all on a one-image model", () => {
    const base = chat("fox", 2);
    expect(addReference([], base, staged("a"), maxReferences(ONE_IMAGE_MODEL))).toEqual([]);
  });

  it("ignores duplicates and the base itself", () => {
    const base = chat("fox", 2);
    const refs = addReference([], base, staged("a"), REFS);
    expect(addReference(refs, base, staged("a"), REFS)).toHaveLength(1);
    expect(addReference(refs, base, base, REFS)).toHaveLength(1);
  });

  it("removes by path and never mutates its input", () => {
    const refs = [staged("a"), staged("b")];
    const next = removeReference(refs, staged("a").path);
    expect(next.map((r) => r.label)).toEqual(["b.jpg"]);
    expect(refs).toHaveLength(2);
  });
});

describe("submitting", () => {
  it("needs a base and a non-blank instruction within the cap, and nothing running", () => {
    const base = chat("fox", 2);
    expect(canSubmit(base, "snow", false)).toBe(true);
    expect(canSubmit(null, "snow", false)).toBe(false);
    expect(canSubmit(base, "   ", false)).toBe(false);
    expect(canSubmit(base, "snow", true)).toBe(false);
    expect(canSubmit(base, "x".repeat(MAX_EDIT_INSTRUCTION), false)).toBe(true);
    expect(canSubmit(base, "x".repeat(MAX_EDIT_INSTRUCTION + 1), false)).toBe(false);
  });

  it("counts code points like the platform", () => {
    expect(instructionLength("🦊🦊")).toBe(2);
    expect(canSubmit(chat("fox", 2), "🦊".repeat(MAX_EDIT_INSTRUCTION), false)).toBe(true);
  });

  it("sends the base first, then the references", () => {
    expect(editSources(chat("fox", 2), [staged("a")], REFS)).toEqual([
      "/data/images/fox.png",
      "/data/images/staged/a.jpg",
    ]);
  });

  it("a one-image model sends the base alone, whatever the tray held", () => {
    const refs = [staged("a"), staged("b")];
    expect(editSources(chat("fox", 2), refs, maxReferences(ONE_IMAGE_MODEL))).toEqual(["/data/images/fox.png"]);
    // Never more than the cap on the desktop image model either.
    expect(editSources(chat("fox", 2), [...refs, staged("c")], REFS)).toHaveLength(3);
  });
});

describe("after an edit", () => {
  it("appends the result as the new base and keeps every staged file reusable", () => {
    const original = staged("orig");
    const history: HistoryNode[] = [{ image: original }];
    const refs = [staged("ref"), chat("fox", 2)];
    const result = chat("result", 9);
    const next = afterEdit(history, refs, result);
    expect(next.base).toBe(result);
    // Staged copies persist for the Studio session: the original node stays
    // a plain, selectable node and the references stay for the next edit.
    expect(next.history).toEqual([{ image: original }, { image: result }]);
    expect(next.refs).toEqual(refs);
    // The previous base can be picked again and sent as a source.
    expect(editSources(next.history[0].image, next.refs, REFS)).toEqual([
      original.path,
      refs[0].path,
      refs[1].path,
    ]);
  });

  it("never duplicates the result as a reference and never mutates its input", () => {
    const result = chat("result", 9);
    const history: HistoryNode[] = [{ image: chat("fox", 2) }];
    const refs = [result, staged("a")];
    const next = afterEdit(history, refs, result);
    expect(next.refs.map((r) => r.path)).toEqual([staged("a").path]);
    expect(history).toHaveLength(1);
    expect(refs).toHaveLength(2);
  });
});

describe("removing the base", () => {
  it("starts a fresh, empty session with no conversation, base, references or history", () => {
    expect(clearedSession()).toEqual({ conversationId: null, base: null, refs: [], history: [] });
  });

  it("returns a new session every time (no shared arrays)", () => {
    const a = clearedSession();
    const b = clearedSession();
    expect(a).not.toBe(b);
    expect(a.refs).not.toBe(b.refs);
    expect(a.history).not.toBe(b.history);
  });
});

describe("errors a folder grant fixes", () => {
  it("only the grant refusal points to Settings", () => {
    expect(needsFolderGrant("source_not_allowed")).toBe(true);
    for (const kind of ["", "unsupported_image", "image_too_large", "protocol", "unauthorized", "server"]) {
      expect(needsFolderGrant(kind)).toBe(false);
    }
  });
});

describe("what the editor can take", () => {
  it("accepts PNG, JPEG and WebP only", () => {
    for (const path of ["/a/b.png", "/a/b.JPG", "/a/b.jpeg", "/a/b.webp"]) expect(isEditableImagePath(path)).toBe(true);
    for (const path of ["/a/b.gif", "/a/b.bmp", "/a/b.avif", "/a/png", "/a/b.png.txt"]) {
      expect(isEditableImagePath(path)).toBe(false);
    }
  });
});
