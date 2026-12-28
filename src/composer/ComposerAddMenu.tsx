// The composer's "+" button. It opens a menu with "Upload image or file",
// "Plugins", "Save as plugin" (when the chat has something to save) and
// "Create an image". While the image mode is on, a chip next to the button
// shows it and turns it off with one click. Arrow keys move
// through the menu; Escape or a click outside closes it.

import { useCallback, useId, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { useHomeStrings } from "../projects/homeStrings";
import { IconFile, IconPlug, IconBolt, IconImage, IconPaperclip, IconPlus, IconX } from "../icons";
import { useOutsideClose } from "../intelligence/useOutsideClose";
import { PluginsSubmenu, type PluginsMenu } from "../plugins/PluginsSubmenu";
import { usePluginStrings } from "../plugins/strings";
import "./composer.css";

export function ComposerAddMenu({
  imageMode,
  plugins,
  disabled,
  uploadOnly,
  onUpload,
  projectResource,
  onSavePlugin,
  onToggleImage,
}: {
  /** The composer sends to the image generator. */
  imageMode: boolean;
  plugins: PluginsMenu;
  /** A reply or an image is on its way: nothing can be added. */
  disabled: boolean;
  /** A reply is streaming: files can still join the next message, nothing else. */
  uploadOnly: boolean;
  onUpload: () => void;
  projectResource?: (key: "plugins" | "files") => void;
  /** Saves the chat as a plugin; absent while the chat has nothing to save. */
  onSavePlugin?: () => void;
  onToggleImage: () => void;
}) {
  const t = useT();
  const s = t.composerAdd;
  const h = useHomeStrings();
  const savePlugin = usePluginStrings().chat.save;
  const [open, setOpen] = useState(false);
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
            <span>{projectResource ? h.attach : s.upload}</span>
          </button>
          {projectResource && <>
            <button type="button" className="composer-add-item" role="menuitem" onClick={choose(() => projectResource("files"))}>
              <IconFile size={18} />{h.projectFiles}
            </button>
            <button type="button" className="composer-add-item" role="menuitem" onClick={choose(() => projectResource("plugins"))}>
              <IconPlug size={18} />{h.projectPlugins}
            </button>
          </>}
          <PluginsSubmenu
            {...plugins}
            disabled={imageMode || uploadOnly}
            onOpen={(route) => choose(() => plugins.onOpen(route))()}
          />
          {onSavePlugin && (
            <button
              type="button"
              role="menuitem"
              className="composer-add-item"
              onClick={choose(onSavePlugin)}
              disabled={uploadOnly}
            >
              <IconBolt size={18} />
              <span>{savePlugin}</span>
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
        </div>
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
