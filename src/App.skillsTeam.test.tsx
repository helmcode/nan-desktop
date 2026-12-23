// @vitest-environment jsdom
// Shared skills (S4) over the mocked Tauri IPC and a fake library API:
// "Share with my team" gating (hidden on NaN and without the org flag), the
// share dialog (exactly what teammates see + the warning), the POST bundle,
// the card states and "Share again" (PUT), the Team tab (featured first,
// sanitized read-only view with provenance, Use in the chat, Stop using,
// Duplicate),
// the 15-minute ETag refresh and the 404 / 429 / 401 states.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invokedWith, resetTauri } from "./test/tauriMock";
import { fakeTeamCore, localBundleOf, meta, skillRoute, wireSkill, type ApiReply, type ApiRequest } from "./test/teamMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { writeProjects } from "./projects/store";
import { openSkillPicker } from "./test/composerAddMenu";
import App from "./App";
import { I18nProvider, type Locale } from "./i18n";
import { resolvedTitle, type Skill, type SkillInput } from "./skills/skills";
import { TEAM_SYNC_INTERVAL_MS, planNextSync, type ShareLink, type TeamMeta } from "./skills/team";
import type { ChatMessageRow } from "./types";

const LOCAL = "0123456789abcdef0123456789abcdef";
const WARNING_EN =
  "Your name will appear as the author. An administrator will review it before your team sees it.";
const WARNING_ES = "Tu nombre aparecerá como autor. Un administrador la revisará antes de que el equipo la vea.";

function row(id: number, role: string, content: string): ChatMessageRow {
  return { id, conversation_id: 7, role, content, model: null, created_at: "", partial: false, media_path: null, sources: [] };
}

function weekly(patch: Partial<Skill> = {}): Skill {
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

type Setup = {
  profile?: "nan" | "helmcode";
  sharing?: boolean;
  /** Override for `GET /api/auth/me` (the org flags). */
  me?: { status: number; body?: Record<string, unknown> };
  /** The realm identity the core reports (privacy fix: the chip's source). */
  activeUser?: { email: string | null; realm: string } | null;
  skills?: Skill[];
  rows?: TeamMeta[];
  links?: Record<string, ShareLink>;
  instructions?: Record<string, string>;
  /** Overrides for `GET /api/skills` (the list), checked first. */
  list?: (req: ApiRequest) => ApiReply | null;
  /** Overrides for `GET /api/skills/{id}` (a bundle), before the row lookup. */
  bundle?: (req: ApiRequest) => ApiReply | null;
  /** Overrides for a publish (`POST /api/skills`, `PUT /api/skills/{id}`). */
  publish?: (req: ApiRequest) => ApiReply | null;
  /** `GET /api/skills/people[?...]`; unset answers 404 like a server without it. */
  people?: ApiReply | ((req: ApiRequest) => ApiReply);
  /** Team skills already in use (pressed "Use" in an earlier session). */
  adopted?: string[];
  /** Core command overrides, applied after the fake team core. */
  core?: Record<string, (args: Record<string, unknown> | undefined) => unknown>;
};

/// The chat handlers, a local skills store and a stateful library API.
function setup(opts: Setup = {}) {
  const profile = opts.profile ?? "helmcode";
  let store = [...(opts.skills ?? [])];
  const rows = [...(opts.rows ?? [])];
  let version = 1;
  let created = 0;
  const route = (req: ApiRequest): ApiReply => {
    if (req.path === "/api/auth/me") {
      if (opts.me) return { status: opts.me.status, body: opts.me.body ?? {} };
      // The real enterprise-api /me shape (handlers/auth.go Me).
      return {
        status: 200,
        body: {
          email: "ana@example.com",
          featureFlags: opts.sharing ? ["chat", "skills_sharing"] : ["chat"],
          skillsSharing: opts.sharing === true,
        },
      };
    }
    if (req.method === "GET" && req.path === "/api/skills") {
      const override = opts.list?.(req);
      if (override) return override;
      const etag = `"v${version}"`;
      if (req.ifNoneMatch === etag) return { status: 304, etag };
      return { status: 200, etag, body: { skills: rows, etag } };
    }
    if (req.method === "GET" && /^\/api\/skills\/people(\?|$)/.test(req.path)) {
      const people = opts.people ?? { status: 404 };
      return typeof people === "function" ? people(req) : people;
    }
    const { id, query } = skillRoute(req.path) ?? { id: "", query: "" };
    if (req.method === "GET") {
      const override = opts.bundle?.(req);
      if (override) return override;
    }
    if (req.method === "POST" || req.method === "PUT") {
      const override = opts.publish?.(req);
      if (override) return override;
    }
    if (req.method === "POST") {
      const added = meta("sk_new", { status: "pending", title: "Weekly report", author_name: "Me" });
      rows.push(added);
      version += 1;
      return { status: 201, body: { skill: added } };
    }
    if (req.method === "PUT") {
      const index = rows.findIndex((r) => r.id === id);
      rows[index] = { ...rows[index], status: "pending", reject_reason: null };
      version += 1;
      return { status: 200, body: { skill: rows[index] } };
    }
    if (req.method === "GET") {
      const found = rows.find((r) => r.id === id);
      return found ? { status: 200, body: wireSkill(found, opts.instructions?.[id], query) } : { status: 404 };
    }
    return { status: 500 };
  };
  const core = fakeTeamCore(route, () => store);
  Object.assign(core.state.links, opts.links ?? {});
  core.state.adopted = [...(opts.adopted ?? [])];
  let next = 0;
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: profile, name: profile, has_key: true, key_mask: "sk-…abcd" }],
      active_profile: profile,
      active_user: opts.activeUser === undefined ? { email: "ana@example.com", realm: "realm-ana" } : opts.activeUser,
    }),
    conversation_list: () => [{ id: 7, title: "Notes", updated_at: "", last_message: null }],
    messages_list: () => [row(1, "user", "Summarize my notes weekly")],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    chat_send: () => undefined,
    artifacts_request: () => ({ status: 200, body: { orgId: "12345678-1234-1234-1234-123456789abc" } }),
    skills_list: () => store,
    skills_create: (args: Record<string, unknown> | undefined) => {
      const input = args?.input as SkillInput;
      next += 1;
      const skill: Skill = {
        id: `${"c".repeat(31)}${next}`,
        name: "copy",
        title: resolvedTitle(input.title, store),
        description: input.description,
        instructions: input.instructions,
        references: input.references,
        created_at: 50,
        updated_at: 50,
      };
      store = [skill, ...store];
      created += 1;
      return skill;
    },
    skills_update: (args: Record<string, unknown> | undefined) => {
      // Regenerates the record like the core: new text, a later updated_at.
      const input = args?.input as SkillInput;
      const old = store.find((s) => s.id === args?.id) as Skill;
      const updated: Skill = { ...old, ...input, updated_at: old.updated_at + 100 };
      store = store.map((s) => (s.id === updated.id ? updated : s));
      return updated;
    },
    skills_delete: () => undefined,
    ...core.handlers,
    ...(opts.core ?? {}),
  });
  return { core, rows, created: () => created, bump: () => { version += 1; } };
}

function renderApp(locale: Locale = "en") {
  return render(
    <I18nProvider initial={locale}>
      <App />
    </I18nProvider>,
  );
}

async function openSkills(settings = "Settings", skills = "Skills"): Promise<void> {
  fireEvent.click(await screen.findByRole("button", { name: /Account menu|Menú de la cuenta/ }));
  fireEvent.click(await screen.findByRole("menuitem", { name: settings }));
  fireEvent.click(await screen.findByRole("button", { name: skills }));
  await screen.findByRole("heading", { name: skills, level: 1 });
}

async function openTeamTab(name = "Team"): Promise<void> {
  fireEvent.click(await screen.findByRole("tab", { name }));
}

/**
 * Captures the team sync delays (the short retries and the 15-minute
 * refresh) without firing them; everything else keeps the real timer.
 */
function captureSyncTimers(): Array<{ delay: number; run: () => void }> {
  const timers: Array<{ delay: number; run: () => void }> = [];
  const original = window.setTimeout.bind(window);
  const watched = [60_000, 5 * 60_000, TEAM_SYNC_INTERVAL_MS];
  vi.spyOn(window, "setTimeout").mockImplementation(((handler: TimerHandler, timeout?: number) => {
    if (typeof timeout === "number" && watched.includes(timeout)) {
      timers.push({ delay: timeout, run: handler as () => void });
      return original(() => {}, 1_000_000);
    }
    return original(handler as () => void, timeout);
  }) as unknown as typeof window.setTimeout);
  return timers;
}

/** The most recent captured timer with that delay (throws when none exists). */
function lastTimerFor(timers: Array<{ delay: number; run: () => void }>, delay: number): () => void {
  const matches = timers.filter((t) => t.delay === delay);
  const last = matches[matches.length - 1];
  if (!last) throw new Error(`no timer for delay ${delay}`);
  return last.run;
}

