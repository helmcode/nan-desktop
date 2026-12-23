// What the core says about a plugin of a project that has to be approved
// (src-tauri/src/plugins/diff.rs), and the pure helpers of its screen.

import type { AuthKind } from "../connectors/types";
import type { Approval, SkillView } from "./types";

/** A connector as the plugin describes it. */
export interface ConnectorSpec {
  name: string;
  url: string;
  auth: AuthKind;
}

export interface ReviewedFile {
  path: string;
  role: "manifest" | "skill" | "script" | "other";
  bytes: number;
  /** Null for a binary file or one too long to show. */
  text: string | null;
}

export type Change = "new" | "modified" | "removed" | "unchanged";

export type FileChange = { path: string; change: Change } & (
  | { body: "text"; diff: string; added: number; removed: number }
  | { body: "size"; before: number | null; after: number | null }
);

export type PieceChange =
  | {
      kind: "connector";
      slug: string;
      name: string;
      change: Change;
      before: ConnectorSpec | null;
      after: ConnectorSpec | null;
    }
  | { kind: "skill"; name: string; title: string; change: Change; files: FileChange[] };

export interface Changes {
  /** The connectors that now go somewhere else. */
  urls: { connector: string; name: string; before: string; after: string }[];
  /** Every piece, before or now, also the ones that did not change. */
  pieces: PieceChange[];
  /** The files that changed and are not of a skill. */
  files: FileChange[];
}

/** A skill as its files have it. */
export type ReviewedSkill = Omit<SkillView, "id">;

export interface Review {
  dir: string;
  /** To send back to approve exactly this. */
  sha256: string;
  status: Approval;
  name: string;
  description: string | null;
  connectors: Record<string, ConnectorSpec>;
  skills: ReviewedSkill[];
  files: ReviewedFile[];
  /** Null shows the whole plugin, as the first time. */
  changes: Changes | null;
}

/** Characters that change how the text around them reads, or that do not show:
 *  controls, marks of direction, spaces without width, fillers and tags. The
 *  joiners stay, since emoji and some languages need them. */
const HIDDEN =
  /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u00ad\u061c\u115f\u1160\u180e\u200b\u200e\u200f\u202a-\u202e\u2060-\u2064\u2066-\u206f\u3164\ufeff\uffa0\u{e0000}-\u{e007f}]/gu;

/** Variation selectors with the Latin letter or space before them. One alone
 *  after an emoji or an ideogram picks how it is drawn; the rest hide text. */
const SELECTORS = /([\sA-Za-z]?)([\ufe00-\ufe0f\u{e0100}-\u{e01ef}]+)/gu;

/** `characters` written by their codes. */
const codes = (characters: string): string =>
  Array.from(characters, (one) => {
    const code = (one.codePointAt(0) ?? 0).toString(16).toUpperCase();
    return `[U+${code.padStart(4, "0")}]`;
  }).join("");

/** `text` with its hidden characters written by their code. */
export function visible(text: string): string {
  return text
    .replace(HIDDEN, codes)
    .replace(SELECTORS, (found: string, before: string, selectors: string) =>
      before === "" && Array.from(selectors).length === 1 ? found : before + codes(selectors),
    );
}

/** `value` with every text in it as it has to be read: nothing can look like
 *  something else. */
export function readable<T>(value: T): T {
  return JSON.parse(
    JSON.stringify(value, (_, one: unknown) => (typeof one === "string" ? visible(one) : one)),
  ) as T;
}

/** The files of a skill, apart from the instructions the screen shows. */
export function filesOf(review: Pick<Review, "files">, skill: string): ReviewedFile[] {
  const folder = `skills/${skill}/`;
  return review.files.filter(
    ({ path, role }) => path.startsWith(folder) && path !== `${folder}SKILL.md` && role !== "other",
  );
}

export interface DiffLine {
  kind: "added" | "removed" | "same" | "skip";
  text: string;
}

/** The lines of a unified diff, without the two that name the file. Those
 *  that it leaves out before each change are one `skip`. */
export function diffLines(diff: string): DiffLine[] {
  const lines = diff.split("\n").slice(2);
  if (lines[lines.length - 1] === "") lines.pop();
  if (/^@@ -[01][, ]/.test(lines[0] ?? "")) lines.shift();
  return lines.map((line) => {
    if (line.startsWith("@@")) return { kind: "skip", text: line };
    const kind = line.startsWith("+") ? "added" : line.startsWith("-") ? "removed" : "same";
    return { kind, text: line.slice(1) };
  });
}
