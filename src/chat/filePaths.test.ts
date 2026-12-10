import { describe, expect, it } from "vitest";
import { messageFiles } from "./filePaths";

describe("messageFiles (chips come only from the reply's artifacts)", () => {
  const DL = "/Users/ana/Downloads";

  it("shows a recorded file as a chip even when the reply never names it", () => {
    const files = messageFiles([{ path: `${DL}/informe-bbva/index.html`, kind: "file" }]);
    expect(files.chips).toEqual([`${DL}/informe-bbva/index.html`]);
    expect(files.images).toEqual([]);
  });

  it("keeps recording order and drops duplicates", () => {
    const files = messageFiles([
      { path: `${DL}/informe-bbva/index.html`, kind: "file" },
      { path: `${DL}/informe-bbva/informe.pdf`, kind: "file" },
      { path: `${DL}/informe-bbva/index.html`, kind: "file" },
    ]);
    expect(files.chips).toEqual([`${DL}/informe-bbva/index.html`, `${DL}/informe-bbva/informe.pdf`]);
  });

  it("keeps a path with spaces whole", () => {
    expect(messageFiles([{ path: `${DL}/probando desktop/report.md`, kind: "file" }]).chips).toEqual([
      `${DL}/probando desktop/report.md`,
    ]);
  });

  it("splits generated images out to render inline", () => {
    const files = messageFiles([{ path: "/data/images/1.png", kind: "image" }]);
    expect(files.images).toEqual(["/data/images/1.png"]);
    expect(files.chips).toEqual([]);
  });

  it("shows nothing for rows without artifacts", () => {
    expect(messageFiles(undefined)).toEqual({ chips: [], images: [], videos: [] });
  });
});
