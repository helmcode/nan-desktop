// Skills: the types and the pure helpers that the plugin dialogs and the
// composer's "/" picker share.
//
// The Rust core owns the store and the validation (src-tauri/src/skills);
// the checks here only give the user an early, localized answer. A skill is
// TEXT: turning it on only sends its id with `chat_send`, and the core adds
// its instructions to that reply's context as a delimited block. It never
// touches tools, folders, approvals or the model.

import type { Strings } from "../i18n";

export type ReferenceFile = { name: string; content: string };

/** A file of a skill other than its SKILL.md, with its size. */
export type SkillFileEntry = { path: string; bytes: number; binary: boolean };

export type Skill = {
  id: string;
  /** Generated agentskills name (slug). Never shown to the user. */
  name: string;
  title: string;
  description: string;
  instructions: string;
  references: ReferenceFile[];
  created_at: number;
  updated_at: number;
  /** The plugin it is part of. `title` is null when it would only repeat the
   *  skill's. */
  plugin?: { key: string; name: string; title: string | null };
};

/** What a person writes in a skill. */
export type SkillInput = Pick<Skill, "title" | "description" | "instructions">;

/** What the form starts from when a chat is saved. */
export type SkillDraft = SkillInput & {
  /** The model wrote it (save_chat_as_skill), not the template. */
  distilled?: boolean;
};

const MAX_SKILL_MD_BYTES = 64 * 1024;
export const MAX_TITLE_CHARS = 120;
const MAX_DESCRIPTION_CHARS = 1024;

/** Generous room for the generated frontmatter around the instructions. */
const FRONTMATTER_ROOM = MAX_DESCRIPTION_CHARS + 64;

// --------------------------------------------------------------- drafts --

/**
 * "Save as skill" on a conversation: the instructions start from the
 * conversation's first system or user message, for the user to review.
 */
export function preloadFromConversation(messages: ReadonlyArray<{ role: string; content: string }>): string {
  const first = messages.find((m) => (m.role === "system" || m.role === "user") && m.content.trim().length > 0);
  return first ? first.content.trim() : "";
}

export function draftFromConversation(messages: ReadonlyArray<{ role: string; content: string }>): SkillDraft {
  return { title: "", description: "", instructions: preloadFromConversation(messages) };
}

/** What the core sends on `chat://skill_draft` (tools/save_skill.rs). */
export type DistilledDraft = { title: string; description: string; instructions: string };

/**
 * R19-A: the `chat://skill_draft` payload, checked field by field. The core
 * validates the draft, but this is the renderer's trust boundary: a payload
 * of another shape (an older or newer core, a corrupted event) is dropped
 * here, so nothing downstream (the save form renders `title.trim()`,
 * `cleanTitle(title)`...) can throw during render and take the window down.
 * Null means "ignore the event"; the template fallback still opens.
 */
export function parseSkillDraftEvent(payload: unknown): { conversationId: number; draft: DistilledDraft } | null {
  if (typeof payload !== "object" || payload === null) return null;
  const { conversation_id: conversationId, draft } = payload as Record<string, unknown>;
  if (typeof conversationId !== "number" || !Number.isSafeInteger(conversationId)) return null;
  if (typeof draft !== "object" || draft === null) return null;
  const { title, description, instructions } = draft as Record<string, unknown>;
  if (typeof title !== "string" || typeof description !== "string" || typeof instructions !== "string") return null;
  return { conversationId, draft: { title, description, instructions } };
}

/** A draft the model distilled with `save_chat_as_skill`, for the save form. */
export function draftFromDistilled(draft: DistilledDraft): SkillDraft {
  return { ...draft, distilled: true };
}

/**
 * Round 15 (F4): the form a finished turn opens. The model's distilled
 * draft wins; when "Save as skill" asked for one and the model never called
 * the tool (or the turn failed), the deterministic template is the
 * fallback; otherwise nothing opens.
 */
export function settleSkillDraft(
  distilled: DistilledDraft | undefined,
  awaiting: boolean,
  messages: ReadonlyArray<{ role: string; content: string }>,
): SkillDraft | null {
  if (distilled) return draftFromDistilled(distilled);
  return awaiting ? draftFromConversation(messages) : null;
}

