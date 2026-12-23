import { describe, expect, it } from "vitest";
import { STRINGS, type Locale } from "../i18n";
import { shareFailureText } from "../skills/SkillsView";
import { fromOthers, inUse, sharedByUser, sourceOf, usageOf } from "./teamAdapter";
import { teamWording } from "./teamWording";
import { plugin, skill, teamRow, teamView } from "./testData";

describe("the team library as plugins", () => {
  it("lists those of others that are served, featured first, apart from the user's", () => {
    const view = teamView([
      teamRow(),
      teamRow({ id: "star", featured: true }),
      teamRow({ id: "gone", status: "hidden", approved_sha256: null }),
      teamRow({ id: "own", mine: true, status: "rejected", approved_sha256: null }),
    ]);
    expect(fromOthers(view).map(({ id }) => id)).toEqual(["star", "t1"]);
    expect(sharedByUser(view).map(({ id }) => id)).toEqual(["own"]);
    expect(fromOthers(view)[1]).toMatchObject({ name: "Releases", publisher: "Ana" });
  });

  it("tells where one is used, if it is on and if its files are here", () => {
    const [releases] = fromOthers(teamView([teamRow()]));
    expect(usageOf(teamView([teamRow()]), releases)).toBeNull();
    expect(usageOf(teamView([teamRow()], { adopted: ["t1"] }), releases)).toEqual({
      projects: null,
      enabled: true,
      ready: true,
    });
    const limited = teamView([teamRow()], { adopted: ["t1"], project_ids: { t1: ["web"] }, disconnected: ["t1"], cached: {} });
    expect(usageOf(limited, releases)).toEqual({ projects: ["web"], enabled: false, ready: false });
  });

  it("counts the user's own copy instead of the one they shared", () => {
    const own = plugin({ skills: [skill({ id: "s1" })] });
    const view = teamView([teamRow({ mine: true })], {
      adopted: ["t1"],
      links: { s1: { remote_id: "t1", sha: "x", local_updated_at: 1 } },
    });
    expect(sourceOf(view, sharedByUser(view)[0].id, [own])).toBe(own);
    expect(inUse(view, [own])).toEqual([]);
    expect(inUse(view, [])).toHaveLength(1);
  });
});

// Texts of the Skills section only.
const LIBRARY = ["tabsLabel", "linkedCopy", "duplicate", "duplicateLabel", "duplicated", "back", "editOwnLabel",
  "intro", "empty", "notLive", "pendingHint", "pendingOrgFromPeople"];

// Why the core or the library refuses the files of a plugin.
const REFUSALS = [
  "title_empty",
  "title_too_long",
  "description_empty",
  "description_too_long",
  "instructions_empty",
  "too_large",
  "bundle_too_large",
  "too_many_files",
  "secret_detected",
  "file_too_large",
  "contains_bom",
  "content_mismatch",
  "not_shareable",
  "front_matter_invalid",
  "extension_not_allowed",
  "not_utf8",
  "duplicate_file",
  "path_invalid",
  "not_found",
  "io",
];

describe("the wording of the team screens", () => {
  it.each(["es", "en"] satisfies Locale[])("never calls a plugin a skill (%s)", (locale) => {
    const strings = teamWording(STRINGS[locale], locale);
    const { team } = strings.skills;
    const shown = Object.entries(team).flatMap(([key, text]) => (LIBRARY.includes(key) ? [] : [text]));
    const refused = REFUSALS.map((code) => {
      const reason = { code, path: "references/a.md" };
      return shareFailureText(strings, { problem: "invalid", reason, detail: null }).text;
    });
    const texts = [...shown, ...refused].map((text: unknown) =>
      typeof text === "function" ? String(text("1", "2")) : JSON.stringify(text),
    );
    expect(texts.filter((text) => /skill(?!\.md)/i.test(text))).toEqual([]);
  });
});
