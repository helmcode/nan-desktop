import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { listChatCandidates } from "./api";
import { ChatInstall, type ChatInstallProps } from "./ChatInstall";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

const candidate = { message_id: 47, path: "/work/report/SKILL.md", resources: ["/work/report/scripts/run.py"] };
const input = { title: "Report", description: "Summarize notes", instructions: "Review all notes.", references: [] };
const draft = { ...input, draft_id: "draft", name: "report", files: [
  { path: "scripts/run.py", bytes: 42, binary: false },
], connected: true };
const saved = { ...draft, id: "project:one", created_at: 4, updated_at: 4, connected: false };
const handlers = {
  skills_chat_candidates: () => [candidate],
  skills_prepare_install: () => draft,
  skills_confirm_install: () => saved,
  skills_discard_install: () => undefined,
};
const base = {
  conversationId: 7, activeProjectId: "work", selectedGrantId: "grant-work", activeSkillTitle: "Current notes",
};
const props = () => ({ ...base, candidate, onInstalled: vi.fn() });

function card(data: ChatInstallProps, locale: "en" | "es" = "en") {
  return <I18nProvider initial={locale}>
    <ProjectProvider profileId="nan" realm="user">
      <ChatInstall {...data} />
    </ProjectProvider>
  </I18nProvider>;
}

function button(name: string) {
  return screen.getByRole("button", { name }) as HTMLButtonElement;
}

async function click(name: string) {
  await act(async () => { fireEvent.click(button(name)); });
}

beforeEach(() => {
  const projects = [
    { id: "work", title: "Work", links: [], folderGrantId: "grant-work" },
    { id: "home", title: "Home", links: [], folderGrantId: "grant-home" },
  ];
  writeProjects("nan", "user", projects);
  resetTauri(handlers);
});
afterEach(() => { cleanup(); localStorage.clear(); });

it("reviews a validated file only on request, then installs manually and selects it for this chat", async () => {
  expect(await listChatCandidates(7)).toEqual([candidate]);
  expect(invokedWith("skills_chat_candidates")).toEqual([{ request: { conversation_id: 7 } }]);
  const data = props();
  render(card(data));
  expect(invokedWith("skills_prepare_install")).toEqual([]);
  await click("Review and install");
  expect(invokedWith("skills_prepare_install")).toEqual([{ request: {
    source: "chat", conversation_id: 7, message_id: 47, path: candidate.path,
  } }]);
  expect(screen.getByText("scripts/run.py")).toBeTruthy();
  expect(screen.getByText("Review all notes.")).toBeTruthy();
  expect((screen.getByRole("checkbox", { name: "Allow automatic use" }) as HTMLInputElement).checked).toBe(false);
  expect(screen.getByText(/will replace "Current notes"/)).toBeTruthy();
  expect(invokedWith("skills_confirm_install")).toEqual([]);
  await click("Install and use here");
  expect(invokedWith("skills_confirm_install")).toEqual([{ request: {
    draft_id: "draft", conversation_id: 7, project: { project_id: "work", grant_id: "grant-work" },
    connected: false, rename: null, replace_id: null,
  } }]);
  expect(data.onInstalled).toHaveBeenCalledExactlyOnceWith(saved, "work", true);
  expect(screen.getByRole("status").textContent).toContain("Report");
  expect(invokedWith("chat_send")).toEqual([]);
  expect(invokedWith("skills_discard_install")).toEqual([]);
});

it("allows only installation in another project and keeps automatic use independent", async () => {
  const data = props();
  render(card(data));
  await click("Review and install");
  fireEvent.click(screen.getByLabelText("Home"));
  expect(button("Install and use here").disabled).toBe(true);
  expect(screen.queryByText(/will replace/)).toBeNull();
  fireEvent.click(screen.getByLabelText("Allow automatic use"));
  await click("Install");
  expect(invokedWith("skills_confirm_install")[0]?.request).toMatchObject({
    connected: true, project: { project_id: "home", grant_id: "grant-home" },
  });
  expect(data.onInstalled).toHaveBeenCalledExactlyOnceWith(saved, "home", false);
});

it("requires the project's selected working folder for use, but always allows global selection", async () => {
  const data = { ...props(), selectedGrantId: null };
  render(card(data));
  await click("Review and install");
  expect(button("Install and use here").disabled).toBe(true);
  fireEvent.click(screen.getByLabelText("Global"));
  expect(button("Install and use here").disabled).toBe(false);
  await click("Install and use here");
  expect(data.onInstalled).toHaveBeenCalledExactlyOnceWith(saved, null, true);
});

