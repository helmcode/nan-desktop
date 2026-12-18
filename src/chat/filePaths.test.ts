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

it("groups only verified skill resources before counting file chips", () => {
  const paths = ["a","b","c","SKILL.md","d","e","f"];
  const files = paths.map(path => ({kind:"file" as const,path}));
  expect(messageFiles(files).chips).toEqual(["a","b","c"]);
  expect(messageFiles(files, [{path:"SKILL.md",resources:paths.slice(0,4)}]).chips)
    .toEqual(["SKILL.md","d","e"]);
});

it("keeps the manifest visible after restart even without permission to install", () => {
  for (const sep of ["/", "\\"]) {
    const files = ["work/assets/a.svg","work/references/n/b.md","work/scripts/c.py",
      "work/SKILL.md","work2/assets/b.svg","work/other.txt"].map(path =>
      ({kind:"file" as const,path:path.replaceAll("/",sep)}));
    expect(messageFiles(files).chips).toEqual(files.slice(3).map(f => f.path));
  }
});

it("does not collapse a root name used as a file or resources past the depth limit", () => {
  const paths = ["work/scripts","work/SKILL.md","work/assets/x/y/z.svg"];
  expect(messageFiles(paths.map(path => ({kind:"file",path}))).chips).toEqual(paths);
});
