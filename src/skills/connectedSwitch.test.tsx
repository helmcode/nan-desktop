// The "Connected" switch on a local skill card: it says whether the
// assistant sees the skill on its own, and the core stores the choice.

import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import { I18nProvider } from "../i18n";
import { SkillsView, type SkillsViewProps } from "./SkillsView";
import type { Skill } from "./skills";

const ID = "b".repeat(32);

function skill(connected: boolean): Skill {
  return {
    id: ID,
    name: "weekly",
    title: "Weekly",
    description: "Writes it. Use when: weekly.",
    instructions: "Step one.",
    references: [],
    created_at: 1,
    updated_at: 1,
    files: [],
    connected,
  };
}

function renderView(skills: Skill[], locale: "en" | "es" = "en") {
  const props: SkillsViewProps = {
    skills,
    loadError: false,
    form: null,
    onFormChange: vi.fn(),
    onSaved: vi.fn(),
    onUpdated: vi.fn(),
    onDeleted: vi.fn(),
    onUse: vi.fn(),
    onBack: vi.fn(),
  };
  render(
    <I18nProvider initial={locale}>
      <SkillsView {...props} />
    </I18nProvider>,
  );
  return props;
}

afterEach(cleanup);

describe("The connected switch", () => {
  it("is a switch that turns the skill off in the core and says so", async () => {
    resetTauri({ skills_set_connected: () => null, skills_unreadable: () => [] });
    const props = renderView([skill(true)]);
    const toggle = screen.getByRole("switch", { name: "Connected: Weekly" });
    expect((toggle as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText("Connected")).toBeTruthy();
    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(invokedWith("skills_set_connected")).toEqual([{ request: { id: ID, connected: false } }]);
    expect(props.onUpdated).toHaveBeenCalledWith({ ...skill(true), connected: false });
  });

  it("stays focusable while the core answers and ignores a second click", async () => {
    let answer: (value: null) => void = () => {};
    const pending = new Promise<null>((resolve) => {
      answer = resolve;
    });
    resetTauri({ skills_set_connected: () => pending, skills_unreadable: () => [] });
    const props = renderView([skill(true)]);
    const toggle = screen.getByRole("switch") as HTMLInputElement;
    toggle.focus();
    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(toggle.getAttribute("aria-busy")).toBe("true");
    expect(toggle.disabled).toBe(false);
    expect(document.activeElement).toBe(toggle);
    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(invokedWith("skills_set_connected")).toHaveLength(1);
    await act(async () => {
      answer(null);
      await pending;
    });
    expect(toggle.getAttribute("aria-busy")).toBe("false");
    expect(props.onUpdated).toHaveBeenCalledTimes(1);
  });

  it("is not shown for a skill that could not move into a folder", () => {
    resetTauri({ skills_unreadable: () => [] });
    renderView([{ ...skill(true), migration_failed: { code: "io" } }]);
    expect(screen.queryByRole("switch")).toBeNull();
  });

  it("explains a disconnected skill can still be used from the chat", () => {
    resetTauri({ skills_unreadable: () => [] });
    renderView([skill(false)], "es");
    const toggle = screen.getByRole("switch", { name: "Conectada: Weekly" }) as HTMLInputElement;
    expect(toggle.checked).toBe(false);
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(screen.getByText("Desconectada")).toBeTruthy();
    const hint = screen.getByText("El asistente no verá esta skill por su cuenta. Puedes seguir usándola desde el chat.");
    expect(toggle.getAttribute("aria-describedby")).toBe(hint.id);
    expect(hint.id).not.toBe("");
  });

  it("keeps the same accessible name in both states, with the state in aria-checked only", async () => {
    resetTauri({ skills_set_connected: () => null, skills_unreadable: () => [] });
    renderView([skill(true)]);
    const toggle = screen.getByRole("switch", { name: "Connected: Weekly" });
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(toggle.getAttribute("aria-describedby")).toBeNull();
    cleanup();
    renderView([skill(false)]);
    const off = screen.getByRole("switch", { name: "Connected: Weekly" });
    expect(off.getAttribute("aria-checked")).toBe("false");
  });

  it("keeps the switch as it was when the core refuses", async () => {
    resetTauri({
      skills_set_connected: () => {
        throw new Error("io");
      },
      skills_unreadable: () => [],
    });
    const props = renderView([skill(true)]);
    await act(async () => {
      fireEvent.click(screen.getByRole("switch"));
    });
    expect(props.onUpdated).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toBe("Could not change the switch. Try again.");
  });
});