// ------------------------------------------------- per-conversation state --

/** The skill turned on per conversation key (the blank chat has its own). */
export type ActiveSkills = ReadonlyMap<number, string>;

/** The skill on in `key`, if it still exists. */
export function activeSkillFor(active: ActiveSkills, key: number, skills: readonly Skill[]): Skill | null {
  const id = active.get(key);
  return id === undefined ? null : (skills.find((skill) => skill.id === id) ?? null);
}

/** Turn a skill on (an id) or off (null) for `key`. */
export function withActiveSkill(active: ActiveSkills, key: number, id: string | null): Map<number, string> {
  const next = new Map(active);
  if (id === null) next.delete(key);
  else next.set(key, id);
  return next;
}

/** The blank chat's skill moves to the conversation row created for it. */
export function adoptActiveSkill(active: ActiveSkills, from: number, to: number): ActiveSkills {
  const id = active.get(from);
  if (id === undefined) return active;
  const next = new Map(active);
  next.delete(from);
  next.set(to, id);
  return next;
}

// ------------------------------------------------------------ the picker --

/**
 * The "/" picker query: the composer starts with "/" and the rest is one
 * word so far ("/inf" -> "inf", "/" -> ""). Anything else is a message.
 */
export function slashQuery(text: string): string | null {
  if (!text.startsWith("/")) return null;
  const rest = text.slice(1);
  if (/\s/.test(rest)) return null;
  return rest;
}

/** Lowercase without accents, so "revision" finds "Revisión". */
export function fold(text: string): string {
  return text
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase();
}

/** Skills whose title, description, name or plugin contain the query. */
export function filterSkills(skills: readonly Skill[], query: string): Skill[] {
  const q = fold(query.trim());
  if (!q) return [...skills];
  return skills.filter((skill) => [skill.title, skill.description, skill.name, skill.plugin?.name ?? ""].some((field) => fold(field).includes(q)));
}

// ------------------------------------------------------------ validation --

const encoder = new TextEncoder();

export function byteLength(text: string): number {
  return encoder.encode(text).length;
}

/** The early, client-side check of the form (the core checks again). */
export function checkDraft(draft: SkillInput): CoreError | null {
  const title = draft.title.trim();
  if (!title) return { code: "title_empty" };
  if ([...title].length > MAX_TITLE_CHARS) return { code: "title_too_long" };
  const description = draft.description.trim();
  if (!description) return { code: "description_empty" };
  if ([...description].length > MAX_DESCRIPTION_CHARS) return { code: "description_too_long" };
  const instructions = draft.instructions.trim();
  if (!instructions) return { code: "instructions_empty" };
  if (byteLength(instructions) > MAX_SKILL_MD_BYTES - FRONTMATTER_ROOM) return { code: "too_large" };
  return null;
}

// --------------------------------------------------------------- errors --

/** The core's refusal, or a problem of the form in the same shape. */
export type CoreError = { code: string; path?: string };

function asCoreError(err: unknown): CoreError | null {
  if (err && typeof err === "object" && typeof (err as CoreError).code === "string") return err as CoreError;
  return null;
}

/** A file size for the files list: B, KB or MB. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The limits of a skill folder, the same as `src-tauri/src/skills/layout.rs`. */
export const FOLDER_LIMITS = {
  files: 100,
  skillBytes: 8 * 1024 * 1024,
  textBytes: 256 * 1024,
  imageBytes: 2 * 1024 * 1024,
  depth: 3,
} as const;

/** The extensions each folder of a skill allows, as in `layout.rs`. */
export const FOLDER_EXTENSIONS = {
  references: ["md", "txt", "json", "yaml", "yml", "csv"],
  scripts: ["py", "sh", "bash", "js", "mjs", "cjs", "ts", "sql"],
  assets: ["md", "txt", "json", "yaml", "yml", "csv", "html", "css", "xml", "png", "jpg", "jpeg", "gif", "webp"],
} as const;

