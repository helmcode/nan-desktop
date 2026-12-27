// Shared skills (S4): the sync decisions (ETag / 304, revocation purge,
// error states), the share upload, the org flag and the derived UI state,
// over the mocked Tauri IPC with a fake core (src/test/teamMock.ts).
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke, resetTauri } from "../test/tauriMock";
import { fakeTeamCore, localBundleOf, meta, skillRoute, wireSkill, type ApiRequest, type ApiReply } from "../test/teamMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import type { Skill } from "./skills";
import { stopUsingTeamSkill } from "./api";
import {
  EMPTY_VIEW,
  startUsingTeamSkill,
  TEAM_PREFIX,
  bundlePath,
  bundlesToFetch,
  fetchPeople,
  fetchSkillsSharing,
  filterPeople,
  loadTeamSkill,
  ownTeamSkillForEdit,
  isServed,
  parsePeople,
  peopleComplete,
  peoplePath,
  publishedRow,
  shareTargetFields,
  parseBundleResponse,
  parseList,
  parseSkillsSharing,
  parseErrorDetail,
  problemForError,
  problemForStatus,
  shareFailureForError,
  shareFailureForReply,
  remoteNameFor,
  shareSkill,
  shareStateFor,
  syncTeam,
  teamAsSkill,
  teamLibrary,
  usableTeamSkills,
  type CacheView,
} from "./team";

const P = "helmcode";
const LOCAL = "0123456789abcdef0123456789abcdef";

function local(patch: Partial<Skill> = {}): Skill {
  return {
    id: LOCAL,
    name: "weekly-report",
    title: "Weekly report",
    description: "Writes the weekly report",
    instructions: "Use **bullets**.",
    references: [
      { name: "z.md", content: "Z" },
      { name: "a.txt", content: "A" },
    ],
    created_at: 1,
    updated_at: 10,
    ...patch,
  };
}

type SentBody = { name: string; title: string; files: Array<{ path: string; content: string }> };

/** The core's skills_bundle with its optional frontmatter `name` override. */
function bundleHonoringName(skills: () => Skill[]) {
  return (args?: Record<string, unknown>) => {
    const skill = skills().find((s) => s.id === args?.id);
    if (!skill) throw { code: "not_found" };
    return localBundleOf(typeof args?.name === "string" ? { ...skill, name: args.name } : skill);
  };
}

/** A route table: list replies in order, bundles by id. */
function api(listReplies: ApiReply[], extra: (req: ApiRequest) => ApiReply | null = () => null) {
  let n = 0;
  return (req: ApiRequest): ApiReply => {
    const custom = extra(req);
    if (custom) return custom;
    if (req.method === "GET" && req.path === "/api/skills") {
      const reply = listReplies[Math.min(n, listReplies.length - 1)];
      n += 1;
      return reply;
    }
    const item = skillRoute(req.path);
    if (req.method === "GET" && item) return { status: 200, body: wireSkill(meta(item.id), undefined, item.query) };
    return { status: 500 };
  };
}

beforeEach(() => resetTauri());

