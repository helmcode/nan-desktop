// Composer folder picker: which working folders THIS conversation may use.
// Multi-select (none, some or all; a new conversation starts with none),
// plus the profile-level actions: add a folder through the native picker,
// whole-computer access and Settings. The selection is a renderer preference
// sent with each message; the Rust core enforces it.
//
// `locked` (R24): while the conversation is replying, its turn runs on the
// selection it was sent with (the core takes it with `chat_send` and the
// model's instructions are fixed for the turn). The chip then stays as it
// is and cannot be changed, so it never shows a folder the running reply is
// not using; it unlocks when the reply ends.

import { useEffect, useRef, useState } from "react";
import { allFolders, isAllSelected, pruneSelection, toggleFolder } from "../chat/folderSelection";
import { folderName } from "../copy";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconCheck, IconChevronDown, IconComputer, IconFile, IconFolder, IconGear, IconPlus, IconWarning } from "../icons";
import type { Workspace } from "../workspace";

export function FolderPicker({
  workspace,
  selected,
  onChange,
  onAskComputerWide,
  onOpenSettings,
  onAttach,
  locked = false,
}: {
  workspace: Workspace;
  /// Selected grant ids of the open conversation.
  selected: string[];
  onChange: (grantIds: string[]) => void;
  onAskComputerWide: () => void;
  onOpenSettings: () => void;
  onAttach?: () => void;
  /// The conversation is replying: the selection cannot change now.
  locked?: boolean;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const folders = workspace.folders;
  const wide = workspace.computerWide !== null;
  const noGrants = !wide && folders.length === 0;
  const chosen = pruneSelection(selected, folders);
  const chosenGrants = folders.filter((grant) => chosen.includes(grant.id));
  const [first, ...rest] = chosenGrants;
  const label = wide
    ? t.workspace.computerWide
    : noGrants
      ? t.workspace.pickFolder
      : first
        ? t.workspace.folderLabel(folderName(first.canonical_path), rest.length)
        : t.workspace.noFolder;

  // A reply that starts while the menu is open closes it.
  useEffect(() => {
    if (locked) setOpen(false);
  }, [locked]);

  useEscape(open, e => {
    e.preventDefault();
    setOpen(false);
    trigger.current?.focus();
  });

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);

  const close = async (action: () => Promise<unknown> | void): Promise<void> => {
    setOpen(false);
    trigger.current?.focus();
    await action();
  };

  // A folder the user adds from the chat is meant for this chat: select it.
  const addAndSelect = async (): Promise<void> => {
    const grant = await workspace.pickFolder();
    if (grant && !chosen.includes(grant.id)) onChange([...chosen, grant.id]);
  };

  const noneSelected = chosen.length === 0;
  const allSelected = isAllSelected(chosen, folders);

  return (
    <div className="ws" ref={rootRef}>
      <button
        ref={trigger}
        type="button"
        className={`ws-chip${wide ? " ws-chip-wide" : ""}${noGrants || (noneSelected && !wide) ? " ws-chip-empty" : ""}`}
        aria-haspopup="menu"
        aria-expanded={open}
        // aria-disabled (not `disabled`) keeps the explanation reachable as
        // a tooltip and by keyboard focus.
        aria-disabled={locked || undefined}
        title={locked ? t.workspace.lockedTitle : t.workspace.chipTitle}
        onClick={() => {
          if (locked) return;
          setOpen(value => !value);
        }}
        disabled={workspace.busy}
      >
        {wide ? <IconWarning size={15} /> : <IconFolder size={15} />}
        <span className="ws-chip-label">{label}</span>
        <IconChevronDown size={14} />
      </button>
      {open && !locked && (
        <div className="ws-menu" role="menu" aria-label={t.workspace.menuLabel}
          onBlur={e => {
            if (e.relatedTarget && !rootRef.current?.contains(e.relatedTarget)) setOpen(false);
          }}
          onKeyDown={e => {
            if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
            e.preventDefault();
            const buttons = Array.from(e.currentTarget.querySelectorAll("button"));
            const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
            const step = e.key === "ArrowDown" ? 1 : -1;
            buttons[(index + step + buttons.length) % buttons.length]?.focus();
          }}>
          {onAttach && <>
            <button type="button" role="menuitem" autoFocus className="ws-menu-item" onClick={() => void close(onAttach)}>
              <IconFile size={15} />
              <span className="ws-menu-text">{t.workspace.attachCopy}</span>
            </button>
            <p className="ws-menu-hint">{t.workspace.copyHint}</p>
            <div className="ws-menu-sep" role="separator" />
          </>}
          {!wide && <>
            <p className="ws-menu-heading">{t.workspace.selectionHeading}</p>
            <p className="ws-menu-hint">{t.workspace.folderHint}</p>
            {folders.length > 0 && <button
              autoFocus={!onAttach}
              type="button"
              role="menuitemcheckbox"
              aria-checked={noneSelected}
              className="ws-menu-item"
              onClick={() => onChange([])}
            >
              <span className="ws-menu-text">{t.workspace.none}</span>
              {noneSelected && <IconCheck size={14} />}
            </button>}
            {folders.length > 1 && (
              <button
                type="button"
                role="menuitemcheckbox"
                aria-checked={allSelected}
                className="ws-menu-item"
                onClick={() => onChange(allFolders(folders))}
              >
                <span className="ws-menu-text">{t.workspace.all}</span>
                {allSelected && <IconCheck size={14} />}
              </button>
            )}
            {folders.map((grant) => {
              const checked = chosen.includes(grant.id);
              return (
                <button
                  key={grant.id}
                  type="button"
                  role="menuitemcheckbox"
                  aria-checked={checked}
                  className="ws-menu-item"
                  aria-label={folderName(grant.canonical_path)}
                  aria-description={grant.canonical_path}
                  onClick={() => onChange(toggleFolder(chosen, grant.id))}
                >
                  <IconFolder size={15} />
                  <span className="ws-folder-path">
                    {folderName(grant.canonical_path)}
                    <small>{grant.canonical_path}</small>
                  </span>
                  {checked && <IconCheck size={14} />}
                </button>
              );
            })}
            {noneSelected && folders.length > 0 && <p className="ws-menu-hint">{t.workspace.noneHint}</p>}
            <button autoFocus={!onAttach && noGrants} type="button" role="menuitem" className="ws-menu-item" onClick={() => void close(addAndSelect)}>
              <IconPlus size={15} />
              <span className="ws-menu-text">{t.workspace.addFolder}</span>
            </button>
            <div className="ws-menu-sep" role="separator" />
          </>}
          {wide && <p className="ws-menu-hint">{t.workspace.wideHint}</p>}
          <button
            type="button"
            role="menuitemcheckbox"
            autoFocus={wide && !onAttach}
            aria-checked={wide}
            className="ws-menu-item ws-menu-item-wide"
            onClick={() => void close(() => (wide ? workspace.disableComputerWide() : onAskComputerWide()))}
          >
            <IconComputer size={15} />
            <span className="ws-menu-text">{t.workspace.computerWide}</span>
            {wide && <IconCheck size={14} />}
          </button>
          <div className="ws-menu-sep" role="separator" />
          <button type="button" role="menuitem" className="ws-menu-item ws-menu-item-muted" onClick={() => void close(onOpenSettings)}>
            <IconGear size={15} />
            <span className="ws-menu-text">{t.workspace.manage}</span>
          </button>
        </div>
      )}
    </div>
  );
}