/** A size limit as people write it: whole MB, else whole KB. */
function limitText(bytes: number): string {
  const mb = 1024 * 1024;
  return bytes % mb === 0 ? `${bytes / mb} MB` : `${Math.round(bytes / 1024)} KB`;
}

function extensionList(extensions: readonly string[]): string {
  return extensions.map((ext) => `.${ext}`).join(", ");
}

/** Localized text for a refused folder flow (an import, "Add files"): the
 *  folder's limits, its allowed files, and every file by its full path. */
export function folderErrorText(t: Strings, err: unknown): string {
  const e = t.skills.errors;
  const core = asCoreError(err);
  if (!core) return e.generic;
  const path = core.path ?? "";
  switch (core.code) {
    case "too_many_files":
      return e.folderTooManyFiles(FOLDER_LIMITS.files);
    case "bundle_too_large":
      return e.folderTooLarge(limitText(FOLDER_LIMITS.skillBytes));
    case "file_too_large":
      return path === "SKILL.md"
        ? e.skillMdTooLarge(limitText(MAX_SKILL_MD_BYTES))
        : e.folderFileTooLarge(path, limitText(FOLDER_LIMITS.textBytes), limitText(FOLDER_LIMITS.imageBytes));
    case "path_invalid":
      return path === "SKILL.md" ? e.noSkillMd : e.folderNotAllowed(path, FOLDER_LIMITS.depth);
    case "path_not_nfc":
      return e.folderNotAllowed(path, FOLDER_LIMITS.depth);
    case "extension_not_allowed":
      return `${e.folderNotAllowed(path, FOLDER_LIMITS.depth)} ${e.folderExtensions(
        extensionList(FOLDER_EXTENSIONS.references),
        extensionList(FOLDER_EXTENSIONS.scripts),
        extensionList(FOLDER_EXTENSIONS.assets),
      )}`;
    case "name_invalid":
      return e.nameInvalid;
    default:
      return coreErrorText(t, core, path);
  }
}

function baseName(path: string): string {
  const slash = path.lastIndexOf("/");
  return slash >= 0 ? path.slice(slash + 1) : path;
}

/** Localized text for a form problem, a file problem or a core refusal. */
export function skillErrorText(t: Strings, err: unknown): string {
  const core = asCoreError(err);
  if (!core) return t.skills.errors.generic;
  return coreErrorText(t, core, baseName(core.path ?? ""));
}

/** The text for `core`, naming its file `name`. */
function coreErrorText(t: Strings, core: CoreError, name: string): string {
  const e = t.skills.errors;
  switch (core.code) {
    case "title_empty":
      return e.titleEmpty;
    case "title_too_long":
      return e.titleTooLong;
    case "description_empty":
      return e.descriptionEmpty;
    case "description_too_long":
      return e.descriptionTooLong;
    case "instructions_empty":
      return e.instructionsEmpty;
    case "too_large":
      return e.tooLarge;
    case "bundle_too_large":
      return e.bundleTooLarge;
    case "too_many_files":
      return e.tooManyFiles;
    case "secret_detected":
      return e.secretDetected(core.path ?? "SKILL.md");
    case "file_too_large":
      if (core.path === "SKILL.md") return e.tooLarge;
      return /^(scripts|assets)\//.test(core.path ?? "")
        ? e.folderFileTooLarge(core.path ?? name, limitText(FOLDER_LIMITS.textBytes), limitText(FOLDER_LIMITS.imageBytes))
        : e.fileTooLarge(name);
    case "contains_bom":
      return e.bom(name);
    case "content_mismatch":
      return e.contentMismatch(name);
    case "not_shareable":
      return e.notShareable;
    case "archive_invalid":
      return e.archiveInvalid;
    case "front_matter_invalid":
      return e.frontMatterInvalid;
    case "extension_not_allowed":
      return e.extension(name);
    case "not_utf8":
    case "contains_nul":
      return e.notText(name);
    case "duplicate_file":
      return e.duplicate(name);
    case "path_invalid":
    case "path_not_nfc":
      return e.fileInvalid(name);
    case "not_found":
      return e.notFound;
    default:
      return e.generic;
  }
}