describe("syncTeam", () => {
  it("discards a superseded response before writing to another organization's cache", async () => {
    let current = true;
    const onCache = vi.fn();
    const core = fakeTeamCore(() => {
      current = false;
      return { status: 200, body: { skills: [meta("old")] } };
    });
    resetTauri(core.handlers);
    await syncTeam(P, { onCache, current: () => current });
    expect(onCache).toHaveBeenCalledTimes(1);
    expect(core.state.skills).toEqual([]);
    expect(invoke.mock.calls.map(call => call[0])).not.toContain("skills_team_cache_store_list");
  });

  it("downloads no bundle on its own: a list refresh only stores titles, descriptions and status", async () => {
    const core = fakeTeamCore(
      api([{ status: 200, etag: '"v1"', body: { skills: [meta("a"), meta("b", { title: "New title" })], etag: '"v1"' } }]),
    );
    resetTauri(core.handlers);
    const { view, problem } = await syncTeam(P);
    expect(problem).toBeNull();
    expect(core.requests.map((r) => `${r.method} ${r.path}`)).toEqual(["GET /api/skills"]);
    expect(core.calls).not.toContain("put");
    expect(view.cached).toEqual({});
    expect(view.adopted).toEqual([]);
    expect(view.skills.map((m) => m.title)).toEqual(["Title a", "New title"]);
    expect(usableTeamSkills(view)).toEqual([]);
  });

  it("stores the list with its ETag and caches the bundles of the skills in use", async () => {
    const core = fakeTeamCore(
      api([
        {
          status: 200,
          etag: '"v1"',
          body: { skills: [meta("a"), meta("p", { status: "pending" }), meta("b"), meta("c")], etag: '"v1"' },
        },
      ]),
    );
    core.state.adopted = ["a", "b"];
    resetTauri(core.handlers);
    const { view, problem } = await syncTeam(P);
    expect(problem).toBeNull();
    expect(view.etag).toBe('"v1"');
    expect(Object.keys(view.cached).sort()).toEqual(["a", "b"]);
    const paths = core.requests.map((r) => `${r.method} ${r.path}`);
    expect(paths).toEqual(["GET /api/skills", "GET /api/skills/a?version=approved", "GET /api/skills/b?version=approved"]);
    expect(core.requests[0].ifNoneMatch).toBeNull();
  });

  it("round 15 (F1): asks for ?version=approved and caches the row plus bundle.files", async () => {
    const core = fakeTeamCore(api([{ status: 200, etag: '"v1"', body: { skills: [meta("a")], etag: '"v1"' } }]));
    core.state.adopted = ["a"];
    resetTauri(core.handlers);
    const { view, problem } = await syncTeam(P);
    expect(problem).toBeNull();
    expect(view.cached).toEqual({ a: meta("a").updated_at });
    const put = invoke.mock.calls.find(([cmd]) => cmd === "skills_team_cache_put")?.[1] as {
      skill: Record<string, unknown>;
    };
    // The core receives the metadata row flattened with the bundle's files.
    expect(put.skill).toEqual({ ...meta("a"), files: wireSkill(meta("a")).bundle?.files });
  });

  it("round 15 (F1): a metadata-only reply (no bundle) is a problem, never cached or silent", async () => {
    const core = fakeTeamCore(
      api([{ status: 200, etag: '"v1"', body: { skills: [meta("a"), meta("b")], etag: '"v1"' } }], (req) =>
        // The server's default branch: `skill` only, bundle null.
        req.path.startsWith("/api/skills/a") ? { status: 200, body: wireSkill(meta("a"), undefined, "") } : null,
      ),
    );
    core.state.adopted = ["a", "b"];
    resetTauri(core.handlers);
    const { view, problem } = await syncTeam(P);
    expect(problem).toBe("invalid");
    // The bad row is not cached; the good one still is (the round goes on).
    expect(Object.keys(view.cached)).toEqual(["b"]);
    expect(core.calls.filter((c) => c === "put")).toHaveLength(1);
  });

  it("sends If-None-Match with the stored ETag; a 304 keeps the cache and refetches nothing", async () => {
    const core = fakeTeamCore(
      api([
        { status: 200, etag: '"v1"', body: { skills: [meta("a")], etag: '"v1"' } },
        { status: 304, etag: '"v1"' },
      ]),
    );
    core.state.adopted = ["a"];
    resetTauri(core.handlers);
    await syncTeam(P);
    core.requests.length = 0;
    core.calls.length = 0;

    const { view, problem } = await syncTeam(P);
    expect(problem).toBeNull();
    expect(core.requests).toHaveLength(1);
    expect(core.requests[0].ifNoneMatch).toBe('"v1"');
    expect(core.calls).not.toContain("store_list");
    expect(core.calls).not.toContain("put");
    expect(view.cached).toHaveProperty("a");
  });

  it("purges a skill in use the next list no longer contains, with its adoption (revocation)", async () => {
    const core = fakeTeamCore(
      api([
        { status: 200, etag: '"v1"', body: { skills: [meta("a"), meta("b")] } },
        { status: 200, etag: '"v2"', body: { skills: [meta("b")] } },
      ]),
    );
    core.state.adopted = ["a", "b"];
    resetTauri(core.handlers);
    await syncTeam(P);
    expect("skill" in (await loadTeamSkill(P, "a"))).toBe(true);

    const { view } = await syncTeam(P);
    expect(view.cached).not.toHaveProperty("a");
    expect(view.adopted).toEqual(["b"]);
    expect(view.skills.map((m) => m.id)).toEqual(["b"]);
    expect(core.state.bundles).not.toHaveProperty("a");
    // "Use" can no longer resolve it from the cache.
    await expect(invoke("skills_team_cache_get", { profileId: P, id: "a" })).rejects.toEqual({ code: "not_found" });
  });

  it("refetches a bundle whose updated_at changed", async () => {
    const core = fakeTeamCore(
      api([
        { status: 200, etag: '"v1"', body: { skills: [meta("a")] } },
        { status: 200, etag: '"v2"', body: { skills: [meta("a", { updated_at: "2026-11-02T00:00:00Z" })] } },
      ]),
    );
    core.state.adopted = ["a"];
    resetTauri(core.handlers);
    await syncTeam(P);
    core.requests.length = 0;
    const { view } = await syncTeam(P);
    expect(core.requests.map((r) => r.path)).toEqual(["/api/skills", "/api/skills/a?version=approved"]);
    expect(view.cached.a).toBe("2026-11-02T00:00:00Z");
  });

  it("404 means the org has sharing off: the cache is cleared", async () => {
    const core = fakeTeamCore(
      api([
        { status: 200, etag: '"v1"', body: { skills: [meta("a")] } },
        { status: 404, body: { error: "not_found" } },
      ]),
    );
    core.state.adopted = ["a"];
    resetTauri(core.handlers);
    await syncTeam(P);
    const { view, problem } = await syncTeam(P);
    expect(problem).toBe("disabled");
    expect(core.calls).toContain("clear");
    expect(view.skills).toEqual([]);
    expect(view.cached).toEqual({});
    expect(core.state.adopted).toEqual([]);
  });

  it("429, 401, 403 and offline keep the cached copy and report the problem", async () => {
    for (const [reply, expected] of [
      [{ status: 429 }, "rate_limited"],
      [{ status: 401 }, "expired"],
      [{ status: 403 }, "forbidden"],
      [{ fail: "offline" }, "offline"],
      [{ fail: "no_session" }, "expired"],
    ] as const) {
      const core = fakeTeamCore(api([{ status: 200, etag: '"v1"', body: { skills: [meta("a")] } }, reply]));
      core.state.adopted = ["a"];
      resetTauri(core.handlers);
      await syncTeam(P);
      const { view, problem } = await syncTeam(P);
      expect(problem).toBe(expected);
      expect(view.cached).toHaveProperty("a");
      expect(core.calls).not.toContain("clear");
    }
  });

  it("a rate limit while fetching bundles stops the round", async () => {
    const core = fakeTeamCore(
      api([{ status: 200, etag: '"v1"', body: { skills: [meta("a"), meta("b")] } }], (req) =>
        req.path === "/api/skills/a?version=approved" ? { status: 429 } : null,
      ),
    );
    core.state.adopted = ["a", "b"];
    resetTauri(core.handlers);
    const { problem, view } = await syncTeam(P);
    expect(problem).toBe("rate_limited");
    expect(core.requests.map((r) => r.path)).toEqual(["/api/skills", "/api/skills/a?version=approved"]);
    expect(view.cached).toEqual({});
  });
});

describe("Use and Stop using", () => {
  const listed = (rows = [meta("a"), meta("b")]) =>
    api([{ status: 200, etag: '"v1"', body: { skills: rows, etag: '"v1"' } }]);

  it("Use downloads the approved bundle, caches it and puts the skill in use", async () => {
    const core = fakeTeamCore(listed());
    resetTauri(core.handlers);
    await syncTeam(P);
    core.requests.length = 0;

    const result = await startUsingTeamSkill(P, "a");
    if (!("view" in result)) throw new Error("expected a view");
    expect(core.requests.map((r) => r.path)).toEqual(["/api/skills/a?version=approved"]);
    const sent = invoke.mock.calls.find(([cmd]) => cmd === "skills_team_use")?.[1] as {
      request: { profile_id: string; skill: Record<string, unknown> };
    };
    expect(sent.request.profile_id).toBe(P);
    expect(sent.request.skill).toEqual({ ...meta("a"), files: wireSkill(meta("a")).bundle?.files });
    expect(result.view.adopted).toEqual(["a"]);
    expect(result.view.cached).toEqual({ a: meta("a").updated_at });
    expect(usableTeamSkills(result.view).map((s) => s.id)).toEqual([`${TEAM_PREFIX}a`]);
  });

  it("a sync returns a fresh view: a Use done while it fetches a bundle is in the result", async () => {
    const core = fakeTeamCore(listed());
    core.state.adopted = ["b"];
    const request = core.handlers.skills_team_request;
    resetTauri({
      ...core.handlers,
      skills_team_request: async (args?: Record<string, unknown>) => {
        if (String(args?.path).startsWith("/api/skills/b")) await startUsingTeamSkill(P, "a");
        return request(args);
      },
    });

    const { view, problem } = await syncTeam(P);
    expect(problem).toBeNull();
    expect([...(view.adopted ?? [])].sort()).toEqual(["a", "b"]);
    expect(Object.keys(view.cached).sort()).toEqual(["a", "b"]);
    expect(usableTeamSkills(view).map((s) => s.id)).toEqual([`${TEAM_PREFIX}a`, `${TEAM_PREFIX}b`]);
  });

  it("Use reports a failed download and puts nothing in use", async () => {
    const core = fakeTeamCore(
      api([{ status: 200, etag: '"v1"', body: { skills: [meta("a")] } }], (req) =>
        req.path.startsWith("/api/skills/a") ? { status: 429 } : null,
      ),
    );
    resetTauri(core.handlers);
    await syncTeam(P);
    expect(await startUsingTeamSkill(P, "a")).toEqual({ problem: "rate_limited" });
    expect(core.calls).not.toContain("use");
    expect(core.state.adopted).toEqual([]);
  });

  it("Stop using removes the adoption and the cached bundle; the next sync fetches nothing", async () => {
    const core = fakeTeamCore(listed());
    resetTauri(core.handlers);
    await syncTeam(P);
    await startUsingTeamSkill(P, "a");

    const view = await stopUsingTeamSkill(P, "a");
    expect(invoke).toHaveBeenCalledWith("skills_team_stop_using", { request: { profile_id: P, id: "a" } });
    expect(view.adopted).toEqual([]);
    expect(view.cached).toEqual({});
    expect(usableTeamSkills(view)).toEqual([]);
    core.requests.length = 0;
    await syncTeam(P);
    expect(core.requests.map((r) => r.path)).toEqual(["/api/skills"]);
  });

  it("a skill in use takes the newest served version on the next sync, without a new Use", async () => {
    const newer = meta("a", { updated_at: "2026-11-05T00:00:00Z", description: "Shared again with changes" });
    const core = fakeTeamCore(
      api([
        { status: 200, etag: '"v1"', body: { skills: [meta("a")] } },
        { status: 200, etag: '"v2"', body: { skills: [newer] } },
      ]),
    );
    resetTauri(core.handlers);
    await syncTeam(P);
    await startUsingTeamSkill(P, "a");
    core.calls.length = 0;

    const { view } = await syncTeam(P);
    expect(core.calls).not.toContain("use");
    expect(view.adopted).toEqual(["a"]);
    expect(view.cached.a).toBe("2026-11-05T00:00:00Z");
    expect(usableTeamSkills(view)[0].description).toBe("Shared again with changes");
  });
});

