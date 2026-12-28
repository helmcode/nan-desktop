// @vitest-environment jsdom
// The team's library in the Plugins screen.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { connector } from "../connectors/testData";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import type { TeamProps } from "../skills/teamText";
import type { CacheView, TeamMeta, TeamProblem } from "../skills/team";
import { invokedWith, type Handler } from "../test/tauriMock";
import { fakeCore, type FakeCore } from "./fakeCore";
import { PluginsView } from "./PluginsView";
import { forgetProblem } from "./teamWork";
import { plugin, PROJECTS, skill, teamRow, teamView } from "./testData";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

beforeEach(() => {
  localStorage.clear();
  forgetProblem("t1");
});
afterEach(cleanup);

interface Setup {
  core?: Partial<FakeCore>;
  view?: CacheView;
  sharing?: boolean | null;
  problem?: TeamProblem;
  /** What fails when it is asked for. */
  broken?: string[];
  bundleSha?: string;
  /** The view the library has once it is read again. */
  synced?: CacheView;
  handlers?: Record<string, Handler>;
  /** What the core answers later, once it did it. */
  slow?: Record<string, Promise<void>>;
}

const LINK = { s1: { remote_id: "t1", remote_name: "releases", sha: "same", local_updated_at: 1 } };

function show({ core = {}, view = teamView([teamRow()]), sharing = true, problem, broken = [], bundleSha = "same", synced, handlers, slow = {} }: Setup = {}): FakeCore {
  let current = view;
  const next = (patch: Partial<CacheView>): CacheView => (current = { ...current, ...patch });
  const wire = (row: TeamMeta) => ({
    status: 200,
    etag: null,
    body: {
      skill: row,
      version: "approved",
      sha256: "sha",
      bundle: { files: [{ path: "SKILL.md", content: "---\nname: releases\ndescription: d\n---\nTag it." }] },
    },
  });
  const usual: Record<string, Handler> = {
    skills_team_request: () => wire(view.skills[0]),
    skills_team_cache_get: () => ({ ...view.skills[0], instructions: "Tag it.", references: [{ name: "steps.md", content: "1" }] }),
    skills_team_cache_put: () => undefined,
    skills_team_use: (args) => {
      const { project_ids } = args?.request as { project_ids: string[] | null };
      return next({ adopted: ["t1"], project_ids: project_ids ? { t1: project_ids } : {} });
    },
    skills_team_stop_using: () => next({ adopted: [] }),
    skills_set_connected: () => undefined,
    skills_team_link: (args) => next({ links: { [args?.localId as string]: args?.link as CacheView["links"][string] } }),
    plugins_share_bundle: (args) => {
      const { base } = args?.request as { base: string };
      const [first] = fake.plugins;
      if (first.base !== base) throw { code: "stale" };
      return { files: [{ path: "SKILL.md", content: "Tag it." }], sha: bundleSha };
    },
  };
  const fake = fakeCore(core, {
    ...usual,
    ...handlers,
    ...Object.fromEntries(
      Object.entries(slow).map(([name, answer]) => [
        name,
        (args: Parameters<Handler>[0]) => {
          const done = usual[name](args);
          return answer.then(() => done);
        },
      ]),
    ),
    ...Object.fromEntries(
      broken.map((name) => [
        name,
        () => {
          throw { code: "io" };
        },
      ]),
    ),
  });
  render(
    <I18nProvider initial="es">
      <ProjectProvider profileId="nan" realm="ana">
        <Screen start={{ view, problem: problem ?? null }} sharing={sharing} synced={synced && (() => next(synced))} read={() => current} />
      </ProjectProvider>
    </I18nProvider>,
  );
  return fake;
}

interface ScreenProps {
  start: TeamProps["state"];
  sharing: boolean | null;
  synced?: () => CacheView;
  /** The library as the core has it. */
  read: () => CacheView;
}

function Screen({ start, sharing, synced, read }: ScreenProps) {
  const [state, setState] = useState(start);
  const nothing = (): void => undefined;
  const team = { profileId: "nan", sharing, state, onState: setState, onRetry: () => setState({ view: read(), problem: null }), onSignIn: nothing };
  return (
    <>
      {synced && (
        <button type="button" onClick={() => setState({ view: synced(), problem: null })}>
          Sync
        </button>
      )}
      <PluginsView team={team} onClose={nothing} onOpenProject={nothing} />
    </>
  );
}

