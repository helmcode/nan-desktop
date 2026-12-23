// The composer's "+" button. It opens a menu with "Upload image or file",
// "View skills" (connect or disconnect skills), "Save as skill" (when the
// chat has something to save), "Create an image" and, when available,
// "Connectors". With plugins, "Plugins" is there instead of the skills and
// the connectors. While the image mode is on, a chip next to the button
// shows it and turns it off with one click. Arrow keys move
// through the menu; Escape or a click outside closes it.

import { useCallback, useId, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconBolt, IconImage, IconPaperclip, IconPlus, IconX } from "../icons";
import { useOutsideClose } from "../intelligence/useOutsideClose";
import { SkillsSubmenu, type SkillsMenu } from "../skills/SkillsSubmenu";
import { AddConnectorFromMenu, ConnectorsSubmenu } from "../connectors/ConnectorsSubmenu";
import type { ConnectorView } from "../connectors/types";
import { PluginsSubmenu, type PluginsMenu } from "../plugins/PluginsSubmenu";
import "./composer.css";

export function ComposerAddMenu({
  imageMode,
  skills,
  disabled,
  uploadOnly,
  onUpload,
  onSaveSkill,
  onToggleImage,
  onManageConnectors,
  plugins,
}: {
  /** The composer sends to the image generator. */
  imageMode: boolean;
  /** The skills listed in the "View skills" submenu, and its actions. */
  skills: SkillsMenu;
  /** A reply or an image is on its way: nothing can be added. */
  disabled: boolean;
  /** A reply is streaming: files can still join the next message, nothing else. */
  uploadOnly: boolean;
  onUpload: () => void;
  /** Saves the chat as a skill; absent while the chat has nothing to save. */
  onSaveSkill?: () => void;
  onToggleImage: () => void;
  /** Opens Settings → Connectors; absent: the menu has no Connectors entry. */
  onManageConnectors?: () => void;
  /** The Plugins submenu, which takes the place of those of skills and connectors. */
  plugins?: PluginsMenu;
}) {
  const t = useT();
  const s = t.composerAdd;
  const [open, setOpen] = useState(false);
  // The connector dialog opened from the menu: adding one, or authorizing `connector`.
  const [connectorDialog, setConnectorDialog] = useState<{ connector?: ConnectorView } | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const menuId = useId();

  const close = useCallback(() => setOpen(false), []);
  useOutsideClose(open, rootRef, close);
  useEscape(open, (e) => {
    e.preventDefault();
    setOpen(false);
    buttonRef.current?.focus();
  });
  const focusFirst = useCallback((el: HTMLDivElement | null) => {
    el?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }, []);

  const choose = (action: () => void) => (): void => {
    setOpen(false);
    action();
  };
  const onMenuKey = (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    // The menu's own items: an open submenu moves through its flyout itself.
    const items = Array.from(
      e.currentTarget.querySelectorAll<HTMLButtonElement>(
        ":scope > button:not(:disabled), :scope > .submenu > button:not(:disabled)",
      ),
    );
    if (items.length === 0) return;
    const at = items.findIndex((b) => b === document.activeElement);
    items[(at + step + items.length) % items.length]?.focus();
  };

  return (
    <div className="composer-add" ref={rootRef}>
      <button
        ref={buttonRef}
        type="button"
        className={`composer-add-btn${open ? " open" : ""}`}
        aria-label={s.button}
        title={s.button}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => setOpen((v) => !v)}
        disabled={disabled}
      >
        <IconPlus size={20} />
      </button>
      {open && (
        <div
          id={menuId}
          className="composer-add-menu"
          role="menu"
          aria-label={s.button}
          ref={focusFirst}
          onKeyDown={onMenuKey}
        >
          <button
            type="button"
            role="menuitem"
            className="composer-add-item"
            onClick={choose(onUpload)}
            disabled={imageMode}
          >
            <IconPaperclip size={18} />
            <span>{s.upload}</span>
          </button>
          {plugins ? (
            <PluginsSubmenu
              plugins={plugins.plugins}
              disabled={imageMode || uploadOnly}
              onOpen={(route) => choose(() => plugins.onOpen(route))()}
            />
          ) : (
            <SkillsSubmenu
              {...skills}
              disabled={imageMode || uploadOnly}
              onCreate={choose(skills.onCreate)}
              onManage={choose(skills.onManage)}
            />
          )}
          {onSaveSkill && (
            <button
              type="button"
              role="menuitem"
              className="composer-add-item"
              onClick={choose(onSaveSkill)}
              disabled={uploadOnly}
            >
              <IconBolt size={18} />
              <span>{t.skills.saveFromChat}</span>
            </button>
          )}
          <button
            type="button"
            role="menuitemcheckbox"
            aria-checked={imageMode}
            className={`composer-add-item${imageMode ? " active" : ""}`}
            onClick={choose(onToggleImage)}
            disabled={uploadOnly}
          >
            <IconImage size={18} />
            <span>{s.createImage}</span>
          </button>
          {onManageConnectors && !plugins && (
            <ConnectorsSubmenu
              onAdd={choose(() => setConnectorDialog({}))}
              onAuthorize={(connector) => choose(() => setConnectorDialog({ connector }))()}
              onManage={choose(onManageConnectors)}
            />
          )}
        </div>
      )}
      {connectorDialog && (
        <AddConnectorFromMenu connector={connectorDialog.connector} onClose={() => setConnectorDialog(null)} />
      )}
      {imageMode && (
        <button
          type="button"
          className="composer-mode-chip"
          aria-label={t.chat.imageModeOff}
          title={t.chat.imageModeOff}
          onClick={onToggleImage}
          disabled={disabled || uploadOnly}
        >
          <IconImage size={15} />
          <span>{t.chat.imageModeOn}</span>
          <IconX size={13} />
        </button>
      )}
    </div>
  );
}