describe("shareSkill", () => {
  it("POSTs exactly the core's canonical bundle (SKILL.md first, then references) and records the link", async () => {
    const skill = local();
    const core = fakeTeamCore(
      api([], (req) =>
        req.method === "POST" ? { status: 201, body: { skill: meta("sk_new", { status: "pending" }) } } : null,
      ),
      () => [skill],
    );
    resetTauri(core.handlers);
    const result = await shareSkill(P, skill, null);
    expect(result.ok).toBe(true);
    const post = core.requests.find((r) => r.method === "POST");
    expect(post?.path).toBe("/api/skills");
    const sent = post?.body as { name: string; title: string; files: Array<{ path: string; content: string }> };
    // Round 16 (P3): enterprise-api's publish contract is {name, title, files};
    // a body of files alone was a 400 invalid_title on every share.
    expect(Object.keys(sent).sort()).toEqual(["files", "name", "title"]);
    expect(sent.name).toBe("weekly-report");
    expect(sent.title).toBe(skill.title);
    expect(sent.files).toEqual(localBundleOf(skill).files);
    expect(sent.files.map((f) => f.path)).toEqual(["SKILL.md", "references/a.txt", "references/z.md"]);
    expect(sent.files[0].content.startsWith("---\nname: weekly-report\ndescription: ")).toBe(true);
    expect(core.state.links[LOCAL]).toEqual({
      remote_id: "sk_new",
      remote_name: "weekly-report",
      sha: `sha-${LOCAL}-10`,
      local_updated_at: 10,
    });
    if (result.ok) expect(result.view.skills.map((m) => m.id)).toContain("sk_new");
  });

  it("re-shares with PUT on the linked id (back to pending)", async () => {
    const skill = local({ updated_at: 20 });
    const core = fakeTeamCore(
      api([], (req) =>
        req.method === "PUT" ? { status: 200, body: { skill: meta("sk_1", { status: "pending" }) } } : null,
      ),
      () => [skill],
    );
    resetTauri(core.handlers);
    const result = await shareSkill(P, skill, { remote_id: "sk_1", sha: "old", local_updated_at: 10 });
    expect(result.ok).toBe(true);
    expect(core.requests.map((r) => `${r.method} ${r.path}`)).toEqual(["PUT /api/skills/sk_1"]);
    expect(core.state.links[LOCAL].local_updated_at).toBe(20);
  });

  it("round 16 (QA1): a title edit after the first share still reshares under the first slug", async () => {
    // Share "Weekly report" -> the title becomes "Weekly report v2" (the core
    // renames the local slug) -> share again. enterprise-api keeps the row's
    // name forever, so the PUT must carry the ORIGINAL slug in the body and
    // in the SKILL.md frontmatter, with the new title.
    const first = local();
    const row = meta("0b6c2f7e-1d1a-4c55-9a38-1f0a2b3c4d5e", { name: "weekly-report", status: "pending" });
    let skills: Skill[] = [first];
    const core = fakeTeamCore(
      api([], (req) =>
        req.method === "POST" ? { status: 201, body: { skill: row } } : req.method === "PUT" ? { status: 200, body: { skill: row } } : null,
      ),
      () => skills,
    );
    resetTauri({ ...core.handlers, skills_bundle: bundleHonoringName(() => skills) });
    expect((await shareSkill(P, first, null)).ok).toBe(true);
    const link = core.state.links[LOCAL];
    expect(link.remote_name).toBe("weekly-report");

    const edited = local({ name: "weekly-report-v2", title: "Weekly report v2", updated_at: 30 });
    skills = [edited];
    const result = await shareSkill(P, edited, link);
    expect(result.ok).toBe(true);
    const put = core.requests.find((r) => r.method === "PUT");
    expect(put?.path).toBe(`/api/skills/${row.id}`);
    const sent = put?.body as SentBody;
    expect(sent.name).toBe("weekly-report");
    expect(sent.title).toBe("Weekly report v2");
    expect(sent.files[0].content.startsWith("---\nname: weekly-report\ndescription: ")).toBe(true);
    expect(sent.files).toEqual(localBundleOf({ ...edited, name: "weekly-report" }).files);
    expect(core.state.links[LOCAL]).toMatchObject({ remote_id: row.id, remote_name: "weekly-report", local_updated_at: 30 });
  });

  it("round 16: a link stored before remote_name reshares under the cached row's name", async () => {
    const edited = local({ name: "weekly-report-v2", title: "Weekly report v2", updated_at: 30 });
    const row = meta("0b6c2f7e-1d1a-4c55-9a38-1f0a2b3c4d5e", { name: "weekly-report", status: "approved" });
    const core = fakeTeamCore(
      api([], (req) => (req.method === "PUT" ? { status: 200, body: { skill: { ...row, status: "pending" } } } : null)),
      () => [edited],
    );
    resetTauri({ ...core.handlers, skills_bundle: bundleHonoringName(() => [edited]) });
    const legacy = { remote_id: row.id, sha: "old", local_updated_at: 10 };
    expect((await shareSkill(P, edited, legacy, [row])).ok).toBe(true);
    const sent = core.requests.find((r) => r.method === "PUT")?.body as SentBody;
    expect(sent.name).toBe("weekly-report");
    expect(sent.files[0].content.startsWith("---\nname: weekly-report\n")).toBe(true);
    // The link is upgraded: the next reshare no longer needs the cached row.
    expect(core.state.links[LOCAL].remote_name).toBe("weekly-report");
  });

  it("round 16: a legacy link with no cached row falls back to the local slug", () => {
    const skill = local({ name: "weekly-report-v2" });
    const legacy = { remote_id: "sk_1", sha: "s", local_updated_at: 1 };
    expect(remoteNameFor(legacy, [], skill)).toBe("weekly-report-v2");
    expect(remoteNameFor(legacy, [meta("sk_1", { name: "weekly-report" })], skill)).toBe("weekly-report");
    expect(remoteNameFor({ ...legacy, remote_name: "first" }, [meta("sk_1", { name: "weekly-report" })], skill)).toBe("first");
  });

  it("round 16 (QA2): the PUT carries {name, title, files}", async () => {
    const skill = local({ name: "weekly-report-v2", title: "Weekly report v2", updated_at: 20 });
    const core = fakeTeamCore(
      api([], (req) => (req.method === "PUT" ? { status: 200, body: { skill: meta("sk_1", { status: "pending" }) } } : null)),
      () => [skill],
    );
    resetTauri({ ...core.handlers, skills_bundle: bundleHonoringName(() => [skill]) });
    await shareSkill(P, skill, { remote_id: "sk_1", remote_name: "weekly-report", sha: "old", local_updated_at: 10 });
    const sent = core.requests.find((r) => r.method === "PUT")?.body as SentBody;
    expect(Object.keys(sent).sort()).toEqual(["files", "name", "title"]);
    expect(sent).toEqual({
      name: "weekly-report",
      title: "Weekly report v2",
      files: localBundleOf({ ...skill, name: "weekly-report" }).files,
    });
  });

  it("a PUT on a deleted row falls back to a new POST", async () => {
    const skill = local();
    const core = fakeTeamCore(
      api([], (req) =>
        req.method === "PUT"
          ? { status: 404 }
          : req.method === "POST"
            ? { status: 201, body: { skill: meta("sk_2", { status: "pending" }) } }
            : null,
      ),
      () => [skill],
    );
    resetTauri(core.handlers);
    resetTauri({ ...core.handlers, skills_bundle: bundleHonoringName(() => [skill]) });
    const result = await shareSkill(P, skill, { remote_id: "sk_gone", remote_name: "weekly-report-old", sha: "s", local_updated_at: 1 });
    expect(result.ok).toBe(true);
    expect(core.state.links[LOCAL].remote_id).toBe("sk_2");
    // QA2: the POST after the 404 sends the same {name, title, files} as the PUT.
    const [put, post] = core.requests.filter((r) => r.method === "PUT" || r.method === "POST");
    expect(put.method).toBe("PUT");
    expect(post.method).toBe("POST");
    const expected = {
      name: "weekly-report-old",
      title: skill.title,
      files: localBundleOf({ ...skill, name: "weekly-report-old" }).files,
    };
    expect(put.body).toEqual(expected);
    expect(post.body).toEqual(expected);
  });

  it("maps 404, 429 and 401 to problems without linking", async () => {
    for (const [status, problem] of [
      [404, "disabled"],
      [429, "rate_limited"],
      [401, "expired"],
    ] as const) {
      const skill = local();
      const core = fakeTeamCore(api([], () => ({ status })), () => [skill]);
      resetTauri(core.handlers);
      expect(await shareSkill(P, skill, null)).toMatchObject({ ok: false, problem, reason: null });
      expect(core.state.links).toEqual({});
    }
  });
});

