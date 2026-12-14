// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { resetTauri } from "../test/tauriMock";
import { pageFor } from "../feedback/feedback";
import { I18nProvider } from "../i18n";
import App from "../App";
import { Projects } from "./Projects";
import { readProjects } from "./store";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

const chats = [{ id: 8, title: "Marketing", last_message: null, updated_at: "" }];
const messages = [
  { id: 12, conversation_id: 8, content: "Sunrise", media_path: "/private/sun.png" },
  { id: 13, conversation_id: 8, attachments: [{ id: "lake", kind: "image", name: "Lake.png", path: "/private/lake.png" }] },
  { id: 14, conversation_id: 8, artifacts: [{ kind: "image", path: "/private/bird.png" }] },
];

const openVideo = vi.fn();
const openChat = vi.fn();
function setup(realm = "ana", profileId = "helmcode") {
  return render(<I18nProvider initial="en">
    <Projects realm={realm} profileId={profileId} orgId="org1" chats={chats} activeChat={8}
      onVideo={openVideo} onChat={openChat} onClose={vi.fn()} />
  </I18nProvider>);
}

beforeEach(() => {
  localStorage.clear();
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: null }],
      active_profile: "nan", active_user: { email: "ana@example.com", realm: "ana" },
    }),
    conversation_list: () => chats,
    messages_list: () => messages,
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    skills_list: () => [],
    video_list: () => [{ id: "v1", title: "Ad" }],
  });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const nameProject = (name: string) => {
  fireEvent.change(screen.getByRole("textbox"), { target: { value: name } });
};
const create = (name: string) => {
  click("New project");
  nameProject(name);
  click("Create");
};

it("opens from the NaN sidebar in Spanish and returns to chat", async () => {
  render(<I18nProvider initial="es"><App /></I18nProvider>);
  fireEvent.click(await screen.findByRole("button", { name: "Proyectos" }));
  expect(await screen.findByRole("heading", { name: "Proyectos" })).toBeTruthy();
  expect(pageFor("projects", null)).toBe("/projects");
  click("Volver al chat");
  expect(screen.queryByRole("heading", { name: "Proyectos" })).toBeNull();
});

it("persists projects by profile and realm, rejects blank or duplicate names and edits linked projects in place", () => {
  const view = setup();
  create("Alpha");
  click("All projects");
  click("New project");
  nameProject(" ");
  expect((button("Create") as HTMLButtonElement).disabled).toBe(true);
  nameProject(" alpha ");
  expect((button("Create") as HTMLButtonElement).disabled).toBe(true);
  nameProject("Beta");
  click("Create");
  click("Link project");
  expect(screen.queryByRole("button", { name: "Beta" })).toBeNull();
  click("Alpha");
  click("Alpha");
  click("Rename");
  nameProject("Gamma");
  click("Save");
  view.unmount();
  expect(readProjects("nan", "ana:org1")).toEqual([]);
  expect(readProjects("helmcode", "bea:org1")).toEqual([]);
  setup();
  click("Beta");
  click("Gamma");
  click("Delete project");
  click("Cancel");
  click("Delete project");
  click("Delete");
  click("Beta");
  expect(screen.queryByRole("button", { name: "Gamma" })).toBeNull();
  expect(readProjects("helmcode", "ana:org1")).toMatchObject([{ title: "Beta", links: [] }]);
});

it("rejects canonically equivalent project names and keeps distinct accents", () => {
  setup();
  create("Café");
  click("All projects");
  click("New project");
  nameProject("Cafe\u0301");
  expect(button("Create").hasAttribute("disabled")).toBe(true);
  expect(screen.getByRole("alert").textContent).toContain("already have a project");
  nameProject("Cafe");
  expect(button("Create").hasAttribute("disabled")).toBe(false);
});

it("folds case when renaming a project and excludes its own title", () => {
  setup();
  create("Straße");
  click("All projects");
  create("Beta");
  click("Rename");
  nameProject(" STRASSE ");
  expect(button("Save").hasAttribute("disabled")).toBe(true);
  nameProject("BETA");
  expect(button("Save").hasAttribute("disabled")).toBe(false);
});

it("links and opens chats, videos and chat images without persisting paths or messages", async () => {
  const view = setup();
  create("Launch");
  click("Link chat");
  click("Marketing");
  click("Link video");
  fireEvent.click(await screen.findByRole("button", { name: "Ad" }));
  click("Link image");
  await screen.findByRole("button", { name: "Sunrise" });
  expect(button("Lake.png")).toBeTruthy();
  expect(button("bird.png")).toBeTruthy();
  click("Sunrise");
  view.unmount();
  expect(JSON.stringify(readProjects("helmcode", "ana:org1"))).not.toMatch(/private|Sunrise|Marketing/);
  setup();
  click("Launch");
  fireEvent.click(await screen.findByRole("button", { name: "Sunrise" }));
  expect(within(screen.getByRole("dialog")).getByRole("img").getAttribute("src")).toContain("sun.png");
  fireEvent.keyDown(document, { key: "Escape" });
  click("Marketing");
  expect(openChat).toHaveBeenCalledWith(8);
  click("Ad");
  expect(openVideo).toHaveBeenCalledWith("v1");
  click("Unlink Ad");
  expect(screen.queryByRole("button", { name: "Ad" })).toBeNull();
  click("Link chat");
  expect(screen.queryAllByRole("button", { name: "Marketing" })).toHaveLength(1);
});