beforeEach(() => window.localStorage.clear());
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Share with my team: gating", () => {
  it("verifies the organization before reading or refreshing its local team cache", async () => {
    let finish!: () => void;
    const pending = new Promise<void>(resolve => { finish = resolve; });
    const { core } = setup({ core: {
      skills_team_request: async args => {
        if (args?.path === "/api/auth/me") await pending;
        return core.handlers.skills_team_request(args);
      },
    } });
    renderApp();
    await waitFor(() => expect(invokedWith("skills_team_request").some(req => req?.path === "/api/auth/me")).toBe(true));
    expect(invokedWith("skills_team_cache_load")).toEqual([]);
    expect(invokedWith("skills_team_request").some(req => req?.path === "/api/skills")).toBe(false);
    await act(async () => { finish(); await pending; });
    await waitFor(() => expect(invokedWith("skills_team_request").some(req => req?.path === "/api/skills")).toBe(true));
    expect(invokedWith("skills_team_cache_load").length).toBeGreaterThan(0);
  });

  it("round 13: the bottom-left chip shows the signed-in user's email", async () => {
    setup({ profile: "helmcode" });
    renderApp();
    await screen.findByText("ana@example.com");
    expect(screen.queryByText("Helmcode for teams")).toBeNull();
  });

  it("privacy fix: the chip names the verified realm identity, never a live /me guess", async () => {
    // Even when /api/auth/me would answer another email, the chip shows the
    // account whose realm is open (the identity the core bound at login).
    setup({ profile: "helmcode", me: { status: 200, body: { email: "mallory@example.com" } } });
    renderApp();
    await screen.findByText("ana@example.com");
    expect(screen.queryByText("mallory@example.com")).toBeNull();
  });

  it("round 13: without an email in the identity the chip keeps the platform label", async () => {
    setup({ profile: "helmcode", activeUser: { email: null, realm: "realm-x" } });
    renderApp();
    await screen.findByText("Helmcode for teams");
    expect(screen.queryByText("ana@example.com")).toBeNull();
  });

  it("is hidden on the community profile even with the flag, and NaN never calls the library", async () => {
    const { core } = setup({ profile: "nan", sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    expect(await screen.findByText("Weekly report")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /with my team/ })).toBeNull();
    expect(screen.queryByRole("tablist")).toBeNull();
    // No library surface may fire on the community profile (and since the
    // privacy fix the chip reads the realm identity, not /api/auth/me).
    expect(core.requests).toEqual([]);
  });

  it("round 15 (F3): on Helmcode with the org flag off it is visible but disabled and says why", async () => {
    const { core } = setup({ sharing: false, skills: [weekly()] });
    renderApp();
    await openSkills();
    await waitFor(() => expect(core.requests.some((r) => r.path === "/api/auth/me")).toBe(true));
    expect(await screen.findByRole("tab", { name: "Team" })).toBeTruthy();
    const button = screen.getByRole("button", { name: 'Share "Weekly report" with my team' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    const why = "Sharing with your team is turned off for your organization. An admin can turn it on in the Helmcode console.";
    expect(button.getAttribute("title")).toBe(why);
    expect(document.getElementById(button.getAttribute("aria-describedby") ?? "")?.textContent).toBe(why);
    fireEvent.click(button);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(core.requests.some((r) => r.method === "POST")).toBe(false);
  });

  it("round 15 (D6): with the org flag off and no own skills there is no share-off note", async () => {
    const { core } = setup({ sharing: false, skills: [] });
    renderApp();
    await openSkills();
    await waitFor(() => expect(core.requests.some((r) => r.path === "/api/auth/me")).toBe(true));
    expect(await screen.findByRole("tab", { name: "Team" })).toBeTruthy();
    expect(screen.queryByText(/turned off for your organization/)).toBeNull();
    expect(document.getElementById("skills-share-off")).toBeNull();
  });

  it("round 15 (F3): with /me unreachable the flag is unknown: no share action and no off note", async () => {
    const { core } = setup({ skills: [weekly()], me: { status: 500 } });
    renderApp();
    await openSkills();
    await waitFor(() => expect(core.requests.some((r) => r.path === "/api/auth/me")).toBe(true));
    expect(await screen.findByText("Weekly report")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /with my team/ })).toBeNull();
    expect(screen.queryByText(/turned off for your organization/)).toBeNull();
  });

  it("round 15 (F3): the real /me reply (skillsSharing + featureFlags) enables it from Mine", async () => {
    setup({ sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    // Mine is the default tab: the action is reachable without visiting Team.
    expect(screen.getByRole("tab", { name: "Mine" }).getAttribute("aria-selected")).toBe("true");
    const button = (await screen.findByRole("button", { name: 'Share "Weekly report" with my team' })) as HTMLButtonElement;
    expect(button.disabled).toBe(false);
    fireEvent.click(button);
    expect(await screen.findByRole("dialog", { name: "Share with my team" })).toBeTruthy();
    expect(screen.queryByText(/turned off for your organization/)).toBeNull();
  });

  it("is visible with the flag", async () => {
    setup({ sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    expect(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' })).toBeTruthy();
    expect(screen.getByText("Local")).toBeTruthy();
  });
});

describe("Share with my team: the flow", () => {
  it("the dialog shows exactly what teammates will see and the warning; confirm POSTs the bundle", async () => {
    const skill = weekly();
    const { core } = setup({ sharing: true, skills: [skill] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));

    const dialog = await screen.findByRole("dialog", { name: "Share with my team" });
    expect(within(dialog).getByText("This is exactly what your teammates will see:")).toBeTruthy();
    expect(within(dialog).getByText("Weekly report")).toBeTruthy();
    expect(within(dialog).getByText("Writes the weekly report")).toBeTruthy();
    // The instructions are rendered (sanitized markdown), not shown raw.
    expect(dialog.querySelector(".share-preview-body strong")?.textContent).toBe("bullets");
    expect(within(dialog).getByText("a.txt")).toBeTruthy();
    expect(within(dialog).getByText("z.md")).toBeTruthy();
    expect(within(dialog).getByText(WARNING_EN)).toBeTruthy();
    expect(core.requests.some((r) => r.method === "POST")).toBe(false);

    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const post = core.requests.find((r) => r.method === "POST");
    expect(post?.path).toBe("/api/skills");
    // enterprise-api's publish contract: the slug, the title and the files.
    expect(post?.body).toEqual({ name: "weekly-report", title: "Weekly report", files: localBundleOf(skill).files });
    expect((post?.body as { files: Array<{ path: string }> }).files.map((f) => f.path)).toEqual([
      "SKILL.md",
      "references/a.txt",
      "references/z.md",
    ]);
    expect(await screen.findByText("Pending approval")).toBeTruthy();
    expect(
      screen.getByText('"Weekly report" was sent for review. Your team will see it once an administrator approves it.'),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: 'Share "Weekly report" with my team' })).toBeNull();
  });

  it("cancel sends nothing", async () => {
    const { core } = setup({ sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(core.requests.some((r) => r.method === "POST")).toBe(false);
  });

  it("a rejected skill shows its reason; edited after sharing it offers Share again (PUT, back to review)", async () => {
    const { core } = setup({
      sharing: true,
      skills: [weekly({ updated_at: 10 })],
      rows: [meta("sk_1", { status: "rejected", reject_reason: "Too vague", author_name: "Me" })],
      links: { [LOCAL]: { remote_id: "sk_1", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    expect(await screen.findByText("Not approved")).toBeTruthy();
    expect(screen.getByText("Reason: Too vague")).toBeTruthy();
    fireEvent.click(
      screen.getByRole("button", { name: 'Share the new version of "Weekly report" with my team' }),
    );
    const dialog = await screen.findByRole("dialog", { name: "Share the new version" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share again" }));
    });
    await waitFor(() => expect(core.requests.some((r) => r.method === "PUT")).toBe(true));
    expect(core.requests.find((r) => r.method === "PUT")?.path).toBe("/api/skills/sk_1");
    expect(await screen.findByText("Pending approval")).toBeTruthy();
    expect(core.state.links[LOCAL].local_updated_at).toBe(10);
  });

  it("an approved, unedited skill shows Shared and no share action", async () => {
    setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      rows: [meta("sk_1", { status: "approved" })],
      links: { [LOCAL]: { remote_id: "sk_1", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    expect(await screen.findByText("Shared")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /with my team/ })).toBeNull();
  });

  it("round 15 (D7): Spanish says 'con el equipo' on Share again too", async () => {
    setup({
      sharing: true,
      skills: [weekly({ updated_at: 10 })],
      rows: [meta("sk_1", { status: "rejected", reject_reason: "Too vague", author_name: "Me" })],
      links: { [LOCAL]: { remote_id: "sk_1", sha: "s", local_updated_at: 5 } },
    });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    expect(
      await screen.findByRole("button", { name: "Compartir la nueva versión de «Weekly report» con el equipo" }),
    ).toBeTruthy();
    expect(screen.queryByText(/mi equipo/)).toBeNull();
  });

  it("speaks Spanish: the button, the dialog warning and the tabs", async () => {
    setup({ sharing: true, skills: [weekly()] });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    expect(await screen.findByRole("tab", { name: "Mías" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Equipo" })).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "Compartir «Weekly report» con el equipo" }));
    const dialog = await screen.findByRole("dialog", { name: "Compartir con el equipo" });
    expect(within(dialog).getByText(WARNING_ES)).toBeTruthy();
  });
});

describe("The Team tab", () => {
  const rows = [
    meta("a", { title: "Alpha", description: "First", author_name: "Ana" }),
    meta("b", { title: "Beta", description: "Second", author_name: "Luis", featured: true }),
    meta("p", { title: "Pending one", status: "pending", author_name: "Me" }),
  ];
  const instructions = { a: "Step **one**.\n\n<img src=x onerror=alert(1)>\n\n<script>alert(1)</script>" };

  it("lives inside Settings with the local and team tabs and no conversation list (S2)", async () => {
    setup({ rows, sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("button", { name: "Skills" }).getAttribute("aria-current")).toBe("page");
    expect(screen.queryByRole("navigation", { name: "History" })).toBeNull();
    expect(screen.getByRole("tab", { name: "Mine" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("tab", { name: "Team" })).toBeTruthy();
    // Local and team skills keep their own lists under the tabs.
    expect(await screen.findByText("Weekly report")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Team" }));
    const list = await screen.findByRole("list", { name: "Team" });
    expect(within(list).getByText("Beta")).toBeTruthy();
  });

  it("lists the org's approved skills, featured first, with author and provenance", async () => {
    setup({ rows });
    renderApp();
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(items[0].textContent).toContain("Beta");
    expect(items[0].textContent).toContain("Featured");
    expect(items[1].textContent).toContain("Alpha");
    expect(within(items[1]).getByText(/Shared by Ana \(team\)/)).toBeTruthy();
    expect(screen.queryByText("Pending one")).toBeNull();
  });

  it("View shows the sanitized instructions with the provenance (no raw HTML)", async () => {
    setup({ rows, instructions });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'View "Alpha"' }));
    expect(await screen.findByRole("heading", { name: "Alpha" })).toBeTruthy();
    expect(screen.getByText("Shared by Ana (team)")).toBeTruthy();
    const body = document.querySelector(".team-skill-body") as HTMLElement;
    expect(body.querySelector("strong")?.textContent).toBe("one");
    expect(body.querySelector("img")).toBeNull();
    expect(body.querySelector("script")).toBeNull();
    expect(screen.getByText("notes.md")).toBeTruthy();
  });

  it("Use turns it on in the chat like a local skill: pill + team:<id> sent", async () => {
    setup({ rows });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'Use "Alpha" in the chat' }));
    expect(await screen.findByText("Using: Alpha")).toBeTruthy();
    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "go" } });
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")[0]?.skillId).toBe("team:a"));
  });

  it("sends a folderless project scope with the selected team skill", async () => {
    const scope = "realm-ana:12345678-1234-1234-1234-123456789abc";
    writeProjects("helmcode", scope, [{ id: "work", title: "Work", links: [{ kind: "chat", id: "7" }] }]);
    localStorage.setItem("helmcode.projectContext.v1:helmcode:" + scope, JSON.stringify({ 7: { id: "work", enabled: true } }));
    setup({ rows });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'Use "Alpha" in the chat' }));
    expect((await screen.findByLabelText("Work") as HTMLInputElement).checked).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Save scope" }));
    expect(await screen.findByText("Using: Alpha")).toBeTruthy();
    expect(invokedWith("skills_team_use")[0]).toMatchObject({ request: { project_ids: ["work"] } });
    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "go" } });
    await act(async () => { fireEvent.keyDown(box, { key: "Enter" }); });
    await waitFor(() => expect(invokedWith("chat_send")[0]).toMatchObject({
      skillId: "team:a", projectScope: { project_id: "work", grant_id: null },
    }));
  });

  it("team skills in use are offered in the composer picker, next to the local ones", async () => {
    setup({ rows, skills: [weekly()], adopted: ["a", "b"] });
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    await waitFor(() => expect(invokedWith("skills_team_cache_put").length).toBeGreaterThanOrEqual(2));
    openSkillPicker();
    const list = await screen.findByRole("listbox", { name: "Your skills" });
    expect(within(list).getByText("Beta")).toBeTruthy();
    expect(within(list).getByText("Alpha")).toBeTruthy();
    expect(within(list).getByText("Weekly report")).toBeTruthy();
  });

  it("Duplicate copies the bundle into a new, editable local skill", async () => {
    const { created } = setup({ rows, instructions });
    renderApp();
    await openSkills();
    await openTeamTab();
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: 'Duplicate "Alpha" in my skills' }));
    });
    await waitFor(() => expect(created()).toBe(1));
    expect(invokedWith("skills_create")[0]).toEqual({
      input: {
        title: "Alpha",
        description: "First",
        instructions: instructions.a,
        references: [{ name: "notes.md", content: "Notes" }],
      },
    });
    expect(await screen.findByText('"Alpha" is now in your skills. You can edit it.')).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Mine" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("button", { name: 'Edit skill "Alpha"' })).toBeTruthy();
  });

  it("refreshes every 15 minutes with If-None-Match (a 304 refetches nothing)", async () => {
    const timers = captureSyncTimers();
    const { core } = setup({ rows, adopted: ["a", "b"] });
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    await waitFor(() => expect(invokedWith("skills_team_cache_put").length).toBeGreaterThanOrEqual(2));
    const refresh = timers.filter((timer) => timer.delay === TEAM_SYNC_INTERVAL_MS);
    expect(refresh).toHaveLength(1);
    const before = core.requests.length;
    await act(async () => {
      refresh[0].run();
    });
    await waitFor(() => expect(core.requests.length).toBeGreaterThan(before));
    const list = core.requests.slice(before).filter((r) => r.path === "/api/skills");
    expect(list).toHaveLength(1);
    expect(list[0].ifNoneMatch).toBe('"v1"');
    expect(core.requests.slice(before).some((r) => r.path.startsWith("/api/skills/"))).toBe(false);
  });
});