describe("the org flag", () => {
  it("parses skills_sharing from /api/auth/me, default false", () => {
    expect(parseSkillsSharing({ skills_sharing: true })).toBe(true);
    expect(parseSkillsSharing({ org: { skills_sharing: true } })).toBe(true);
    expect(parseSkillsSharing({ features: { skills_sharing: true } })).toBe(true);
    expect(parseSkillsSharing({ skills_sharing: "yes" })).toBe(false);
  });

  it("round 15 (F3): reads the real enterprise-api /me shape (skillsSharing + featureFlags)", () => {
    expect(parseSkillsSharing({ email: "a@b.c", featureFlags: [], skillsSharing: true })).toBe(true);
    expect(parseSkillsSharing({ featureFlags: ["chat", "skills_sharing"], skillsSharing: false })).toBe(true);
    expect(parseSkillsSharing({ featureFlags: ["chat"], skillsSharing: false })).toBe(false);
    expect(parseSkillsSharing({ featureFlags: "skills_sharing" })).toBe(false);
    expect(parseSkillsSharing({ skillsSharing: "true" })).toBe(false);
    expect(parseSkillsSharing({ email: "a@b.c" })).toBe(false);
    expect(parseSkillsSharing(null)).toBe(false);
  });

  it("is never fetched for the community profile", async () => {
    const core = fakeTeamCore(() => ({ status: 200, body: { skills_sharing: true } }));
    resetTauri(core.handlers);
    expect(await fetchSkillsSharing("nan")).toBe(false);
    expect(core.requests).toHaveLength(0);
    expect(await fetchSkillsSharing(P)).toBe(true);
    expect(core.requests[0]).toMatchObject({ method: "GET", path: "/api/auth/me" });
  });

  it("is unknown (null), not off, when /api/auth/me fails", async () => {
    resetTauri(fakeTeamCore(() => ({ status: 401 })).handlers);
    expect(await fetchSkillsSharing(P)).toBeNull();
    resetTauri(fakeTeamCore(() => ({ fail: "offline" })).handlers);
    expect(await fetchSkillsSharing(P)).toBeNull();
  });
});

