import { describe, expect, it } from "vitest";
import {
  DEFAULT_PREVIEW_RATIO,
  MIN_CHAT_PX,
  MIN_PREVIEW_PX,
  PREVIEW_WIDTH_STORAGE_KEY,
  clampPreviewRatio,
  ratioFromPointer,
  readPreviewRatio,
  writePreviewRatio,
} from "./previewWidth";

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => void data.set(key, value),
    data,
  };
}

describe("preview width", () => {
  it("defaults to the pane taking about two thirds of the chat area", () => {
    expect(DEFAULT_PREVIEW_RATIO).toBe(0.65);
    expect(readPreviewRatio(memoryStorage())).toBe(DEFAULT_PREVIEW_RATIO);
  });

  it("reads a stored ratio and ignores a malformed or out-of-range one", () => {
    expect(readPreviewRatio(memoryStorage({ [PREVIEW_WIDTH_STORAGE_KEY]: "0.4" }))).toBe(0.4);
    expect(readPreviewRatio(memoryStorage({ [PREVIEW_WIDTH_STORAGE_KEY]: "wide" }))).toBe(DEFAULT_PREVIEW_RATIO);
    expect(readPreviewRatio(memoryStorage({ [PREVIEW_WIDTH_STORAGE_KEY]: "1.5" }))).toBe(DEFAULT_PREVIEW_RATIO);
    expect(readPreviewRatio(memoryStorage({ [PREVIEW_WIDTH_STORAGE_KEY]: "0" }))).toBe(DEFAULT_PREVIEW_RATIO);
  });

  it("writes the ratio and survives a storage that throws", () => {
    const storage = memoryStorage();
    writePreviewRatio(0.5, storage);
    expect(storage.data.get(PREVIEW_WIDTH_STORAGE_KEY)).toBe("0.5");
    expect(() =>
      writePreviewRatio(0.5, {
        setItem: () => {
          throw new Error("quota");
        },
      }),
    ).not.toThrow();
  });

  it("keeps both the pane and the chat above their minimum widths", () => {
    const width = 2000;
    expect(clampPreviewRatio(0.05, width)).toBeCloseTo(MIN_PREVIEW_PX / width);
    expect(clampPreviewRatio(0.99, width)).toBeCloseTo((width - MIN_CHAT_PX) / width);
    expect(clampPreviewRatio(0.5, width)).toBe(0.5);
  });

  it("gives the pane its minimum when the area cannot fit both minimums", () => {
    expect(clampPreviewRatio(0.65, 500)).toBeCloseTo(MIN_PREVIEW_PX / 500);
  });

  it("turns the pointer position into the share of the area right of it", () => {
    const area = { left: 100, width: 1000 };
    expect(ratioFromPointer(area, 500)).toBeCloseTo(0.6);
    expect(ratioFromPointer(area, 1090)).toBeCloseTo(MIN_PREVIEW_PX / 1000);
  });
});