describe("Use and Stop using a team skill", () => {
  const rows = [meta("a", { title: "Alpha" }), meta("b", { title: "Beta" })];

  it("the sync downloads no bundle: a skill not in use shows no badge, no switch and no Stop using", async () => {
    const { core } = setup({ rows });
    renderApp();
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(2));
    expect(core.requests.some((r) => r.path.startsWith("/api/skills/"))).toBe(false);
    expect(invokedWith("skills_team_cache_put")).toHaveLength(0);
    expect(within(list).queryByText("Preparing…")).toBeNull();
    expect(within(list).queryByRole("switch")).toBeNull();
    expect(within(list).queryByRole("button", { name: 'Stop using "Alpha"' })).toBeNull();
    expect(within(list).getByRole("button", { name: 'Use "Alpha" in the chat' })).toBeTruthy();
  });

  it("Use says it is downloading while the bundle is fetched and put in use", async () => {
    let answer: () => void = () => {};
    const held = new Promise<void>((resolve) => {
      answer = resolve;
    });
    let useCommand: (args: Record<string, unknown> | undefined) => unknown = () => null;
    const { core } = setup({
      rows,
      core: {
        skills_team_use: async (args) => {
          await held;
          return useCommand(args);
        },
      },
    });
    useCommand = core.handlers.skills_team_use;
    renderApp();
    await openSkills();
    await openTeamTab();
    const button = await screen.findByRole("button", { name: 'Use "Alpha" in the chat' });
    await act(async () => {
      fireEvent.click(button);
    });
    await waitFor(() => expect(button.getAttribute("aria-busy")).toBe("true"));
    expect(button.textContent).toBe("Downloading…");
    await act(async () => {
      answer();
      await held;
    });
    expect(await screen.findByText("Using: Alpha")).toBeTruthy();
  });

  it("Use puts the skill in use for the picker; Stop using takes it out and removes its bundle", async () => {
    const { core } = setup({ rows, skills: [weekly()] });
    renderApp();
    await openSkills();
    await openTeamTab();
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: 'Use "Alpha" in the chat' }));
    });
    expect(await screen.findByText("Using: Alpha")).toBeTruthy();
    expect(invokedWith("skills_team_use")[0]).toMatchObject({ request: { profile_id: "helmcode", skill: { id: "a" } } });
    expect(core.state.adopted).toEqual(["a"]);
    expect(core.state.cached).toHaveProperty("a");
    // Use leaves Settings for the chat; back in the Team tab the card is in use.
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    const alpha = within(list).getAllByRole("listitem").find((item) => item.textContent?.includes("Alpha")) as HTMLElement;
    expect(within(alpha).getByRole("switch")).toBeTruthy();

    await act(async () => {
      fireEvent.click(within(alpha).getByRole("button", { name: 'Stop using "Alpha"' }));
    });
    await waitFor(() => expect(within(alpha).queryByRole("button", { name: 'Stop using "Alpha"' })).toBeNull());
    expect(invokedWith("skills_team_stop_using")[0]).toEqual({ request: { profile_id: "helmcode", id: "a" } });
    expect(core.state.adopted).toEqual([]);
    expect(core.state.cached).not.toHaveProperty("a");
    expect(within(alpha).queryByRole("switch")).toBeNull();
  });

  it("after Stop using, the chat's pill for that skill is gone and the next send does not carry it", async () => {
    setup({ rows, skills: [weekly()] });
    renderApp();
    await openSkills();
    await openTeamTab();
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: 'Use "Alpha" in the chat' }));
    });
    expect(await screen.findByText("Using: Alpha")).toBeTruthy();

    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    const alpha = within(list).getAllByRole("listitem").find((item) => item.textContent?.includes("Alpha")) as HTMLElement;
    await act(async () => {
      fireEvent.click(within(alpha).getByRole("button", { name: 'Stop using "Alpha"' }));
    });
    await waitFor(() => expect(within(alpha).queryByRole("button", { name: 'Stop using "Alpha"' })).toBeNull());
    fireEvent.click(screen.getAllByRole("button", { name: "Back to chat" })[0]);

    const box = await screen.findByRole("textbox", { name: "Message" });
    expect(screen.queryByText("Using: Alpha")).toBeNull();
    expect(screen.queryByRole("button", { name: "Turn off Alpha in this chat" })).toBeNull();
    openSkillPicker();
    const picker = await screen.findByRole("listbox", { name: "Your skills" });
    expect(within(picker).queryByText("Alpha")).toBeNull();
    fireEvent.keyDown(box, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("listbox", { name: "Your skills" })).toBeNull());

    const composer = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(composer, { target: { value: "go" } });
    await act(async () => {
      fireEvent.keyDown(composer, { key: "Enter" });
    });
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(1));
    expect(invokedWith("chat_send")[0]).not.toHaveProperty("skillId");
  });

  it("the picker's team section holds only the skills in use", async () => {
    setup({ rows, skills: [weekly()], adopted: ["b"] });
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    await waitFor(() => expect(invokedWith("skills_team_cache_put").length).toBeGreaterThanOrEqual(1));
    openSkillPicker();
    const list = await screen.findByRole("listbox", { name: "Your skills" });
    expect(within(list).getByText("Beta")).toBeTruthy();
    expect(within(list).queryByText("Alpha")).toBeNull();
  });

  it("speaks Spanish: Stop using", async () => {
    setup({ rows, adopted: ["a"] });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    await openTeamTab("Equipo");
    expect(await screen.findByRole("button", { name: "Dejar de usar «Alpha»" })).toBeTruthy();
  });
});

