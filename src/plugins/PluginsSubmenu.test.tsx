// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { connector } from "../connectors/testData";
import { ComposerAddMenu } from "../composer/ComposerAddMenu";
import { I18nProvider } from "../i18n";
import { EMPTY_VIEW, type CacheView } from "../skills/team";
import { invokedWith } from "../test/tauriMock";
import { fakeCore } from "./fakeCore";
import type { PluginRoute } from "./PluginScreen";
import { plugin, projectPlugin, PROJECTS, skill, teamRow, teamView } from "./testData";
import { useChatPlugins } from "./useChatPlugins";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());
afterEach(cleanup);

interface MenuProps {
  onOpen: (route: PluginRoute | null) => void;
  team?: CacheView;
  onTeamEnabled?: (id: string, enabled: boolean) => void;
}

function Menu({ onOpen, team = EMPTY_VIEW, onTeamEnabled = () => undefined }: MenuProps) {
  const plugins = useChatPlugins(PROJECTS[0], true);
  return (
    <ComposerAddMenu
      imageMode={false}
      plugins={{ plugins, createIn: "web", onOpen, team, onTeamEnabled }}
      onUpload={() => undefined}
      onSavePlugin={() => undefined}
      onToggleImage={() => undefined}
    />
  );
}

async function open(onOpen = vi.fn(), rest: Omit<MenuProps, "onOpen"> = {}) {
  render(
    <I18nProvider initial="es">
      <Menu onOpen={onOpen} {...rest} />
    </I18nProvider>,
  );
  fireEvent.click(screen.getAllByRole("button")[0]);
  fireEvent.click(await screen.findByRole("menuitem", { name: "Plugins" }));
  await screen.findByRole("menuitem", { name: "Gestionar plugins" });
  return onOpen;
}

it("groups those of the project and those of the app, each with its switch", async () => {
  const waiting = connector({ name: "GitHub", status: { state: "needs_authorization" } });
  fakeCore({ plugins: [projectPlugin(), plugin(), plugin({ id: "p2", folder: "code", name: "Code", connectors: [waiting] })] });
  await open();
  const inside = within(await screen.findByRole("group", { name: "Este proyecto" }));
  const app = within(screen.getByRole("group", { name: "Toda la app" }));
  expect(inside.getAllByRole("menuitemcheckbox")).toHaveLength(1);
  expect(app.getAllByRole("menuitemcheckbox")).toHaveLength(2);
  expect(app.getByText("En «Web» se usa la versión del proyecto.")).toBeTruthy();
  expect(app.getByText("Falta autorizar GitHub")).toBeTruthy();
  fireEvent.click(app.getByRole("menuitemcheckbox", { name: /Code/ }));
  await waitFor(() =>
    expect(invokedWith("plugins_set_enabled")).toEqual([
      { request: { owner: { scope: "app", id: "p2" }, enabled: false } },
    ]),
  );
});

it("offers to review instead of a switch", async () => {
  fakeCore({ plugins: [projectPlugin({ approval: "new" })] });
  const onOpen = await open();
  const review = await screen.findByRole("menuitem", { name: "Revisar Issues" });
  expect(within(screen.getByRole("group", { name: "Este proyecto" })).queryByRole("menuitemcheckbox")).toBeNull();
  fireEvent.click(review);
  expect(onOpen).toHaveBeenCalledWith({ kind: "review", project: "web", dir: "issues" });
});

it("leads to creating one and to all of them", async () => {
  fakeCore();
  const onOpen = await open();
  expect(await screen.findByText("Aún no tienes plugins")).toBeTruthy();
  fireEvent.click(screen.getByRole("menuitem", { name: "Crear plugin" }));
  expect(onOpen).toHaveBeenLastCalledWith({ kind: "create", project: "web" });
  await open(onOpen);
  fireEvent.click(screen.getByRole("menuitem", { name: "Gestionar plugins" }));
  expect(onOpen).toHaveBeenLastCalledWith(null);
});

it("says that they could not be read", async () => {
  fakeCore({}, { plugins_list: () => { throw { code: "io" }; } });
  await open();
  expect(await screen.findByText(/No se han podido cargar tus plugins/)).toBeTruthy();
});

it("says why a switch could not change", async () => {
  fakeCore({ plugins: [plugin()] }, { plugins_set_enabled: () => { throw { code: "stale" }; } });
  await open();
  fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: /Issues/ }));
  expect(await screen.findByText("El plugin ha cambiado. Revísalo otra vez.")).toBeTruthy();
});

it("says why the switch of one of the team could not change", async () => {
  fakeCore({}, { skills_set_connected: () => { throw { code: "io" }; } });
  const onTeamEnabled = vi.fn();
  await open(undefined, { team: teamView([teamRow()], { adopted: ["t1"] }), onTeamEnabled });
  fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: /Releases/ }));
  expect(await screen.findByText("No ha funcionado. Inténtalo de nuevo en un momento.")).toBeTruthy();
  expect(onTeamEnabled).not.toHaveBeenCalled();
});

it("lists those of the team in use, without the ones the user has installed", async () => {
  fakeCore({ plugins: [plugin({ name: "Mine", skills: [skill({ id: "mine" })] })] }, { skills_set_connected: () => undefined });
  const rows = [teamRow(), teamRow({ id: "t2", title: "Mine too", mine: true }), teamRow({ id: "t3", title: "Unused" })];
  const onTeamEnabled = vi.fn();
  await open(undefined, {
    team: teamView(rows, {
      adopted: ["t1", "t2"],
      links: { mine: { remote_id: "t2", sha: "x", local_updated_at: 1 } },
    }),
    onTeamEnabled,
  });
  await screen.findByRole("menuitemcheckbox", { name: /Mine/ });
  const team = within(screen.getByRole("group", { name: "Equipo" }));
  expect(team.getAllByRole("menuitemcheckbox")).toHaveLength(1);
  fireEvent.click(team.getByRole("menuitemcheckbox", { name: /Releases/ }));
  await waitFor(() => expect(onTeamEnabled).toHaveBeenCalledWith("team:t1", false));
  expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: "team:t1", connected: false } }]);
});
