import { describe, expect, it } from "vitest";
import { diffLines, filesOf, visible, type ReviewedFile } from "./review";
import { review } from "./testData";

describe("diffLines", () => {
  it("keeps what each line is and its text", () => {
    const diff = "--- a\n+++ b\n@@ -4,3 +4,3 @@\n same\n-old\n+new\n@@ -9 +9 @@\n+--- not a header\n";
    expect(diffLines(diff)).toEqual([
      { kind: "skip", text: "@@ -4,3 +4,3 @@" },
      { kind: "same", text: "same" },
      { kind: "removed", text: "old" },
      { kind: "added", text: "new" },
      { kind: "skip", text: "@@ -9 +9 @@" },
      { kind: "added", text: "--- not a header" },
    ]);
  });

  it("skips nothing when the change is at the start of the file", () => {
    for (const header of ["@@ -1 +1 @@", "@@ -1,2 +1,3 @@", "@@ -0,0 +1 @@"]) {
      expect(diffLines(`--- a\n+++ b\n${header}\n+new\n`)).toEqual([{ kind: "added", text: "new" }]);
    }
    expect(diffLines("--- a\n+++ b\n@@ -10 +10 @@\n+new\n")).toHaveLength(2);
  });
});

describe("filesOf", () => {
  it("gives the files of that skill that are not its instructions", () => {
    const file = (path: string, role: ReviewedFile["role"]) => ({ path, role, bytes: 1, text: "" });
    const files = [
      file("plugin.json", "manifest"),
      file("skills/minutes/SKILL.md", "skill"),
      file("skills/minutes/scripts/a.py", "script"),
      file("skills/minutes-long/notes.md", "skill"),
    ];
    expect(filesOf(review({ files }), "minutes").map(({ path }) => path)).toEqual(["skills/minutes/scripts/a.py"]);
  });
});

describe("visible", () => {
  it("writes hidden characters by their code and leaves every language alone", () => {
    expect(visible("a\u202eb\u200f\ufeff\u0007")).toBe("a[U+202E]b[U+200F][U+FEFF][U+0007]");
    expect(visible("a\u3164b\ufe01")).toBe("a[U+3164]b[U+FE01]");
    expect(visible("👍\ufe0f\u{e0101}\u{e0102}")).toBe("👍[U+FE0F][U+E0101][U+E0102]");
    for (const text of ["línea\r\n\tdos", "مرحبا بالعالم", "می\u200cخواهم", "👩\u200d💻", "❤\ufe0f", "1\ufe0f\u20e3", "葛\u{e0100}", "日本語"]) {
      expect(visible(text)).toBe(text);
    }
  });
});