describe("An interrupted bundle round (round 14/S3)", () => {
  it("retries in 60 seconds, then 5 minutes, then the normal interval", () => {
    expect(planNextSync("rate_limited", 0)).toEqual({ delayMs: 60_000, failures: 1 });
    expect(planNextSync("rate_limited", 1)).toEqual({ delayMs: 5 * 60_000, failures: 2 });
    expect(planNextSync("expired", 2)).toEqual({ delayMs: TEAM_SYNC_INTERVAL_MS, failures: 3 });
  });

  it("round 14 QA: the ladder escalates through App and resets after a success", async () => {
    const timers = captureSyncTimers();
    let failing = true;
    const grab = setup({
      rows: [meta("a", { title: "Alpha" })],
      adopted: ["a"],
      bundle: () => (failing ? { status: 429 } : null),
    });
    const rows = grab.rows as TeamMeta[];
    renderApp();
    await openSkills();
    await openTeamTab();
    await waitFor(() => expect(screen.getByText("Preparing…")).toBeTruthy());
    const at = (delay: number) => timers.filter((t) => t.delay === delay);
    /** The delays of the timers scheduled after `from` (a slice window). */
    const delaysSince = (from: number) => timers.slice(from).map((t) => t.delay);
    const call = lastTimerFor(timers, 60_000);

    // First failure schedules 60s; a second one escalates to 5 minutes.
    await act(async () => {
      call();
    });
    await waitFor(() => expect(screen.getByText("Preparing…")).toBeTruthy());
    expect(at(5 * 60_000).length > 0).toBe(true);
    const ladderAtFive = lastTimerFor(timers, 5 * 60_000);

    // A success resets the ladder: the timers that success round schedules are
    // the normal 15-minute refresh only.
    failing = false;
    const beforeSuccess = timers.length;
    await act(async () => {
      ladderAtFive();
    });
    await waitFor(() => expect(screen.queryByText("Preparing…")).toBeNull());
    const successRound = delaysSince(beforeSuccess);
    expect(successRound).toContain(TEAM_SYNC_INTERVAL_MS);
    expect(successRound.filter((delay) => delay === 60_000 || delay === 5 * 60_000)).toEqual([]);

    // A fresh failure starts the ladder over at 60 seconds (count reset).
    // Give the sync something NEW to fetch: bump the list etag and the row
    // version, so bundlesToFetch adds it again while the bundle keeps failing.
    rows[0] = meta("a", { title: "Alpha", updated_at: "2026-11-12T00:00:00Z" });
    grab.bump();
    failing = true;
    const beforeFreshFailure = timers.length;
    // Flush the async round inside act so its re-scheduling happens while
    // React is settled; the run continues through list -> bundle -> plan.
    const finalTimer = lastTimerFor(timers, TEAM_SYNC_INTERVAL_MS);
    await act(async () => {
      finalTimer();
      await Promise.resolve();
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByText("Preparing…")).toBeTruthy());
    // The fresh round scheduled the first rung (60s), not the 5-minute one.
    const freshRound = delaysSince(beforeFreshFailure);
    expect(freshRound).toEqual([60_000]);
    expect(freshRound).not.toContain(5 * 60_000);
  });

  it("a completed round goes back to the normal interval and resets the count", () => {
    expect(planNextSync(null, 2)).toEqual({ delayMs: TEAM_SYNC_INTERVAL_MS, failures: 0 });
    // Only the two problems that stop a round early ask for a short retry.
    expect(planNextSync("offline", 1)).toEqual({ delayMs: TEAM_SYNC_INTERVAL_MS, failures: 0 });
    expect(planNextSync("generic", 0)).toEqual({ delayMs: TEAM_SYNC_INTERVAL_MS, failures: 0 });
  });

  it("a row in use without a cached bundle says it is being prepared", async () => {
    setup({ rows: [meta("a", { title: "Alpha" })], adopted: ["a"], bundle: () => ({ status: 429 }) });
    renderApp();
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    const item = within(list).getByRole("listitem");
    expect(item.textContent).toContain("Alpha");
    expect(within(item).getByText("Preparing…")).toBeTruthy();
    // Round 14 (C10): a space keeps the accessible name "Alpha Preparing…".
    expect(item.querySelector(".skill-title")?.textContent).toBe("Alpha Preparing…");
    // Round 14 (C11): the badge explains what it is waiting for.
    expect(within(item).getByText("Preparing…").getAttribute("title")).toBe(
      "Downloading to this computer; ready in a few seconds.",
    );
  });

  it("the retry in a minute caches the bundle and clears Preparing; cached rows keep their actions", async () => {
    const timers = captureSyncTimers();
    let stopped = true;
    setup({ rows: [meta("a", { title: "Alpha" })], adopted: ["a"], bundle: () => (stopped ? { status: 429 } : null) });
    renderApp();
    await openSkills();
    await openTeamTab();
    expect(await screen.findByText("Preparing…")).toBeTruthy();
    const retry = timers.filter((timer) => timer.delay === 60_000);
    expect(retry).toHaveLength(1);

    stopped = false;
    await act(async () => {
      retry[0].run();
    });
    await waitFor(() => expect(screen.queryByText("Preparing…")).toBeNull());
    const item = within(screen.getByRole("list", { name: "Team" })).getByRole("listitem");
    expect(within(item).getByRole("button", { name: 'View "Alpha"' })).toBeTruthy();
    expect(within(item).getByRole("button", { name: 'Use "Alpha" in the chat' })).toBeTruthy();
    expect(within(item).getByRole("button", { name: 'Duplicate "Alpha" in my skills' })).toBeTruthy();
    // The next round is the normal refresh again.
    expect(timers[timers.length - 1].delay).toBe(TEAM_SYNC_INTERVAL_MS);
  });

  it("round 15 (F1): the real server reply caches the bundle; the badge clears and Use works", async () => {
    setup({ rows: [meta("a", { title: "Alpha" })], adopted: ["a"] });
    renderApp();
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    await waitFor(() => expect(within(list).getByRole("button", { name: 'Use "Alpha" in the chat' })).toBeTruthy());
    expect(within(list).queryByText("Preparing…")).toBeNull();
    const put = invokedWith("skills_team_cache_put")[0] as { skill: { id: string; files: unknown[] } };
    expect(put.skill.id).toBe("a");
    expect(put.skill.files).toHaveLength(2);
  });

  it("round 15 (F1): a reply without the bundle keeps Preparing and shows the problem", async () => {
    setup({
      rows: [meta("a", { title: "Alpha" })],
      adopted: ["a"],
      // A reply with metadata only, bundle null.
      bundle: () => ({ status: 200, body: wireSkill(meta("a", { title: "Alpha" }), undefined, "") }),
    });
    renderApp();
    await openSkills();
    await openTeamTab();
    expect(await screen.findByText("Preparing…")).toBeTruthy();
    expect(await screen.findByText("This skill has a file the app cannot accept.")).toBeTruthy();
    expect(invokedWith("skills_team_cache_put")).toHaveLength(0);
  });

  it("speaks Spanish: the preparing badge", async () => {
    setup({ rows: [meta("a", { title: "Alpha" })], adopted: ["a"], bundle: () => ({ status: 429 }) });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    await openTeamTab("Equipo");
    expect(await screen.findByText("Preparando…")).toBeTruthy();
  });
});

describe("Escape inside the Skills section (round 14/C2)", () => {
  it("with the form open it closes the form and stays in Skills", async () => {
    setup({ skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "New skill" }));
    expect(await screen.findByRole("heading", { name: "New skill", level: 1 })).toBeTruthy();

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
    expect(screen.getByRole("heading", { name: "Skills", level: 1 })).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeTruthy();
  });

  it("round 14 (F1): with a half-filled form it keeps the draft and stays in the form", async () => {
    setup({ skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "New skill" }));
    const name = await screen.findByRole("textbox", { name: "Name" });
    fireEvent.change(name, { target: { value: "Standup notes" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Instructions" }), {
      target: { value: "Use **bullets** for the standup" },
    });

    fireEvent.keyDown(document.body, { key: "Escape" });

    // Nothing typed is thrown away: the form is still open, with its content.
    expect(screen.getByRole("heading", { name: "New skill", level: 1 })).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("Standup notes");
    expect((screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe(
      "Use **bullets** for the standup",
    );
    // And the key never reached the Settings surface.
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeTruthy();
  });

  it("round 14 (F1): Escape that cancels an IME composition does nothing", async () => {
    setup({ skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "New skill" }));
    expect(await screen.findByRole("heading", { name: "New skill", level: 1 })).toBeTruthy();

    // macOS composition (Japanese/Chinese input): Escape cancels the
    // composition, so it must not close anything -- not even an empty form.
    fireEvent.keyDown(document.body, { key: "Escape", isComposing: true });

    expect(screen.getByRole("heading", { name: "New skill", level: 1 })).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeTruthy();
  });

  it("round 14 (F2): with the form and the account menu open, Escape closes only the menu", async () => {
    setup({ skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "New skill" }));
    const name = await screen.findByRole("textbox", { name: "Name" });
    fireEvent.change(name, { target: { value: "Standup notes" } });
    // The account menu stays available in the Settings sidebar, so both
    // surfaces are open at once: the menu was opened last.
    fireEvent.click(screen.getByRole("button", { name: /Account menu/ }));
    expect(screen.getByRole("menu")).toBeTruthy();

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByRole("heading", { name: "New skill", level: 1 })).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe("Standup notes");
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeTruthy();
  });

  it("with a team skill open it closes the detail and stays in Skills", async () => {
    setup({ rows: [meta("a", { title: "Alpha" })] });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'View "Alpha"' }));
    expect(await screen.findByRole("heading", { name: "Alpha", level: 2 })).toBeTruthy();

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(screen.queryByRole("heading", { name: "Alpha" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeTruthy();
  });

  it("with nothing open it leaves Settings, like every other section", async () => {
    setup({ rows: [meta("a", { title: "Alpha" })], skills: [weekly()] });
    renderApp();
    await openSkills();

    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(await screen.findByRole("textbox", { name: "Message" })).toBeTruthy();
  });

  it("round 14 (C12): the purpose field keeps its activation guide visible", async () => {
    setup({ skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "New skill" }));
    const purpose = await screen.findByRole("textbox", { name: "What it is for" });
    expect(purpose.getAttribute("placeholder")).toBe("e.g. Write the weekly report from my notes");
    expect(purpose.getAttribute("aria-describedby")).toBe("skill-purpose-hint");
    expect(document.getElementById("skill-purpose-hint")?.textContent).toBe(
      'Describe what it does and when to use it: start with "Use when…"',
    );
  });
});

