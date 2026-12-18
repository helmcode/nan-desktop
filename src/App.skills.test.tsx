// @vitest-environment jsdom
// Local skills (T14/S1) over the mocked Tauri IPC: the Skills view (empty
// state, create, edit, delete), the composer's "Skills" option in the + menu and "/"
// picker, the "Using: ..." pill (on/off changes the NEXT chat_send), "Save as
// skill" preloading the chat's first message, and the size cap.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { emit, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { openAddMenu, openSkillPicker } from "./test/composerAddMenu";
import App from "./App";
import { I18nProvider, type Locale } from "./i18n";
import type { Skill, SkillInput } from "./skills/skills";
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

function skill(id: string, title: string, description: string, instructions = `${title} steps`): Skill {
  return { id, name: "x", title, description, instructions, references: [], created_at: 1, updated_at: 1 };
}

/// Chat handlers plus an in-memory skills store behind the four commands.
function handlers(initial: Skill[], messages: ChatMessageRow[] = [row(1, "user", "Summarize my notes weekly")]) {
  let store = [...initial];
  let next = 0;
  let input: SkillInput;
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
    skills_list: () => store,
    skills_prepare_install: (args: Record<string, unknown> | undefined) => {
      input = (args?.request as { input: SkillInput }).input;
      return { ...input, draft_id: "draft", name: "weekly", connected: true, files: [] };
    },
    skills_confirm_install: () => {
      next += 1;
      const created = skill(`${"c".repeat(31)}${next}`, input.title.trim(), input.description.trim(), input.instructions);
      store = [created, ...store];
      return created;
    },
    skills_update: (args: Record<string, unknown> | undefined) => {
      const input = args?.input as SkillInput;
      const updated = skill(String(args?.id), input.title.trim(), input.description.trim(), input.instructions);
      store = store.map((s) => (s.id === updated.id ? updated : s));
      return updated;
    },
    skills_delete: (args: Record<string, unknown> | undefined) => {
      store = store.filter((s) => s.id !== args?.id);
      return undefined;
    },
  };
}

function renderApp(locale: Locale = "en") {
  return render(
    <I18nProvider initial={locale}>
      <App />
    </I18nProvider>,
  );
}