describe("derived state", () => {
  const view = (patch: Partial<CacheView>): CacheView => ({ ...EMPTY_VIEW, ...patch });

  it("the library is approved rows, featured first, server order kept", () => {
    const v = view({
      skills: [
        meta("a"),
        meta("b", { featured: true }),
        meta("p", { status: "pending" }),
        meta("c"),
        meta("d", { featured: true }),
        meta("r", { status: "rejected" }),
      ],
    });
    expect(teamLibrary(v).map((m) => m.id)).toEqual(["b", "d", "a", "c"]);
  });

  it("only cached team skills in use are offered in the picker, with a team: id", () => {
    const v = view({ skills: [meta("a"), meta("b"), meta("c")], cached: { b: "x", c: "x" }, adopted: ["a", "b"] });
    expect(usableTeamSkills(v).map((s) => s.id)).toEqual([`${TEAM_PREFIX}b`]);
    expect(teamAsSkill(meta("a")).title).toBe("Title a");
  });

  it("share state: local, in review, shared, not approved with its reason, edited", () => {
    const skill = local();
    expect(shareStateFor(skill, view({}))).toEqual({ kind: "local" });
    const link = { remote_id: "sk", sha: "s", local_updated_at: 10 };
    // Linked but the row is gone: local again.
    expect(shareStateFor(skill, view({ links: { [LOCAL]: link } }))).toEqual({ kind: "local" });
    const withRow = (status: string, reason: string | null = null) =>
      view({ links: { [LOCAL]: link }, skills: [meta("sk", { status, reject_reason: reason })] });
    expect(shareStateFor(skill, withRow("pending"))).toMatchObject({ kind: "pending", edited: false });
    expect(shareStateFor(skill, withRow("approved"))).toMatchObject({ kind: "approved", edited: false });
    expect(shareStateFor(skill, withRow("rejected", "Too vague"))).toEqual({
      kind: "rejected",
      live: false,
      edited: false,
      reason: "Too vague",
      audience: "org",
      recipients: [],
      pendingAudience: null,
    });
    expect(shareStateFor(local({ updated_at: 11 }), withRow("approved"))).toMatchObject({ edited: true });
  });

  it("status and error mapping", () => {
    expect(problemForStatus(200)).toBeNull();
    expect(problemForStatus(304)).toBeNull();
    expect(problemForStatus(404)).toBe("disabled");
    expect(problemForStatus(401)).toBe("expired");
    expect(problemForStatus(403)).toBe("forbidden");
    expect(problemForStatus(429)).toBe("rate_limited");
    expect(problemForStatus(500)).toBe("generic");
    expect(problemForError({ code: "no_session" })).toBe("expired");
    expect(problemForError({ code: "offline" })).toBe("offline");
    expect(problemForError({ code: "bundle", reason: { code: "too_many_files" } })).toBe("invalid");
    expect(problemForError("boom")).toBe("generic");
  });

  it("round 16: reads {code, detail} objects and falls back to substrings of a string error", () => {
    expect(problemForError({ code: "no_session", detail: "NoSession" })).toBe("expired");
    expect(problemForError({ code: "unavailable", detail: "Unavailable" })).toBe("offline");
    expect(problemForError({ code: "request_invalid", detail: "RequestInvalid" })).toBe("generic");
    expect(problemForError("NoSession")).toBe("expired");
    expect(problemForError("no_session")).toBe("expired");
    expect(problemForError("Offline")).toBe("offline");
    expect(problemForError("Unavailable")).toBe("offline");
    expect(problemForError("Bundle { reason: TooManyFiles }")).toBe("invalid");
    expect(problemForError("bundle not cached")).toBe("invalid");
    expect(problemForError(new Error("offline"))).toBe("offline");
    expect(problemForError(null)).toBe("generic");
  });

  it("round 16: parseErrorDetail returns the core detail or the raw text", () => {
    expect(parseErrorDetail({ code: "io", detail: "Io" })).toBe("Io");
    expect(parseErrorDetail("invalid args `body` for command")).toBe("invalid args `body` for command");
    expect(parseErrorDetail(new Error("boom"))).toBe("boom");
    expect(parseErrorDetail({ code: "io" })).toBeNull();
    expect(parseErrorDetail("")).toBeNull();
    expect(parseErrorDetail(undefined)).toBeNull();
  });

  it("round 16: a thrown core refusal keeps its validator reason", () => {
    expect(
      shareFailureForError({ code: "bundle", detail: "d", reason: { code: "secret_detected", path: "references/a.md" } }),
    ).toEqual({ problem: "invalid", reason: { code: "secret_detected", path: "references/a.md" }, detail: "d" });
    expect(shareFailureForError({ code: "offline", detail: "Offline" })).toEqual({
      problem: "offline",
      reason: null,
      detail: "Offline",
    });
  });

  it("round 16: server publish errors map to problems with the reason and the path", () => {
    expect(
      shareFailureForReply(400, { error: "secret_detected", detail: '"references/brand.md" looks like it contains a credential' }),
    ).toMatchObject({ problem: "invalid", reason: { code: "secret_detected", path: "references/brand.md" } });
    expect(shareFailureForReply(400, { error: "invalid_title", detail: "title must be 1..80 characters" })).toMatchObject({
      problem: "invalid",
      reason: { code: "invalid_title" },
    });
    expect(shareFailureForReply(400, { error: "missing_skill_md" }).reason).toEqual({ code: "path_invalid", path: "SKILL.md" });
    expect(shareFailureForReply(413, { error: "payload_too_large" }).reason).toEqual({ code: "bundle_too_large" });
    expect(shareFailureForReply(400, { error: "invalid_body" })).toMatchObject({ problem: "invalid", reason: null });
    expect(shareFailureForReply(409, { error: "name_taken" }).problem).toBe("name_taken");
    expect(shareFailureForReply(409, { error: "sha256_mismatch" }).problem).toBe("stale");
    expect(shareFailureForReply(409, { error: "skill_hidden" }).problem).toBe("stale");
    expect(shareFailureForReply(429, { error: "skill_limit_reached" }).problem).toBe("library_full");
    expect(shareFailureForReply(429, { error: "pending_limit_reached" }).problem).toBe("limit_reached");
    // QA1: the row's name never changes; a mismatch has its own problem.
    expect(shareFailureForReply(400, { error: "name_mismatch", detail: "a skill's name cannot change" })).toEqual({
      problem: "name_mismatch",
      reason: null,
      detail: "HTTP 400 name_mismatch a skill's name cannot change",
    });
    expect(shareFailureForReply(429, { error: "rate_limited" }).problem).toBe("rate_limited");
    expect(shareFailureForReply(403, { error: "not_author" }).problem).toBe("forbidden");
    expect(shareFailureForReply(503, { error: "storage_unavailable" })).toEqual({
      problem: "generic",
      reason: null,
      detail: "HTTP 503 storage_unavailable",
    });
    expect(shareFailureForReply(502, null).detail).toBe("HTTP 502");
  });

  it("round 16: a skill the core refuses to bundle never reaches the network and says why", async () => {
    const skill = local();
    const core = fakeTeamCore(api([]), () => [skill]);
    resetTauri({
      ...core.handlers,
      skills_bundle: () => {
        throw { code: "secret_detected", path: "references/a.txt" };
      },
    });
    expect(await shareSkill(P, skill, null)).toEqual({
      ok: false,
      problem: "invalid",
      reason: { code: "secret_detected", path: "references/a.txt" },
      detail: null,
    });
    expect(core.requests).toHaveLength(0);
  });

  it("parses the list body and needs only missing or outdated bundles of skills in use", () => {
    expect(parseList({ nope: 1 })).toBeNull();
    const parsed = parseList({ skills: [meta("a"), { id: "" }, "x", meta("b")], etag: '"e"' });
    expect(parsed?.skills.map((m) => m.id)).toEqual(["a", "b"]);
    expect(parsed?.etag).toBe('"e"');
    const v = view({
      skills: [meta("a"), meta("b"), meta("p", { status: "pending" }), meta("n")],
      cached: { a: meta("a").updated_at, b: "old" },
      adopted: ["a", "b", "p"],
    });
    expect(bundlesToFetch(v).map((m) => m.id)).toEqual(["b"]);
  });
});

