// @vitest-environment jsdom
// Skills in the chat (T14/S1) over the mocked Tauri IPC: the "/" picker, the
// "Using: ..." pill (on/off changes the NEXT chat_send) and "Save as plugin".
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { openAddMenu, openSkillPicker } from "./test/composerAddMenu";
import App from "./App";
import { I18nProvider, type Locale } from "./i18n";
import { fakeCore } from "./plugins/fakeCore";
import { plugin, skill } from "./plugins/testData";
import type { PluginView, SkillView } from "./plugins/types";
import type { ChatMessageRow } from "./types";

const ID_A = "0123456789abcdef0123456789abcdef";
const ID_B = "fedcba9876543210fedcba9876543210";

function row(id: number, role: string, content: string): ChatMessageRow {
  return {
    id,
    conversation_id: 7,
    role,
    content,
    model: null,
    created_at: "",
    partial: false,
    media_path: null,
    sources: [],
  };
}

function mine(id: string, title: string, description: string): SkillView {
  return skill({ id, name: title.toLowerCase(), title, description });
}

/// The chat's handlers next to a core whose plugins have the given skills.
function handlers(skills: SkillView[], messages: ChatMessageRow[] = [row(1, "user", "Summarize my notes weekly")]) {
  return {
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "nan",
    }),
    conversation_list: () => [{ id: 7, title: "Notes", updated_at: "", last_message: null }],
    messages_list: () => messages,
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    chat_send: () => undefined,
    plugins: skills.length > 0 ? [plugin({ name: "Mine", connectors: [], skills })] : [],
  };
}

function start({ plugins, ...app }: Record<string, unknown> & { plugins: PluginView[] }): FakeCore {
  return fakeCore({ plugins }, app as Parameters<typeof fakeCore>[1]);
}

function renderApp(locale: Locale = "en") {
  return render(
    <I18nProvider initial={locale}>
      <App />
    </I18nProvider>,
  );
}

async function composer(): Promise<HTMLElement> {
  return screen.findByRole("textbox", { name: "Message" });
}

async function sendMessage(text: string): Promise<void> {
  const box = await composer();
  fireEvent.change(box, { target: { value: text } });
  await act(async () => {
    fireEvent.keyDown(box, { key: "Enter" });
  });
}

beforeEach(() => window.localStorage.clear());
afterEach(cleanup);

describe("The update button (round 14/S1)", () => {
  const newerVersion = () => ({ version: "0.2.3", current_version: "0.2.2" });

  it("lives in the account section while a newer version exists, even after the banner is dismissed", async () => {
    start({ ...handlers([]), update_check: newerVersion, update_install: () => undefined });
    renderApp();
    // The banner offers the update first; dismissing it must not hide it.
    fireEvent.click(await screen.findByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Account menu/ }));
    const update = await screen.findByRole("menuitem", { name: "Update" });
    await act(async () => {
      fireEvent.click(update);
    });
    expect(invokedWith("update_install")).toHaveLength(1);
  });

  it("is hidden on the latest version", async () => {
    start({ ...handlers([]), update_check: () => null });
    renderApp();
    await waitFor(() => expect(invokedWith("update_check").length).toBeGreaterThan(0));
    fireEvent.click(screen.getByRole("button", { name: /Account menu/ }));
    expect(screen.getByRole("menu")).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Update" })).toBeNull();
  });

  it("is hidden while the updater cannot check", async () => {
    start({
      ...handlers([]),
      update_check: () => {
        throw new Error("no release feed");
      },
    });
    renderApp();
    await waitFor(() => expect(invokedWith("update_check").length).toBeGreaterThan(0));
    fireEvent.click(screen.getByRole("button", { name: /Account menu/ }));
    expect(screen.getByRole("menu")).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Update" })).toBeNull();
  });
});