describe("Team library errors", () => {
  it("404: the org has shared skills off", async () => {
    setup({ list: () => ({ status: 404 }) });
    renderApp();
    await openSkills();
    await openTeamTab();
    expect(await screen.findByText("Your organization does not have shared skills turned on.")).toBeTruthy();
  });

  it("404 in Spanish", async () => {
    setup({ list: () => ({ status: 404 }) });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    await openTeamTab("Equipo");
    expect(await screen.findByText("Tu organización no tiene skills compartidas activadas")).toBeTruthy();
  });

  it("429: a gentle wait a moment", async () => {
    setup({ list: () => ({ status: 429 }) });
    renderApp();
    await openSkills();
    await openTeamTab();
    expect(await screen.findByText("Wait a moment and try again.")).toBeTruthy();
  });

  it("401: the session-expired flow", async () => {
    setup({ list: () => ({ status: 401 }) });
    renderApp();
    await openSkills();
    await openTeamTab();
    expect(await screen.findByText("Your session has expired.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Sign in again" })).toBeTruthy();
  });
});

describe("Share with my team: while it is sent", () => {
  it("the dialog can be closed", async () => {
    const { core } = setup({ sharing: true, skills: [weekly()] });
    const real = core.handlers.skills_team_request;
    core.handlers.skills_team_request = (args) => (args?.method === "POST" ? new Promise(() => undefined) : real(args));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = within(await screen.findByRole("dialog"));
    await act(async () => {
      fireEvent.click(dialog.getByRole("button", { name: "Share" }));
    });
    expect(dialog.queryByTestId("share-problem")).toBeNull();
    const cancel = dialog.getByRole<HTMLButtonElement>("button", { name: "Cancel" });
    expect(cancel.disabled).toBe(false);
    fireEvent.click(cancel);
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("Share with my team: failures say what went wrong (round 16, P3)", () => {
  async function shareAndFail(opts: Setup, locale: Locale = "en"): Promise<HTMLElement> {
    setup({ sharing: true, skills: [weekly()], ...opts });
    renderApp(locale);
    await openSkills(locale === "es" ? "Ajustes" : "Settings");
    const share = locale === "es" ? "Compartir «Weekly report» con el equipo" : 'Share "Weekly report" with my team';
    fireEvent.click(await screen.findByRole("button", { name: share }));
    const dialog = await screen.findByRole("dialog");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: locale === "es" ? "Compartir" : "Share" }));
    });
    return within(dialog).findByTestId("share-problem");
  }

  it("a server validation refusal names the file and the rule, like a local save", async () => {
    const line = await shareAndFail({
      publish: () => ({
        status: 400,
        body: {
          error: "secret_detected",
          detail: '"references/creds.md" looks like it contains a credential (credential_assignment); remove it and publish again',
        },
      }),
    });
    expect(line.textContent).toContain("references/creds.md seems to contain credentials");
    expect(line.textContent).not.toContain("Could not reach your team");
  });

  it("a core bundle refusal reads its SkillError reason", async () => {
    const line = await shareAndFail({
      core: {
        skills_team_request: (args) => {
          if (args?.method === "POST") {
            throw {
              code: "bundle",
              detail: "Bundle { reason: FileTooLarge }",
              reason: { code: "file_too_large", path: "references/helmcode-brandbook.md" },
            };
          }
          if (args?.path === "/api/auth/me") {
            return { status: 200, etag: null, body: { featureFlags: ["skills_sharing"], skillsSharing: true } };
          }
          return { status: 200, etag: null, body: { skills: [] } };
        },
      },
    });
    expect(line.textContent).toContain("helmcode-brandbook.md is too large (64 KB at most).");
  });

  it("a title over the library cap says the cap", async () => {
    const line = await shareAndFail({
      publish: () => ({ status: 400, body: { error: "invalid_title", detail: "title must be 1..80 characters" } }),
    });
    expect(line.textContent).toBe("To share it, the name must be 80 characters at most.");
  });

  it("rate limited, stale and name taken have their own words", async () => {
    expect((await shareAndFail({ publish: () => ({ status: 429, body: { error: "rate_limited" } }) })).textContent).toBe(
      "Wait a moment and try again.",
    );
    cleanup();
    expect(
      (await shareAndFail({ publish: () => ({ status: 409, body: { error: "not_pending" } }) })).textContent,
    ).toContain("changed in your team's library meanwhile");
    cleanup();
    expect(
      (await shareAndFail({ publish: () => ({ status: 409, body: { error: "name_taken" } }) })).textContent,
    ).toContain("already has a skill with this name");
    cleanup();
    expect(
      (
        await shareAndFail({
          publish: () => ({ status: 429, body: { error: "pending_limit_reached", detail: "at most 20 skills can await review" } }),
        })
      ).textContent,
    ).toContain("too many skills awaiting review");
  });

  it("an unknown failure says the SHARE failed (not 'loading') and shows the detail", async () => {
    const line = await shareAndFail({ publish: () => ({ status: 500, body: { error: "internal_error" } }) }, "es");
    expect(line.textContent).toContain("No se ha podido compartir la skill.");
    expect(line.textContent).not.toContain("cargar las skills");
    expect(line.querySelector(".share-problem-detail")?.textContent).toBe("Detalle: HTTP 500 internal_error");
  });

  it("round 16 (UX): a secret found while sharing says to remove it and share again, not 'not saved'", async () => {
    const line = await shareAndFail(
      { publish: () => ({ status: 400, body: { error: "secret_detected", detail: '"references/creds.md" looks like a credential' } }) },
      "es",
    );
    expect(line.textContent).toBe(
      "references/creds.md parece contener credenciales. Quítalas de la skill y vuelve a compartirla.",
    );
    expect(line.textContent).not.toContain("no se guarda");
    cleanup();
    // Without a path the skill itself is named.
    const bare = await shareAndFail({ publish: () => ({ status: 400, body: { error: "secret_detected" } }) });
    expect(bare.textContent).toBe(
      "Weekly report seems to contain credentials. Remove them from the skill and share it again.",
    );
  });

  it("round 16 (UX): a full library and too many pending reviews read differently", async () => {
    const full = await shareAndFail({ publish: () => ({ status: 429, body: { error: "skill_limit_reached" } }) }, "es");
    expect(full.textContent).toBe(
      "La biblioteca de tu equipo está llena. Pide a un administrador que libere espacio eliminando skills.",
    );
    cleanup();
    const pending = await shareAndFail({ publish: () => ({ status: 429, body: { error: "pending_limit_reached" } }) }, "es");
    expect(pending.textContent).toBe(
      "Tu equipo tiene demasiadas skills pendientes de revisión. Pide a un administrador que las revise.",
    );
  });

  it("round 16 (QA1): a name the library no longer matches has its own words", async () => {
    const line = await shareAndFail(
      { publish: () => ({ status: 400, body: { error: "name_mismatch", detail: "a skill's name cannot change" } }) },
      "es",
    );
    expect(line.textContent).toContain(
      "El nombre de la skill en la biblioteca ya no coincide; elimínala de la cola y vuelve a compartirla.",
    );
    expect(line.textContent).not.toContain("No se ha podido compartir");
  });

  it("round 16 (UX): stale says to close this window", async () => {
    const line = await shareAndFail({ publish: () => ({ status: 409, body: { error: "not_pending" } }) }, "es");
    expect(line.textContent).toContain("Cierra esta ventana y vuelve a intentarlo.");
  });

  it("round 16 (UX): a title over the library cap is flagged as the dialog opens and Share is disabled", async () => {
    const long = "W".repeat(81);
    const publishes: string[] = [];
    setup({
      sharing: true,
      skills: [weekly({ title: long })],
      publish: (req) => {
        publishes.push(req.method);
        return null;
      },
    });
    renderApp("es");
    await openSkills("Ajustes");
    fireEvent.click(await screen.findByRole("button", { name: `Compartir «${long}» con el equipo` }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByTestId("share-problem").textContent).toBe(
      "Para compartirla, el nombre debe tener como máximo 80 caracteres.",
    );
    const share = within(dialog).getByRole("button", { name: "Compartir" });
    expect((share as HTMLButtonElement).disabled).toBe(true);
    await act(async () => {
      fireEvent.click(share);
    });
    expect(publishes).toEqual([]);
  });

  it("round 16 (UX): a title at the cap (80 characters, multi-byte too) opens with Share enabled", async () => {
    const atCap = "á".repeat(80);
    setup({ sharing: true, skills: [weekly({ title: atCap })] });
    renderApp("es");
    await openSkills("Ajustes");
    fireEvent.click(await screen.findByRole("button", { name: `Compartir «${atCap}» con el equipo` }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByTestId("share-problem")).toBeNull();
    expect((within(dialog).getByRole("button", { name: "Compartir" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("offline says to check the network, without the 'last saved copy' line of the library", async () => {
    const line = await shareAndFail({ publish: () => ({ fail: "offline" }) });
    expect(line.textContent).toBe("No connection. Check your network and try again.");
  });
});

describe("round 17 (S3): an own share awaiting approval says so in Mine", () => {
  afterEach(() => vi.restoreAllMocks());

  it("shows Pending approval with the admin tooltip, and the next sync that approves it clears it", async () => {
    const timers = captureSyncTimers();
    // The server list carries the member's own skills in any state.
    const grab = setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      rows: [meta("sk_1", { status: "pending", author_name: "Me" })],
      links: { [LOCAL]: { remote_id: "sk_1", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    const badge = await screen.findByTestId("share-pending");
    expect(screen.getByText("Pending approval")).toBe(badge);
    expect(badge.getAttribute("title")).toBe("An administrator must approve it before your team sees it.");
    expect(badge.textContent).toContain("An administrator must approve it before your team sees it.");
    expect(badge.querySelector(".visually-hidden")).not.toBeNull();
    // Nothing to do meanwhile: no duplicate share offered.
    expect(screen.queryByRole("button", { name: /with my team/ })).toBeNull();

    // An admin approves it on the console; the next background sync clears it.
    (grab.rows as TeamMeta[])[0] = meta("sk_1", { status: "approved", author_name: "Me" });
    grab.bump();
    const refresh = lastTimerFor(timers, TEAM_SYNC_INTERVAL_MS);
    await act(async () => {
      refresh();
      await Promise.resolve();
    });
    expect(await screen.findByText("Shared")).toBeTruthy();
    expect(screen.queryByTestId("share-pending")).toBeNull();
  });

  it("speaks Spanish", async () => {
    setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      rows: [meta("sk_1", { status: "pending", author_name: "Me" })],
      links: { [LOCAL]: { remote_id: "sk_1", sha: "s", local_updated_at: 5 } },
    });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    const badge = await screen.findByTestId("share-pending");
    expect(screen.getByText("Pendiente de aprobación")).toBe(badge);
    expect(badge.getAttribute("title")).toBe("Un administrador debe aprobarla antes de que la vea tu equipo.");
  });

  it("a local skill with no share link shows no pending badge", async () => {
    setup({ sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    await screen.findByRole("button", { name: 'Share "Weekly report" with my team' });
    expect(screen.queryByTestId("share-pending")).toBeNull();
  });
});

// ------------------------------------------------------------------------
// Bug fix: the author of a team skill can edit it, attached files included,
// and share the new version to the SAME library row.

const BRAND_ROW = "11111111-2222-4333-8444-555555555555";

function brandRow(patch: Partial<TeamMeta> = {}): TeamMeta {
  return meta(BRAND_ROW, {
    name: "brand-kit",
    title: "Brand Kit",
    description: "Applies the brand",
    author_name: "ana@example.com",
    mine: true,
    ...patch,
  });
}

async function attach(name: string, content: string): Promise<void> {
  const input = screen.getByLabelText("Attach files") as HTMLInputElement;
  const file = new File([content], name, { type: "text/markdown" });
  Object.defineProperty(input, "files", { value: [file], configurable: true });
  await act(async () => {
    fireEvent.change(input);
  });
}

describe("Bug fix: editing your own team skill and its attached files", () => {
  it("a team skill you authored offers Edit (not Duplicate)", async () => {
    setup({ rows: [brandRow(), meta("other", { title: "Other", author_name: LUIS_EMAIL })] });
    renderApp();
    await openSkills();
    await openTeamTab();
    expect(await screen.findByRole("button", { name: 'Edit your skill "Brand Kit"' })).toBeTruthy();
    expect(screen.queryByRole("button", { name: 'Duplicate "Brand Kit" in my skills' })).toBeNull();
    expect(screen.getByText(/Shared by you/)).toBeTruthy();
    // Someone else's skill is still duplicated, never edited.
    expect(screen.getByRole("button", { name: 'Duplicate "Other" in my skills' })).toBeTruthy();
    expect(screen.queryByRole("button", { name: 'Edit your skill "Other"' })).toBeNull();
  });

  it("without a local copy, Edit makes one linked to the row; replacing a file and Share again PUTs the same row", async () => {
    const { core } = setup({ rows: [brandRow()], sharing: true });
    renderApp();
    await openSkills();
    await openTeamTab();
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: 'Edit your skill "Brand Kit"' }));
    });
    // The form opens on the copy, with the attached file editable.
    expect(await screen.findByRole("heading", { name: "Edit skill", level: 1 })).toBeTruthy();
    const createdInput = invokedWith("skills_create")[0]?.input as SkillInput;
    expect(createdInput.references).toEqual([{ name: "notes.md", content: "Notes" }]);
    const localId = Object.keys(core.state.links)[0];
    expect(core.state.links[localId]).toMatchObject({ remote_id: BRAND_ROW, remote_name: "brand-kit" });
    expect(screen.getByText("notes.md")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Remove notes.md" })).toBeTruthy();

    // Picking the new version of the same file replaces it (no "already attached").
    await attach("notes.md", "New notes");
    expect(screen.queryByRole("alert")).toBeNull();
    await attach("palette.md", "#0B0F14");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save skill" }));
    });
    expect(invokedWith("skills_update")[0]?.input).toMatchObject({
      references: [
        { name: "notes.md", content: "New notes" },
        { name: "palette.md", content: "#0B0F14" },
      ],
    });

    // Back in Mine: edited after sharing -> Share again -> PUT to the SAME row.
    fireEvent.click(
      await screen.findByRole("button", { name: 'Share the new version of "Brand Kit" with my team' }),
    );
    const dialog = await screen.findByRole("dialog", { name: "Share the new version" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share again" }));
    });
    await waitFor(() => expect(core.requests.some((r) => r.method === "PUT")).toBe(true));
    expect(core.requests.some((r) => r.method === "POST")).toBe(false);
    const put = core.requests.find((r) => r.method === "PUT");
    expect(put?.path).toBe(`/api/skills/${BRAND_ROW}`);
    const body = put?.body as { name: string; files: Array<{ path: string; content: string }> };
    expect(body.name).toBe("brand-kit");
    expect(body.files.map((f) => f.path)).toEqual(["SKILL.md", "references/notes.md", "references/palette.md"]);
    expect(body.files.find((f) => f.path === "references/notes.md")?.content).toBe("New notes");
  });

  it("explains the new linked copy when an unlinked local skill has the same title", async () => {
    const { core } = setup({ rows: [brandRow()], skills: [weekly({ title: "Brand Kit" })] });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'Edit your skill "Brand Kit"' }));
    expect(await screen.findByDisplayValue("Brand Kit 2")).toBeTruthy();
    expect(screen.getByText('You’re editing the team copy as "Brand Kit 2". Your existing skill is unchanged.')).toBeTruthy();
    expect(core.state.links[LOCAL]).toBeUndefined();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByText(/You’re editing the team copy/)).toBeNull();
  });

  it("with its linked local copy already here, Edit opens that copy and creates nothing", async () => {
    const mine = weekly({ id: LOCAL, title: "Brand Kit", name: "brand-kit", updated_at: 5 });
    const { created } = setup({
      rows: [brandRow()],
      skills: [mine],
      links: { [LOCAL]: { remote_id: BRAND_ROW, remote_name: "brand-kit", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    await openTeamTab();
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: 'Edit your skill "Brand Kit"' }));
    });
    expect(await screen.findByRole("heading", { name: "Edit skill", level: 1 })).toBeTruthy();
    expect((screen.getByDisplayValue("Brand Kit") as HTMLInputElement).value).toBe("Brand Kit");
    expect(screen.getByText("a.txt")).toBeTruthy();
    expect(created()).toBe(0);
  });
});

