// Add a skill to a plugin, written here or imported from a file, or edit
// one it has.

import { useRef, useState, type FormEvent } from "react";
import { fileToBase64 } from "../chat/attachments";
import { useT } from "../i18n";
import { IconFile, IconPlus, IconX } from "../icons";
import { checkDraft, FOLDER_LIMITS, folderErrorText, skillErrorText } from "../skills/skills";
import { Dialog } from "./Dialog";
import { Editable } from "./Editable";
import { usePluginStrings } from "./strings";
import { Tabs } from "./Tabs";
import type { AddedFile, SkillRequest, SkillText, SkillView } from "./types";

/** The text of a skill to add, and why it could not be added, if it was tried. */
export type UnsavedText = SkillText & { error: unknown };

export function SkillDialog({
  skill = null,
  text,
  onSave,
  errorText,
  onClose,
}: {
  /** The skill to edit; without it, the dialog adds one. */
  skill?: SkillView | null;
  /** What the skill to add starts with. */
  text?: UnsavedText;
  /** Resolves to false when the user closed the file dialog. */
  onSave: (request: SkillRequest) => Promise<boolean>;
  /** Why the core refused. */
  errorText: (err: unknown) => string;
  onClose: () => void;
}) {
  const t = useT();
  const p = usePluginStrings();
  const s = p.skill;
  const [tab, setTab] = useState<"write" | "import">("write");
  const start = skill ?? text;
  const [title, setTitle] = useState(start?.title ?? "");
  const [description, setDescription] = useState(start?.description ?? "");
  const [instructions, setInstructions] = useState(start?.instructions ?? "");
  const [added, setAdded] = useState<AddedFile[]>([]);
  const [removed, setRemoved] = useState<string[]>([]);
  const [error, setError] = useState(text && text.error !== null ? errorText(text.error) : null);
  const [saving, setSaving] = useState(false);
  /** Files that were picked and are still being read. */
  const [reading, setReading] = useState(false);
  const picker = useRef<HTMLInputElement | null>(null);
  const kept = (skill?.files ?? []).map((file) => file.path).filter((path) => !removed.includes(path));

  /** A text that comes from a chat is nowhere else. */
  const written =
    text !== undefined ||
    added.length + removed.length > 0 ||
    title !== (skill?.title ?? "") ||
    description !== (skill?.description ?? "") ||
    instructions !== (skill?.instructions ?? "");

  const save = async (request: SkillRequest): Promise<void> => {
    setSaving(true);
    setError(null);
    try {
      if (await onSave(request)) return onClose();
    } catch (err) {
      setError(errorText(err));
    }
    setSaving(false);
  };

  const onSubmit = (e: FormEvent): void => {
    e.preventDefault();
    if (reading) return;
    const problem = checkDraft({ title, description, instructions });
    if (problem) return setError(skillErrorText(t, problem));
    void save({ kind: "form", name: skill?.name ?? null, title, description, instructions, added, removed });
  };

  const attach = async (input: HTMLInputElement): Promise<void> => {
    const files = Array.from(input.files ?? []);
    input.value = "";
    const large = files.find((file) => file.size > FOLDER_LIMITS.imageBytes);
    if (large) return setError(folderErrorText(t, { code: "file_too_large", path: large.name }));
    setReading(true);
    try {
      const read = await Promise.all(files.map(async (file) => ({ name: file.name, data: await fileToBase64(file) })));
      const names = new Set(read.map((file) => file.name));
      setAdded((prev) => [...prev.filter((file) => !names.has(file.name)), ...read]);
      setError(null);
    } catch {
      setError(p.errors.generic);
    }
    setReading(false);
  };

  const fileRow = (name: string, onRemove: () => void) => (
    <li key={name} className="skill-file">
      <IconFile size={14} />
      <span className="skill-file-name">{name}</span>
      <button
        type="button"
        className="icon-btn"
        aria-label={s.removeFile(name)}
        title={s.removeFile(name)}
        onClick={onRemove}
      >
        <IconX size={14} />
      </button>
    </li>
  );

  const problem = error && (
    <p className="inline-error" role="alert">
      {error}
    </p>
  );

  const write = (
    <form className="connector-form" onSubmit={onSubmit} noValidate>
      {text?.hint && <p className="skill-hint">{text.hint}</p>}
      <Editable disabled={saving}>
        <label className="artifact-field">
          <span className="artifact-label">{s.name}</span>
          <input type="text" className="text-input" value={title} onChange={(e) => setTitle(e.target.value)} />
        </label>
        <label className="artifact-field">
          <span className="artifact-label">{s.when}</span>
          <input
            type="text"
            className="text-input"
            value={description}
            onChange={(e) => setDescription(e.target.value)}
          />
          <span className="skill-hint">{s.whenHint}</span>
        </label>
        <label className="artifact-field">
          <span className="artifact-label">{s.instructions}</span>
          <textarea
            className="text-input plugin-instructions"
            rows={8}
            value={instructions}
            onChange={(e) => setInstructions(e.target.value)}
          />
        </label>
        {kept.length + added.length > 0 && (
          <ul className="skill-files" aria-label={s.files}>
            {kept.map((path) => fileRow(path, () => setRemoved((prev) => [...prev, path])))}
            {added.map((file) => fileRow(file.name, () => setAdded((prev) => prev.filter((other) => other !== file))))}
          </ul>
        )}
        <div>
          <button type="button" className="btn btn-ghost btn-sm" disabled={reading} onClick={() => picker.current?.click()}>
            <IconPlus size={14} />
            {s.addFiles}
          </button>
          <input
            ref={picker}
            type="file"
            multiple
            className="visually-hidden"
            tabIndex={-1}
            aria-label={s.addFiles}
            onChange={(e) => void attach(e.currentTarget)}
          />
        </div>
      </Editable>
      {problem}
      <div className="modal-actions">
        <button type="button" className="btn btn-ghost" onClick={onClose} disabled={saving}>
          {p.form.cancel}
        </button>
        <button type="submit" className="btn btn-primary" disabled={saving || reading}>
          {skill ? s.save : s.add}
        </button>
      </div>
    </form>
  );

  if (skill) {
    return (
      <Dialog title={s.editTitle} busy={saving} written={written} onClose={onClose}>
        {write}
      </Dialog>
    );
  }
  return (
    <Dialog title={s.addTitle} busy={saving} written={written} onClose={onClose}>
      <Tabs
        label={s.addTitle}
        tabs={[
          { key: "write", text: s.write },
          { key: "import", text: s.import },
        ]}
        active={tab}
        disabled={saving}
        onPick={(next) => {
          setTab(next);
          setError(null);
        }}
      >
        {tab === "write" ? (
          write
        ) : (
          <div className="connector-form">
            <p>{s.importHint}</p>
            <div className="plugin-actions">
              {(["file", "folder"] as const).map((source) => (
                <button
                  key={source}
                  type="button"
                  className="btn btn-secondary"
                  disabled={saving}
                  onClick={() => void save({ kind: "pick", source })}
                >
                  {source === "file" ? s.pickFile : s.pickFolder}
                </button>
              ))}
            </div>
            {saving && (
              <p className="skills-notice" role="status">
                {s.importing}
              </p>
            )}
            {problem}
          </div>
        )}
      </Tabs>
    </Dialog>
  );
}
