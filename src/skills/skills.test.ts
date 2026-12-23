// Skills: the pure helpers behind the composer picker, "Save as skill" and the
// texts of what the core refuses.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { en } from "../i18n/en";
import { es } from "../i18n/es";
import {
  FOLDER_EXTENSIONS,
  FOLDER_LIMITS,
  parseSkillDraftEvent,
  activeSkillFor,
  adoptActiveSkill,
  checkDraft,
  draftFromConversation,
  draftFromDistilled,
  filterSkills,
  fold,
  folderErrorText,
  formatBytes,
  preloadFromConversation,
  settleSkillDraft,
  skillErrorText,
  slashQuery,
  withActiveSkill,
  type Skill,
} from "./skills";

function skill(id: string, title: string, extra: Partial<Skill> = {}): Skill {
  return {
    id,
    name: title.toLowerCase().replace(/[^a-z0-9]+/g, "-"),
    title,
    description: `${title} description`,
    instructions: `${title} instructions`,
    references: [],
    created_at: 1,
    updated_at: 1,
    ...extra,
  };
}

describe("the / picker query", () => {
  it("is the word typed after a leading slash", () => {
    expect(slashQuery("/")).toBe("");
    expect(slashQuery("/inf")).toBe("inf");
    expect(slashQuery("/Revisión")).toBe("Revisión");
  });

  it("is null for anything that is a message", () => {
    expect(slashQuery("")).toBeNull();
    expect(slashQuery("hello")).toBeNull();
    expect(slashQuery(" /inf")).toBeNull();
    expect(slashQuery("/inf now")).toBeNull();
    expect(slashQuery("/inf\n")).toBeNull();
  });

  it("filters by title, description or name, ignoring case and accents", () => {
    const list = [skill("a", "Revisión de código"), skill("b", "Informe semanal", { description: "Weekly notes" })];
    expect(fold("Revisión")).toBe("revision");
    expect(filterSkills(list, "").map((s) => s.id)).toEqual(["a", "b"]);
    expect(filterSkills(list, "REVISION").map((s) => s.id)).toEqual(["a"]);
    expect(filterSkills(list, "weekly").map((s) => s.id)).toEqual(["b"]);
    expect(filterSkills(list, "informe-sem").map((s) => s.id)).toEqual(["b"]);
    expect(filterSkills(list, "nothing")).toEqual([]);
  });
});

describe("Save as skill (preload)", () => {
  it("starts from the conversation's first system or user message", () => {
    expect(
      preloadFromConversation([
        { role: "assistant", content: "Hi!" },
        { role: "user", content: "  Write the weekly report from these notes.  " },
        { role: "user", content: "second" },
      ]),
    ).toBe("Write the weekly report from these notes.");
    expect(preloadFromConversation([{ role: "system", content: "Be formal." }, { role: "user", content: "x" }])).toBe(
      "Be formal.",
    );
    expect(preloadFromConversation([{ role: "user", content: "  " }, { role: "user", content: "real" }])).toBe("real");
    expect(preloadFromConversation([])).toBe("");
  });
});

describe("form checks", () => {
  const ok = { title: "T", description: "D", instructions: "I" };

  it("accepts a complete form", () => {
    expect(checkDraft(ok)).toBeNull();
  });

  it("asks for every field", () => {
    expect(checkDraft({ ...ok, title: " " })).toEqual({ code: "title_empty" });
    expect(checkDraft({ ...ok, description: "" })).toEqual({ code: "description_empty" });
    expect(checkDraft({ ...ok, instructions: "\n" })).toEqual({ code: "instructions_empty" });
    expect(checkDraft({ ...ok, title: "t".repeat(121) })).toEqual({ code: "title_too_long" });
    expect(checkDraft({ ...ok, description: "d".repeat(1025) })).toEqual({ code: "description_too_long" });
  });

  it("rejects 100 KiB of instructions", () => {
    expect(checkDraft({ ...ok, instructions: "a".repeat(100 * 1024) })).toEqual({ code: "too_large" });
  });
});