// ------------------------------------------------------------------------
// Share with specific people (no admin approval; the org share keeps it).

const ANA_ID = "6f1c2b9e-5d3a-4c1e-9b8f-0a1b2c3d4e5f";
const LUIS_ID = "0b7e1d2c-3f4a-4b5c-8d6e-7f8091a2b3c4";
// enterprise-api's shape: users have no display name, so name is the email.
const ANA_EMAIL = "ana.perez@example.com";
const LUIS_EMAIL = "luis@example.com";
const PEOPLE: ApiReply = {
  status: 200,
  body: {
    people: [
      { user_id: ANA_ID, name: ANA_EMAIL, email: ANA_EMAIL },
      { user_id: LUIS_ID, name: LUIS_EMAIL, email: LUIS_EMAIL },
    ],
    total: 2,
  },
};

describe("Share with specific people", () => {
  it("the dialog offers Whole team (admin approval) or Specific people; picking people POSTs them", async () => {
    const skill = weekly();
    const { core } = setup({
      sharing: true,
      skills: [skill],
      people: PEOPLE,
      publish: (req) =>
        req.method === "POST"
          ? {
              status: 201,
              body: {
                skill: meta("sk_people", {
                  status: "approved",
                  mine: true,
                  audience: "people",
                  recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }],
                }),
              },
            }
          : null,
    });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = await screen.findByRole("dialog", { name: "Share with my team" });
    const org = (await within(dialog).findByRole("radio", { name: "Whole team (needs admin approval)" })) as HTMLInputElement;
    expect(org.checked).toBe(true);
    expect(within(dialog).getByText(WARNING_EN)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("radio", { name: "Specific people" }));
    // Nobody picked yet: Share is disabled and says why.
    expect((within(dialog).getByRole("button", { name: "Share" }) as HTMLButtonElement).disabled).toBe(true);
    expect(within(dialog).getByText("Pick at least one person.")).toBeTruthy();
    expect(
      within(dialog).getByText(
        "Your name will appear as the author. Only the people you pick will see it, right away, without an admin review.",
      ),
    ).toBeTruthy();
    // Search ignores accents and case, by name or email.
    fireEvent.change(within(dialog).getByRole("searchbox", { name: "Search people…" }), { target: { value: "perez" } });
    const list = within(dialog).getByRole("list", { name: "People" });
    expect(within(list).queryByText(LUIS_EMAIL)).toBeNull();
    fireEvent.click(within(list).getByRole("checkbox", { name: new RegExp(ANA_EMAIL) }));
    expect(within(dialog).getByRole("list", { name: "Chosen people" }).textContent).toContain(ANA_EMAIL);
    // The email is the name: shown once, never twice.
    expect(within(list).getAllByText(ANA_EMAIL)).toHaveLength(1);
    // The whole org fit in one page: the search stayed local.
    const peopleCalls = core.requests.filter((r) => r.path.startsWith("/api/skills/people")).map((r) => r.path);
    expect(peopleCalls).toEqual(["/api/skills/people?limit=200"]);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const post = core.requests.find((r) => r.method === "POST");
    expect(post?.body).toMatchObject({ name: "weekly-report", audience: "people", recipients: [ANA_ID] });
    expect(await screen.findByText('"Weekly report" is now shared with 1 person.')).toBeTruthy();
    expect(screen.getByText("Shared with 1 person")).toBeTruthy();
    expect(screen.getByText(`Shared with ${ANA_EMAIL}`)).toBeTruthy();
  });

  it("Whole team sends audience org when the server knows audiences", async () => {
    const { core } = setup({ sharing: true, skills: [weekly()], people: PEOPLE });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByRole("radio", { name: "Specific people" });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    });
    await waitFor(() => expect(core.requests.some((r) => r.method === "POST")).toBe(true));
    const body = core.requests.find((r) => r.method === "POST")?.body as Record<string, unknown>;
    expect(body.audience).toBe("org");
    expect(body.recipients).toBeUndefined();
  });

  it("an older server (404 on /people) keeps the plain team share: no choice, no audience sent", async () => {
    const { core } = setup({ sharing: true, skills: [weekly()] });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() => expect(core.requests.some((r) => r.path.startsWith("/api/skills/people"))).toBe(true));
    expect(within(dialog).queryByRole("radio")).toBeNull();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    });
    await waitFor(() => expect(core.requests.some((r) => r.method === "POST")).toBe(true));
    const body = core.requests.find((r) => r.method === "POST")?.body as Record<string, unknown>;
    expect("audience" in body).toBe(false);
    expect(await screen.findByText("Pending approval")).toBeTruthy();
  });

  it("Change people on a people share PUTs the new recipients (same row, no new version needed)", async () => {
    const { core } = setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      people: PEOPLE,
      rows: [
        meta("sk_1", {
          status: "approved",
          mine: true,
          audience: "people",
          recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }],
        }),
      ],
      links: { [LOCAL]: { remote_id: "sk_1", remote_name: "weekly-report", sha: "s", local_updated_at: 5 } },
      publish: (req) =>
        req.method === "PUT"
          ? {
              status: 200,
              body: {
                skill: meta("sk_1", {
                  status: "approved",
                  mine: true,
                  audience: "people",
                  recipients: [{ user_id: LUIS_ID, name: LUIS_EMAIL }],
                }),
              },
            }
          : null,
    });
    renderApp();
    await openSkills();
    expect(await screen.findByText(`Shared with ${ANA_EMAIL}`)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Share the new version/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: 'Change who can see "Weekly report"' }));
    const dialog = await screen.findByRole("dialog", { name: "Change who can see it" });
    expect((within(dialog).getByRole("radio", { name: "Specific people" }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(dialog).getByRole("button", { name: `Remove ${ANA_EMAIL}` }));
    const list = await within(dialog).findByRole("list", { name: "People" });
    fireEvent.click(within(list).getByRole("checkbox", { name: new RegExp(LUIS_EMAIL) }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await waitFor(() => expect(core.requests.some((r) => r.method === "PUT")).toBe(true));
    const put = core.requests.find((r) => r.method === "PUT");
    expect(put?.path).toBe("/api/skills/sk_1");
    expect(put?.body).toMatchObject({ name: "weekly-report", audience: "people", recipients: [LUIS_ID] });
    expect(await screen.findByText('Saved who can see "Weekly report".')).toBeTruthy();
    expect(screen.getByText(`Shared with ${LUIS_EMAIL}`)).toBeTruthy();
  });

  it("the library marks a skill shared with you, by its author", async () => {
    setup({
      rows: [meta("sw", { title: "Pitch deck", author_name: "Luis", audience: "people", shared_with_me: true })],
    });
    renderApp();
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    expect(within(list).getByText(/Shared with you by Luis/)).toBeTruthy();
  });

  it("speaks Spanish: the audience choice and the shared-with-you line", async () => {
    setup({
      sharing: true,
      skills: [weekly()],
      people: PEOPLE,
      rows: [meta("sw", { title: "Pitch deck", author_name: "Luis", audience: "people", shared_with_me: true })],
    });
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    fireEvent.click(await screen.findByRole("button", { name: "Compartir «Weekly report» con el equipo" }));
    const dialog = await screen.findByRole("dialog");
    expect(
      await within(dialog).findByRole("radio", { name: "Todo el equipo (necesita la aprobación de un administrador)" }),
    ).toBeTruthy();
    expect(within(dialog).getByRole("radio", { name: "Personas concretas" })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancelar" }));
    await openTeamTab("Equipo");
    expect(await screen.findByText(/Compartida contigo por Luis/)).toBeTruthy();
  });
});

describe("Share with specific people: the final contract (enterprise-api #176)", () => {
  it("a large org (total > first page) searches the server with q while typing", async () => {
    const page = Array.from({ length: 200 }, (_, i) => {
      const email = `user${String(i).padStart(3, "0")}@example.com`;
      return { user_id: `00000000-0000-4000-8000-${String(i).padStart(12, "0")}`, name: email, email };
    });
    const zoe = { user_id: "99999999-0000-4000-8000-000000000000", name: "zoe@corp.example", email: "zoe@corp.example" };
    const { core } = setup({
      sharing: true,
      skills: [weekly()],
      people: (req) =>
        req.path.includes("q=zoe")
          ? { status: 200, body: { people: [zoe], total: 1 } }
          : { status: 200, body: { people: page, total: 250 } },
    });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = await screen.findByRole("dialog");
    await choosePeople(dialog);
    fireEvent.change(within(dialog).getByRole("searchbox", { name: "Search people…" }), { target: { value: "zoe" } });
    const list = within(dialog).getByRole("list", { name: "People" });
    expect(await within(list).findByRole("checkbox", { name: /zoe@corp\.example/ })).toBeTruthy();
    expect(core.requests.map((r) => r.path)).toContain("/api/skills/people?limit=200&q=zoe");
  });

  it("someone no longer in the team: the 400 recipient_not_member says so", async () => {
    setup({
      sharing: true,
      skills: [weekly()],
      people: PEOPLE,
      publish: () => ({ status: 400, body: { error: "recipient_not_member", detail: "every recipient must be a member" } }),
    });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
    const dialog = await screen.findByRole("dialog");
    await choosePeople(dialog);
    fireEvent.click(within(dialog).getByRole("checkbox", { name: new RegExp(LUIS_EMAIL) }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    });
    expect((await within(dialog).findByTestId("share-problem")).textContent).toContain(
      "Someone you picked is no longer in the team. Review the people and try again.",
    );
  });

  it("a people share sent to the whole team says it awaits approval and still reaches its people", async () => {
    setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      rows: [
        meta("sk_1", {
          status: "pending",
          mine: true,
          audience: "people",
          pending_audience: "org",
          approved_sha256: "abc",
          recipients: [
            { user_id: ANA_ID, name: ANA_EMAIL },
            { user_id: LUIS_ID, name: LUIS_EMAIL },
          ],
        }),
      ],
      links: { [LOCAL]: { remote_id: "sk_1", remote_name: "weekly-report", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    expect(
      await screen.findByText("Pending admin approval to share with the whole team; still shared with 2 people."),
    ).toBeTruthy();
    expect(screen.getByText("Pending approval")).toBeTruthy();
  });

  it("recipients keep using it while it awaits org approval, and never get Edit", async () => {
    setup({
      rows: [
        meta("sw", {
          title: "Pitch deck",
          author_name: "",
          status: "pending",
          approved_sha256: "abc",
          audience: "people",
          shared_with_me: true,
        } as Partial<TeamMeta> & { author_email?: string }),
      ],
      list: () => ({
        status: 200,
        etag: '"p1"',
        body: {
          skills: [
            {
              ...meta("sw", { title: "Pitch deck", status: "pending", audience: "people", shared_with_me: true }),
              author_name: undefined,
              author_email: "luis@example.com",
              approved_sha256: "abc",
            },
          ],
        },
      }),
    });
    renderApp();
    await openSkills();
    await openTeamTab();
    const list = await screen.findByRole("list", { name: "Team" });
    expect(within(list).getByText(/Shared with you by luis@example\.com/)).toBeTruthy();
    expect(within(list).getByRole("button", { name: 'Use "Pitch deck" in the chat' })).toBeTruthy();
    expect(within(list).queryByRole("button", { name: /Edit your skill/ })).toBeNull();
  });
});

// ------------------------------------------------------------------------
// Review round (QA / UX / Security on PR #87).

function manyPeople(n: number) {
  return Array.from({ length: n }, (_, i) => {
    const email = `p${String(i).padStart(2, "0")}@example.com`;
    return { user_id: `00000000-0000-4000-8000-${String(i).padStart(12, "0")}`, name: email, email };
  });
}

/** "Specific people", once the member list has loaded (it is disabled until then). */
async function choosePeople(dialog: HTMLElement): Promise<void> {
  const radio = (await within(dialog).findByRole("radio", { name: "Specific people" })) as HTMLInputElement;
  await waitFor(() => expect(radio.disabled).toBe(false));
  fireEvent.click(radio);
}

async function openShare(): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: 'Share "Weekly report" with my team' }));
  return screen.findByRole("dialog");
}

