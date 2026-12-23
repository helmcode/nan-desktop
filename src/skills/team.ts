// Shared skills (S4): "Share with my team" and the team library, on top of
// the local skills of S1. Helmcode only: the community profile has no orgs,
// so nothing here runs (or shows) on NaN.
//
// The session JWT never leaves the Rust core, so every library call goes
// through `skills_team_request` (a closed route allowlist: /api/auth/me and
// /api/skills[/{id}], GET /api/skills/people) and the core adds the Bearer. The sync DECISIONS live
// here (ETag / 304, purge, error states) and the core keeps the offline
// cache (app_data/skills-cache/<profile>/): the last list, its ETag, the
// skills in use, one folder per cached team bundle and the local -> shared
// links. The sync downloads no bundle on its own: "Use" downloads one and
// puts the skill in use, and the sync then keeps it on the newest version.
//
// A team skill is text exactly like a local one: "Use" sends `team:<id>` as
// the skill id and the core injects the cached bundle as the same delimited
// block, with a "Shared by <author> (team)" provenance line.

import { invoke } from "@tauri-apps/api/core";
import { startUsingTeamSkill as cacheAndStartUsing } from "./api";
import { isTeamConnected } from "./connected";
import { createSkill, fold, type ReferenceFile, type Skill } from "./skills";

/** The only tenant with orgs (and so with a team library). */
export const TEAM_PROFILE = "helmcode";
/** What `chat_send` receives as `skill_id` for a team skill. */
export const TEAM_PREFIX = "team:";
/** Background refresh of the team library while the app runs. */
export const TEAM_SYNC_INTERVAL_MS = 15 * 60 * 1000;
/**
 * Retries after a bundle round stopped early: a rate limit (429) or an
 * expired session (401) leaves the rows listed with no cached bundle, so the
 * next sync cannot wait the full refresh interval. One minute first, then
 * five, then the normal interval.
 */
export const TEAM_RETRY_DELAYS_MS = [60 * 1000, 5 * 60 * 1000] as const;
const SKILLS_PATH = "/api/skills";
const ME_PATH = "/api/auth/me";
/** The org members a skill can be shared with (everyone but the caller). */
export const PEOPLE_PATH = "/api/skills/people";
/** Most people one skill can be shared with (enterprise-api's cap). */
export const MAX_RECIPIENTS = 50;

export type TeamStatus = "pending" | "approved" | "rejected" | "hidden";

/**
 * Who a shared skill reaches: the whole org (an admin approves it first) or
 * the people the author picked (served to them at once, invisible to the
 * rest). A row from a server without audiences reads as "org".
 */
export type ShareAudience = "org" | "people";

/** One person a skill is shared with, as the author sees the row. */
export type Recipient = { user_id: string; name: string };

/** One org member the author can pick (`GET /api/skills/people`). */
export type Person = { user_id: string; name: string; email: string };

/** What a share sends besides the bundle: the audience and, for people, who. */
export type ShareTarget =
  | { audience: "org" }
  | {
      audience: "people";
      recipients: string[];
      /** Display names by id, never sent: they fill the row when the reply
       *  leaves the recipients out. */
      names?: Record<string, string>;
    };

/** One row of `GET /api/skills`. */
export type TeamMeta = {
  id: string;
  name: string;
  title: string;
  description: string;
  status: TeamStatus | string;
  featured: boolean;
  author_name: string;
  updated_at: string;
  bundle_bytes: number;
  reject_reason?: string | null;
  /** The caller authored this row (enterprise-api `mine`). */
  mine?: boolean;
  /** "org" or "people"; absent on a server without audiences (= org). */
  audience?: ShareAudience;
  /** The audience a pending submission asks for (author only): "org"
   *  while a people share waits for an admin to publish it org-wide. */
  pending_audience?: ShareAudience | null;
  /** Hash of the approved bundle: set while an approved version is served,
   *  even when a newer submission is pending again. */
  approved_sha256?: string | null;
  /** Someone shared it with the caller personally (audience "people"). */
  shared_with_me?: boolean;
  /** Who it is shared with; only the author receives it. */
  recipients?: Recipient[];
};

/**
 * A local skill that was shared: what was sent and when. `remote_name` is
 * the slug the row was first published under (the library never renames a
 * row, so every reshare must send it); links stored before round 16 lack it.
 */
export type ShareLink = { remote_id: string; remote_name?: string; sha: string; local_updated_at: number };

/** The core's cache as it stands. `cached`: id -> the updated_at it holds. */
export type CacheView = {
  etag: string | null;
  skills: TeamMeta[];
  cached: Record<string, unknown>;
  links: Record<string, ShareLink>;
  /** Team skills the user turned off for the model (absent: none). */
  disconnected?: string[];
  /** Team skills the user pressed "Use" on (absent: none). */
  adopted?: string[];
  /** A missing entry for an adopted skill means it is global. */
  project_ids?: Record<string, string[]>;
};

/** A cached team skill (View, Use, Duplicate). */
export type TeamSkill = {
  id: string;
  title: string;
  description: string;
  author_name: string;
  instructions: string;
  references: ReferenceFile[];
};

export type TeamResponse = { status: number; etag: string | null; body: unknown };