describe("the bundle contract (round 15/F1)", () => {
  const row = meta("sk_1");
  const files = [{ path: "SKILL.md", content: "---\nname: x\n---\n\nBody\n" }];
  const reply = (patch: Record<string, unknown> = {}) => ({
    skill: row,
    version: "approved",
    sha256: "abc123",
    bundle: { files },
    ...patch,
  });

  it("requests the approved version by id, URL-encoded", () => {
    expect(bundlePath("sk_1")).toBe("/api/skills/sk_1?version=approved");
    expect(bundlePath("a b")).toBe("/api/skills/a%20b?version=approved");
  });

  it("parses {skill, version, sha256, bundle:{files}} into the row plus its files", () => {
    expect(parseBundleResponse(reply())).toEqual({ ...row, files });
  });

  it("drops extra file fields so only {path, content} reach the core", () => {
    const parsed = parseBundleResponse(reply({ bundle: { files: [{ ...files[0], mode: 420 }] } }));
    expect(parsed?.files).toEqual(files);
  });

  it.each([
    ["metadata only (no ?version)", { version: null, sha256: null, bundle: null }],
    ["the pending version", { version: "pending" }],
    ["no sha256", { sha256: null }],
    ["an empty sha256", { sha256: "" }],
    ["files inside skill instead of bundle", { skill: { ...row, files }, bundle: null }],
    ["a bare array as bundle", { bundle: files }],
    ["an empty bundle", { bundle: { files: [] } }],
    ["a malformed file", { bundle: { files: [{ path: "SKILL.md" }] } }],
    ["no skill row", { skill: null }],
  ])("refuses %s", (_label, patch) => {
    expect(parseBundleResponse(reply(patch))).toBeNull();
  });

  it("refuses non-object bodies", () => {
    expect(parseBundleResponse(null)).toBeNull();
    expect(parseBundleResponse("x")).toBeNull();
  });
});

describe("share with people: the row fields", () => {
  it("parseList reads mine, audience, shared_with_me and recipients; an old row reads as org", () => {
    const parsed = parseList({
      skills: [
        {
          id: "p",
          name: "brand-kit",
          status: "approved",
          mine: true,
          audience: "people",
          shared_with_me: false,
          recipients: [{ user_id: "u1", name: "Ana" }, { name: "no id" }, "junk"],
        },
        { id: "o", name: "old", status: "approved" },
        { id: "w", status: "approved", audience: "everyone", shared_with_me: true, mine: "yes" },
      ],
    });
    expect(parsed?.skills[0]).toMatchObject({
      mine: true,
      audience: "people",
      shared_with_me: false,
      recipients: [{ user_id: "u1", name: "Ana" }],
    });
    expect(parsed?.skills[1]).toMatchObject({ mine: false, audience: "org", shared_with_me: false, recipients: [] });
    // Unknown audiences fall back to org; only a real true counts.
    expect(parsed?.skills[2]).toMatchObject({ mine: false, audience: "org", shared_with_me: true });
  });

  it("a people share is approved at once and shows in the library and the share state with its recipients", () => {
    const row = meta("sk", { audience: "people", mine: true, recipients: [{ user_id: "u1", name: "Ana" }] });
    const v = { ...EMPTY_VIEW, skills: [row], links: { [LOCAL]: { remote_id: "sk", sha: "s", local_updated_at: 10 } } };
    expect(teamLibrary(v).map((m) => m.id)).toEqual(["sk"]);
    expect(shareStateFor(local(), v)).toEqual({
      kind: "approved",
      live: true,
      edited: false,
      reason: null,
      audience: "people",
      recipients: [{ user_id: "u1", name: "Ana" }],
      pendingAudience: null,
    });
  });

  it("a 304 keeps the stored people rows (the ETag logic is unchanged)", async () => {
    const rows = [meta("sw", { audience: "people", shared_with_me: true, author_name: "Luis" })];
    const core = fakeTeamCore(api([{ status: 200, etag: '"v1"', body: { skills: rows } }, { status: 304, etag: '"v1"' }]));
    resetTauri(core.handlers);
    await syncTeam(P);
    const second = await syncTeam(P);
    expect(core.requests.filter((r) => r.path === "/api/skills").map((r) => r.ifNoneMatch)).toEqual([null, '"v1"']);
    expect(second.problem).toBeNull();
    expect(teamLibrary(second.view)[0]).toMatchObject({ id: "sw", shared_with_me: true, author_name: "Luis" });
  });
});