describe("Share dialog: review fixes", () => {
  it("UX2: a failed member list keeps the choice, says why and retries", async () => {
    let calls = 0;
    setup({
      sharing: true,
      skills: [weekly()],
      people: () => {
        calls += 1;
        return calls === 1 ? { status: 500 } : PEOPLE;
      },
    });
    renderApp();
    await openSkills();
    const dialog = await openShare();
    await waitFor(() => expect(calls).toBe(1));
    const people = within(dialog).getByRole("radio", { name: "Specific people" }) as HTMLInputElement;
    await waitFor(() => expect(people.disabled).toBe(false));
    fireEvent.click(people);
    expect(within(dialog).getByRole("alert").textContent).toContain(
      "Could not load your team. Try again, or share with the whole team.",
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Try again" }));
    expect(await within(dialog).findByRole("checkbox", { name: new RegExp(LUIS_EMAIL) })).toBeTruthy();
    expect(calls).toBe(2);
  });

  it("UX nit: while the members load, Specific people is shown but disabled", async () => {
    setup({ sharing: true, skills: [weekly()], people: PEOPLE });
    // Hold the people request open (restored after, so no other test sees it).
    const pending = new Promise<never>(() => {});
    const { invoke } = await import("./test/tauriMock");
    const real = invoke.getMockImplementation()!;
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) =>
      cmd === "skills_team_request" && String(args?.path).startsWith("/api/skills/people") ? pending : real(cmd, args),
    );
    try {
      renderApp();
      await openSkills();
      const dialog = await openShare();
      const people = (await within(dialog).findByRole("radio", { name: "Specific people" })) as HTMLInputElement;
      expect(people.disabled).toBe(true);
      expect(within(dialog).getByText("Loading people…")).toBeTruthy();
      expect(
        (within(dialog).getByRole("radio", { name: "Whole team (needs admin approval)" }) as HTMLInputElement).checked,
      ).toBe(true);
      // A quick Share before the list answers sends no audience (safe on an older server).
      await act(async () => {
        fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
      });
      await waitFor(() => expect(invokedWith("skills_team_request").some((a) => a?.method === "POST")).toBe(true));
      const post = invokedWith("skills_team_request").find((a) => a?.method === "POST");
      expect("audience" in (post?.body as Record<string, unknown>)).toBe(false);
    } finally {
      invoke.mockImplementation(real);
    }
  });

  it("the 50-person cap disables the rest and says so (announced politely)", async () => {
    setup({ sharing: true, skills: [weekly()], people: { status: 200, body: { people: manyPeople(51), total: 51 } } });
    renderApp();
    await openSkills();
    const dialog = await openShare();
    await choosePeople(dialog);
    const list = await within(dialog).findByRole("list", { name: "People" });
    const boxes = within(list).getAllByRole("checkbox") as HTMLInputElement[];
    for (const box of boxes.slice(0, 50)) fireEvent.click(box);
    expect(boxes[50].disabled).toBe(true);
    const count = within(dialog).getByText("You can share with 50 people at most.");
    expect(count.getAttribute("aria-live")).toBe("polite");
    // The title says where it goes.
    expect(within(dialog).getByRole("heading", { name: "Share with specific people" })).toBeTruthy();
  });

  it("removing a chosen person moves focus to the next chip", async () => {
    setup({ sharing: true, skills: [weekly()], people: PEOPLE });
    renderApp();
    await openSkills();
    const dialog = await openShare();
    await choosePeople(dialog);
    fireEvent.click(await within(dialog).findByRole("checkbox", { name: new RegExp(ANA_EMAIL) }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: new RegExp(LUIS_EMAIL) }));
    fireEvent.click(within(dialog).getByRole("button", { name: `Remove ${ANA_EMAIL}` }));
    await waitFor(() =>
      expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: `Remove ${LUIS_EMAIL}` })),
    );
    fireEvent.click(within(dialog).getByRole("button", { name: `Remove ${LUIS_EMAIL}` }));
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole("searchbox")));
  });

  it("recipient_not_member names who left and marks their chip", async () => {
    setup({
      sharing: true,
      skills: [weekly()],
      people: PEOPLE,
      publish: () => ({ status: 400, body: { error: "recipient_not_member", detail: "x", recipients: [LUIS_ID] } }),
    });
    renderApp();
    await openSkills();
    const dialog = await openShare();
    await choosePeople(dialog);
    fireEvent.click(await within(dialog).findByRole("checkbox", { name: new RegExp(LUIS_EMAIL) }));
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Share" }));
    });
    expect((await within(dialog).findByTestId("share-problem")).textContent).toContain(
      `No longer in the team: ${LUIS_EMAIL}.`,
    );
    const chips = within(dialog).getByRole("list", { name: "Chosen people" });
    expect(within(chips).getByText("No longer in the team")).toBeTruthy();
  });

  it("Change people can move a people share back to the whole team (PUT org, back to review)", async () => {
    const { core } = setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      people: PEOPLE,
      rows: [
        meta("sk_1", { status: "approved", mine: true, audience: "people", recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }] }),
      ],
      links: { [LOCAL]: { remote_id: "sk_1", remote_name: "weekly-report", sha: "s", local_updated_at: 5 } },
      publish: () => ({
        status: 200,
        body: {
          skill: {
            ...meta("sk_1", { status: "pending", mine: true, audience: "people", pending_audience: "org", approved_sha256: "a" }),
            recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }],
          },
        },
      }),
    });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Change who can see "Weekly report"' }));
    const dialog = await screen.findByRole("dialog", { name: "Change who can see it" });
    fireEvent.click(within(dialog).getByRole("radio", { name: "Whole team (needs admin approval)" }));
    expect(
      within(dialog).getByText("Your name will appear as the author. An administrator will review it before your team sees it."),
    ).toBeTruthy();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await waitFor(() => expect(core.requests.some((r) => r.method === "PUT")).toBe(true));
    const body = core.requests.find((r) => r.method === "PUT")?.body as Record<string, unknown>;
    expect(body.audience).toBe("org");
    expect(body.recipients).toBeUndefined();
    expect(await screen.findByText(/was sent for review/)).toBeTruthy();
    expect(
      screen.getByText("Pending admin approval to share with the whole team; still shared with 1 person."),
    ).toBeTruthy();
  });

  it.each(["approved", "rejected"])("a rejected people -> org request shows its status and keeps the people share (%s)", async (status) => {
    setup({
      sharing: true,
      skills: [weekly({ updated_at: 5 })],
      rows: [
        meta("sk_1", {
          status,
          approved_sha256: "old",
          mine: true,
          audience: "people",
          reject_reason: "Not for everyone",
          recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }],
        }),
      ],
      links: { [LOCAL]: { remote_id: "sk_1", remote_name: "weekly-report", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    expect(await screen.findByText("Reason: Not for everyone")).toBeTruthy();
    expect(screen.getByText("Team sharing declined")).toBeTruthy();
    expect(screen.getByText(`Shared with ${ANA_EMAIL}`)).toBeTruthy();
    await openTeamTab();
    expect(screen.getByText("Team sharing declined")).toBeTruthy();
  });

  it("an edited people share says it goes to its people, not 'my team'", async () => {
    setup({
      sharing: true,
      skills: [weekly({ updated_at: 50 })],
      rows: [meta("sk_1", { status: "approved", mine: true, audience: "people", recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }] })],
      links: { [LOCAL]: { remote_id: "sk_1", remote_name: "weekly-report", sha: "s", local_updated_at: 5 } },
    });
    renderApp();
    await openSkills();
    expect(await screen.findByRole("button", { name: 'Share the new version of "Weekly report" with its people' })).toBeTruthy();
  });
});