/**
 * Why the library is not (fully) usable right now:
 * - disabled: 404, the org has skills sharing off
 * - expired: 401 (or no session in the vault), the session-expired flow
 * - forbidden: 403
 * - rate_limited: 429, a gentle "wait a moment"
 * - offline: the request did not complete (the cache keeps working)
 * - invalid: the bundle failed the validator (the core's or the server's)
 * - stale: 409, the shared row changed meanwhile (hidden, no longer pending)
 * - name_taken: 409, the org already has a skill with this slug
 * - library_full: 429 skill_limit_reached, the library holds its maximum
 * - limit_reached: 429 pending_limit_reached, too many awaiting review
 * - name_mismatch: 400, the slug sent is not the row's (it never changes)
 * - recipient_not_member: 400, someone picked is no longer in the org
 * - too_many_recipients / recipients_required / recipient_is_author: 400,
 *   the people list is too long, empty, or holds the author
 * - audience_invalid: 400 invalid_audience / invalid_recipient /
 *   recipients_not_allowed (an app bug, never the user's input)
 * - generic: anything else
 */
export type TeamProblem =
  | "disabled"
  | "expired"
  | "forbidden"
  | "rate_limited"
  | "offline"
  | "invalid"
  | "stale"
  | "name_taken"
  | "library_full"
  | "limit_reached"
  | "name_mismatch"
  | "recipient_not_member"
  | "too_many_recipients"
  | "recipients_required"
  | "recipient_is_author"
  | "audience_invalid"
  | "generic";

export type TeamState = { view: CacheView; problem: TeamProblem | null };

/** When to sync again: the wait and the consecutive interrupted rounds. */
export type TeamSyncPlan = { delayMs: number; failures: number };

export const EMPTY_VIEW: CacheView = { etag: null, skills: [], cached: {}, links: {} };

// ------------------------------------------------------------------ IPC --

function request(
  profileId: string,
  method: "GET" | "POST" | "PUT" | "DELETE",
  path: string,
  body: unknown = null,
  ifNoneMatch: string | null = null,
): Promise<TeamResponse> {
  return invoke<TeamResponse>("skills_team_request", { profileId, method, path, body, ifNoneMatch });
}

export function loadCache(profileId: string): Promise<CacheView> {
  return invoke<CacheView>("skills_team_cache_load", { profileId });
}

function storeList(profileId: string, etag: string | null, skills: TeamMeta[]): Promise<CacheView> {
  return invoke<CacheView>("skills_team_cache_store_list", { profileId, etag, skills });
}

function cachePut(profileId: string, skill: WireSkill): Promise<TeamSkill> {
  return invoke<TeamSkill>("skills_team_cache_put", { profileId, skill });
}

function cacheGet(profileId: string, id: string): Promise<TeamSkill> {
  return invoke<TeamSkill>("skills_team_cache_get", { profileId, id });
}

function cacheClear(profileId: string): Promise<void> {
  return invoke<void>("skills_team_cache_clear", { profileId });
}

export function setLink(profileId: string, localId: string, link: ShareLink | null): Promise<CacheView> {
  return invoke<CacheView>("skills_team_link", { profileId, localId, link });
}

export type LocalBundle = { files: Array<{ path: string; content: string }>; sha: string };

/**
 * The canonical bundle of a local skill, generated by the core. `name`
 * overrides the SKILL.md frontmatter name (a reshare sends the row's slug,
 * which a later title edit no longer matches locally); the body is the same.
 */
export function localBundle(id: string, name?: string): Promise<LocalBundle> {
  return invoke("skills_bundle", name === undefined ? { id } : { id, name });
}

// --------------------------------------------------------------- errors --

export function problemForStatus(status: number): TeamProblem | null {
  if ((status >= 200 && status < 300) || status === 304) return null;
  switch (status) {
    case 401:
      return "expired";
    case 403:
      return "forbidden";
    case 404:
      return "disabled";
    case 429:
      return "rate_limited";
    default:
      return "generic";
  }
}

/**
 * A core refusal as a problem. The core sends `{code, detail, reason?}`
 * (skills_team.rs `TeamError`); a bare string (an older core, or Tauri's
 * own argument errors) is matched by substring so it never reads generic
 * when it does say what failed.
 */
export function problemForError(err: unknown): TeamProblem {
  const code = err && typeof err === "object" ? (err as { code?: unknown }).code : undefined;
  switch (code) {
    case "no_session":
      return "expired";
    case "offline":
    case "unavailable":
      return "offline";
    case "bundle":
      return "invalid";
    case undefined:
      break;
    default:
      return "generic";
  }
  const text = typeof err === "string" ? err : err instanceof Error ? err.message : "";
  if (/no_?session/i.test(text)) return "expired";
  if (/offline|unavailable/i.test(text)) return "offline";
  if (/bundle|not cached/i.test(text)) return "invalid";
  return "generic";
}

/** The human detail of a failure: the core's `detail`, or the raw text. */
export function parseErrorDetail(err: unknown): string | null {
  if (typeof err === "string") return err || null;
  if (err instanceof Error) return err.message || null;
  if (err && typeof err === "object") {
    const detail = (err as { detail?: unknown }).detail;
    if (typeof detail === "string" && detail) return detail;
  }
  return null;
}