describe("Skills in the composer", () => {
  it("typing / lists the skills; picking one shows the pill and sends its id", async () => {
    start(handlers([mine(ID_A, "Tone", "Formal tone"), mine(ID_B, "Report", "Weekly report")]));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    openSkillPicker();
    const list = await screen.findByRole("listbox", { name: "Your skills" });
    expect(within(list).getAllByRole("option").map((o) => o.textContent)).toEqual([
      "ToneFormal tone",
      "ReportWeekly report",
    ]);
    fireEvent.click(within(list).getByText("Report"));
    expect(await screen.findByText("Using: Report")).toBeTruthy();
    expect(screen.queryByRole("listbox")).toBeNull();

    await sendMessage("go");
    await waitFor(() =>
      expect(invokedWith("chat_send")).toEqual([
        { conversationId: 7, model: "deepseek-v4-flash", content: "go", grantIds: [], skillId: ID_B },
      ]),
    );
  });

  it("turning the pill off removes the skill from the NEXT message", async () => {
    start(handlers([mine(ID_A, "Tone", "Formal tone")]));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    openSkillPicker();
    fireEvent.click(within(await screen.findByRole("listbox")).getByText("Tone"));
    await sendMessage("first");
    await waitFor(() => expect(invokedWith("chat_send")[0]?.skillId).toBe(ID_A));
    // The mock never streams a reply; finish the turn so the composer is
    // enabled again for the second message.
    await act(async () => emit("chat://done", { conversation_id: 7 }));

    fireEvent.click(screen.getByRole("button", { name: "Turn off Tone in this chat" }));
    expect(screen.queryByText("Using: Tone")).toBeNull();
    await sendMessage("second");
    await waitFor(() => expect(invokedWith("chat_send")).toHaveLength(2));
    expect(invokedWith("chat_send")[1]).toEqual({
      conversationId: 7,
      model: "deepseek-v4-flash",
      content: "second",
      grantIds: [],
    });
    expect(invokedWith("chat_send")[1]).not.toHaveProperty("skillId");
  });

  it("typing / opens the picker, filters it and Enter picks without sending", async () => {
    start(handlers([mine(ID_A, "Tone", "Formal tone"), mine(ID_B, "Revisión", "Code review")]));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    const box = await composer();
    fireEvent.change(box, { target: { value: "/" } });
    const list = await screen.findByRole("listbox", { name: "Your skills" });
    expect(within(list).getAllByRole("option")).toHaveLength(2);
    fireEvent.change(box, { target: { value: "/revision" } });
    await waitFor(() => expect(within(screen.getByRole("listbox")).getAllByRole("option")).toHaveLength(1));
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
    });
    expect(await screen.findByText("Using: Revisión")).toBeTruthy();
    expect((box as HTMLTextAreaElement).value).toBe("");
    expect(invokedWith("chat_send")).toEqual([]);
  });

  it("arrow keys move the highlight and Escape closes the / picker", async () => {
    start(handlers([mine(ID_A, "Tone", "Formal tone"), mine(ID_B, "Report", "Weekly report")]));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    const box = await composer();
    fireEvent.change(box, { target: { value: "/" } });
    const options = within(await screen.findByRole("listbox")).getAllByRole("option");
    expect(options[0].getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    await waitFor(() =>
      expect(within(screen.getByRole("listbox")).getAllByRole("option")[1].getAttribute("aria-selected")).toBe("true"),
    );
    fireEvent.keyDown(box, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
    expect(screen.queryByText(/Using:/)).toBeNull();
  });

  it("a skill deleted elsewhere is turned off and nothing is sent twice", async () => {
    const table = handlers([mine(ID_A, "Tone", "Formal tone")]);
    start({
      ...table,
      chat_send: () => {
        throw "skill:NotFound";
      },
    });
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    openSkillPicker();
    fireEvent.click(within(await screen.findByRole("listbox")).getByText("Tone"));
    await sendMessage("hello");
    expect(
      await screen.findByText("The skill in use no longer exists, so it was turned off. Send the message again."),
    ).toBeTruthy();
    expect(screen.queryByText("Using: Tone")).toBeNull();
    expect(((await composer()) as HTMLTextAreaElement).value).toBe("hello");
  });
});