/** An answer of the core that comes when `end` is called. */
function pending(): { answer: Promise<void>; end: () => void } {
  let end = (): void => undefined;
  const answer = new Promise<void>((resolve) => (end = resolve));
  return { answer, end: () => end() };
}

const click = async (name: string) => fireEvent.click(await screen.findByRole("button", { name }));
const openTab = async () => fireEvent.click(await screen.findByRole("tab", { name: "Equipo" }));
const row = async (name: string) => within((await screen.findByRole("button", { name })).closest("li") as HTMLElement);

describe("the Team tab", () => {
  it("is not there without a team library", async () => {
    fakeCore();
    render(
      <I18nProvider initial="es">
        <ProjectProvider profileId="nan" realm="ana">
          <PluginsView onClose={() => undefined} onOpenProject={() => undefined} />
        </ProjectProvider>
      </I18nProvider>,
    );
    await screen.findByRole("tab", { name: "Instalados" });
    expect(screen.queryByRole("tab", { name: "Equipo" })).toBeNull();
  });

  it("lists what others publish and puts it in use in the whole app", async () => {
    show();
    await openTab();
    expect((await row("Releases")).getByText("Publicado por Ana")).toBeTruthy();
    await click("Usar Releases");
    expect(await (await row("Releases")).findByText("En uso")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(invokedWith("skills_team_use")).toHaveLength(1);
  });

  it("asks where to use it when there are projects", async () => {
    writeProjects("nan", "ana", PROJECTS);
    show();
    await openTab();
    await click("Usar Releases");
    const dialog = within(await screen.findByRole("dialog"));
    fireEvent.click(dialog.getByRole("radio", { name: /Solo en los proyectos/ }));
    const use = dialog.getByRole<HTMLButtonElement>("button", { name: "Usar" });
    expect(use.disabled).toBe(true);
    fireEvent.click(dialog.getByRole("checkbox", { name: "Web" }));
    fireEvent.click(use);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(screen.getByRole("tab", { name: "Instalados" }));
    expect(within(await screen.findByRole("region", { name: "Web" })).getByRole("button", { name: "Releases" })).toBeTruthy();
  });

  it("changes where one in use is used, starting from where it is", async () => {
    writeProjects("nan", "ana", PROJECTS);
    show({ view: teamView([teamRow()], { adopted: ["t1"], project_ids: { t1: ["web"] } }) });
    await click("Releases");
    await click("Cambiar dónde se usa");
    const dialog = within(await screen.findByRole("dialog"));
    expect(dialog.getByRole<HTMLInputElement>("checkbox", { name: "Web" }).checked).toBe(true);
    fireEvent.click(dialog.getByRole("radio", { name: /En toda la app/ }));
    fireEvent.click(dialog.getByRole("button", { name: "Guardar" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(invokedWith("skills_team_use").at(-1)).toMatchObject({ request: { project_ids: null } });
  });

  it("reads the content again when it could not", async () => {
    let fails = true;
    show({
      broken: ["skills_team_request"],
      handlers: {
        skills_team_cache_get: () => {
          if (fails) throw { code: "not_found" };
          return { ...teamRow(), instructions: "Tag\u200b it.", references: [] };
        },
      },
    });
    await openTab();
    await click("Releases");
    await screen.findByRole("alert");
    fails = false;
    await click("Reintentar");
    expect(await screen.findByText("Tag[U+200B] it.")).toBeTruthy();
  });

  it.each([
    [[{ user_id: "u1", name: "Luis" }], "Sigue compartido con 1 persona."],
    [undefined, "Sigue compartido con las personas que elegiste."],
  ])("says who keeps using a share with people that waits for approval", async (recipients, said) => {
    show({ view: teamView([teamRow({ mine: true, status: "pending", audience: "people", recipients })]) });
    await openTab();
    await click("Releases");
    expect(await screen.findByText(said)).toBeTruthy();
  });

  it("keeps the dialog open and says why when it fails", async () => {
    writeProjects("nan", "ana", PROJECTS);
    show({ broken: ["skills_team_use"] });
    await openTab();
    await click("Usar Releases");
    const dialog = within(await screen.findByRole("dialog"));
    fireEvent.click(dialog.getByRole("button", { name: "Usar" }));
    expect(await dialog.findByRole("alert")).toBeTruthy();
  });

  it("shows those the user shared with their status", async () => {
    const mine = teamRow({ mine: true, status: "rejected", approved_sha256: null, reject_reason: "Falta un paso" });
    show({ view: teamView([mine]) });
    await openTab();
    const own = within(await screen.findByRole("region", { name: "Compartidos por ti" }));
    expect(own.getByText("No aprobado")).toBeTruthy();
    expect(own.getByText("Motivo: Falta un paso")).toBeTruthy();
    expect(own.queryByRole("button", { name: "Usar Releases" })).toBeNull();
  });

  it("only says that sharing is off when it is", async () => {
    show({ problem: "disabled" });
    await openTab();
    expect(await screen.findByText("Tu organización no tiene plugins compartidos activados")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Releases" })).toBeNull();
  });
});

describe("the plugins of the team in use", () => {
  const used = teamView([teamRow()], { adopted: ["t1"] });

  it("are among the installed, with their switch and a way to leave them", async () => {
    show({ view: used });
    const toggle = await screen.findByRole<HTMLInputElement>("switch", { name: /Releases/ });
    fireEvent.click(toggle);
    await waitFor(() => expect(toggle.checked).toBe(false));
    expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: "team:t1", connected: false } }]);
    await click("Dejar de usar Releases");
    expect(await screen.findByRole("heading", { name: "Aún no tienes plugins" })).toBeTruthy();
  });

  it("do not bring back what the library lost while the switch was saved", async () => {
    const save = pending();
    show({ view: used, synced: teamView([]), handlers: { skills_set_connected: () => save.answer } });
    fireEvent.click(await screen.findByRole("switch", { name: /Releases/ }));
    await click("Sync");
    await act(async () => save.end());
    expect(screen.queryByRole("switch", { name: /Releases/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Releases" })).toBeNull();
  });

  it("do not bring back what the library lost while it was put in use", async () => {
    const use = pending();
    const view = teamView([teamRow()]);
    show({ view, synced: teamView([]), handlers: { skills_team_use: () => use.answer.then(() => used) } });
    await openTab();
    await click("Usar Releases");
    await waitFor(() => expect(invokedWith("skills_team_use")).toHaveLength(1));
    await click("Sync");
    await act(async () => use.end());
    expect(screen.queryByRole("button", { name: "Releases" })).toBeNull();
  });

  it("keep what the library read while they were put in use", async () => {
    writeProjects("nan", "ana", PROJECTS);
    const use = pending();
    const newer = teamView([teamRow()], { adopted: ["t1"], project_ids: { t1: ["loose"] } });
    const older = teamView([teamRow()], { adopted: ["t1"], project_ids: { t1: ["web"] } });
    show({ synced: newer, handlers: { skills_team_use: () => use.answer.then(() => older) } });
    await openTab();
    await click("Usar Releases");
    fireEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Usar" }));
    await waitFor(() => expect(invokedWith("skills_team_use")).toHaveLength(1));
    fireEvent.click(screen.getByText("Sync"));
    await act(async () => use.end());
    await click("Releases");
    expect(await screen.findByText(/Loose/)).toBeTruthy();
    expect(screen.queryByText(/Web/)).toBeNull();
  });

  it("say why a change failed in the screen that is open when it does", async () => {
    const stop = pending();
    const refuse = () => {
      throw { code: "io" };
    };
    show({ view: used, handlers: { skills_team_stop_using: () => stop.answer.then(refuse) } });
    await click("Dejar de usar Releases");
    await click("Releases");
    await screen.findByRole("heading", { level: 1, name: "Releases" });
    expect(screen.queryByRole("alert")).toBeNull();
    await act(async () => stop.end());
    expect(await screen.findByRole("alert")).toBeTruthy();
    await click("Volver");
    await screen.findByRole("switch", { name: /Releases/ });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keep both switches that change at once in different groups", async () => {
    writeProjects("nan", "ana", PROJECTS);
    const save = pending();
    const rows = [teamRow(), teamRow({ id: "t2", name: "notes", title: "Notes" })];
    const view = teamView(rows, { adopted: ["t1", "t2"], project_ids: { t2: ["web"] } });
    show({ view, handlers: { skills_set_connected: () => save.answer } });
    const switches = await waitFor(() => [/Releases/, /Notes/].map((name) => screen.getByRole<HTMLInputElement>("switch", { name })));
    for (const one of switches) fireEvent.click(one);
    await act(async () => save.end());
    expect(switches.map(({ checked }) => checked)).toEqual([false, false]);
  });

  it("wait for the change to the same one started in another place", async () => {
    writeProjects("nan", "ana", PROJECTS);
    const stop = pending();
    const view = teamView([teamRow()], { adopted: ["t1"], project_ids: { t1: ["web", "loose"] } });
    show({ view, slow: { skills_team_stop_using: stop.answer } });
    const rows = await screen.findAllByRole("button", { name: "Dejar de usar Releases" });
    expect(rows).toHaveLength(2);
    fireEvent.click(rows[0]);
    fireEvent.click(rows[1]);
    await openTab();
    await click("Releases");
    await screen.findByRole("heading", { level: 1, name: "Releases" });
    const again = await screen.findByRole<HTMLButtonElement>("button", { name: /Dejar de usar/ });
    expect(again.disabled).toBe(true);
    await act(async () => stop.end());
    expect(invokedWith("skills_team_stop_using")).toHaveLength(1);
    expect(await screen.findByRole<HTMLButtonElement>("button", { name: /^Usar/ })).toBeTruthy();
  });
});

describe("the detail of a plugin of the team", () => {
  it("shows its content and makes a copy", async () => {
    const mine = plugin({ id: "copy", name: "Releases" });
    show({ core: { draft: mine } });
    await openTab();
    await click("Releases");
    expect(await screen.findByText("Tag it.")).toBeTruthy();
    expect(screen.getByText("steps.md")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Editar" })).toBeNull();
    await click("Duplicar en mis plugins");
    await waitFor(() => expect(invokedWith("plugins_draft_commit")).toHaveLength(1));
    expect(await screen.findByRole("button", { name: "Eliminar plugin" })).toBeTruthy();
  });

  it("leaves no draft behind when the copy fails", async () => {
    show({ broken: ["plugins_skill_save"] });
    await openTab();
    await click("Releases");
    await click("Duplicar en mis plugins");
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(invokedWith("plugins_draft_discard")).toHaveLength(1);
  });

  it("opens for editing the plugin the user shares", async () => {
    const own = plugin({ connectors: [], skills: [skill()] });
    const links = { [own.skills[0].id as string]: { remote_id: "t1", sha: "x", local_updated_at: 1 } };
    show({ core: { plugins: [own] }, view: teamView([teamRow({ mine: true })], { links }) });
    await openTab();
    await click("Releases");
    await click("Editar");
    expect(await screen.findByRole("heading", { level: 1, name: "Issues" })).toBeTruthy();
    await screen.findByRole("button", { name: "Eliminar plugin" });
    expect(invokedWith("plugins_draft_open")).toHaveLength(0);
    expect(invokedWith("skills_team_link")).toHaveLength(0);
  });

  it("makes for editing the plugin the user shares and no longer has", async () => {
    show({ view: teamView([teamRow({ mine: true })]) });
    await openTab();
    await click("Releases");
    await click("Editar");
    await screen.findByRole("button", { name: "Eliminar plugin" });
    expect(invokedWith("skills_team_link")).toHaveLength(1);
  });

  it("copies the loaded title when the team listing was renamed separately", async () => {
    const row = teamRow({ mine: true });
    show({
      view: teamView([row]),
      handlers: {
        skills_team_cache_get: () => ({ ...row, title: "Release checklist", instructions: "Tag it.", references: [] }),
      },
    });
    await openTab();
    await click("Releases");
    await click("Editar");
    await screen.findByRole("button", { name: "Eliminar plugin" });
    expect(invokedWith("plugins_skill_save")).toMatchObject([{ request: { skill: { title: "Release checklist" } } }]);
    expect(invokedWith("plugins_draft_commit")).toMatchObject([{ request: { name: "Release checklist" } }]);
    expect(invokedWith("skills_team_link")).toMatchObject([{ link: { remote_id: row.id, remote_name: row.name } }]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps an unrelated local skill with the same title separate when editing a team skill", async () => {
    const other = plugin({ skills: [skill({ id: "other", title: "Releases" })], connectors: [] });
    const core = show({ core: { plugins: [other] }, view: teamView([teamRow({ mine: true })]) });
    await openTab();
    await click("Releases");
    await click("Editar");
    await screen.findByRole("button", { name: "Eliminar plugin" });
    expect(core.plugins).toHaveLength(2);
    expect(core.plugins[0]).toEqual(other);
    expect(invokedWith("skills_team_link")).toMatchObject([{ localId: core.plugins[1].skills[0].id, link: { remote_id: "t1" } }]);
  });

  it("stays on the screen until the copy is made", async () => {
    const save = pending();
    show({ core: { draft: plugin({ id: "copy", name: "Releases" }) }, handlers: { plugins_draft_open: () => save.answer.then(() => ({ id: "d1" })) } });
    await openTab();
    await click("Releases");
    await click("Duplicar en mis plugins");
    await click("Volver");
    expect(screen.getByRole("heading", { level: 1, name: "Releases" })).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Duplicar en mis plugins" }).disabled).toBe(true);
    await act(async () => save.end());
    expect(await screen.findByRole("button", { name: "Eliminar plugin" })).toBeTruthy();
  });

  it("does not leave a copy that could not be linked", async () => {
    show({ view: teamView([teamRow({ mine: true })]), broken: ["skills_team_link"] });
    await openTab();
    await click("Releases");
    await click("Editar");
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(invokedWith("plugins_delete")).toHaveLength(1);
  });
});

describe("sharing an installed plugin", () => {
  const alone = plugin({ connectors: [], skills: [skill()] });
  const open = async (setup: Setup) => {
    show(setup);
    await click("Issues");
    await screen.findByRole("heading", { level: 1, name: "Issues" });
  };

  it("offers it only for what the server can take", async () => {
    await open({ core: { plugins: [alone] } });
    await click("Compartir con el equipo");
    expect(await screen.findByRole("dialog")).toBeTruthy();
    cleanup();
    await open({ core: { plugins: [plugin({ connectors: [connector()], skills: [skill()] })] } });
    await screen.findByRole("button", { name: "Eliminar plugin" });
    expect(screen.queryByRole("region", { name: "Equipo" })).toBeNull();
  });

  const published = () => invokedWith("skills_team_request").filter((args) => args?.method === "POST");
  const openDialog = async () => {
    const opener = await screen.findByRole("button", { name: "Compartir con el equipo" });
    opener.focus();
    fireEvent.click(opener);
    const dialog = await screen.findByRole("dialog");
    return { opener, dialog, inside: within(dialog) };
  };
  const send = (dialog: ReturnType<typeof within>) => dialog.getByRole<HTMLButtonElement>("button", { name: /^Compartir/ });

  it("sends nothing if the files are not those on screen", async () => {
    const fake = show({ core: { plugins: [alone] } });
    await click("Issues");
    const { inside } = await openDialog();
    fake.plugins = [{ ...alone, base: "changed on disk" }];
    fireEvent.click(send(inside));
    expect((await inside.findByRole("alert")).textContent).toContain("ha cambiado mientras tanto");
    expect(published()).toEqual([]);
  });

  it("cannot be closed or sent twice while it is sent", async () => {
    const reply = pending();
    const sent = { status: 201, etag: null, body: { skill: teamRow({ mine: true, status: "pending" }) } };
    await open({
      core: { plugins: [alone] },
      handlers: { skills_team_request: (args) => (args?.method === "POST" ? reply.answer.then(() => sent) : { status: 404, etag: null, body: null }) },
    });
    const { dialog, inside } = await openDialog();
    fireEvent.click(send(inside));
    await waitFor(() => expect(published()).toHaveLength(1));
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    fireEvent.mouseDown(dialog.parentElement as HTMLElement);
    expect(inside.getByRole<HTMLButtonElement>("button", { name: "Cancelar" }).disabled).toBe(true);
    expect(screen.getByRole("dialog")).toBe(dialog);
    await act(async () => reply.end());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(published()).toHaveLength(1);
  });

  it("does not undo what the library read while it was sent", async () => {
    const reply = pending();
    const sent = teamRow({ mine: true, status: "pending" });
    const other = teamRow({ id: "t2", name: "notes", title: "Notes" });
    const synced = teamView([other], { adopted: ["t2"] });
    show({
      core: { plugins: [alone] },
      view: teamView([]),
      synced,
      handlers: {
        skills_team_request: (args) =>
          args?.method === "POST" ? reply.answer.then(() => ({ status: 201, etag: null, body: { skill: sent } })) : { status: 404, etag: null, body: null },
      },
    });
    await click("Issues");
    const { inside } = await openDialog();
    fireEvent.click(send(inside));
    await waitFor(() => expect(published()).toHaveLength(1));
    fireEvent.click(screen.getByText("Sync"));
    await act(async () => reply.end());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await click("Volver");
    expect(await screen.findByRole("switch", { name: /Notes/ })).toBeTruthy();
  });

  it("does not bring back what was taken away while its link was saved", async () => {
    const link = pending();
    const sent = teamRow({ mine: true, status: "pending" });
    show({
      core: { plugins: [alone] },
      view: teamView([]),
      synced: teamView([]),
      handlers: {
        skills_team_request: (args) =>
          args?.method === "POST" ? { status: 201, etag: null, body: { skill: sent } } : { status: 404, etag: null, body: null },
        skills_team_link: () => link.answer.then(() => teamView([], { links: { s1: { ...LINK.s1 } } })),
      },
    });
    await click("Issues");
    const { inside } = await openDialog();
    fireEvent.click(send(inside));
    await waitFor(() => expect(invokedWith("skills_team_link")).toHaveLength(1));
    fireEvent.click(screen.getByText("Sync"));
    await act(async () => link.end());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await click("Volver");
    await openTab();
    expect(screen.queryByRole("button", { name: "Releases" })).toBeNull();
  });

  it("reads the plugin again when its files are no longer those it read", async () => {
    let first = true;
    const share = (): { files: []; sha: string } => {
      if (first) {
        first = false;
        fake.plugins = [{ ...alone, base: "newer" }];
        throw { code: "stale" };
      }
      return { files: [], sha: "same" };
    };
    const fake = show({ core: { plugins: [alone] }, handlers: { plugins_share_bundle: share } });
    await click("Issues");
    expect(await screen.findByRole("button", { name: "Compartir con el equipo" })).toBeTruthy();
    const bases = invokedWith("plugins_share_bundle").map((args) => (args?.request as { base: string }).base);
    expect(bases).toEqual([alone.base, "newer"]);
  });

  it("keeps the focus in the dialog and gives it back", async () => {
    await open({ core: { plugins: [alone] } });
    const { opener, dialog, inside } = await openDialog();
    const cancel = inside.getByRole("button", { name: "Cancelar" });
    expect(document.activeElement).toBe(cancel);
    send(inside).focus();
    fireEvent.keyDown(send(inside), { key: "Tab" });
    expect(document.activeElement).not.toBe(send(inside));
    expect(dialog.contains(document.activeElement)).toBe(true);
    fireEvent.click(cancel);
    expect(document.activeElement).toBe(opener);
  });

  it("hides what cannot be shared, but says why a read failed", async () => {
    const refuse = (code: string) => ({
      plugins_share_bundle: () => {
        throw { code: "skill", name: "triage", error: { code } };
      },
    });
    await open({ core: { plugins: [alone] }, handlers: refuse("not_shareable") });
    await waitFor(() => expect(invokedWith("plugins_share_bundle").length).toBeGreaterThan(0));
    expect(screen.queryByRole("region", { name: "Equipo" })).toBeNull();
    cleanup();
    await open({ core: { plugins: [alone] }, handlers: refuse("bundle_too_large") });
    expect((await screen.findByRole("alert")).textContent).toContain("256 KB");
    cleanup();
    let down = true;
    const io = () => {
      if (down) throw { code: "io" };
      return { files: [], sha: "same" };
    };
    await open({ core: { plugins: [alone] }, handlers: { plugins_share_bundle: io } });
    await screen.findByRole("alert");
    down = false;
    await click("Reintentar");
    expect(await screen.findByRole("button", { name: "Compartir con el equipo" })).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("explains why it cannot be shared when the organization turned it off", async () => {
    await open({ core: { plugins: [alone] }, sharing: false });
    const share = await screen.findByRole<HTMLButtonElement>("button", { name: "Compartir con el equipo" });
    expect(share.disabled).toBe(true);
    expect(share.getAttribute("aria-describedby")).toBeTruthy();
  });

  it("offers the new version once it changes", async () => {
    const view = teamView([teamRow({ mine: true })], { links: LINK });
    await open({ core: { plugins: [alone] }, view });
    await screen.findByText("Compartido con tu equipo");
    expect(screen.queryByRole("button", { name: "Compartir la nueva versión" })).toBeNull();
    cleanup();
    await open({ core: { plugins: [alone] }, view, bundleSha: "other" });
    expect(await screen.findByRole("button", { name: "Compartir la nueva versión" })).toBeTruthy();
  });

  it("says what the team uses when the plugin has more than can be shared", async () => {
    const view = teamView([teamRow({ mine: true })], { links: LINK });
    await open({ core: { plugins: [plugin({ connectors: [connector()], skills: [skill()] })] }, view });
    expect(await screen.findByText("El equipo sigue usando la versión que compartiste.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Compartir/ })).toBeNull();
  });
});