describe("per-conversation active skill", () => {
  const list = [skill("a", "A"), skill("b", "B")];

  it("turns a skill on and off for one conversation only", () => {
    let active = withActiveSkill(new Map(), 7, "a");
    expect(activeSkillFor(active, 7, list)?.id).toBe("a");
    expect(activeSkillFor(active, 8, list)).toBeNull();
    active = withActiveSkill(active, 7, null);
    expect(activeSkillFor(active, 7, list)).toBeNull();
  });

  it("the blank chat's skill moves to its new row", () => {
    const active = adoptActiveSkill(withActiveSkill(new Map(), -1, "b"), -1, 12);
    expect(activeSkillFor(active, 12, list)?.id).toBe("b");
    expect(activeSkillFor(active, -1, list)).toBeNull();
    const none = new Map<number, string>();
    expect(adoptActiveSkill(none, -1, 12)).toBe(none);
  });

  it("a deleted or unknown skill is never active", () => {
    const active = withActiveSkill(new Map(), 7, "a");
    expect(activeSkillFor(active, 7, [list[1]])).toBeNull();
  });
});

describe("error texts", () => {
  it("round 14: secret_detected names the file in en and es, defaulting to SKILL.md", () => {
    expect(skillErrorText(en, { code: "secret_detected", path: "references/a.md" })).toBe(
      en.skills.errors.secretDetected("references/a.md"),
    );
    expect(skillErrorText(es, { code: "secret_detected", path: "references/a.md" })).toBe(
      es.skills.errors.secretDetected("references/a.md"),
    );
    expect(skillErrorText(en, { code: "secret_detected" })).toBe(
      en.skills.errors.secretDetected("SKILL.md"),
    );
    expect(skillErrorText(es, { code: "secret_detected" })).toBe(
      es.skills.errors.secretDetected("SKILL.md"),
    );
    // The equality above would also hold if the template dropped its
    // placeholder; these pin the file name in the rendered text.
    expect(skillErrorText(en, { code: "secret_detected", path: "references/a.md" })).toContain("references/a.md");
    expect(skillErrorText(es, { code: "secret_detected", path: "references/a.md" })).toContain("references/a.md");
    expect(skillErrorText(en, { code: "secret_detected" })).toContain("SKILL.md");
    expect(skillErrorText(es, { code: "secret_detected" })).toContain("SKILL.md");
  });

  it("localizes the core's refusals and the local problems", () => {
    expect(skillErrorText(en, { code: "file_too_large", path: "SKILL.md" })).toBe(en.skills.errors.tooLarge);
    expect(skillErrorText(en, { code: "file_too_large", path: "references/a.md" })).toBe(
      en.skills.errors.fileTooLarge("a.md"),
    );
    expect(skillErrorText(en, { code: "extension_not_allowed", path: "references/x.sh" })).toBe(
      en.skills.errors.extension("x.sh"),
    );
    expect(skillErrorText(es, { code: "bundle_too_large" })).toBe(es.skills.errors.bundleTooLarge);
    expect(skillErrorText(es, { code: "not_found" })).toBe(es.skills.errors.notFound);
    expect(skillErrorText(en, new Error("boom"))).toBe(en.skills.errors.generic);
    expect(skillErrorText(en, { code: "something_new" })).toBe(en.skills.errors.generic);
  });
});