/** The validator refusal (`SkillError`-shaped) carried by a bundle error. */
function bundleReason(err: unknown): { code: string; path?: string } | null {
  if (!err || typeof err !== "object") return null;
  const { code, reason } = err as { code?: unknown; reason?: unknown };
  if (code !== "bundle" || !reason || typeof reason !== "object") return null;
  return typeof (reason as { code?: unknown }).code === "string" ? (reason as { code: string; path?: string }) : null;
}

/** Longest title the library accepts (enterprise-api `maxSkillTitleRunes`,
 * mirrored by skills_team.rs `MAX_SHARED_TITLE_CHARS`). */
export const MAX_SHARED_TITLE_CHARS = 80;

/** Why a share failed: the problem, the validator reason when there is one,
 * and the raw detail for anything the UI cannot name. */
export type ShareFailure = {
  problem: TeamProblem;
  reason: { code: string; path?: string } | null;
  detail: string | null;
  /** `recipient_not_member`: who is no longer in the org (their ids). */
  recipients?: string[];
};

/** enterprise-api validation codes (internal/skills/validate.go) as the
 * core's `SkillError` codes, so one localized mapping covers both. */
const SERVER_REASONS: Record<string, string> = {
  secret_detected: "secret_detected",
  file_too_large: "file_too_large",
  bundle_too_large: "bundle_too_large",
  payload_too_large: "bundle_too_large",
  too_many_files: "too_many_files",
  duplicate_path: "duplicate_file",
  invalid_path: "path_invalid",
  invalid_layout: "path_invalid",
  missing_skill_md: "path_invalid",
  invalid_extension: "extension_not_allowed",
  invalid_encoding: "not_utf8",
  invalid_description: "description_too_long",
  invalid_title: "invalid_title",
  invalid_name: "name_invalid",
};

/** enterprise-api's audience / recipient 400 codes as share problems. */
const RECIPIENT_PROBLEMS: Record<string, TeamProblem> = {
  recipient_not_member: "recipient_not_member",
  too_many_recipients: "too_many_recipients",
  recipients_required: "recipients_required",
  recipient_is_author: "recipient_is_author",
  invalid_audience: "audience_invalid",
  invalid_recipient: "audience_invalid",
  recipients_not_allowed: "audience_invalid",
};

/** A non-2xx publish reply (`{error, detail}`) as a share failure. */
export function shareFailureForReply(status: number, body: unknown): ShareFailure {
  const reply = body && typeof body === "object" ? (body as { error?: unknown; detail?: unknown }) : {};
  const code = typeof reply.error === "string" ? reply.error : "";
  const serverDetail = typeof reply.detail === "string" ? reply.detail : "";
  const detail = [`HTTP ${status}`, code, serverDetail].filter(Boolean).join(" ");
  const mapped = SERVER_REASONS[code];
  if (mapped && (status === 400 || status === 413)) {
    // The server quotes the offending path in its detail: "\"references/a.md\" ...".
    const path = /"([^"]+)"/.exec(serverDetail)?.[1] ?? (code === "missing_skill_md" ? "SKILL.md" : undefined);
    return { problem: "invalid", reason: path ? { code: mapped, path } : { code: mapped }, detail };
  }
  if (status === 400 && code === "name_mismatch") return { problem: "name_mismatch", reason: null, detail };
  if (status === 400 && Object.prototype.hasOwnProperty.call(RECIPIENT_PROBLEMS, code)) {
    const failure: ShareFailure = { problem: RECIPIENT_PROBLEMS[code], reason: null, detail };
    const ids = (body as { recipients?: unknown } | null)?.recipients;
    if (code === "recipient_not_member" && Array.isArray(ids)) {
      failure.recipients = ids.filter((id): id is string => typeof id === "string");
    }
    return failure;
  }
  if (status === 409) {
    return { problem: code === "name_taken" ? "name_taken" : "stale", reason: null, detail };
  }
  if (status === 429 && code === "skill_limit_reached") return { problem: "library_full", reason: null, detail };
  if (status === 429 && code === "pending_limit_reached") return { problem: "limit_reached", reason: null, detail };
  if (status === 400) return { problem: "invalid", reason: null, detail };
  return { problem: problemForStatus(status) ?? "generic", reason: null, detail };
}

/** A thrown core refusal as a share failure. */
export function shareFailureForError(err: unknown): ShareFailure {
  return { problem: problemForError(err), reason: bundleReason(err), detail: parseErrorDetail(err) };
}

// ----------------------------------------------------------------- flag --

/** The enterprise-api feature flag that gates the whole library. */
export const SKILLS_SHARING_FLAG = "skills_sharing";

/**
 * The org's `skills_sharing` flag from `GET /api/auth/me`. enterprise-api
 * answers `{skillsSharing: bool, featureFlags: ["skills_sharing", ...]}`
 * (handlers/auth.go Me); either one turns it on. Legacy snake_case shapes
 * (top level or under `org`, `organization`, `features`, `flags`,
 * `feature_flags`) are still accepted. Anything else is false.
 */
export function parseSkillsSharing(body: unknown): boolean {
  if (!body || typeof body !== "object") return false;
  const me = body as Record<string, unknown>;
  if (me.skillsSharing === true || me.skills_sharing === true) return true;
  if (Array.isArray(me.featureFlags) && me.featureFlags.includes(SKILLS_SHARING_FLAG)) return true;
  for (const key of ["org", "organization", "features", "flags", "feature_flags"]) {
    const nested = me[key];
    if (nested && typeof nested === "object" && (nested as Record<string, unknown>).skills_sharing === true) {
      return true;
    }
  }
  return false;
}