/// Round 14 (S2): the Skills view is a Settings section now, so the way in
/// is the account menu and then the section list (no left-rail entry).
async function openSkills(settings = "Settings", skills = "Skills"): Promise<void> {
  fireEvent.click(await screen.findByRole("button", { name: /Account menu|Menú de la cuenta/ }));
  fireEvent.click(await screen.findByRole("menuitem", { name: settings }));
  fireEvent.click(await screen.findByRole("button", { name: skills }));
  await screen.findByRole("heading", { name: skills, level: 1 });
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
    resetTauri({ ...handlers([]), update_check: newerVersion, update_install: () => undefined });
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
    resetTauri({ ...handlers([]), update_check: () => null });
    renderApp();
    await waitFor(() => expect(invokedWith("update_check").length).toBeGreaterThan(0));
    fireEvent.click(screen.getByRole("button", { name: /Account menu/ }));
    expect(screen.getByRole("menu")).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Update" })).toBeNull();
  });

  it("is hidden while the updater cannot check", async () => {
    resetTauri({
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

describe("Skills view", () => {
  it("opens from the Settings section list, inside Settings, with a way to create one", async () => {
    resetTauri(handlers([]));
    renderApp();
    await openSkills();
    // Inside Settings: the section list replaced the conversation sidebar.
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("button", { name: "Skills" }).getAttribute("aria-current")).toBe("page");
    expect(screen.queryByRole("navigation", { name: "History" })).toBeNull();
    expect(screen.getByText("You have no skills yet")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Create a skill" })).toBeTruthy();
  });

  it("creates a skill from the three fields; the user never sees frontmatter", async () => {
    resetTauri(handlers([]));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "Create a skill" }));
    expect(screen.queryByText(/name:|description:|---/)).toBeNull();
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Weekly report" } });
    fireEvent.change(screen.getByRole("textbox", { name: "What it is for" }), {
      target: { value: "Writes the weekly report" },
    });
    fireEvent.change(screen.getByRole("textbox", { name: "Instructions" }), { target: { value: "Use bullets." } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Review installation" }));
    });
    expect(invokedWith("skills_confirm_install")).toEqual([]);
    expect(invokedWith("skills_prepare_install")[0]?.request).toEqual({
      source: "form",
      input: {
        title: "Weekly report",
        description: "Writes the weekly report",
        instructions: "Use bullets.",
        references: [],
      },
    });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Install" })); });
    expect(invokedWith("skills_confirm_install")).toEqual([{ request: {
      draft_id: "draft", project: null, rename: null, replace_id: null, connected: true,
    } }]);
    expect(await screen.findByText("Weekly report")).toBeTruthy();
    expect(screen.getByText("Writes the weekly report")).toBeTruthy();
  });

  it("warns about a duplicate global name without assuming a destination", async () => {
    resetTauri(handlers([skill("a".repeat(32), "Weekly report", "Writes it")]));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "New skill" }));
    const name = screen.getByRole("textbox", { name: "Name" });
    fireEvent.change(name, { target: { value: "weekly  report" } });
    const hint = screen.getByText(/already have a skill with this name/);
    // D8: described to the input, not a live region announced per keystroke.
    expect(hint.getAttribute("role")).toBeNull();
    expect(hint.closest("[role=status],[aria-live]")).toBeNull();
    expect(hint.textContent).toBe('You already have a skill with this name. Review the destination before installing.');
    expect(name.getAttribute("aria-describedby")).toBe(hint.id);
    fireEvent.change(name, { target: { value: "Monthly report" } });
    expect(screen.queryByText(/already have a skill with this name/)).toBeNull();
    expect(name.getAttribute("aria-describedby")).toBeNull();
  });

  it("round 15 (F2): editing a skill never shows the duplicate-name hint", async () => {
    resetTauri(
      handlers([skill("a".repeat(32), "Weekly report", "Writes it"), skill("b".repeat(32), "Weekly report 2", "Other")]),
    );
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Edit skill "Weekly report 2"' }));
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Weekly report" } });
    expect(screen.queryByText(/already have a skill with this name/)).toBeNull();
  });

  it("round 15 (F2): speaks Spanish: the duplicate-name hint", async () => {
    resetTauri(handlers([skill("a".repeat(32), "Informe", "Hace informes")]));
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    fireEvent.click(await screen.findByRole("button", { name: "Nueva skill" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Nombre" }), { target: { value: "Informe" } });
    expect(screen.getByText("Ya tienes una skill con este nombre. Revisa el destino antes de instalarla.")).toBeTruthy();
  });

  it("asks for the missing fields before saving", async () => {
    resetTauri(handlers([]));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "Create a skill" }));
    fireEvent.click(screen.getByRole("button", { name: "Review installation" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Give the skill a name.");
    expect(invokedWith("skills_prepare_install")).toEqual([]);
  });

  it("rejects 100 KiB of instructions without calling the core", async () => {
    resetTauri(handlers([]));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "Create a skill" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Big" } });
    fireEvent.change(screen.getByRole("textbox", { name: "What it is for" }), { target: { value: "Too big" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Instructions" }), {
      target: { value: "a".repeat(100 * 1024) },
    });
    fireEvent.click(screen.getByRole("button", { name: "Review installation" }));
    expect((await screen.findByRole("alert")).textContent).toBe("The instructions are too long (64 KB at most).");
    expect(invokedWith("skills_prepare_install")).toEqual([]);
  });

  it("shows the core's refusal when it rejects the bundle", async () => {
    const table = handlers([]);
    resetTauri({
      ...table,
      skills_prepare_install: () => {
        throw { code: "bundle_too_large" };
      },
    });
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: "Create a skill" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "X" } });
    fireEvent.change(screen.getByRole("textbox", { name: "What it is for" }), { target: { value: "Y" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Instructions" }), { target: { value: "Z" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Review installation" }));
    });
    expect((await screen.findByRole("alert")).textContent).toBe(
      "The skill is too large with its files (256 KB at most).",
    );
  });

  it("edits (regenerates) and deletes with a second click", async () => {
    resetTauri(handlers([skill(ID_A, "Tone", "Formal tone")]));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Edit skill "Tone"' }));
    expect(await screen.findByRole("heading", { name: "Edit skill" })).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe("Tone steps");
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Tone v2" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save skill" }));
    });
    expect(invokedWith("skills_update")).toEqual([
      { id: ID_A, input: { title: "Tone v2", description: "Formal tone", instructions: "Tone steps", references: [] } },
    ]);
    expect(await screen.findByText("Tone v2")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: 'Delete skill "Tone v2"' }));
    expect(invokedWith("skills_delete")).toEqual([]);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: 'Click again to delete "Tone v2" forever' }));
    });
    expect(invokedWith("skills_delete")).toEqual([{ id: ID_A }]);
    expect(await screen.findByText("You have no skills yet")).toBeTruthy();
  });

  it("is translated to Spanish", async () => {
    resetTauri(handlers([]));
    renderApp("es");
    await openSkills("Ajustes", "Skills");
    expect(await screen.findByText("Todavía no tienes skills")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Crear una skill" }));
    expect(screen.getByRole("textbox", { name: "Para qué sirve" })).toBeTruthy();
  });
});

