import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";

const legacy = vi.hoisted(() => ({ GlobalWorkerOptions: { workerSrc: "" } }));
vi.mock("pdfjs-dist/legacy/build/pdf.mjs", () => legacy);
vi.mock("pdfjs-dist/legacy/build/pdf.worker.min.mjs?url", () => ({ default: "/legacy.worker.js" }));

import { loadPdfJs } from "./pdfjs";

/** Every non-test source file under `dir`. */
function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.(ts|tsx)$/.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
  });
}

describe("loadPdfJs", () => {
  it("loads the legacy build and its worker", async () => {
    const pdfjs = await loadPdfJs();
    expect(pdfjs.GlobalWorkerOptions).toBe(legacy.GlobalWorkerOptions);
    expect(legacy.GlobalWorkerOptions.workerSrc).toBe("/legacy.worker.js");
  });

  // The modern build calls JavaScript built-ins (Math.sumPrecise,
  // Map.prototype.getOrInsertComputed, Uint8Array.fromBase64) that older
  // system webviews lack, so every PDF failed to open there.
  it("is the only way the app loads pdf.js, always the legacy build", () => {
    const modern = /(from\s+|import\(\s*)["']pdfjs-dist(?!\/legacy\/)/;
    const offenders = sources(join(__dirname, "..")).filter((path) => modern.test(readFileSync(path, "utf8")));
    expect(offenders).toEqual([]);
  });
});
