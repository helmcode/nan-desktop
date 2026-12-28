// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { readProjects, writeProjects } from "./store";

const key = "helmcode.projects.v1:nan:ana";
const legacy = JSON.stringify(["a", "b"].map(id => ({
  id, title: id, folderGrantId: "grant",
  links: ["chat", "project", "video", "image", "file", "chat"].map(kind => ({ kind, id: "8" }))
    .concat(["0", "7.5", "bad"].map(id => ({ kind: "chat", id }))),
})));

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem(key, legacy);
});

it("migrates only valid conversations once and preserves both memberships and the backup", () => {
  const expected = ["a", "b"].map(id => ({ id, title: id, folderGrantId: "grant", conversationIds: [8] }));
  expect(readProjects("nan", "ana")).toEqual(expected);
  expect(readProjects("nan", "ana")).toEqual(expected);
  expect(writeProjects("nan", "ana", expected.slice(1))).toBe(true);
  expect(readProjects("nan", "ana")).toEqual(expected.slice(1));
  expect(localStorage.getItem(key)).toBe(legacy);
  expect(readProjects("nan", "ana:org")).toEqual([]);
});

it("leaves migration retryable on failed verification and never replaces invalid data", () => {
  const spy = vi.spyOn(localStorage, "setItem").mockImplementationOnce(() => {});
  expect(readProjects("nan", "ana")).toHaveLength(2);
  expect(localStorage.getItem(key.replace("v1", "v2"))).toBeNull();
  spy.mockRestore();
  expect(readProjects("nan", "ana")).toHaveLength(2);
  localStorage.setItem(key.replace("v1", "v2"), "broken");
  expect(readProjects("nan", "ana")).toBeNull();
  expect(localStorage.getItem(key)).toBe(legacy);
});