describe("save-as-skill drafts (round 15/F4)", () => {
  const rows = [
    { role: "assistant", content: "Hi" },
    { role: "user", content: "Summarize my notes weekly" },
  ];
  const distilled = { title: "T", description: "D. Use when: x.", instructions: "1. Step." };

  it("the model's draft prefills every field and is marked as distilled", () => {
    expect(draftFromDistilled(distilled)).toEqual({
      title: "T",
      description: "D. Use when: x.",
      instructions: "1. Step.",
      distilled: true,
    });
  });

  it("settles to the model's draft, else the template when asked, else nothing", () => {
    expect(settleSkillDraft(distilled, true, rows)).toEqual(draftFromDistilled(distilled));
    expect(settleSkillDraft(distilled, false, rows)).toEqual(draftFromDistilled(distilled));
    expect(settleSkillDraft(undefined, true, rows)).toEqual(draftFromConversation(rows));
    expect(settleSkillDraft(undefined, true, rows)?.distilled).toBeUndefined();
    expect(settleSkillDraft(undefined, false, rows)).toBeNull();
  });

  it("has the request and the review hint in both languages", () => {
    expect(en.skills.distillPrompt).toBe("Save this conversation as a reusable skill.");
    expect(es.skills.distillPrompt).toBe("Guarda esta conversación como una skill reutilizable.");
    expect(en.skills.reviewHintDistilled).toContain("AI summarized");
    expect(es.skills.reviewHintDistilled).toContain("La IA ha resumido");
  });
});

describe("R19-A: the chat://skill_draft payload is parsed defensively", () => {
  const good = { conversation_id: 7, draft: { title: "T", description: "D", instructions: "1. Step." } };

  it("a well-formed payload passes through", () => {
    expect(parseSkillDraftEvent(good)).toEqual({
      conversationId: 7,
      draft: { title: "T", description: "D", instructions: "1. Step." },
    });
  });

  it("extra fields are dropped, never forwarded to the form", () => {
    const parsed = parseSkillDraftEvent({ ...good, draft: { ...good.draft, html: "<img onerror>" } });
    expect(parsed?.draft).toEqual(good.draft);
  });

  it.each([
    ["null", null],
    ["a string", "draft"],
    ["an array", []],
    ["no draft", { conversation_id: 7 }],
    ["a null draft", { conversation_id: 7, draft: null }],
    ["a string id", { ...good, conversation_id: "7" }],
    ["a fractional id", { ...good, conversation_id: 7.5 }],
    ["a NaN id", { ...good, conversation_id: Number.NaN }],
    ["a missing title", { ...good, draft: { description: "D", instructions: "I" } }],
    ["a numeric description", { ...good, draft: { ...good.draft, description: 42 } }],
    ["object instructions", { ...good, draft: { ...good.draft, instructions: { text: "I" } } }],
    ["the tool's own arg names", { conversation_id: 7, draft: { name: "T", description: "D", instructions: "I" } }],
  ])("%s is ignored without throwing", (_label, payload) => {
    expect(() => parseSkillDraftEvent(payload)).not.toThrow();
    expect(parseSkillDraftEvent(payload)).toBeNull();
  });

  it("a parsed draft always renders: every form field is a string", () => {
    const parsed = parseSkillDraftEvent(good);
    const form = settleSkillDraft(parsed?.draft, true, []);
    expect(typeof form?.title.trim()).toBe("string");
    expect(typeof form?.description.trim()).toBe("string");
    expect(typeof form?.instructions.trim()).toBe("string");
  });
});