describe("share with people: the members", () => {
  const ana = { user_id: "u1", name: "Ana Pérez", email: "ana@example.com" };
  const luis = { user_id: "u2", name: "Luis", email: "luis@corp.example" };

  it("parsePeople reads {people, total} (or a bare array), drops rows without an id", () => {
    expect(parsePeople({ people: [ana, luis], total: 250 })).toEqual({ people: [ana, luis], total: 250 });
    expect(parsePeople([ana, { name: "x" }, null])).toEqual({ people: [ana], total: 1 });
    // A missing or impossible total is the count received.
    expect(parsePeople({ people: [luis] })).toEqual({ people: [luis], total: 1 });
    expect(parsePeople({ people: [luis], total: -3 })).toEqual({ people: [luis], total: 1 });
    expect(peopleComplete({ people: [luis], total: 1 })).toBe(true);
    expect(peopleComplete({ people: [luis], total: 2 })).toBe(false);
    expect(parsePeople({ user_id: "u1" })).toBeNull();
    expect(parsePeople("nope")).toBeNull();
  });

  it("filterPeople matches name or email, without accents or case", () => {
    expect(filterPeople([ana, luis], "PEREZ")).toEqual([ana]);
    expect(filterPeople([ana, luis], "corp")).toEqual([luis]);
    expect(filterPeople([ana, luis], "  ")).toEqual([ana, luis]);
  });

  it("fetchPeople: 200 lists, 404 is an older server (unsupported), other failures are problems", async () => {
    const cases: Array<[ApiReply, unknown]> = [
      [{ status: 200, body: { people: [ana], total: 1 } }, { people: [ana], total: 1 }],
      [{ status: 404 }, { unsupported: true }],
      [{ status: 401 }, { problem: "expired" }],
      [{ status: 429 }, { problem: "rate_limited" }],
      [{ status: 200, body: { nope: 1 } }, { problem: "generic" }],
      [{ fail: "offline" }, { problem: "offline" }],
    ];
    for (const [reply, expected] of cases) {
      const core = fakeTeamCore(() => reply);
      resetTauri(core.handlers);
      expect(await fetchPeople(P)).toEqual(expected);
      expect(core.requests.map((r) => `${r.method} ${r.path}`)).toEqual(["GET /api/skills/people?limit=200"]);
    }
  });

  it("asks the server's max page and searches with an encoded q", async () => {
    expect(peoplePath()).toBe("/api/skills/people?limit=200");
    expect(peoplePath("  ")).toBe("/api/skills/people?limit=200");
    expect(peoplePath("ana@x.com&admin=1")).toBe("/api/skills/people?limit=200&q=ana%40x.com%26admin%3D1");
    const core = fakeTeamCore(() => ({ status: 200, body: { people: [luis], total: 1 } }));
    resetTauri(core.handlers);
    expect(await fetchPeople(P, "luis")).toEqual({ people: [luis], total: 1 });
    expect(core.requests[0].path).toBe("/api/skills/people?limit=200&q=luis");
  });

  it("maps the audience / recipient 400 codes to their own problems", () => {
    const cases: Array<[string, string]> = [
      ["recipient_not_member", "recipient_not_member"],
      ["too_many_recipients", "too_many_recipients"],
      ["recipients_required", "recipients_required"],
      ["recipient_is_author", "recipient_is_author"],
      ["invalid_audience", "audience_invalid"],
      ["invalid_recipient", "audience_invalid"],
      ["recipients_not_allowed", "audience_invalid"],
    ];
    for (const [code, problem] of cases) {
      expect(shareFailureForReply(400, { error: code, detail: "d" }).problem).toBe(problem);
    }
    // Inherited keys are not codes.
    expect(shareFailureForReply(400, { error: "constructor" }).problem).toBe("invalid");
  });

  it("served rows: approved, or an approved version pending again; never hidden", () => {
    expect(isServed(meta("a"))).toBe(true);
    expect(isServed(meta("a", { status: "pending", approved_sha256: "abc" }))).toBe(true);
    expect(isServed(meta("a", { status: "pending" }))).toBe(false);
    expect(isServed(meta("a", { status: "hidden", approved_sha256: "abc" }))).toBe(false);
    const v = {
      ...EMPTY_VIEW,
      skills: [meta("a", { status: "pending", approved_sha256: "abc" }), meta("b", { status: "pending" })],
      adopted: ["a", "b"],
    };
    expect(teamLibrary(v).map((m) => m.id)).toEqual(["a"]);
    expect(bundlesToFetch(v).map((m) => m.id)).toEqual(["a"]);
  });

  it("the author falls back to author_email (enterprise-api sends no name)", () => {
    const parsed = parseList({ skills: [{ id: "x", status: "approved", author_email: "luis@example.com" }] });
    expect(parsed?.skills[0].author_name).toBe("luis@example.com");
    const both = parseList({ skills: [{ id: "x", status: "approved", author_name: "Luis", author_email: "l@x" }] });
    expect(both?.skills[0].author_name).toBe("Luis");
  });
});

describe("share with people: the publish body", () => {
  it("shareTargetFields: none keeps the row's audience; org; people deduplicated", () => {
    expect(shareTargetFields(null)).toEqual({});
    expect(shareTargetFields({ audience: "org" })).toEqual({ audience: "org" });
    expect(shareTargetFields({ audience: "people", recipients: ["u1", "u2", "u1"] })).toEqual({
      audience: "people",
      recipients: ["u1", "u2"],
    });
  });

  it("shareSkill sends the audience and recipients next to {name, title, files}", async () => {
    const skill = local();
    const core = fakeTeamCore(
      api([], (req) =>
        req.method === "POST"
          ? { status: 201, body: { skill: meta("sk_p", { audience: "people", recipients: [{ user_id: "u1", name: "Ana" }] }) } }
          : null,
      ),
      () => [skill],
    );
    resetTauri(core.handlers);
    const result = await shareSkill(P, skill, null, [], { audience: "people", recipients: ["u1"] });
    expect(result.ok).toBe(true);
    const sent = core.requests.find((r) => r.method === "POST")?.body as Record<string, unknown>;
    expect(Object.keys(sent).sort()).toEqual(["audience", "files", "name", "recipients", "title"]);
    expect(sent.recipients).toEqual(["u1"]);
    if (result.ok) expect(result.view.skills.find((m) => m.id === "sk_p")?.audience).toBe("people");
  });
});