describe("Save as plugin", () => {
  const chatRows = () => [row(1, "assistant", "Hi"), row(2, "user", "Summarize my notes weekly"), row(3, "user", "later")];
  const distilled = {
    title: "Weekly notes summary",
    description: "Summarizes the week's notes in bullets. Use when: weekly summary, resume my notes.",
    instructions: "Summarize the notes so they can be skimmed.\n\n1. Read every note of the week.\n2. Group by project.\n3. Write bullets.",
  };

  async function clickSave(): Promise<void> {
    await screen.findByText("Summarize my notes weekly");
    openAddMenu("Add files and more");
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Save as plugin" }));
    });
  }

  it("round 15 (F4): keeps distilled drafts in chat and opens the editor only on request", async () => {
    const core = start(handlers([], chatRows()));
    renderApp();
    const box = await composer();
    fireEvent.change(box, { target: { value: "half-typed idea" } });
    await clickSave();
    // The request goes to the model as a normal turn; the composer keeps its text.
    expect(invokedWith("chat_send")).toHaveLength(1);
    expect(invokedWith("chat_send")[0]).toMatchObject({ conversationId: 7, content: "Save this conversation as a reusable skill." });
    expect((box as HTMLTextAreaElement).value).toBe("half-typed idea");
    // While the turn runs nothing opens and the button cannot be pressed again.
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();
    const menu = openAddMenu();
    expect((within(menu).getByRole("menuitem", { name: "Save as plugin" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(window, { key: "Escape" });

    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("The AI summarized this conversation as a skill. Review and adjust the text before saving."),
    ).toBeTruthy();
    // Nothing is created until the user asks for it.
    expect(invokedWith("plugins_draft_open")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: `Install the skill ${distilled.title}` }));

    expect(await screen.findByRole("heading", { name: "Create plugin" })).toBeTruthy();
    expect(await screen.findByText(distilled.title)).toBeTruthy();
    expect(core.draft?.skills).toMatchObject([distilled]);
    expect(invokedWith("plugins_commit")).toEqual([]);
    // Going back keeps the offer, and creating the plugin takes it away.
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    fireEvent.click(screen.getByRole("button", { name: "Leave" }));
    fireEvent.click(await screen.findByRole("button", { name: "Back" }));
    fireEvent.click(await screen.findByRole("button", { name: `Install the skill ${distilled.title}` }));
    await screen.findByText(distilled.title);
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Weekly" } });
    fireEvent.click(screen.getByRole("button", { name: "Create plugin" }));
    await screen.findByRole("switch", { name: "Use Weekly" });
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    await composer();
    expect(screen.queryByText(distilled.title)).toBeNull();
  });

  it("R19-A: a malformed distilled draft cannot crash the window; the template opens instead", async () => {
    start(handlers([], chatRows()));
    renderApp();
    await clickSave();
    await act(async () =>
      emit("chat://skill_draft", { conversation_id: 7, draft: { title: null, description: 3, instructions: {} } }),
    );
    await act(async () => emit("chat://skill_draft", { conversation_id: 7 }));
    await act(async () => emit("chat://skill_draft", null));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByRole("heading", { name: "Add skill to the plugin" })).toBeTruthy();
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    expect(screen.queryByText("Something went wrong")).toBeNull();
  });

  it("round 15 (F4): without a tool call the deterministic template is the fallback", async () => {
    const core = start(handlers([], chatRows()));
    renderApp();
    await clickSave();
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByRole("heading", { name: "Add skill to the plugin" })).toBeTruthy();
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    expect(screen.queryByText("We copied the start of this chat. Review the text before saving.")).toBeNull();
    const instructions = screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement;
    expect(instructions.value).toBe("Summarize my notes weekly");
    expect(invokedWith("plugins_skill_save")).toEqual([]);

    const dialog = within(screen.getByRole("dialog"));
    fireEvent.change(dialog.getByRole("textbox", { name: "Name" }), { target: { value: "Weekly" } });
    fireEvent.change(dialog.getByRole("textbox", { name: /^When to use it/ }), { target: { value: "Weekly notes" } });
    fireEvent.change(instructions, { target: { value: "Summarize my notes weekly, in bullets." } });
    await act(async () => {
      fireEvent.click(dialog.getByRole("button", { name: "Add skill" }));
    });
    await waitFor(() =>
      expect(core.draft?.skills).toMatchObject([
        { title: "Weekly", description: "Weekly notes", instructions: "Summarize my notes weekly, in bullets." },
      ]),
    );
  });

  it("keeps the template until its conversation is on screen", async () => {
    start(handlers([], chatRows()));
    renderApp();
    await clickSave();
    fireEvent.click(screen.getByRole("button", { name: "Plugins" }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Back" }));
    expect(await screen.findByRole("heading", { name: "Add skill to the plugin" })).toBeTruthy();
  });

  it("round 15 (F4): a failed turn and an unsendable request both fall back to the template", async () => {
    start(handlers([], chatRows()));
    renderApp();
    await clickSave();
    await act(async () => emit("chat://error", { conversation_id: 7, kind: "network" }));
    expect(await screen.findByRole("heading", { name: "Add skill to the plugin" })).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe(
      "Summarize my notes weekly",
    );
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    cleanup();

    start({
      ...handlers([], chatRows()),
      chat_send: () => {
        throw "offline";
      },
    });
    renderApp();
    await clickSave();
    expect(await screen.findByRole("heading", { name: "Add skill to the plugin" })).toBeTruthy();
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    expect(screen.queryByText("We copied the start of this chat. Review the text before saving.")).toBeNull();
  });

  it("round 15 (F4): a suggested draft stays in chat until the user decides to install it", async () => {
    start(handlers([], chatRows()));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    await sendMessage("thanks");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();

    await sendMessage("guarda esto como skill");
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByText(distilled.title)).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();
    expect(screen.getByText("The assistant suggests saving this skill. Review it before saving.")).toBeTruthy();
    expect(
      screen.queryByText("The AI summarized this conversation as a skill. Review and adjust the text before saving."),
    ).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(distilled.title)).toBeNull();
    expect(invokedWith("plugins_draft_open")).toEqual([]);
    expect(invokedWith("chat_send")).toHaveLength(2);
  });

  it("offers the reviewed manifest when resources were written before the file chip limit", async () => {
    const paths = ["assets/a.svg","assets/b.svg","assets/c.svg","SKILL.md"].map(name => "/work/demo/" + name);
    start({ ...handlers([], [row(1,"user","Create a skill"), {
      ...row(2,"assistant","Ready"), artifacts: paths.map(path => ({ path, kind: "file" as const })),
    }]), skills_chat_candidates: () => [{ message_id:2, path:paths[3], resources:paths }] });
    renderApp();
    const button = await screen.findByRole("button", { name: "Install the skill demo/SKILL.md" });
    expect(screen.queryByText("a.svg")).toBeNull();
    fireEvent.click(button);
    await waitFor(() => expect(invokedWith("plugins_skill_save")[0]).toMatchObject({
      request: { owner: { scope: "draft" }, skill: { kind: "chat", conversation_id: 7, message_id: 2, path: paths[3] } },
    }));
    expect(await screen.findByText("Pieces")).toBeTruthy();
  });

  it("says that the skill of the chat is no longer the one it offered", async () => {
    const path = "/work/demo/SKILL.md";
    start({ ...handlers([], [row(1, "user", "Create a skill"), {
      ...row(2, "assistant", "Ready"), artifacts: [{ path, kind: "file" as const }],
    }]), skills_chat_candidates: () => [{ message_id: 2, path, resources: [path] }],
      plugins_skill_save: () => { throw { code: "not_found" }; } });
    renderApp();
    fireEvent.click(await screen.findByRole("button", { name: "Install the skill demo/SKILL.md" }));
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The skill of the chat has changed or is no longer there. You can add it from its files.",
    );
    expect(screen.getByRole("textbox", { name: "Name" })).toBeTruthy();
  });

  it("round 15 (D1): Stop cancels Save as plugin: no form, no jump to Plugins", async () => {
    start(handlers([], chatRows()));
    renderApp();
    await clickSave();
    expect(invokedWith("chat_send")).toHaveLength(1);
    // Even a draft that already arrived is dropped when the user stops.
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://stopped", { conversation_id: 7 }));
    // Let the finish path reload the rows and settle.
    await waitFor(() => expect(invokedWith("messages_list").length).toBeGreaterThan(1));
    await act(async () => {});
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();
    expect(screen.queryByText("Pieces")).toBeNull();
    expect(screen.getByRole("navigation", { name: "History" })).toBeTruthy();
    // The next plain turn does not resurrect the cancelled ask either.
    await sendMessage("thanks");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    await act(async () => {});
    expect(screen.queryByRole("heading", { name: "Add skill to the plugin" })).toBeNull();
  });

  it("round 15 (D3/D4): speaks Spanish: the fallback and the proposal hints", async () => {
    start(handlers([], chatRows()));
    renderApp("es");
    await screen.findByText("Summarize my notes weekly");
    openAddMenu("Añadir archivos y más");
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Guardar como plugin" }));
    });
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("No hemos podido resumir el chat; hemos copiado su inicio. Revísalo antes de guardar."),
    ).toBeTruthy();
    cleanup();

    start(handlers([], chatRows()));
    renderApp("es");
    await screen.findByText("Summarize my notes weekly");
    // The model calls the tool on its own (no Save as plugin press).
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("El asistente propone guardar esta skill. Revísala antes de guardar."),
    ).toBeTruthy();
  });

  it("round 15 (F4): speaks Spanish: the request and the review hint", async () => {
    start(handlers([], chatRows()));
    renderApp("es");
    await screen.findByText("Summarize my notes weekly");
    openAddMenu("Añadir archivos y más");
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Guardar como plugin" }));
    });
    expect(invokedWith("chat_send")[0]).toMatchObject({ content: "Guarda esta conversación como una skill reutilizable." });
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("La IA ha resumido esta conversación como skill. Revisa y ajusta el texto antes de guardar."),
    ).toBeTruthy();
  });

  it("is not offered on an empty chat", async () => {
    start({ ...handlers([], []), conversation_list: () => [] });
    renderApp();
    await composer();
    expect(screen.queryByRole("button", { name: "Save as plugin" })).toBeNull();
    expect(within(openAddMenu()).queryByRole("menuitem", { name: "Save as plugin" })).toBeNull();
  });
});
