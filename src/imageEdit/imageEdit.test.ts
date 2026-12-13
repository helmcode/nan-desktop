import { describe, expect, it } from "vitest";
import {
  DESKTOP_IMAGE_MODEL,
  MAX_EDIT_IMAGES,
  MAX_EDIT_INSTRUCTION,
  MAX_EDIT_REQUEST_IMAGES,
  addImages,
  afterEdit,
  canSubmit,
  editModelFor,
  editSources,
  instructionLength,
  isEditableImagePath,
  maxEditImages,
  maxRequestImages,
  needsFolderGrant,
  regionToolsAvailable,
  removeImage,
  setBase,
  stagedImage,
  type EditImage,
} from "./imageEdit";

const ONE_IMAGE_MODEL = "something-new";

const chat = (name: string, messageId: number): EditImage => ({
  path: `/data/images/${name}.png`,
  label: name,
  messageId,
});
const staged = (name: string): EditImage => ({
  path: `/data/images/staged/${name}.jpg`,
  label: `${name}.jpg`,
  messageId: null,
});
const labels = (images: readonly EditImage[]) => images.map((image) => image.label);

describe("the edit model and its caps", () => {
  it("is the desktop image model on both tenants", () => {
    expect(DESKTOP_IMAGE_MODEL).toBe("gemini-nano-banana-2.1");
    expect(editModelFor("nan")).toBe(DESKTOP_IMAGE_MODEL);
    expect(editModelFor("helmcode")).toBe(DESKTOP_IMAGE_MODEL);
    expect(editModelFor("unknown")).toBe("");
  });

  it("takes 5 user images (base + 4) and 6 per request on both tenants (mirrors the core)", () => {
    expect(MAX_EDIT_IMAGES).toBe(5);
    expect(MAX_EDIT_REQUEST_IMAGES).toBe(6);
    for (const profile of ["nan", "helmcode"]) {
      expect(maxEditImages(editModelFor(profile))).toBe(5);
      expect(maxRequestImages(editModelFor(profile))).toBe(6);
      expect(regionToolsAvailable(editModelFor(profile))).toBe(true);
    }
  });

  it("gives unknown models the strictest caps: the base alone, no marked copy", () => {
    for (const model of ["flux-3-image-klein", ONE_IMAGE_MODEL, editModelFor("unknown")]) {
      expect(maxEditImages(model)).toBe(1);
      expect(maxRequestImages(model)).toBe(1);
      expect(regionToolsAvailable(model)).toBe(false);
    }
  });
});

describe("the images of an edit", () => {
  it("the first image added is the base; the rest are references, in order", () => {
    const { images, overflow } = addImages([], [staged("a"), staged("b")], MAX_EDIT_IMAGES);
    expect(labels(images)).toEqual(["a.jpg", "b.jpg"]);
    expect(overflow).toEqual([]);
    expect(labels(addImages(images, [chat("fox", 2)], MAX_EDIT_IMAGES).images)).toEqual(["a.jpg", "b.jpg", "fox"]);
  });

  it("caps at 5 and returns what did not fit", () => {
    const six = ["a", "b", "c", "d", "e", "f"].map(staged);
    const { images, overflow } = addImages([], six, MAX_EDIT_IMAGES);
    expect(images).toHaveLength(5);
    expect(labels(overflow)).toEqual(["f.jpg"]);
    // A full edit takes nothing more.
    expect(addImages(images, [staged("g")], MAX_EDIT_IMAGES)).toEqual({ images, overflow: [staged("g")] });
  });

  it("takes only the base on a one-image model", () => {
    const { images, overflow } = addImages([], [staged("a"), staged("b")], maxEditImages(ONE_IMAGE_MODEL));
    expect(labels(images)).toEqual(["a.jpg"]);
    expect(labels(overflow)).toEqual(["b.jpg"]);
  });

  it("skips duplicates", () => {
    const { images } = addImages([staged("a")], [staged("a"), staged("b"), staged("b")], MAX_EDIT_IMAGES);
    expect(labels(images)).toEqual(["a.jpg", "b.jpg"]);
  });

  it("any reference can become the base; the old base takes its place", () => {
    const images = [chat("fox", 2), staged("a"), staged("b")];
    expect(labels(setBase(images, staged("b").path))).toEqual(["b.jpg", "a.jpg", "fox"]);
    // The base itself or an unknown path change nothing.
    expect(setBase(images, images[0].path)).toEqual(images);
    expect(setBase(images, "/nope.png")).toEqual(images);
    // Never mutates its input.
    expect(labels(images)).toEqual(["fox", "a.jpg", "b.jpg"]);
  });

  it("removing the base promotes the first reference", () => {
    const images = [chat("fox", 2), staged("a"), staged("b")];
    expect(labels(removeImage(images, images[0].path))).toEqual(["a.jpg", "b.jpg"]);
    expect(labels(removeImage(images, staged("a").path))).toEqual(["fox", "b.jpg"]);
  });

  it("sends the base first, then the references, never more than the cap", () => {
    const images = [chat("fox", 2), staged("a"), staged("b")];
    expect(editSources(images, MAX_EDIT_IMAGES)).toEqual([
      "/data/images/fox.png",
      "/data/images/staged/a.jpg",
      "/data/images/staged/b.jpg",
    ]);
    expect(editSources(images, 1)).toEqual(["/data/images/fox.png"]);
  });

  it("after an edit the result is the new base and the references stay", () => {
    const images = [chat("fox", 2), staged("a"), staged("b")];
    const result = chat("result", 9);
    expect(labels(afterEdit(images, result))).toEqual(["result", "a.jpg", "b.jpg"]);
  });

  it("a staged file is named by its own file name, with no chat message", () => {
    expect(stagedImage({ path: "/data/images/staged/x.png", name: "holiday.png" })).toEqual({
      path: "/data/images/staged/x.png",
      label: "holiday.png",
      localCopy: true,
      messageId: null,
    });
  });
});

describe("submitting", () => {
  const images = [chat("fox", 2)];

  it("needs an image and a non-blank instruction, and no edit running", () => {
    expect(canSubmit([], "snow", false)).toBe(false);
    expect(canSubmit(images, "   ", false)).toBe(false);
    expect(canSubmit(images, "snow", true)).toBe(false);
    expect(canSubmit(images, "snow", false)).toBe(true);
  });

  it("caps the instruction at 2000 characters (code points)", () => {
    expect(MAX_EDIT_INSTRUCTION).toBe(2000);
    expect(canSubmit(images, "a".repeat(2000), false)).toBe(true);
    expect(canSubmit(images, "a".repeat(2001), false)).toBe(false);
    expect(instructionLength("😀".repeat(3))).toBe(3);
  });
});

describe("small rules", () => {
  it("only the grant refusal pairs with Open Settings", () => {
    expect(needsFolderGrant("source_not_allowed")).toBe(true);
    expect(needsFolderGrant("image_too_large")).toBe(false);
  });

  it("only PNG, JPEG and WebP are editable", () => {
    for (const ok of ["a.png", "b.JPG", "c.jpeg", "d.webp"]) expect(isEditableImagePath(ok)).toBe(true);
    for (const no of ["a.gif", "b.svg", "c.pdf", "png"]) expect(isEditableImagePath(no)).toBe(false);
  });
});