/**
 * Whether the share action is enabled: helmcode AND the org flag on.
 * `null` when /api/auth/me could not answer (offline, expired, ...): the
 * flag is unknown, so the UI neither enables nor explains a disabled share.
 */
export async function fetchSkillsSharing(profileId: string): Promise<boolean | null> {
  if (profileId !== TEAM_PROFILE) return false;
  try {
    const res = await request(profileId, "GET", ME_PATH);
    return res.status === 200 ? parseSkillsSharing(res.body) : null;
  } catch {
    return null;
  }
}

// ----------------------------------------------------------------- sync --

function asMeta(value: unknown): TeamMeta | null {
  if (!value || typeof value !== "object") return null;
  const row = value as Record<string, unknown>;
  if (typeof row.id !== "string" || !row.id) return null;
  const text = (key: string): string => (typeof row[key] === "string" ? (row[key] as string) : "");
  return {
    id: row.id,
    name: text("name"),
    title: text("title") || text("name"),
    description: text("description"),
    status: text("status"),
    featured: row.featured === true,
    // enterprise-api sends `author_email` (users have no display name).
    author_name: text("author_name") || text("author_email"),
    updated_at: text("updated_at"),
    bundle_bytes: typeof row.bundle_bytes === "number" ? row.bundle_bytes : 0,
    reject_reason: typeof row.reject_reason === "string" ? row.reject_reason : null,
    mine: row.mine === true,
    audience: row.audience === "people" ? "people" : "org",
    pending_audience: row.pending_audience === "org" || row.pending_audience === "people" ? row.pending_audience : null,
    approved_sha256: typeof row.approved_sha256 === "string" && row.approved_sha256 ? row.approved_sha256 : null,
    shared_with_me: row.shared_with_me === true,
    recipients: Array.isArray(row.recipients) ? row.recipients.map(asRecipient).filter(isPresent) : [],
  };
}

function isPresent<T>(value: T | null): value is T {
  return value !== null;
}

function asRecipient(value: unknown): Recipient | null {
  if (!value || typeof value !== "object") return null;
  const row = value as Record<string, unknown>;
  if (typeof row.user_id !== "string" || !row.user_id) return null;
  return { user_id: row.user_id, name: typeof row.name === "string" ? row.name : "" };
}

function asPerson(value: unknown): Person | null {
  if (!value || typeof value !== "object") return null;
  const row = value as Record<string, unknown>;
  if (typeof row.user_id !== "string" || !row.user_id) return null;
  const text = (key: string): string => (typeof row[key] === "string" ? (row[key] as string) : "");
  return { user_id: row.user_id, name: text("name"), email: text("email") };
}

/** How many members one `GET /api/skills/people` asks for (the server's max). */
export const PEOPLE_PAGE = 200;

/** A page of members and how many match in total. */
export type PeoplePage = { people: Person[]; total: number };

/**
 * `GET /api/skills/people` -> `{people: [...], total}` (a bare array is
 * accepted too). `null` for a body of another shape. A missing total is
 * the count received.
 */
export function parsePeople(body: unknown): PeoplePage | null {
  const list = Array.isArray(body)
    ? body
    : body && typeof body === "object" && Array.isArray((body as { people?: unknown }).people)
      ? (body as { people: unknown[] }).people
      : null;
  if (!list) return null;
  const people = list.map(asPerson).filter(isPresent);
  const raw = body && typeof body === "object" && !Array.isArray(body) ? (body as { total?: unknown }).total : undefined;
  const total = typeof raw === "number" && Number.isFinite(raw) && raw >= people.length ? raw : people.length;
  return { people, total };
}

/** The people route with the page size and, when searching, `q`. */
export function peoplePath(query = ""): string {
  const q = query.trim();
  return `${PEOPLE_PATH}?limit=${PEOPLE_PAGE}${q ? `&q=${encodeURIComponent(q)}` : ""}`;
}

/** Whether the first page holds every member (no server search needed). */
export function peopleComplete(page: PeoplePage): boolean {
  return page.total <= page.people.length;
}

/**
 * The people a skill can be shared with. `unsupported`: the server has no
 * per-person sharing (an older enterprise-api answers 404 while the library
 * itself works), so the UI hides the option; any other failure is a problem.
 */
export async function fetchPeople(
  profileId: string,
  query = "",
): Promise<PeoplePage | { unsupported: true } | { problem: TeamProblem }> {
  let res: TeamResponse;
  try {
    res = await request(profileId, "GET", peoplePath(query));
  } catch (err) {
    return { problem: problemForError(err) };
  }
  if (res.status === 404) return { unsupported: true };
  const problem = problemForStatus(res.status);
  if (problem) return { problem };
  return parsePeople(res.body) ?? { problem: "generic" };
}

/** Members matching a search (name or email, accents and case ignored). */
export function filterPeople(people: readonly Person[], query: string): Person[] {
  const q = fold(query.trim());
  if (!q) return [...people];
  return people.filter((person) => fold(person.name).includes(q) || fold(person.email).includes(q));
}

