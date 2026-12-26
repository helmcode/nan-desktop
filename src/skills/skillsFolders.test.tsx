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
import { EMPTY_VIEW } from "./team";
import { readFileSync } from "node:fs";
import { FOLDER_EXTENSIONS, FOLDER_LIMITS, draftFromSkill, folderErrorText, formatBytes, skillErrorText, type Skill } from "./skills";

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
  it("reviews an optional default update through the installer without replacing a custom version on cancel", async () => {
    const current = { ...skill(), default_update: true, connected: false };
    resetTauri({
      skills_prepare_install: () => ({ ...skill(), draft_id: "preview", instructions: "Updated steps." }),
      skills_discard_install: () => undefined,
    });
    const props = renderView({ skills: [current] });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: 'Review update for "Weekly"' })); });
    expect(invokedWith("skills_prepare_install")).toEqual([{ request: { source: "default", name: "weekly" } }]);
    expect(screen.getByText("Updated steps.")).toBeTruthy();
    expect((screen.getByLabelText("Allow automatic use") as HTMLInputElement).checked).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(invokedWith("skills_confirm_install")).toEqual([]);
    expect(props.onSaved).not.toHaveBeenCalled();
    expect(screen.getByText("Review update")).toBeTruthy();
  });

  it("imports a folder through the core and announces it", async () => {
    const imported = skill([{ path: "scripts/run.py", bytes: 12, binary: false }]);
    resetTauri({
      skills_prepare_install: () => ({ ...imported, draft_id: "preview" }),
      skills_confirm_install: () => imported,
    });
    const props = renderView({});
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import folder" }));
    });
    expect(invokedWith("skills_prepare_install")).toEqual([{ request: { source: "folder" } }]);
    expect(props.onSaved).not.toHaveBeenCalled();
    expect(screen.getByText("scripts/run.py")).toBeTruthy();
    expect(screen.getByText("Step one.")).toBeTruthy();
    expect(invokedWith("skills_confirm_install")).toEqual([]);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Install" })); });
    expect(props.onSaved).toHaveBeenCalledWith(imported);
    expect(screen.getByRole("status").textContent).toBe('Imported "Weekly".');
  });

  it("does nothing when the dialog is closed, and explains a refused zip", async () => {
    let answer: () => unknown = () => null;
    resetTauri({ skills_prepare_install: () => answer() });
    const props = renderView({ skills: [skill()] });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import ZIP or .skill" }));
    });
    expect(invokedWith("skills_prepare_install")).toEqual([{ request: { source: "zip" } }]);
    expect(props.onSaved).not.toHaveBeenCalled();
    answer = () => {
      throw { code: "archive_invalid" };
    };
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import ZIP or .skill" }));
    });
    expect(screen.getByRole("alert").textContent).toBe(en.skills.errors.archiveInvalid);
  });

  it("says it is importing and ignores clicks until the core answers", async () => {
    let answer: (value: null) => void = () => {};
    const pending = new Promise<null>((resolve) => {
      answer = resolve;
    });
    resetTauri({ skills_prepare_install: () => pending });
    renderView({ skills: [skill()] });
    const folder = screen.getByRole("button", { name: "Import folder" });
    await act(async () => {
      fireEvent.click(folder);
    });
    expect(folder.getAttribute("aria-busy")).toBe("true");
    expect(folder.textContent).toBe("Importing…");
    expect(screen.getByRole("button", { name: "Import ZIP or .skill" }).getAttribute("aria-busy")).toBe("true");
    await act(async () => {
      fireEvent.click(folder);
      fireEvent.click(screen.getByRole("button", { name: "Import ZIP or .skill" }));
    });
    expect(invokedWith("skills_prepare_install")).toHaveLength(1);
    await act(async () => {
      answer(null);
      await pending;
    });
    expect(folder.getAttribute("aria-busy")).toBe("false");
    expect(folder.textContent).toBe("Import folder");
  });

  it("explains a refused folder with its own texts, naming the full path", async () => {
    resetTauri({
      skills_prepare_install: () => {
        throw { code: "extension_not_allowed", path: "scripts/tools/run.exe" };
      },
    });
    renderView({ skills: [skill()] });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import folder" }));
    });
    const text = screen.getByRole("alert").textContent ?? "";
    expect(text).toContain(
      "scripts/tools/run.exe is not allowed in a skill. Only SKILL.md and files in references/, scripts/ and assets/ are, at most 3 levels deep.",
    );
    expect(text).toContain(".py");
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
    expect(screen.getByRole("alert").textContent).toBe(en.skills.errors.contentMismatch("assets/logo.png"));
    answer = () => {
      throw { code: "file_too_large", path: "references/big.md" };
    };
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Add files" }));
    });
    expect(screen.getByRole("alert").textContent).toBe(
      "references/big.md is too large (256 KB for text files, 2 MB for images).",
    );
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
        folderErrorText(t, { code: "bundle_too_large" }),
      ];
      for (const text of texts) expect(text).not.toBe(t.skills.errors.generic);
      expect(texts[4]).toBe(t.skills.errors.folderFileTooLarge("scripts/big.py", "256 KB", "2 MB"));
      expect(skillErrorText(t, { code: "bundle_too_large" })).toBe(t.skills.errors.bundleTooLarge);
    }
  });

  it("use the folder limits, not the form's, and full paths", () => {
    expect(folderErrorText(en, { code: "too_many_files" })).toBe("A skill can have up to 100 files.");
    expect(folderErrorText(en, { code: "bundle_too_large" })).toBe("The skill is too large (8 MB at most with all its files).");
    expect(folderErrorText(en, { code: "file_too_large", path: "assets/img/logo.png" })).toBe(
      "assets/img/logo.png is too large (256 KB for text files, 2 MB for images).",
    );
    expect(folderErrorText(en, { code: "file_too_large", path: "SKILL.md" })).toBe("SKILL.md is too large (64 KB at most).");
    expect(folderErrorText(en, { code: "content_mismatch", path: "assets/img/logo.png" })).toBe(
      en.skills.errors.contentMismatch("assets/img/logo.png"),
    );
    expect(folderErrorText(es, { code: "too_many_files" })).toBe("Una skill puede tener hasta 100 archivos.");
  });

  it("have their own texts for an import", () => {
    expect(folderErrorText(en, { code: "path_invalid", path: "SKILL.md" })).toBe(
      "The folder has no SKILL.md with a name and description header.",
    );
    expect(folderErrorText(en, { code: "path_invalid", path: "notes/a.md" })).toBe(
      "notes/a.md is not allowed in a skill. Only SKILL.md and files in references/, scripts/ and assets/ are, at most 3 levels deep.",
    );
    expect(folderErrorText(en, { code: "name_invalid" })).toBe(
      "The name in SKILL.md must use lowercase letters, digits and hyphens.",
    );
    expect(folderErrorText(en, { code: "extension_not_allowed", path: "references/a.exe" })).toContain(
      "references/a.exe is not allowed in a skill.",
    );
    for (const code of ["path_invalid", "name_invalid", "extension_not_allowed"]) {
      const text = folderErrorText(es, { code, path: "notes/a.md" });
      expect(text).not.toBe(es.skills.errors.generic);
      expect(text).not.toContain("adjuntar");
    }
    expect(folderErrorText(es, { code: "path_invalid", path: "SKILL.md" })).toBe(
      "La carpeta no tiene un SKILL.md con una cabecera de name y description.",
    );
  });

  it("use the same limits as the core", () => {
    const rust = readFileSync("src-tauri/src/skills/layout.rs", "utf8");
    const constant = (name: string): string => rust.match(new RegExp(`const ${name}: [^=]+= ([^;]+);`))?.[1] ?? "";
    const list = (name: string): string[] => [...constant(name).matchAll(/"([a-z]+)"/g)].map((m) => m[1]);
    expect(constant("MAX_FILES")).toBe(String(FOLDER_LIMITS.files));
    expect(constant("MAX_SEGMENTS")).toBe(String(FOLDER_LIMITS.depth));
    expect(constant("MAX_TEXT_BYTES")).toBe(`${FOLDER_LIMITS.textBytes / 1024} * 1024`);
    expect(constant("MAX_BINARY_BYTES")).toBe(`${FOLDER_LIMITS.imageBytes / (1024 * 1024)} * 1024 * 1024`);
    expect(constant("MAX_SKILL_BYTES")).toBe(`${FOLDER_LIMITS.skillBytes / (1024 * 1024)} * 1024 * 1024`);
    expect(FOLDER_EXTENSIONS.references).toEqual(list("TEXT_EXTENSIONS"));
    expect(FOLDER_EXTENSIONS.scripts).toEqual(list("SCRIPT_EXTENSIONS"));
    expect(FOLDER_EXTENSIONS.assets).toEqual([
      ...list("TEXT_EXTENSIONS"),
      ...list("ASSET_TEXT_EXTENSIONS"),
      ...list("IMAGE_EXTENSIONS"),
    ]);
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
    expect(list.textContent).toContain("Its SKILL.md or app data is damaged or missing.");
    expect(list.textContent).not.toContain(skillErrorText(en, { code: "front_matter_invalid" }));
    expect(list.textContent).toContain(en.skills.unownedFolder);
    expect(en.skills.unownedFolder).toContain("To use it, import it with Import folder.");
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

  it("names a skill without a name and keeps Delete only for skills", async () => {
    resetTauri({
      skills_unreadable: () => [{ id: "b".repeat(32), name: null, reason: { code: "io" } }],
    });
    renderView({ skills: [skill()] });
    await act(async () => {});
    const list = screen.getByRole("list", { name: en.skills.unreadableTitle });
    expect(list.textContent).toContain("Unnamed skill");
    expect(screen.getByRole("button", { name: en.skills.deleteLabel("Unnamed skill") })).toBeTruthy();
    expect(en.skills.unreadableHint).not.toBe("These skills could not be read. Delete them, or fix their folder and open Skills again.");
  });

  it("shows a record that could not be moved as read-only, without Edit or Share, and offers a duplicate", async () => {
    resetTauri({ skills_unreadable: () => [] });
    const failed = { ...skill(), migration_failed: { code: "secret_detected", path: "references/key.md" } };
    const props = renderView({
      skills: [failed],
      team: {
        profileId: "helmcode",
        sharing: true,
        state: { view: EMPTY_VIEW, problem: null },
        onState: vi.fn(),
        onRetry: vi.fn(),
        onUse: vi.fn(),
        onSignIn: vi.fn(),
      },
    });
    await act(async () => {});
    expect(screen.getByText(en.skills.migrationFailed)).toBeTruthy();
    expect(en.skills.migrationFailed).not.toContain(en.skills.errors.generic);
    expect(screen.queryByText(/Try again/)).toBeNull();
    expect(screen.queryByRole("button", { name: en.skills.editLabel("Weekly") })).toBeNull();
    expect(screen.queryByRole("button", { name: en.skills.team.shareLabel("Weekly") })).toBeNull();
    expect(screen.getByRole("button", { name: en.skills.useLabel("Weekly") })).toBeTruthy();
    expect(screen.getByRole("button", { name: en.skills.deleteLabel("Weekly") })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: en.skills.duplicateLabel("Weekly") }));
    expect(props.onFormChange).toHaveBeenCalledWith({ ...draftFromSkill(failed), id: null });
  });
});

