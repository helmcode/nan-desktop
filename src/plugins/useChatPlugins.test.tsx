// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Project } from "../projects/store";
import { emit } from "../test/tauriMock";
import { PLUGINS_CHANGED_EVENT } from "./api";
import { fakeCore } from "./fakeCore";
import { plugin, projectPlugin, PROJECTS, skill } from "./testData";
import { useChatPlugins } from "./useChatPlugins";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());
afterEach(cleanup);

const [web] = PROJECTS;
const inFolder = (id: string) => [
  { project: "web", plugins: [projectPlugin({ skills: [skill({ id })] })], unreadable: [], error: null },
];
const app = plugin({ skills: [skill({ id: "a1" })] });

it("leaves out those of the folder that the project had", async () => {
  let answer = (_: unknown): void => undefined;
  const reads = [
    () => Promise.resolve(inFolder("project:old")),
    () => new Promise((resolve) => (answer = resolve)),
  ];
  fakeCore({ plugins: [app] }, { plugins_in_projects: () => reads.shift()?.() });
  const { result, rerender } = renderHook(({ folderGrantId }) => useChatPlugins(true, { ...web, folderGrantId }, true), {
    initialProps: { folderGrantId: "g1" },
  });
  const picked = () => result.current.skills.map((one) => one.id);
  await waitFor(() => expect(picked()).toEqual(["project:old"]));
  rerender({ folderGrantId: "g2" });
  expect(result.current).toMatchObject({ skills: [], app: [], state: "loading" });
  await waitFor(() => expect(reads).toEqual([]));
  await act(async () => answer(inFolder("project:new")));
  expect(picked()).toEqual(["project:new"]);
});

it("waits for those of the project before offering the ones of the app", async () => {
  let answer = (_: unknown): void => undefined;
  fakeCore({ plugins: [app] }, { plugins_in_projects: () => new Promise((resolve) => (answer = resolve)) });
  const start: { project: Project | null; usesFolder: boolean } = { project: null, usesFolder: false };
  const { result, rerender } = renderHook(({ project, usesFolder }) => useChatPlugins(true, project, usesFolder), {
    initialProps: start,
  });
  const picked = () => result.current.skills.map((one) => one.id);
  await waitFor(() => expect(picked()).toEqual(["a1"]));
  rerender({ project: web, usesFolder: true });
  expect(result.current).toMatchObject({ skills: [], state: "loading" });
  rerender({ project: web, usesFolder: false });
  expect(picked()).toEqual(["a1"]);
  rerender({ project: web, usesFolder: true });
  await act(async () => answer(inFolder("project:new")));
  expect(picked()).toEqual(["project:new"]);
  expect(result.current.state).toBe("ready");
});

it("offers none while they cannot be read again", async () => {
  let broken = false;
  const core = fakeCore({}, {
    plugins_list: () => {
      if (broken) throw { code: "io" };
      return { plugins: core.plugins, unreadable: [] };
    },
  });
  core.plugins = [app];
  const { result } = renderHook(() => useChatPlugins(true, null, false));
  await waitFor(() => expect(result.current.skills).toHaveLength(1));
  broken = true;
  await act(async () => emit(PLUGINS_CHANGED_EVENT, null));
  await waitFor(() => expect(result.current.state).toBe("failed"));
  expect(result.current.skills).toEqual([]);
  broken = false;
  await act(async () => emit(PLUGINS_CHANGED_EVENT, null));
  await waitFor(() => expect(result.current.state).toBe("ready"));
});