/** `{skills: [...], etag}`; `null` for a body of another shape. */
export function parseList(body: unknown): { skills: TeamMeta[]; etag: string | null } | null {
  if (!body || typeof body !== "object" || !Array.isArray((body as { skills?: unknown }).skills)) return null;
  const raw = body as { skills: unknown[]; etag?: unknown };
  return {
    skills: raw.skills.map(asMeta).filter((meta): meta is TeamMeta => meta !== null),
    etag: typeof raw.etag === "string" ? raw.etag : null,
  };
}

function sameVersion(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/**
 * Whether the row has a version the caller may use (enterprise-api
 * `skillServable`, mirrored by skills_team.rs `is_served`): approved, or an
 * approved version still served while a newer submission is pending again
 * (an edit, or a people share asking for the whole org). Never hidden.
 */
export function isServed(meta: TeamMeta): boolean {
  if (meta.status === "approved") return true;
  return meta.status !== "hidden" && typeof meta.approved_sha256 === "string" && meta.approved_sha256 !== "";
}

/** Whether the cache holds the row's current bundle (Use needs it on disk). */
export function isBundleCached(view: CacheView, meta: TeamMeta): boolean {
  return meta.id in view.cached && sameVersion(view.cached[meta.id], meta.updated_at);
}

/** Whether the user pressed "Use" on the team skill `id` (it is in use). */
export function isAdopted(view: CacheView, id: string): boolean {
  return (view.adopted ?? []).includes(id);
}

/** Served rows in use whose bundle is missing from the cache or outdated:
 *  the only bundles a sync downloads. */
export function bundlesToFetch(view: CacheView): TeamMeta[] {
  return view.skills.filter((meta) => isServed(meta) && isAdopted(view, meta.id) && !isBundleCached(view, meta));
}

/**
 * The wait before the next sync. A round that stored a list but stopped
 * before caching every bundle (`rate_limited` / `expired`) retries in 60s
 * and then 5 minutes, so the composer picker fills as soon as the limit
 * passes; after that, and after any round that completed, it waits the
 * normal refresh interval and the counter starts over.
 */
export function planNextSync(problem: TeamProblem | null, failures: number): TeamSyncPlan {
  const interrupted = problem === "rate_limited" || problem === "expired";
  if (!interrupted) return { delayMs: TEAM_SYNC_INTERVAL_MS, failures: 0 };
  const count = failures + 1;
  const retry = count <= TEAM_RETRY_DELAYS_MS.length ? TEAM_RETRY_DELAYS_MS[count - 1] : null;
  return { delayMs: retry ?? TEAM_SYNC_INTERVAL_MS, failures: count };
}

/** The bundle version the sync serves: only what an admin approved. */
export const APPROVED_VERSION = "approved";

/** Sync always uses the approved version. Only Edit requests a draft. */
export function bundlePath(id: string, version: "approved" | "pending" = APPROVED_VERSION): string {
  return `${SKILLS_PATH}/${encodeURIComponent(id)}?version=${version}`;
}

/** What `skills_team_cache_put` receives: the row plus its bundle files. */
export type WireSkill = TeamMeta & { files: Array<{ path: string; content: string }> };

function isWireFile(value: unknown): value is { path: string; content: string } {
  if (!value || typeof value !== "object") return false;
  const file = value as Record<string, unknown>;
  return typeof file.path === "string" && typeof file.content === "string";
}

/**
 * The single-skill reply of enterprise-api (`handlers/skills.go` Get):
 * `{skill, version, sha256, bundle: {files: [{path, content}]}}`. The
 * metadata (`skill`) never carries the files; the bundle only comes with an
 * explicit `?version=`, and `version`/`sha256`/`bundle` are null otherwise.
 * Anything but the requested version with its hash is `null`.
 * The hash is part of the contract (a reply without it is refused) but the
 * caller has no use for its value, so only the skill is returned.
 */
export function parseBundleResponse(body: unknown, version: "approved" | "pending" = APPROVED_VERSION): WireSkill | null {
  if (!body || typeof body !== "object") return null;
  const reply = body as Record<string, unknown>;
  const meta = asMeta(reply.skill);
  if (!meta || reply.version !== version) return null;
  if (typeof reply.sha256 !== "string" || !reply.sha256) return null;
  const bundle = reply.bundle;
  if (!bundle || typeof bundle !== "object") return null;
  const files = (bundle as { files?: unknown }).files;
  if (!Array.isArray(files) || files.length === 0 || !files.every(isWireFile)) return null;
  return { ...meta, files: files.map(({ path, content }) => ({ path, content })) };
}

/** Fetch the requested bundle without changing the team cache. */
async function fetchWire(
  profileId: string,
  id: string,
  version: "approved" | "pending",
): Promise<{ wire: WireSkill } | { problem: TeamProblem }> {
  let res: TeamResponse;
  try {
    res = await request(profileId, "GET", bundlePath(id, version));
  } catch (err) {
    return { problem: problemForError(err) };
  }
  if (version === "pending" && res.status === 404) return { problem: "stale" };
  const problem = problemForStatus(res.status);
  if (problem) return { problem };
  // A reply without the bundle is a contract problem, never a silent skip:
  // the row stays "Preparing" and the banner says the library failed.
  const wire = parseBundleResponse(res.body, version);
  if (!wire || wire.id !== id) return { problem: "invalid" };
  return { wire };
}

/** The core caches approved bundles only for skills in use. Drafts go straight to the editor. */
async function fetchBundle(
  profileId: string,
  id: string,
  version: "approved" | "pending" = APPROVED_VERSION,
): Promise<{ skill: TeamSkill } | { problem: TeamProblem }> {
  const fetched = await fetchWire(profileId, id, version);
  if ("problem" in fetched) return fetched;
  const { wire } = fetched;
  try {
    if (version === "pending") {
      if (!wire.mine) return { problem: "invalid" };
      return { skill: await invoke<TeamSkill>("skills_team_parse_draft", { skill: wire }) };
    }
    return { skill: await cachePut(profileId, wire) };
  } catch (err) {
    return { problem: problemForError(err) };
  }
}

/**
 * "Use" on a team skill: download its approved bundle; the core caches it
 * as a folder and records the skill as in use. The view it returns holds
 * the skill in use and its cached version.
 */
export async function startUsingTeamSkill(
  profileId: string,
  id: string,
  projectIds: string[] | null = null,
): Promise<{ view: CacheView } | { problem: TeamProblem }> {
  const fetched = await fetchWire(profileId, id, APPROVED_VERSION);
  if ("problem" in fetched) return fetched;
  try {
    return { view: await cacheAndStartUsing(profileId, fetched.wire, projectIds) };
  } catch (err) {
    return { problem: problemForError(err) };
  }
}

/**
 * One sync of the team library: `GET /api/skills` with the stored ETag.
 * 304 keeps the cache; 200 stores the list (titles, descriptions, status;
 * the core purges every skill in use that is no longer served, with its
 * bundle and its switch: revocation is effective). It downloads no bundle
 * for a skill nobody pressed "Use" on: only the skills in use whose cached
 * bundle is missing or outdated, so they stay on the newest served version.
 * 404 (the org turned sharing off) clears the cache. Other failures keep
 * the cache.
 */
export async function syncTeam(
  profileId: string,
  round?: { current: () => boolean; onCache: (view: CacheView) => void },
): Promise<TeamState> {
  let view = await loadCache(profileId);
  if (round && !round.current()) return { view, problem: null };
  round?.onCache(view);
  let res: TeamResponse;
  try {
    res = await request(profileId, "GET", SKILLS_PATH, null, view.etag);
  } catch (err) {
    return { view, problem: problemForError(err) };
  }
  if (round && !round.current()) return { view, problem: null };
  if (res.status === 404) {
    await cacheClear(profileId);
    return { view: await loadCache(profileId), problem: "disabled" };
  }
  if (res.status === 200) {
    const list = parseList(res.body);
    if (!list) return { view, problem: "generic" };
    view = await storeList(profileId, res.etag ?? list.etag, list.skills);
  } else if (res.status !== 304) {
    return { view, problem: problemForStatus(res.status) };
  }
  let problem: TeamProblem | null = null;
  for (const meta of bundlesToFetch(view)) {
    if (round && !round.current()) return { view, problem: null };
    const fetched = await fetchBundle(profileId, meta.id);
    if ("problem" in fetched) {
      // A rate limit or an expired session stops the round; a single bad
      // bundle does not stop it.
      if (fetched.problem === "rate_limited" || fetched.problem === "expired") {
        problem = fetched.problem;
        break;
      }
      // The others still report (the first one wins) so a missing bundle is
      // never silent: the row keeps "Preparing" and the banner explains.
      problem = problem ?? fetched.problem;
    }
  }
  // A fresh read: a Use or Stop using done while this sync was fetching is
  // in the cache, and the view returned here replaces the renderer's.
  return { view: await loadCache(profileId), problem };
}

/** A team skill for View / Use / Duplicate: the cache, else a fetch (the
 *  core caches it only when the skill is in use). */
export async function loadTeamSkill(
  profileId: string,
  id: string,
): Promise<{ skill: TeamSkill } | { problem: TeamProblem }> {
  try {
    return { skill: await cacheGet(profileId, id) };
  } catch {
    return fetchBundle(profileId, id);
  }
}

// ---------------------------------------------------------------- share --

export type ShareResult =
  | { ok: true; meta: TeamMeta; view: CacheView }
  | ({ ok: false } & ShareFailure);

/**
 * "Share with my team" (POST) or "Share again" (PUT, back to pending): the
 * core builds the canonical bundle {files:[SKILL.md, references...]} with
 * the SAME generator as every local save; this sends it with the skill's
 * slug and title (enterprise-api's publish contract is `{name, title,
 * files}`) and records the link. A PUT on a row the admin deleted (404)
 * falls back to a new POST; a POST 404 means the org has sharing off.
 * A failure carries what went wrong (round 16), never just "generic".
 *
 * A reshare sends the row's slug (`remoteNameFor`), not the local one: a
 * title edit renames the local slug, and enterprise-api refuses any other
 * name for an existing row (400 name_mismatch). `rows` is the cached list,
 * the fallback for links stored before `remote_name` existed.
 */
export async function shareSkill(
  profileId: string,
  skill: Skill,
  link: ShareLink | null,
  rows: TeamMeta[] = [],
  target: ShareTarget | null = null,
  bundleOf: (name?: string) => Promise<LocalBundle> = (sent) => localBundle(skill.id, sent),
): Promise<ShareResult> {
  const name = link ? remoteNameFor(link, rows, skill) : skill.name;
  let bundle: LocalBundle;
  try {
    bundle = await bundleOf(link ? name : undefined);
  } catch (err) {
    // The core refused to build the bundle (skills_bundle re-validates a
    // record saved before a rule landed): a `SkillError` `{code, path?}`.
    const reason = err && typeof err === "object" && typeof (err as { code?: unknown }).code === "string"
      ? (err as { code: string; path?: string })
      : null;
    if (reason?.code === "stale") return { ok: false, problem: "stale", reason: null, detail: null };
    return { ok: false, problem: reason ? "invalid" : "generic", reason, detail: parseErrorDetail(err) };
  }
  try {
    // No target keeps what the row has (a PUT without `audience` keeps the
    // current one; a POST without it shares with the whole org, which is
    // also all an older server understands).
    const body = { name, title: skill.title, files: bundle.files, ...shareTargetFields(target) };
    let res = link
      ? await request(profileId, "PUT", `${SKILLS_PATH}/${encodeURIComponent(link.remote_id)}`, body)
      : await request(profileId, "POST", SKILLS_PATH, body);
    if (link && res.status === 404) res = await request(profileId, "POST", SKILLS_PATH, body);
    if (problemForStatus(res.status)) return { ok: false, ...shareFailureForReply(res.status, res.body) };
    const raw = res.body && typeof res.body === "object" ? (res.body as { skill?: unknown }).skill : null;
    const parsed = asMeta(raw);
    if (!parsed) return { ok: false, problem: "generic", reason: null, detail: `HTTP ${res.status} unexpected reply` };
    const meta = publishedRow(parsed, raw as Record<string, unknown>, rows.find((row) => row.id === parsed.id), target);
    const view = await setLink(profileId, skill.id, {
      remote_id: meta.id,
      remote_name: name,
      sha: bundle.sha,
      local_updated_at: skill.updated_at,
    });
    return { ok: true, meta, view: withRow(view, meta) };
  } catch (err) {
    return { ok: false, ...shareFailureForError(err) };
  }
}

/** The publish body fields of a share target (none for `null`). Ids are
 *  lowercased before deduplicating (the core refuses a repeated id). */
export function shareTargetFields(
  target: ShareTarget | null,
): { audience?: ShareAudience; recipients?: string[] } {
  if (!target) return {};
  if (target.audience === "org") return { audience: "org" };
  return { audience: "people", recipients: [...new Set(target.recipients.map((id) => id.toLowerCase()))] };
}

/** Display names keyed by lowercased id (the body sends lowercased ids). */
function namesByLowerId(names: Record<string, string> | undefined): Record<string, string> {
  return Object.fromEntries(Object.entries(names ?? {}).map(([id, name]) => [id.toLowerCase(), name]));
}

/**
 * The row a publish reply describes. The publisher is the author, so it is
 * `mine`; when the reply leaves out `audience` or `recipients`, what was
 * just sent (or, with no target, what the row had) fills them, so the card
 * never reads "Shared with 0 people" until the next sync.
 */
export function publishedRow(
  meta: TeamMeta,
  raw: Record<string, unknown>,
  previous: TeamMeta | undefined,
  target: ShareTarget | null,
): TeamMeta {
  const row: TeamMeta = { ...meta, mine: true };
  if (!("audience" in raw)) {
    row.audience = row.pending_audience === "org" && previous?.audience === "people"
      ? "people" : target?.audience ?? previous?.audience ?? "org";
  }
  if (!("recipients" in raw)) {
    if (target?.audience === "people") {
      row.recipients = shareTargetFields(target).recipients?.map((id) => ({
        user_id: id,
        name: namesByLowerId(target.names)[id] ?? previous?.recipients?.find((r) => r.user_id === id)?.name ?? "",
      }));
    } else if (row.audience === "people") {
      row.recipients = previous?.recipients ?? [];
    }
  }
  return row;
}

/** The latest version of a row: the author's last submission if it is theirs. */
export function loadLatest(profileId: string, meta: TeamMeta): Promise<{ skill: TeamSkill } | { problem: TeamProblem }> {
  // A rejected revision is also stored under ?version=pending. If that
  // revision cannot be fetched, avoid silently showing an older version.
  return meta.mine && (meta.status === "pending" || meta.status === "rejected")
    ? fetchBundle(profileId, meta.id, "pending")
    : loadTeamSkill(profileId, meta.id);
}

function createFromTeam({ title, description, instructions, references }: TeamSkill): Promise<Skill> {
  return createSkill({
    title,
    description,
    instructions,
    references: references.map((reference) => ({ ...reference })),
  });
}

/**
 * Bug fix (own team skills): "Edit" on a team skill the caller authored.
 * The local copy linked to the row when there is one; otherwise the
 * latest submission becomes a new local skill LINKED to the row (its slug as
 * `remote_name`), so the author can change the text and the attached files
 * and "Share again" updates the SAME row (PUT) instead of a POST that the
 * library refuses as `name_taken`. Duplicate stays an unlinked copy.
 */
export async function ownTeamSkillForEdit(
  profileId: string,
  meta: TeamMeta,
  skills: readonly Skill[],
  view: CacheView,
  /** Stores the copy that is linked to the row. */
  create: (skill: TeamSkill) => Promise<Skill> = createFromTeam,
  bundleOf: (copy: Skill, name: string) => Promise<LocalBundle> = (copy, name) => localBundle(copy.id, name),
): Promise<{ ok: true; skill: Skill; view: CacheView; created: boolean } | { ok: false; problem: TeamProblem } | { ok: false; error: unknown }> {
  const linked = Object.entries(view.links).find(
    ([localId, link]) => link.remote_id === meta.id && skills.some((skill) => skill.id === localId),
  );
  if (linked) {
    const skill = skills.find((candidate) => candidate.id === linked[0]) as Skill;
    return { ok: true, skill, view, created: false };
  }
  const loaded = await loadLatest(profileId, meta);
  if ("problem" in loaded) return { ok: false, problem: loaded.problem };
  let created: Skill;
  try {
    created = await create(loaded.skill);
  } catch (err) {
    return { ok: false, error: err };
  }
  const remoteName = meta.name || created.name;
  let sha = "";
  try {
    sha = (await bundleOf(created, remoteName)).sha;
  } catch {
    // The hash is informative only; the link is what matters.
  }
  try {
    const next = await setLink(profileId, created.id, {
      remote_id: meta.id,
      remote_name: remoteName,
      sha,
      local_updated_at: created.updated_at,
    });
    return { ok: true, skill: created, view: next, created: true };
  } catch (err) {
    return { ok: false, problem: problemForError(err) };
  }
}

/**
 * The slug a reshare must send: the one stored at the first share; for a
 * link stored before that existed, the cached row's name (the library's
 * truth; the remote id is a UUID, never a slug); the local slug last.
 */
export function remoteNameFor(link: ShareLink, rows: TeamMeta[], skill: Skill): string {
  if (link.remote_name) return link.remote_name;
  const row = rows.find((meta) => meta.id === link.remote_id);
  return row?.name || skill.name;
}

/** The view with `meta` replacing (or added as) its row. */
export function withRow(view: CacheView, meta: TeamMeta): CacheView {
  const exists = view.skills.some((row) => row.id === meta.id);
  return {
    ...view,
    skills: exists ? view.skills.map((row) => (row.id === meta.id ? meta : row)) : [...view.skills, meta],
  };
}

// ---------------------------------------------------- what the UI shows --

export type ShareState =
  | { kind: "local" }
  | {
      kind: "pending" | "approved" | "rejected" | "hidden";
      /** There is a version available to this audience, even during review. */
      live: boolean;
      edited: boolean;
      reason: string | null;
      /** Who the row reaches; "org" for a server without audiences. */
      audience: ShareAudience;
      /** The people it is shared with (audience "people"). */
      recipients: Recipient[];
      /** A pending submission's audience when it differs (people -> org). */
      pendingAudience: ShareAudience | null;
    };

/** The share state of a local skill: local, in review, shared, not approved. */
export function shareStateFor(skill: Skill, view: CacheView): ShareState {
  const link = view.links[skill.id];
  if (!link) return { kind: "local" };
  const row = view.skills.find((meta) => meta.id === link.remote_id);
  if (!row) return { kind: "local" };
  const kind = row.status === "approved" || row.status === "rejected" || row.status === "hidden" ? row.status : "pending";
  return {
    kind,
    live: isServed(row),
    edited: skill.updated_at > link.local_updated_at,
    reason: row.reject_reason ?? null,
    audience: row.audience === "people" ? "people" : "org",
    recipients: row.recipients ?? [],
    pendingAudience: row.pending_audience ?? null,
  };
}

/** The team library: served rows, featured first (server order kept). */
export function teamLibrary(view: CacheView): TeamMeta[] {
  const approved = view.skills.filter(isServed);
  return [...approved.filter((meta) => meta.featured), ...approved.filter((meta) => !meta.featured)];
}

/** Restrict adoption to the current project for chat use. Settings and sync
 * keep the full library and cache, including skills used in other projects. */
export function scopedTeamView(view: CacheView, projectId: string | null): CacheView {
  if (!view.adopted || !view.project_ids) return view;
  const adopted = view.adopted.filter(id => {
    const ids = view.project_ids?.[id];
    return ids === undefined || (Array.isArray(ids) && !!projectId && ids.includes(projectId));
  });
  return { ...view, adopted };
}

/** Team skills in use with a cached bundle, on or off. */
export function usableTeamSkills(view: CacheView): Skill[] {
  return teamLibrary(view)
    .filter((meta) => isAdopted(view, meta.id) && meta.id in view.cached)
    .map((meta) => teamAsSkill(meta));
}

/** The ones that a chat can use now: the ones that are on. */
export function pickableTeamSkills(view: CacheView): Skill[] {
  return usableTeamSkills(view).filter(({ id }) => isTeamConnected(view, id.slice(TEAM_PREFIX.length)));
}

export function teamAsSkill(meta: TeamMeta): Skill {
  return {
    id: `${TEAM_PREFIX}${meta.id}`,
    name: meta.name,
    title: meta.title,
    description: meta.description,
    instructions: "",
    references: [],
    created_at: 0,
    updated_at: 0,
  };
}

export function isTeamSkillId(id: string): boolean {
  return id.startsWith(TEAM_PREFIX);
}
