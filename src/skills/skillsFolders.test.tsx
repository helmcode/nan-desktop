// Skill folders in the Skills view: importing a folder or a zip, and the
// form's list of the files it does not edit (size, add, remove), and the
// skills the core cannot read or could not move into a folder.

import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import { I18nProvider } from "../i18n";
import { en } from "../i18n/en";
import { es } from "../i18n/es";
import { SkillsView, type SkillsViewProps } from "./SkillsView";
import { draftFromSkill, formatBytes, importErrorText, skillErrorText, type Skill } from "./skills";

const ID = "a".repeat(32);

function skill(files: Skill["files"] = []): Skill {
  return {
    id: ID,
    name: "weekly",
    title: "Weekly",
    description: "Writes it. Use when: weekly.",
    instructions: "Step one.",
    references: [],
    created_at: 1,
    updated_at: 1,
    files,
    connected: true,
  };
}

function renderView(props: Partial<SkillsViewProps>) {
  const all: SkillsViewProps = {
    skills: [],
    loadError: false,
    form: null,
    onFormChange: vi.fn(),
    onSaved: vi.fn(),
    onUpdated: vi.fn(),
    onDeleted: vi.fn(),
    onUse: vi.fn(),
    onBack: vi.fn(),
    ...props,
  };
  render(
    <I18nProvider initial="en">
      <SkillsView {...all} />
    </I18nProvider>,
  );
  return all;
}

afterEach(cleanup);

describe("Importing a skill", () => {
  it("imports a folder through the core and announces it", async () => {
    const imported = skill([{ path: "scripts/run.py", bytes: 12, binary: false }]);
    resetTauri({ skills_import: () => imported });
    const props = renderView({});
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import folder" }));
    });
    expect(invokedWith("skills_import")).toEqual([{ request: { source: "folder" } }]);
    expect(props.onSaved).toHaveBeenCalledWith(imported);
    expect(screen.getByRole("status").textContent).toBe('Imported "Weekly".');
  });

  it("does nothing when the dialog is closed, and explains a refused zip", async () => {
    let answer: () => unknown = () => null;
    resetTauri({ skills_import: () => answer() });
    const props = renderView({ skills: [skill()] });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import zip" }));
    });
    expect(invokedWith("skills_import")).toEqual([{ request: { source: "zip" } }]);
    expect(props.onSaved).not.toHaveBeenCalled();
    answer = () => {
      throw { code: "archive_invalid" };
    };
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import zip" }));
    });
    expect(screen.getByRole("alert").textContent).toBe(en.skills.errors.archiveInvalid);
  });
});

describe("The other files of a skill", () => {
  const files = [
    { path: "assets/logo.png", bytes: 2048, binary: true },
    { path: "scripts/run.py", bytes: 12, binary: false },
  ];

  it("lists them with their size when editing, and removes one at once", async () => {
    const after = skill([files[1]]);
    resetTauri({ skills_remove_file: () => after });
    const current = skill(files);
    const props = renderView({ skills: [current], form: draftFromSkill(current) });
    const list = screen.getByRole("list", { name: "Other files" });
    expect(list.textContent).toContain("assets/logo.png");
    expect(list.textContent).toContain("2 KB");
    expect(list.textContent).toContain("12 B");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Remove assets/logo.png" }));
    });
    expect(invokedWith("skills_remove_file")).toEqual([{ request: { id: ID, path: "assets/logo.png" } }]);
    expect(props.onUpdated).toHaveBeenCalledWith(after);
  });

  it("adds files through the core picker and ignores a closed dialog", async () => {
    let answer: () => unknown = () => null;
    resetTauri({ skills_add_files: () => answer() });
    const current = skill();
    const props = renderView({ skills: [current], form: draftFromSkill(current) });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    });
    expect(invokedWith("skills_add_files")).toEqual([{ request: { id: ID } }]);
    expect(props.onUpdated).not.toHaveBeenCalled();
    answer = () => {
      throw { code: "content_mismatch", path: "assets/logo.png" };
    };
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    });
    expect(screen.getByRole("alert").textContent).toBe(en.skills.errors.contentMismatch("logo.png"));
  });

  it("says how many entries of the folder are ignored", () => {
    resetTauri({});
    const current = { ...skill(), ignored: ["notes.exe", "references/hosts.md"] };
    renderView({ skills: [current], form: draftFromSkill(current) });
    expect(screen.getByText(en.skills.ignoredFiles(2))).toBeTruthy();
  });

  it("is not offered for a skill that is not saved yet", () => {
    resetTauri({});
    renderView({ form: { ...draftFromSkill(skill()), id: null } });
    expect(screen.queryByRole("button", { name: "Add files" })).toBeNull();
  });
});