describe("Portable exports", () => {
  it("exports a local copy with only its id, including when team sharing is unavailable", async () => {
    resetTauri({ skills_export: () => true });
    renderView({ skills: [skill()] });
    await act(async () => fireEvent.click(screen.getByRole("button", { name: 'Export "Weekly" as .skill' })));
    expect(invokedWith("skills_export")).toEqual([{ request: { id: ID, project: null } }]);
    expect(screen.getByText("Skill exported.")).toBeTruthy();
  });

  it("keeps cancellation quiet, explains failure and re-enables export", async () => {
    resetTauri({ skills_export: vi.fn().mockResolvedValueOnce(false).mockRejectedValueOnce("stale") });
    renderView({ skills: [skill()] });
    const button = screen.getByRole("button", { name: 'Export "Weekly" as .skill' }) as HTMLButtonElement;
    await act(async () => fireEvent.click(button));
    expect(screen.queryByText("Skill exported.")).toBeNull();
    await act(async () => fireEvent.click(button));
    expect(screen.getByRole("alert").textContent).toContain("Could not export");
    expect(button.disabled).toBe(false);
  });
});

it("prevents repeated exports while the native picker is open", async () => {
  let finish = (_saved: boolean) => {};
  const picked = new Promise<boolean>(resolve => { finish = resolve; });
  resetTauri({ skills_export: () => picked });
  renderView({ skills: [skill()] });
  const button = screen.getByRole("button", { name: 'Export "Weekly" as .skill' }) as HTMLButtonElement;
  fireEvent.click(button);
  expect(button.disabled).toBe(true);
  fireEvent.click(button);
  expect(invokedWith("skills_export")).toHaveLength(1);
  await act(async () => { finish(true); await picked; });
  expect(button.disabled).toBe(false);
});