describe("bug fix: editing your own team skill", () => {
  const row = meta("sk_brand", { name: "brand-kit", title: "Brand Kit", mine: true });

  it("with a linked local copy, returns it and creates nothing", async () => {
    const skill = local();
    const v: CacheView = { ...EMPTY_VIEW, skills: [row], links: { [LOCAL]: { remote_id: "sk_brand", sha: "s", local_updated_at: 10 } } };
    const core = fakeTeamCore(api([]));
    resetTauri({ ...core.handlers, skills_create: () => { throw new Error("must not create"); } });
    const result = await ownTeamSkillForEdit(P, row, [skill], v);
    expect(result).toEqual({ ok: true, skill, view: v, created: false, titleChanged: false });
  });

  it("a link whose local skill is gone does not count: the bundle becomes a new local copy LINKED to the row", async () => {
    const created = local({ id: "c".repeat(32), name: "brand-kit-2", title: "Brand Kit", updated_at: 77 });
    const core = fakeTeamCore(api([{ status: 200, body: { skills: [row] } }]), () => [created]);
    resetTauri({
      ...core.handlers,
      skills_create: () => created,
      skills_bundle: bundleHonoringName(() => [created]),
    });
    await syncTeam(P);
    const v: CacheView = { ...(await syncTeam(P)).view };
    v.links = { ["d".repeat(32)]: { remote_id: "sk_brand", sha: "s", local_updated_at: 1 } };
    const result = await ownTeamSkillForEdit(P, row, [], v);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.created).toBe(true);
    expect(result.skill).toBe(created);
    // The reshare later sends the ROW's slug, never the copy's own one.
    expect(core.state.links[created.id]).toEqual({
      remote_id: "sk_brand",
      remote_name: "brand-kit",
      sha: `sha-${created.id}-77`,
      local_updated_at: 77,
    });
    expect(result.view.links[created.id]?.remote_id).toBe("sk_brand");
  });

  it("does not flag a changed title when the row was renamed elsewhere: the loaded bundle decides", async () => {
    const row = meta("sk_brand", { name: "brand-kit", title: "Brand Kit", mine: true });
    const renamed = { ...row, title: "Brand Kit Pro" };
    const created = local({ id: "c".repeat(32), name: "brand-kit", title: "Brand Kit", updated_at: 77 });
    const core = fakeTeamCore(
      api([
        { status: 200, body: { skills: [row] } },
        { status: 200, body: { skills: [renamed] } },
      ]),
      () => [created],
    );
    core.state.adopted = [row.id];
    resetTauri({
      ...core.handlers,
      skills_create: () => created,
      skills_bundle: bundleHonoringName(() => [created]),
    });
    await syncTeam(P);
    // The list is renamed on the server; the cached bundle keeps the old title.
    const { view } = await syncTeam(P);
    const result = await ownTeamSkillForEdit(P, renamed, [], view);
    expect(result).toMatchObject({ ok: true, created: true, titleChanged: false });
    if (!result.ok) return;
    expect(result.skill.title).toBe("Brand Kit");
  });

  it("flags the notice only when a local skill took the loaded title and the core suffixed it", async () => {
    const row = meta("sk_brand", { name: "brand-kit", title: "Brand Kit", mine: true });
    const existing = local({ title: "Brand Kit" });
    const created = local({ id: "c".repeat(32), name: "brand-kit-2", title: "Brand Kit 2", updated_at: 77 });
    const core = fakeTeamCore(api([{ status: 200, body: { skills: [row] } }]), () => [created]);
    core.state.adopted = [row.id];
    resetTauri({
      ...core.handlers,
      skills_create: () => created,
      skills_bundle: bundleHonoringName(() => [created]),
    });
    const { view } = await syncTeam(P);
    const result = await ownTeamSkillForEdit(P, row, [existing], view);
    expect(result).toMatchObject({ ok: true, created: true, titleChanged: true });
    if (!result.ok) return;
    expect(result.skill.title).toBe("Brand Kit 2");
  });

  it("recovers the author's pending revision without replacing the approved cache", async () => {
    const pending = { ...row, status: "pending", approved_sha256: "old" };
    const created = local({ instructions: "New text", references: [{ name: "notes.md", content: "Updated" }] });
    const core = fakeTeamCore(api([{ status: 200, body: { skills: [pending] } }], (req) => {
      if (req.path.endsWith("?version=approved")) return { status: 200, body: wireSkill(pending, "Old text") };
      if (!req.path.endsWith("?version=pending")) return null;
      const body = wireSkill(pending, "New text");
      body.bundle!.files[1].content = "Updated";
      return { status: 200, body: { ...body, version: "pending" } };
    }), () => [created]);
    core.state.adopted = [row.id];
    const parse = vi.fn(() => created);
    const create = vi.fn(() => created);
    core.state.adopted = [row.id];
    resetTauri({ ...core.handlers, skills_team_parse_draft: parse, skills_create: create });
    const { view } = await syncTeam(P);
    const result = await ownTeamSkillForEdit(P, pending, [], view);
    expect(result.ok).toBe(true);
    expect(parse).toHaveBeenCalledWith(expect.objectContaining({
      skill: expect.objectContaining({ files: [
        expect.objectContaining({ content: expect.stringContaining("New text") }),
        { path: "references/notes.md", content: "Updated" },
      ] }),
    }));
    expect(create).toHaveBeenCalledWith({ input: expect.objectContaining({
      instructions: "New text", references: created.references,
    }) });
    expect(core.state.bundles[row.id].instructions).toBe("Old text");
    expect(core.state.links[created.id].remote_id).toBe(row.id);
  });

  it.each([
    [{ status: 404 }, "stale"],
    [{ status: 200, body: wireSkill(row) }, "invalid"],
    [{ fail: "offline" }, "offline"],
  ] as const)("never edits an old copy if the pending revision is unavailable (%s)", async (reply, problem) => {
    const core = fakeTeamCore(() => reply);
    const create = vi.fn();
    resetTauri({ ...core.handlers, skills_create: create });
    const result = await ownTeamSkillForEdit(P, { ...row, status: "pending" }, [], EMPTY_VIEW);
    expect(result).toEqual({ ok: false, problem });
    expect(core.requests[0].path).toBe("/api/skills/sk_brand?version=pending");
    expect(create).not.toHaveBeenCalled();
  });

  it("a bundle that cannot load reports the problem and creates nothing", async () => {
    const core = fakeTeamCore(() => ({ status: 429 }));
    let creates = 0;
    resetTauri({ ...core.handlers, skills_create: () => { creates += 1; return local(); } });
    expect(await ownTeamSkillForEdit(P, row, [], EMPTY_VIEW)).toEqual({ ok: false, problem: "rate_limited" });
    expect(creates).toBe(0);
  });
});

describe("review fixes", () => {
  it("Security nit: recipient ids are lowercased before deduplicating", () => {
    expect(shareTargetFields({ audience: "people", recipients: ["AB-1", "ab-1", "Cd-2"] })).toEqual({
      audience: "people",
      recipients: ["ab-1", "cd-2"],
    });
  });

  it("recipient_not_member carries who left", () => {
    const failure = shareFailureForReply(400, { error: "recipient_not_member", detail: "x", recipients: ["u2", 7] });
    expect(failure).toMatchObject({ problem: "recipient_not_member", recipients: ["u2"] });
    expect(shareFailureForReply(400, { error: "too_many_recipients" }).recipients).toBeUndefined();
  });

  it("a publish reply without audience or recipients keeps what was sent (QA nit)", () => {
    const parsed = meta("sk", { mine: false, audience: "org", recipients: [] });
    const people = publishedRow(parsed, { id: "sk" }, undefined, {
      audience: "people",
      recipients: ["U1"],
      names: { U1: "ana@example.com" },
    });
    expect(people).toMatchObject({ mine: true, audience: "people", recipients: [{ user_id: "u1", name: "ana@example.com" }] });
    const previous = meta("sk", { audience: "people", recipients: [{ user_id: "u9", name: "Old" }] });
    // No target (a plain reshare): the row's own audience and people stay.
    expect(publishedRow(parsed, { id: "sk" }, previous, null)).toMatchObject({
      audience: "people",
      recipients: [{ user_id: "u9", name: "Old" }],
    });
    // During org review the approved audience is still the previous people.
    expect(publishedRow(meta("sk", { status: "pending", audience: "people", pending_audience: "org" }),
      { id: "sk", audience: "people" }, previous, { audience: "org" })).toMatchObject({
      audience: "people", recipients: previous.recipients,
    });
    // A reply that says it wins.
    expect(
      publishedRow(meta("sk", { audience: "org" }), { id: "sk", audience: "org", recipients: [] }, previous, null),
    ).toMatchObject({ audience: "org", recipients: [] });
  });

  it("ownTeamSkillForEdit: a refused create or a failed link is reported", async () => {
    const row = meta("sk_brand", { name: "brand-kit", mine: true });
    const core = fakeTeamCore(api([{ status: 200, body: { skills: [row] } }]));
    resetTauri({ ...core.handlers, skills_create: () => { throw { code: "too_many_files" }; } });
    await syncTeam(P);
    expect(await ownTeamSkillForEdit(P, row, [], (await syncTeam(P)).view)).toEqual({
      ok: false,
      error: { code: "too_many_files" },
    });

    const created = local({ id: "c".repeat(32) });
    const core2 = fakeTeamCore(api([{ status: 200, body: { skills: [row] } }]), () => [created]);
    resetTauri({
      ...core2.handlers,
      skills_create: () => created,
      skills_team_link: () => { throw { code: "io" }; },
    });
    const v = (await syncTeam(P)).view;
    expect(await ownTeamSkillForEdit(P, row, [], v)).toEqual({ ok: false, problem: "generic" });
  });
});