describe("Folder refusals", () => {
  it("have their own text in every language", () => {
    for (const t of [en, es]) {
      const texts = [
        skillErrorText(t, { code: "contains_bom", path: "references/a.md" }),
        skillErrorText(t, { code: "content_mismatch", path: "assets/a.png" }),
        skillErrorText(t, { code: "not_shareable" }),
        skillErrorText(t, { code: "archive_invalid" }),
        skillErrorText(t, { code: "file_too_large", path: "scripts/big.py" }),
        skillErrorText(t, { code: "front_matter_invalid" }),
        importErrorText(t, { code: "bundle_too_large" }),
      ];
      for (const text of texts) expect(text).not.toBe(t.skills.errors.generic);
      expect(texts[4]).toBe(t.skills.errors.otherFileTooLarge("big.py"));
      expect(skillErrorText(t, { code: "bundle_too_large" })).toBe(t.skills.errors.bundleTooLarge);
    }
  });

  it("formats sizes", () => {
    expect([formatBytes(10), formatBytes(2048), formatBytes(3 * 1024 * 1024)]).toEqual(["10 B", "2 KB", "3.0 MB"]);
  });
});

describe("Skills the core cannot read", () => {
  it("lists them with why, and deletes one only on the second click", async () => {
    let left = [
      { id: "b".repeat(32), name: "broken", reason: { code: "front_matter_invalid" } },
      { id: null, name: "notes", reason: { code: "not_found" } },
    ];
    resetTauri({
      skills_unreadable: () => left,
      skills_delete: () => {
        left = left.filter((entry) => entry.id === null);
        return null;
      },
    });
    renderView({ skills: [skill()] });
    await act(async () => {});
    const list = screen.getByRole("list", { name: en.skills.unreadableTitle });
    expect(list.textContent).toContain("broken");
    expect(list.textContent).toContain(skillErrorText(en, { code: "front_matter_invalid" }));
    expect(list.textContent).toContain(en.skills.unownedFolder);
    expect(screen.queryByRole("button", { name: en.skills.deleteLabel("notes") })).toBeNull();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: en.skills.deleteLabel("broken") }));
    });
    expect(invokedWith("skills_delete")).toEqual([]);
    const armed = screen.getByRole("button", { name: en.skills.deleteArmedLabel("broken") });
    await act(async () => {
      fireEvent.blur(armed);
    });
    expect(screen.getByRole("button", { name: en.skills.deleteLabel("broken") })).toBeTruthy();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: en.skills.deleteLabel("broken") }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: en.skills.deleteArmedLabel("broken") }));
    });
    expect(invokedWith("skills_delete")).toEqual([{ id: "b".repeat(32) }]);
    expect(screen.getByRole("list", { name: en.skills.unreadableTitle }).textContent).not.toContain("broken");
  });

  it("shows a record that could not be moved, with why, without Edit", async () => {
    resetTauri({ skills_unreadable: () => [] });
    renderView({ skills: [{ ...skill(), migration_failed: { code: "secret_detected", path: "references/key.md" } }] });
    await act(async () => {});
    const why = skillErrorText(en, { code: "secret_detected", path: "references/key.md" });
    expect(screen.getByText(`${en.skills.migrationFailed} ${why}`)).toBeTruthy();
    expect(screen.queryByRole("button", { name: en.skills.editLabel("Weekly") })).toBeNull();
    expect(screen.getByRole("button", { name: en.skills.useLabel("Weekly") })).toBeTruthy();
  });
});
