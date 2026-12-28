// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { readProjects, writeProjects, type Project } from "./store";
import { useProjectWorkspace } from "./useProjectWorkspace";

const api = vi.hoisted(() => ({
  createChat: vi.fn(),
  bindFolder: vi.fn(),
  resolveFolder: vi.fn(),
}));
vi.mock("./api", () => api);

const project: Project = { id: "p", title: "Work", folderGrantId: "g1", conversationIds: [8] };
const org = "d904d133-a4c4-48ac-9af7-10e369fbc098";
const other = "ec72c2ff-b7bc-4fb9-abb7-83742e2712b2";
const reportError = vi.fn();
const select = vi.fn();

beforeEach(() => {
  localStorage.clear();
  vi.resetAllMocks();
  api.resolveFolder.mockResolvedValue("g1");
  api.createChat.mockResolvedValue(9);
  writeProjects("nan", "test", [project]);
  writeProjects("helmcode", "test:" + org, [project]);
});
afterEach(cleanup);

function community() {
  return renderHook((id: number) => useProjectWorkspace("nan", "test", undefined, id, reportError),
    { initialProps: 8 });
}

function enterprise() {
  return renderHook((id: string | undefined) => useProjectWorkspace("helmcode", "test", id, 8, reportError),
    { initialProps: org as string | undefined });
}

function delayCreation() {
  let complete = (_id: number) => {};
  api.createChat.mockReturnValueOnce(new Promise<number>(resolve => { complete = resolve; }));
  return () => complete(9);
}

it("links a new chat, selects it and inherits only a backend-confirmed folder", async () => {
  const { result, rerender } = community();
  await act(() => result.current.start(project, select));
  expect(api.createChat).toHaveBeenCalledWith("nan");
  expect(select).toHaveBeenCalledWith(9);
  expect(readProjects("nan", "test")?.[0].conversationIds).toEqual([8, 9]);
  rerender(9);
  await waitFor(() => expect(result.current.folders(["manual"])).toEqual(["manual", "g1"]));
  expect(api.resolveFolder).toHaveBeenCalledWith("nan", project.id);
  expect(reportError).not.toHaveBeenCalled();
});

it("does not restore a project deleted during chat creation", async () => {
  const { result } = community();
  const finish = delayCreation();
  const pending = result.current.start(project, select);
  writeProjects("nan", "test", []);
  finish();
  await act(() => pending);
  expect(select).not.toHaveBeenCalled();
  expect(readProjects("nan", "test")).toEqual([]);
  expect(reportError).toHaveBeenCalled();
});

it("keeps a manual opt-out and drops the active project when its chat is unlinked", async () => {
  const { result } = community();
  await act(async () => { result.current.open(8, project); });
  await waitFor(() => expect(result.current.folders([])).toEqual(["g1"]));
  act(() => { expect(result.current.manual(["manual"])).toEqual(["manual"]); });
  await act(async () => { result.current.open(8, project); });
  expect(result.current.folders(["manual"])).toEqual(["manual"]);
  act(() => { expect(result.current.manual(["g1", "manual"])).toEqual(["manual"]); });
  await waitFor(() => expect(result.current.folders([])).toEqual(["g1"]));
  const detached = { ...project, conversationIds: [] };
  writeProjects("nan", "test", [detached]);
  act(() => result.current.changed([project], [detached]));
  expect(result.current.project).toBeUndefined();
  expect(result.current.folders([])).toEqual([]);
  writeProjects("nan", "test", [project]);
  act(() => result.current.changed([detached], [project]));
  expect(result.current.project).toEqual(project);
});

it("does not activate or link a chat when the organization changes mid-create", async () => {
  writeProjects("helmcode", "test:" + other, [project]);
  const { result, rerender } = enterprise();
  const finish = delayCreation();
  const pending = result.current.start(project, select);
  rerender(other);
  finish();
  await act(() => pending);
  expect(select).not.toHaveBeenCalled();
  for (const id of [org, other]) expect(readProjects("helmcode", "test:" + id)).toEqual([project]);
});

it("requires a verified enterprise organization to use its projects", async () => {
  const { result, rerender } = enterprise();
  for (const invalid of [undefined, "00000000-0000-0000-0000-000000000000"]) {
    rerender(invalid);
    await act(() => result.current.start(project, select));
    await expect(result.current.bind(project.id, "g1")).rejects.toBeDefined();
    expect(result.current.project).toBeUndefined();
  }
  expect(api.createChat).not.toHaveBeenCalled();
  expect(api.bindFolder).not.toHaveBeenCalled();
  rerender(org);
  await act(async () => { result.current.open(8, project); });
  await waitFor(() => expect(result.current.folders([])).toEqual(["g1"]));
  await result.current.bind(project.id, "g1");
  expect(api.bindFolder).toHaveBeenCalledWith("helmcode", project.id, "g1");
});

it.each([null, "other"])("ignores an unconfirmed stored binding when the backend returns %s", async verified => {
  api.resolveFolder.mockResolvedValue(verified);
  const { result } = community();
  await act(async () => { result.current.open(8, project); });
  expect(api.resolveFolder).toHaveBeenCalled();
  expect(result.current.manual(["g1"])).toEqual(["g1"]);
  expect(result.current.folders(["manual"])).toEqual(["manual"]);
});

it("preserves the original draft and reuses the created chat when navigation interrupts creation", async () => {
  const { result } = community();
  const finish = delayCreation();
  const pending = result.current.start(project, select, () => false);
  finish();
  await act(() => pending);
  expect(select).not.toHaveBeenCalled();
  await act(() => result.current.start(project, select));
  expect(api.createChat).toHaveBeenCalledTimes(1);
  expect(select).toHaveBeenCalledWith(9);
});

it("keeps the most recent project of a shared chat when an older save finishes", async () => {
  const second = { ...project, id: "q", title: "Other" };
  const rows = [project, second];
  writeProjects("nan", "test", rows);
  const {result} = community();
  act(() => result.current.open(8, project));
  const finished = result.current.changed;
  act(() => result.current.open(8, second));
  act(() => finished(rows, rows));
  await waitFor(() => expect(result.current.project?.id).toBe("q"));
});
