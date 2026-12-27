// An image in the chat (generated, edited, or attached by the user). The
// image itself is a button: clicking it selects it and opens a small menu
// next to it with Edit (the chat's edit mode on this image), Expand (the
// lightbox) and Save (the native Save-as dialog, opened by the core). Esc,
// a click elsewhere or picking an item closes the menu; focus goes back to
// the image.

import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useEscape } from "../escapeLayers";
import { useT } from "../i18n";
import { IconDownload, IconExpand, IconPencil } from "../icons";
import { useImageDimensions } from "../imageEdit/ImageActions";
import { ProjectButton } from "../projects/ProjectButton";
import { ImageLightbox } from "../imageEdit/ImageLightbox";
import { useSaveImage, type SaveImageResult } from "./useSaveImage";

export function ChatImage({
  path,
  alt,
  onResult,
  onEdit,
  imageClassName = "msg-image",
  selected = false,
  previewed = false,
}: {
  /// Absolute path of the image (an app image: a chat result or a sent
  /// attachment).
  path: string;
  alt: string;
  onResult: (result: SaveImageResult) => void;
  /// When set, the menu offers Edit.
  onEdit?: () => void;
  imageClassName?: string;
  /// The image is the base of the open edit (outlined).
  selected?: boolean;
  /// The preview already offers project actions for this image.
  previewed?: boolean;
}) {
  const t = useT();
  const dimensions = useImageDimensions(path);
  const { busy, save } = useSaveImage(path, onResult);
  const [open, setOpen] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [inside, setInside] = useState(false);
  const wrapRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);

  const focusImage = (): void => {
    const button = buttonRef.current;
    if (button?.isConnected) button.focus();
  };
  const close = (refocus: boolean): void => {
    setOpen(false);
    if (refocus) focusImage();
  };

  useEscape(open, (e) => {
    e.preventDefault();
    e.stopPropagation();
    close(true);
  });

  // A click anywhere else closes the menu.
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent): void => {
      if (e.target instanceof Node && (buttonRef.current?.contains(e.target) || menuRef.current?.contains(e.target))) return;
      setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  // Focus the first item, and keep the menu inside the window: next to the
  // image when there is room, over its corner otherwise.
  useEffect(() => {
    if (!open) return;
    const menu = menuRef.current;
    menu?.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
    const wrap = wrapRef.current;
    if (wrap && menu && typeof window !== "undefined") {
      const right = wrap.getBoundingClientRect().right + 8 + menu.offsetWidth;
      setInside(right > window.innerWidth);
    }
  }, [open]);

  const items: { key: string; label: string; icon: ReactNode; run: () => void; disabled?: boolean }[] = [
    ...(onEdit ? [{ key: "edit", label: t.imageEdit.edit, icon: <IconPencil size={15} />, run: onEdit }] : []),
    { key: "expand", label: t.imageEdit.expand, icon: <IconExpand size={15} />, run: () => setExpanded(true) },
    { key: "save", label: t.imageEdit.save, icon: <IconDownload size={15} />, run: () => void save(), disabled: busy },
  ];

  // Arrow keys move between the items (menu pattern).
  const onMenuKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const buttons = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = (at + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
    buttons[next]?.focus();
  };

  return (
    <div className="msg-image-wrap" ref={wrapRef}>
      <button
        ref={buttonRef}
        type="button"
        className={`msg-image-button${open || selected ? " selected" : ""}`}
        aria-label={t.imageEdit.imageButton(alt)}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        <img className={imageClassName} src={convertFileSrc(path)} alt={alt} title={alt} onLoad={dimensions.onLoad} />
      </button>
      {!previewed && (
        <div className="image-details">
          {imageClassName === "msg-image" && dimensions.label && <span>{dimensions.label}</span>}
          {!selected && <ProjectButton kind="image" path={path} iconOnly={imageClassName === "msg-attach-image"} />}
        </div>
      )}
      {open && (
        <div
          ref={menuRef}
          className={`image-menu${inside ? " inside" : ""}`}
          role="menu"
          aria-label={t.imageEdit.menuLabel(alt)}
          onKeyDown={onMenuKey}
          // Tab out of the menu closes it (menu pattern).
          onBlur={(e) => {
            const next = e.relatedTarget;
            if (next instanceof Node && (buttonRef.current?.contains(next) || menuRef.current?.contains(next))) return;
            if (next === null) return; // focus left the window, or a click handled by mousedown
            setOpen(false);
          }}
        >
          {items.map((item) => (
            <button
              key={item.key}
              type="button"
              role="menuitem"
              className="image-menu-item"
              disabled={item.disabled}
              onClick={() => {
                // Save keeps focus on the image; Edit moves it to the composer.
                close(item.key === "save");
                item.run();
              }}
            >
              {item.icon}
              {item.label}
            </button>
          ))}
        </div>
      )}
      {expanded && (
        <ImageLightbox
          path={path}
          label={alt}
          onClose={() => {
            setExpanded(false);
            focusImage();
          }}
        />
      )}
    </div>
  );
}