describe("Using a skill in the chat", () => {
  it("View skills in the + menu switches a skill off and on, and Manage skills opens Skills", async () => {
    resetTauri({ ...handlers([skill(ID_A, "Tone", "Formal tone")]), skills_set_connected: () => null });
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    const entry = within(openAddMenu()).getByRole("menuitem", { name: "View skills" });
    fireEvent.mouseEnter(entry.parentElement as HTMLElement);
    const tone = screen.getByRole("menuitemcheckbox", { name: /Tone/ });
    expect(tone.getAttribute("aria-checked")).toBe("true");
    await act(async () => {
      fireEvent.click(tone);
    });
    expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: ID_A, connected: false } }]);
    expect(screen.getByRole("menuitemcheckbox", { name: /Tone/ }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(screen.getByRole("menuitem", { name: "Manage skills" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(await screen.findByRole("heading", { name: "Skills" })).toBeTruthy();
  });

  it("typing / lists the skills; picking one shows the pill and sends its id", async () => {
    resetTauri(handlers([skill(ID_A, "Tone", "Formal tone"), skill(ID_B, "Report", "Weekly report")]));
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
    resetTauri(handlers([skill(ID_A, "Tone", "Formal tone")]));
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
    resetTauri(handlers([skill(ID_A, "Tone", "Formal tone"), skill(ID_B, "Revisión", "Code review")]));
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
    resetTauri(handlers([skill(ID_A, "Tone", "Formal tone"), skill(ID_B, "Report", "Weekly report")]));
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

  it("a / with no skills offers to create one", async () => {
    resetTauri(handlers([]));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    fireEvent.change(await composer(), { target: { value: "/" } });
    expect(await screen.findByText("You have no skills yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Create a skill" }));
    expect(await screen.findByRole("heading", { name: "New skill" })).toBeTruthy();
  });

  it("Use in chat from the list turns it on and returns to the chat", async () => {
    resetTauri(handlers([skill(ID_A, "Tone", "Formal tone")]));
    renderApp();
    await openSkills();
    fireEvent.click(await screen.findByRole("button", { name: 'Use "Tone" in the chat' }));
    expect(await screen.findByText("Using: Tone")).toBeTruthy();
    // Using it leaves Settings: the chat is back, section list and all gone.
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "History" })).toBeTruthy();
    expect(await composer()).toBeTruthy();
  });

  it("a skill deleted elsewhere is turned off and nothing is sent twice", async () => {
    const table = handlers([skill(ID_A, "Tone", "Formal tone")]);
    resetTauri({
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

describe("Save as skill", () => {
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
      fireEvent.click(screen.getByRole("menuitem", { name: "Save as skill" }));
    });
  }

  it("round 15 (F4): keeps distilled drafts in chat and opens the editor only on request", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp();
    const box = await composer();
    fireEvent.change(box, { target: { value: "half-typed idea" } });
    await clickSave();
    // The request goes to the model as a normal turn; the composer keeps its text.
    expect(invokedWith("chat_send")).toHaveLength(1);
    expect(invokedWith("chat_send")[0]).toMatchObject({ conversationId: 7, content: "Save this conversation as a reusable skill." });
    expect((box as HTMLTextAreaElement).value).toBe("half-typed idea");
    // While the turn runs nothing opens and the button cannot be pressed again.
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
    const menu = openAddMenu();
    expect((within(menu).getByRole("menuitem", { name: "Save as skill" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(window, { key: "Escape" });

    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    await screen.findByRole("button", { name: "Review and install" });
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));

    expect(await screen.findByRole("heading", { name: "New skill" })).toBeTruthy();
    expect(
      screen.getByText("The AI summarized this conversation as a skill. Review and adjust the text before saving."),
    ).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Name" }) as HTMLInputElement).value).toBe(distilled.title);
    expect((screen.getByRole("textbox", { name: "What it is for" }) as HTMLInputElement).value).toBe(distilled.description);
    expect((screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe(distilled.instructions);
    // Nothing is saved until the user does.
    expect(invokedWith("skills_prepare_install")).toEqual([]);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Review installation" }));
    });
    expect(invokedWith("skills_prepare_install")[0]?.request).toEqual({ source: "form", input: { ...distilled, references: [] } });
  });

  it("R19-A: a malformed distilled draft cannot crash the window; the template opens instead", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp();
    await clickSave();
    await act(async () =>
      emit("chat://skill_draft", { conversation_id: 7, draft: { title: null, description: 3, instructions: {} } }),
    );
    await act(async () => emit("chat://skill_draft", { conversation_id: 7 }));
    await act(async () => emit("chat://skill_draft", null));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByRole("heading", { name: "New skill" })).toBeTruthy();
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    expect(screen.queryByText("Something went wrong")).toBeNull();
  });

  it("round 15 (F4): without a tool call the deterministic template is the fallback", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp();
    await clickSave();
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByRole("heading", { name: "New skill" })).toBeTruthy();
    // The form lives in the Skills section of the Settings surface (round 14).
    const nav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByRole("button", { name: "Skills" }).getAttribute("aria-current")).toBe("page");
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    expect(screen.queryByText("We copied the start of this chat. Review the text before saving.")).toBeNull();
    const instructions = screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement;
    expect(instructions.value).toBe("Summarize my notes weekly");
    expect(invokedWith("skills_prepare_install")).toEqual([]);

    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Weekly" } });
    fireEvent.change(screen.getByRole("textbox", { name: "What it is for" }), { target: { value: "Weekly notes" } });
    fireEvent.change(instructions, { target: { value: "Summarize my notes weekly, in bullets." } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Review installation" }));
    });
    expect(invokedWith("skills_prepare_install")[0]?.request).toEqual({
      source: "form",
      input: {
        title: "Weekly",
        description: "Weekly notes",
        instructions: "Summarize my notes weekly, in bullets.",
        references: [],
      },
    });
  });

  it("round 15 (F4): a failed turn and an unsendable request both fall back to the template", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp();
    await clickSave();
    await act(async () => emit("chat://error", { conversation_id: 7, kind: "network" }));
    expect(await screen.findByRole("heading", { name: "New skill" })).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe(
      "Summarize my notes weekly",
    );
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    cleanup();

    resetTauri({
      ...handlers([], chatRows()),
      chat_send: () => {
        throw "offline";
      },
    });
    renderApp();
    await clickSave();
    expect(await screen.findByRole("heading", { name: "New skill" })).toBeTruthy();
    expect(
      screen.getByText("We could not summarize this chat, so we copied its start. Review it before saving."),
    ).toBeTruthy();
    expect(screen.queryByText("We copied the start of this chat. Review the text before saving.")).toBeNull();
  });

  it("round 15 (F4): a suggested draft stays in chat until the user decides to install it", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp();
    await screen.findByText("Summarize my notes weekly");
    await sendMessage("thanks");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();

    await sendMessage("guarda esto como skill");
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(await screen.findByText(distilled.title)).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
    expect(screen.getByText("The assistant suggests saving this skill. Review it before saving.")).toBeTruthy();
    expect(
      screen.queryByText("The AI summarized this conversation as a skill. Review and adjust the text before saving."),
    ).toBeNull();
    expect(invokedWith("skills_prepare_install")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Review and install" }));
    fireEvent.click(await screen.findByRole("button", { name: "Install and use here" }));
    await waitFor(() => expect(invokedWith("skills_confirm_install")).toHaveLength(1));
    expect(invokedWith("skills_confirm_install")[0]).toMatchObject({request:{conversation_id:7,connected:false}});
    expect(invokedWith("chat_send")).toHaveLength(2);
  });

  it("offers the reviewed manifest when resources were written before the file chip limit", async () => {
    const paths = ["assets/a.svg","assets/b.svg","assets/c.svg","SKILL.md"].map(name => "/work/demo/" + name);
    resetTauri({ ...handlers([], [row(1,"user","Create a skill"), {
      ...row(2,"assistant","Ready"), artifacts: paths.map(path => ({ path, kind: "file" as const })),
    }]), skills_chat_candidates: () => [{ message_id:2, path:paths[3], resources:paths }] });
    renderApp();
    const button = await screen.findByRole("button", { name: "Review and install" });
    expect(screen.getByText("demo/SKILL.md")).toBeTruthy();
    expect(screen.queryByText("a.svg")).toBeNull();
    fireEvent.click(button);
    await waitFor(() => expect(invokedWith("skills_prepare_install")[0]).toEqual({
      request: {source:"chat",conversation_id:7,message_id:2,path:paths[3]},
    }));
  });

  it("round 15 (D1): Stop cancels Save as skill: no form, no jump to Settings", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp();
    await clickSave();
    expect(invokedWith("chat_send")).toHaveLength(1);
    // Even a draft that already arrived is dropped when the user stops.
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://stopped", { conversation_id: 7 }));
    // Let the finish path reload the rows and settle.
    await waitFor(() => expect(invokedWith("messages_list").length).toBeGreaterThan(1));
    await act(async () => {});
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).toBeNull();
    expect(screen.getByRole("navigation", { name: "History" })).toBeTruthy();
    // The next plain turn does not resurrect the cancelled ask either.
    await sendMessage("thanks");
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    await act(async () => {});
    expect(screen.queryByRole("heading", { name: "New skill" })).toBeNull();
  });

  it("round 15 (D3/D4): speaks Spanish: the fallback and the proposal hints", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp("es");
    await screen.findByText("Summarize my notes weekly");
    openAddMenu("Añadir archivos y más");
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Guardar como skill" }));
    });
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("No hemos podido resumir el chat; hemos copiado su inicio. Revísalo antes de guardar."),
    ).toBeTruthy();
    cleanup();

    resetTauri(handlers([], chatRows()));
    renderApp("es");
    await screen.findByText("Summarize my notes weekly");
    // The model calls the tool on its own (no Save as skill press).
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("El asistente propone guardar esta skill. Revísala antes de guardar."),
    ).toBeTruthy();
  });

  it("round 15 (F4): speaks Spanish: the request and the review hint", async () => {
    resetTauri(handlers([], chatRows()));
    renderApp("es");
    await screen.findByText("Summarize my notes weekly");
    openAddMenu("Añadir archivos y más");
    await act(async () => {
      fireEvent.click(screen.getByRole("menuitem", { name: "Guardar como skill" }));
    });
    expect(invokedWith("chat_send")[0]).toMatchObject({ content: "Guarda esta conversación como una skill reutilizable." });
    await act(async () => emit("chat://skill_draft", { conversation_id: 7, draft: distilled }));
    await act(async () => emit("chat://done", { conversation_id: 7 }));
    expect(
      await screen.findByText("La IA ha resumido esta conversación como skill. Revisa y ajusta el texto antes de guardar."),
    ).toBeTruthy();
  });

  it("is not offered on an empty chat", async () => {
    resetTauri({ ...handlers([], []), conversation_list: () => [] });
    renderApp();
    await composer();
    expect(screen.queryByRole("button", { name: "Save as skill" })).toBeNull();
    expect(within(openAddMenu()).queryByRole("menuitem", { name: "Save as skill" })).toBeNull();
  });
});
