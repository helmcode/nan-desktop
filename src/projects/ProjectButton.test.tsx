// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { webcrypto } from "node:crypto";
import { I18nProvider } from "../i18n";
import type { ChatMessageRow } from "../types";
import { ProjectButton, ProjectChatTitle, ProjectProvider } from "./ProjectButton";
import { messageFiles, messageImages } from "./media";
import { readProjects, writeProjects } from "./store";

const messages = [
  { id: 12, conversation_id: 8, content: "Sunrise", media_path: "/private/sun.png" },
  { id: 13, conversation_id: 8, attachments: [{ id: "lake", kind: "image", name: "Lake.png", path: "/private/lake.png" }] },
  { id: 14, conversation_id: 8, artifacts: [{ kind: "image", path: "/private/bird.png" }] },
] as ChatMessageRow[];
function view(realm = "ana", orgId?: string, loading = false) {
  return <I18nProvider initial="en">
    <ProjectProvider profileId="helmcode" realm={realm} orgId={orgId} messages={messages} loading={loading}>
      <ProjectChatTitle id={8} title="Marketing" />
      <ProjectButton kind="chat" id={8} />
    </ProjectProvider>
  </I18nProvider>;
}
const trigger = () => screen.getByRole("button", { name: "Add to project" });
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
const name = (value: string) => fireEvent.change(screen.getByLabelText("Project name"), { target: { value } });
beforeEach(() => localStorage.clear());
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

it("hides links until the organisation is verified and drops the open dialog between accounts", () => {
  writeProjects("helmcode", "ana:orgA", [{ id: "p", title: "Secret", links: [{ kind: "chat", id: "8" }] }]);
  const ui = render(view("ana", "orgA", true));
  expect(screen.queryByText("Secret")).toBeNull();
  ui.rerender(view());
  expect(screen.queryByText("Secret")).toBeNull();
  ui.rerender(view("ana", "orgA"));
  click("Manage projects, Secret");
  expect(screen.getByRole("dialog")).toBeTruthy();
  ui.rerender(view("ana", "orgB"));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.queryByText("Secret")).toBeNull();
  fireEvent.click(trigger());
  name("Draft");
  ui.rerender(view("bea", "orgB"));
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.click(trigger());
  expect(screen.queryByDisplayValue("Draft")).toBeNull();
});

it("keeps recent projects first, supports several links, rejects duplicate names and restores focus", () => {
  writeProjects("helmcode", "ana:orgA", [
    { id: "b", title: "Beta", links: [] }, { id: "a", title: "Alpha", links: [] },
  ]);
  render(view("ana", "orgA"));
  const button = trigger();
  fireEvent.click(button);
  click("New project");
  click("All projects");
  expect(screen.getByRole("button", { name: "Beta" })).toBeTruthy();
  click("New project");
  name(" alpha ");
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Create and add" }).hasAttribute("disabled")).toBe(true);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(document.activeElement).toBe(button);
  fireEvent.click(button);
  click("Alpha");
  fireEvent.click(button);
  expect(within(screen.getByRole("dialog")).getAllByRole("button", { pressed: false })[0].textContent).toBe("Beta");
  click("Beta");
  expect(screen.getByTitle("Beta, Alpha")).toBeTruthy();
  expect(readProjects("helmcode", "ana:orgA")?.map(p => p.links.length)).toEqual([1, 1]);
});

it("rejects equivalent Unicode names when creating a project from a chat", () => {
  render(view("test", "orgA"));
  fireEvent.click(trigger());
  name("ＩＣＥ");
  click("Create and add");
  click("Manage projects, ＩＣＥ");
  click("New project");
  const submit = screen.getByRole("button", { name: "Create and add" });
  name("ice");
  expect(submit.hasAttribute("disabled")).toBe(true);
  expect(screen.getByRole("alert").textContent).toContain("already have a project");
  name("ıce");
  expect(submit.hasAttribute("disabled")).toBe(false);
});

it("fails visibly on storage errors and preserves unreadable data", () => {
  const ui = render(view("ana", "orgA"));
  vi.spyOn(localStorage, "setItem").mockImplementation(() => { throw Error("full"); });
  fireEvent.click(trigger());
  name("Launch");
  click("Create and add");
  expect(screen.getByRole("alert").textContent).toContain("saved");
  expect(screen.getByDisplayValue("Launch")).toBeTruthy();
  ui.unmount();
  vi.spyOn(localStorage, "getItem").mockReturnValue("broken");
  render(view("ana", "orgA"));
  fireEvent.click(trigger());
  expect(screen.getByRole("alert").textContent).toContain("loaded");
  expect(screen.queryByLabelText("Project name")).toBeNull();
});

it("links generated, attached and result images, and video IDs without storing paths", () => {
  writeProjects("nan", "ana", [{ id: "a", title: "Alpha", links: [] }]);
  render(<I18nProvider initial="en">
    <ProjectProvider profileId="nan" realm="ana" messages={messages}>
      {messages.flatMap(messageImages).map(item => <ProjectButton key={item.id} kind="image" path={item.path} />)}
      <ProjectButton kind="image" path="/unknown/image.png" />
      <ProjectButton kind="video" id="v1" iconOnly />
    </ProjectProvider>
  </I18nProvider>);
  const buttons = screen.getAllByRole("button", { name: "Add to project" });
  expect(buttons.length).toBe(4);
  for (const button of buttons) {
    fireEvent.click(button);
    click("Alpha");
  }
  expect(readProjects("nan", "ana")?.[0].links).toEqual([
    { kind: "image", id: "8:12:main" }, { kind: "image", id: "8:13:lake" },
    { kind: "image", id: "8:14:result0" }, { kind: "video", id: "v1" },
  ]);
});

it("never maps a file to a different file after an artifact reorder, even with identical basenames", async () => {
  vi.stubGlobal("crypto", webcrypto);
  const files = ["/private/a/page.html", "/private/b/page.html"].map(path => ({ kind: "file", path }));
  const row = { ...messages[0], artifacts: files } as ChatMessageRow;
  const [a, b] = await messageFiles(row);
  expect(a.id).not.toContain("private");
  expect(a.id).not.toEqual(b.id);
  expect(await messageFiles({ ...row, artifacts: files.reverse() })).toEqual([b, a]);
  expect((await messageFiles({ ...row, id: 44 }))[1].id).toEqual(a.id);
  expect((await messageFiles({ ...row, conversation_id: 44 }))[1].id).not.toEqual(a.id);
});