it("handles an editable proposed form, discards cancelled reviews and keeps the conversation ID", async () => {
  const data = { ...base, input, onInstalled: vi.fn(), onEdit: vi.fn(), onDismiss: vi.fn() };
  render(card(data));
  expect(screen.getByText("Report")).toBeTruthy();
  await click("Edit");
  expect(data.onEdit).toHaveBeenCalledTimes(1);
  await click("Review and install");
  expect(invokedWith("skills_prepare_install")[0]).toEqual({ request: { source: "form", input, conversation_id: 7 } });
  await click("Cancel");
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "draft" } }]);
  expect(data.onDismiss).not.toHaveBeenCalled();
  await click("Dismiss");
  expect(data.onDismiss).toHaveBeenCalledTimes(1);
  expect(data.onInstalled).not.toHaveBeenCalled();
  await click("Review and install");
  await click("Install");
  expect(invokedWith("skills_confirm_install")[0]?.request).toMatchObject({ conversation_id: 7, connected: false });
  expect(data.onInstalled).toHaveBeenCalledExactlyOnceWith(saved, "work", false);
});

it("invalidates the original review on a conversation change", async () => {
  const data = props();
  const view = render(card(data));
  await click("Review and install");
  view.rerender(card({ ...data, conversationId: 9 }));
  expect(button("Review and install")).toBeTruthy();
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "draft" } }]);
  expect(data.onInstalled).not.toHaveBeenCalled();
});

it("does not activate after the grant is deselected during confirmation", async () => {
  let finish!: (value: typeof saved) => void;
  const pending = new Promise<typeof saved>(resolve => { finish = resolve; });
  resetTauri({ ...handlers, skills_confirm_install: () => pending });
  const data = props();
  const view = render(card(data));
  await click("Review and install");
  await click("Install and use here");
  view.rerender(card({ ...data, selectedGrantId: null }));
  await act(async () => { finish(saved); await pending; });
  expect(data.onInstalled).toHaveBeenCalledExactlyOnceWith(saved, "work", false);
});

it("shows a localized preparation error without disclosing raw paths or installing", async () => {
  resetTauri({ ...handlers, skills_prepare_install: () => { throw Error("/secret/file"); } });
  render(card(props(), "es"));
  await click("Revisar e instalar");
  expect(screen.getByRole("alert").textContent).not.toContain("/secret/");
  expect(invokedWith("skills_confirm_install")).toEqual([]);
  expect(button("Revisar e instalar").disabled).toBe(false);
});

it("restores keyboard focus to the card after cancelling with Escape", async () => {
  render(card(props()));
  await click("Review and install");
  fireEvent.keyDown(window, { key: "Escape" });
  expect(document.activeElement).toBe(button("Review and install"));
  expect(invokedWith("skills_discard_install")).toEqual([{ request: { draft_id: "draft" } }]);
});

it("requires confirmation before replacing and using here, including when activation is valid", async () => {
  resetTauri({ ...handlers, skills_confirm_install: vi.fn().mockRejectedValueOnce("conflict:project:one").mockResolvedValue(saved) });
  const data = props();
  render(card(data));
  await click("Review and install");
  await click("Install and use here");
  expect(button("Replace and use here").disabled).toBe(true);
  expect(data.onInstalled).not.toHaveBeenCalled();
  fireEvent.click(screen.getByLabelText("Remove the previous version and all its files"));
  await click("Replace and use here");
  expect(invokedWith("skills_confirm_install")[1]?.request).toMatchObject({
    conversation_id: 7, connected: false, replace_id: "project:one",
  });
  expect(data.onInstalled).toHaveBeenCalledExactlyOnceWith(saved, "work", true);
});

it("keeps a second suggestion in the same chat independent of earlier success", async () => {
  const data = { ...base, input, onInstalled: vi.fn() };
  const view = render(card(data));
  await click("Review and install");
  await click("Install");
  expect(screen.getByRole("status")).toBeTruthy();
  view.rerender(card({ ...data, input: { ...input, title: "Second" } }));
  expect(screen.getByText("Second")).toBeTruthy();
  expect(screen.queryByRole("status")).toBeNull();
  expect(button("Review and install")).toBeTruthy();
});