describe("Folder refusals", () => {
  it("have their own text in every language", () => {
    for (const t of [en, es]) {
      const texts = [
        skillErrorText(t, { code: "contains_bom", path: "references/a.md" }),
        skillErrorText(t, { code: "content_mismatch", path: "assets/a.png" }),
        skillErrorText(t, { code: "not_shareable" }),
        skillErrorText(t, { code: "archive_invalid" }),
        skillErrorText(t, { code: "file_too_large", path: "scripts/big.py" }),
        skillErrorText(t, { code: "front_matter_invalid" }),
        folderErrorText(t, { code: "bundle_too_large" }),
      ];
      for (const text of texts) expect(text).not.toBe(t.skills.errors.generic);
      expect(texts[4]).toBe(t.skills.errors.folderFileTooLarge("scripts/big.py", "256 KB", "2 MB"));
      expect(skillErrorText(t, { code: "bundle_too_large" })).toBe(t.skills.errors.bundleTooLarge);
    }
  });

  it("use the folder limits, not the form's, and full paths", () => {
    expect(folderErrorText(en, { code: "too_many_files" })).toBe("A skill can have up to 100 files.");
    expect(folderErrorText(en, { code: "bundle_too_large" })).toBe("The skill is too large (8 MB at most with all its files).");
    expect(folderErrorText(en, { code: "file_too_large", path: "assets/img/logo.png" })).toBe(
      "assets/img/logo.png is too large (256 KB for text files, 2 MB for images).",
    );
    expect(folderErrorText(en, { code: "file_too_large", path: "SKILL.md" })).toBe("SKILL.md is too large (64 KB at most).");
    expect(folderErrorText(en, { code: "content_mismatch", path: "assets/img/logo.png" })).toBe(
      en.skills.errors.contentMismatch("assets/img/logo.png"),
    );
    expect(folderErrorText(es, { code: "too_many_files" })).toBe("Una skill puede tener hasta 100 archivos.");
  });

  it("have their own texts for an import", () => {
    expect(folderErrorText(en, { code: "path_invalid", path: "SKILL.md" })).toBe(
      "The folder has no SKILL.md with a name and description header.",
    );
    expect(folderErrorText(en, { code: "path_invalid", path: "notes/a.md" })).toBe(
      "notes/a.md is not allowed in a skill. Only SKILL.md and files in references/, scripts/ and assets/ are, at most 3 levels deep.",
    );
    expect(folderErrorText(en, { code: "name_invalid" })).toBe(
      "The name in SKILL.md must use lowercase letters, digits and hyphens.",
    );
    expect(folderErrorText(en, { code: "extension_not_allowed", path: "references/a.exe" })).toContain(
      "references/a.exe is not allowed in a skill.",
    );
    for (const code of ["path_invalid", "name_invalid", "extension_not_allowed"]) {
      const text = folderErrorText(es, { code, path: "notes/a.md" });
      expect(text).not.toBe(es.skills.errors.generic);
      expect(text).not.toContain("adjuntar");
    }
    expect(folderErrorText(es, { code: "path_invalid", path: "SKILL.md" })).toBe(
      "La carpeta no tiene un SKILL.md con una cabecera de name y description.",
    );
  });

  it("use the same limits as the core", () => {
    const rust = readFileSync("src-tauri/src/skills/layout.rs", "utf8");
    const constant = (name: string): string => rust.match(new RegExp(`const ${name}: [^=]+= ([^;]+);`))?.[1] ?? "";
    const list = (name: string): string[] => [...constant(name).matchAll(/"([a-z]+)"/g)].map((m) => m[1]);
    expect(constant("MAX_FILES")).toBe(String(FOLDER_LIMITS.files));
    expect(constant("MAX_SEGMENTS")).toBe(String(FOLDER_LIMITS.depth));
    expect(constant("MAX_TEXT_BYTES")).toBe(`${FOLDER_LIMITS.textBytes / 1024} * 1024`);
    expect(constant("MAX_BINARY_BYTES")).toBe(`${FOLDER_LIMITS.imageBytes / (1024 * 1024)} * 1024 * 1024`);
    expect(constant("MAX_SKILL_BYTES")).toBe(`${FOLDER_LIMITS.skillBytes / (1024 * 1024)} * 1024 * 1024`);
    expect(FOLDER_EXTENSIONS.references).toEqual(list("TEXT_EXTENSIONS"));
    expect(FOLDER_EXTENSIONS.scripts).toEqual(list("SCRIPT_EXTENSIONS"));
    expect(FOLDER_EXTENSIONS.assets).toEqual([
      ...list("TEXT_EXTENSIONS"),
      ...list("ASSET_TEXT_EXTENSIONS"),
      ...list("IMAGE_EXTENSIONS"),
    ]);
  });

  it("formats sizes", () => {
    expect([formatBytes(10), formatBytes(2048), formatBytes(3 * 1024 * 1024)]).toEqual(["10 B", "2 KB", "3.0 MB"]);
  });
});