describe("Team tab: review fixes", () => {
  it("the opened skill's header says it was shared with you, by whom", async () => {
    setup({ rows: [meta("sw", { title: "Pitch deck", author_name: "Luis", audience: "people", shared_with_me: true })] });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'View "Pitch deck"' }));
    expect(await screen.findByRole("heading", { name: "Pitch deck" })).toBeTruthy();
    expect(document.querySelector(".team-skill-detail .skill-provenance")?.textContent).toBe("Shared with you by Luis");
  });

  it("the opened own people share says who it is shared with", async () => {
    setup({
      rows: [brandRow({ audience: "people", recipients: [{ user_id: ANA_ID, name: ANA_EMAIL }] })],
    });
    renderApp();
    await openSkills();
    await openTeamTab();
    fireEvent.click(await screen.findByRole("button", { name: 'View "Brand Kit"' }));
    await screen.findByRole("heading", { name: "Brand Kit" });
    expect(document.querySelector(".team-skill-detail .skill-provenance")?.textContent).toBe(
      `Shared by you with ${ANA_EMAIL}`,
    );
  });

  it("Edit on an own skill whose bundle cannot load says why and creates nothing", async () => {
    const { created } = setup({
      rows: [brandRow()],
      bundle: () => ({ status: 429 }),
    });
    renderApp();
    await openSkills();
    await openTeamTab();
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: 'Edit your skill "Brand Kit"' }));
    });
    expect(await screen.findAllByText("Wait a moment and try again.")).not.toHaveLength(0);
    expect(created()).toBe(0);
    expect(screen.queryByRole("heading", { name: "Edit skill", level: 1 })).toBeNull();
  });
});

describe("Share dialog layout (UX round 2)", () => {
  // jsdom has no layout: pin the CSS contract instead. The dialog scrolls
  // inside the window and no child (the preview above all) shrinks to fit.
  it("scrolls within the viewport and never collapses the preview", async () => {
    const { readFileSync } = await import("node:fs");
    const css = readFileSync("src/App.css", "utf8");
    const rule = (selector: string): string => {
      const escaped = selector.replace(/[.*+?^${}()|[\]\\>]/g, "\\$&");
      return new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(css)?.[1] ?? "";
    };
    expect(rule(".share-dialog")).toMatch(/max-height:\s*calc\(100vh - 3rem\)/);
    expect(rule(".share-dialog")).toMatch(/overflow-y:\s*auto/);
    expect(rule(".share-dialog > *")).toMatch(/flex-shrink:\s*0/);
    expect(rule(".share-dialog .artifact-chips")).toMatch(/overflow-y:\s*auto/);
  });
});
