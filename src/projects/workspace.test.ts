import { expect, it } from "vitest";
import { activeProject, effectiveFolders, markProject } from "./workspace";

const a = { id:"a", title:"A", folderGrantId:"f1", links:[{kind:"chat" as const,id:"7"}] };
const b = { ...a, id:"b", folderGrantId:"f2" };
it("never inherits a folder merely from membership and requires a live link", () => {
  expect(activeProject([a,b],7,{})).toBeUndefined();
  const map = markProject({},7,a);
  expect(activeProject([a,b],7,map)).toEqual(a);
  expect(activeProject([b],7,map)).toBeUndefined();
  expect(activeProject([{...a, links:[]}],7,map)).toBeUndefined();
  expect(activeProject([a,b],8,map)).toBeUndefined();
});
it("switches only the inherited folder and respects deselection", () => {
  const map = markProject({},7,a);
  expect(effectiveFolders(["extra"],a,map[7])).toEqual(["extra","f1"]);
  expect(effectiveFolders(["extra"],b,markProject(map,7,b)[7])).toEqual(["extra","f2"]);
  expect(effectiveFolders([],a,markProject(map,7,a,false)[7])).toEqual([]);
  expect(effectiveFolders(["extra"],undefined,map[7])).toEqual(["extra"]);
});
it("remembers a deselected project folder when reopening the same chat", () => {
  const off = markProject({},7,a,false);
  expect(markProject(off,7,a)[7].enabled).toBe(false);
  expect(markProject(off,7,b)[7].enabled).toBe(true);
});