it("keeps unavailable links removable if their chat or video has gone", async () => {
  const view = setup();
  create("Launch");
  click("Link video");
  fireEvent.click(await screen.findByRole("button", { name: "Ad" }));
  view.unmount();
  resetTauri({ video_list: () => [] });
  setup();
  click("Launch");
  fireEvent.click(await screen.findByRole("button", { name: "Unlink Unavailable video" }));
  expect(readProjects("helmcode", "ana:org1")?.[0].links).toEqual([]);
});

it("reports storage errors without pretending to save or overwriting unreadable projects", () => {
  const view = setup();
  vi.spyOn(localStorage, "setItem").mockImplementation(() => { throw Error("full"); });
  create("Launch");
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(button("Create")).toBeTruthy();
  view.unmount();
  vi.spyOn(localStorage, "getItem").mockReturnValue('[{"title":"broken"}]');
  setup();
  expect(screen.getByRole("alert")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "New project" })).toBeNull();
});

it("separates the same Helmcode account's projects by current organization even with sharing disabled", async () => {
  function signIn(orgId?: string) {
    resetTauri({
      profiles_load: () => ({
        profiles: [{ id: "helmcode", name: "Helmcode", has_key: true, key_mask: null }],
        active_profile: "helmcode", active_user: { email: "ana@example.com", realm: "ana" },
      }),
      artifacts_request: () => ({ status: 200, body: { orgId, artifacts: false } }),
      conversation_list: () => [],
      video_list: () => [],
    });
    return render(<I18nProvider initial="en"><App /></I18nProvider>);
  }
  const first = signIn("d904d133-a4c4-48ac-9af7-10e369fbc098");
  fireEvent.click(await screen.findByRole("button", { name: "Projects" }));
  await screen.findByRole("button", { name: "New project" });
  create("Private campaign");
  first.unmount();
  const second = signIn("ec72c2ff-b7bc-4fb9-abb7-83742e2712b2");
  fireEvent.click(await screen.findByRole("button", { name: "Projects" }));
  await screen.findByRole("button", { name: "New project" });
  expect(screen.queryByText("Private campaign")).toBeNull();
  second.unmount();
  signIn("00000000-0000-0000-0000-000000000000");
  fireEvent.click(await screen.findByRole("button", { name: "Projects" }));
  expect(screen.queryByRole("button", { name: "New project" })).toBeNull();
  expect(screen.queryByText("Private campaign")).toBeNull();
  resetTauri({ artifacts_request: () => ({ status: 200, body: { orgId: "d904d133-a4c4-48ac-9af7-10e369fbc098" } }) });
  click("Try again");
  expect(await screen.findByText("Private campaign")).toBeTruthy();
});

it("resolves linked web pages and documents from the original message even after reordering", async () => {
  const { webcrypto } = await import("node:crypto");
  vi.stubGlobal("crypto", webcrypto);
  const onFile = vi.fn();
  let messageId = 12;
  const files = ["/private/one/site.html", "/private/two/report.pdf"].map(path => ({ kind: "file", path }));
  resetTauri({
    video_list: () => [],
    messages_list: () => [
      { id: messageId, conversation_id: 8, artifacts: files },
      { id: messageId + 1, conversation_id: 8, artifacts: files },
      { id: 12, conversation_id: 9, artifacts: [{ kind: "file", path: "/other/other.pdf" }] },
    ],
  });
  const ui = () => render(<I18nProvider initial="en">
    <Projects realm="ana" profileId="nan" chats={chats} activeChat={8} onFile={onFile}
      onVideo={openVideo} onChat={openChat} onClose={vi.fn()} />
  </I18nProvider>);
  const first = ui();
  create("Files");
  click("Link file");
  await screen.findByRole("button", { name: "site.html" });
  expect(screen.queryByText("other.pdf")).toBeNull();
  expect(screen.queryByRole("img", { hidden: true })).toBeNull();
  click("site.html");
  expect(JSON.stringify(readProjects("nan", "ana"))).not.toMatch(/private|site/);
  first.unmount();
  messageId = 42; // Sync replaces text rows with newly allocated ids.
  files.reverse();
  const second = ui();
  click("Files");
  fireEvent.click(await screen.findByRole("button", { name: "site.html" }));
  expect(onFile).toHaveBeenCalledWith("/private/one/site.html", 8);
  second.unmount();
  files.pop();
  ui();
  click("Files");
  fireEvent.click(await screen.findByRole("button", { name: "Unlink Unavailable file" }));
  expect(readProjects("nan", "ana")?.[0].links).toEqual([]);
  vi.unstubAllGlobals();
});
