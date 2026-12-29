// @vitest-environment jsdom
// The composer's "+" button: a menu with "Upload image or file", "Plugins" (a
// submenu with their switches) and "Create an image". While the image mode is
// on, a chip next to the button shows it and turns it off.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { I18nProvider, type Lang } from "../i18n";
import type { InChat } from "../plugins/useChatPlugins";
import { EMPTY_VIEW } from "../skills/team";
import { ComposerAddMenu } from "./ComposerAddMenu";

const NONE: InChat = {
  project: [],
  app: [],
  taken: new Set(),
  skills: [],
  tools: 0,
  toReview: false,
  projectTitle: null,
  state: "ready",
  refresh: () => Promise.resolve(),
};

type Props = Parameters<typeof ComposerAddMenu>[0];

function setup(over: Partial<Props> = {}, lang: Lang = "en") {
  const props: Props = {
    imageMode: false,
    plugins: { plugins: NONE, onOpen: vi.fn(), team: EMPTY_VIEW, onTeamEnabled: vi.fn() },
    disabled: false,
    uploadOnly: false,
    onUpload: vi.fn(),
    onToggleImage: vi.fn(),
    ...over,
  };
  render(
    <I18nProvider initial={lang}>
      <button type="button">outside</button>
      <ComposerAddMenu {...props} />
    </I18nProvider>,
  );
  return props;
}

const plus = () => screen.getByRole("button", { name: "Add files and more" });
const items = (menu: HTMLElement): HTMLElement[] =>
  Array.from(menu.querySelectorAll<HTMLElement>('[role^="menuitem"]'));
const open = () => {
  fireEvent.click(plus());
  return screen.getByRole("menu");
};

afterEach(cleanup);

describe("ComposerAddMenu", () => {
  it("is a + button that opens a menu with the three options, focusing the first", () => {
    setup();
    expect(plus().getAttribute("aria-haspopup")).toBe("menu");
    expect(plus().getAttribute("aria-expanded")).toBe("false");
    const menu = open();
    expect(plus().getAttribute("aria-expanded")).toBe("true");
    const all = items(menu);
    expect(all.map((i) => i.textContent)).toEqual(["Upload image or file", "Plugins", "Create an image"]);
    expect(all.every((i) => i.querySelector("svg") !== null)).toBe(true);
    expect(document.activeElement).toBe(all[0]);
  });

  it("each option runs its action and closes the menu", () => {
    const props = setup();
    fireEvent.click(within(open()).getByRole("menuitem", { name: "Upload image or file" }));
    expect(props.onUpload).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(within(open()).getByRole("menuitem", { name: "Plugins" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Add or manage plugins" }));
    expect(props.plugins.onOpen).toHaveBeenCalledWith(null);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(within(open()).getByRole("menuitemcheckbox", { name: "Create an image" }));
    expect(props.onToggleImage).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("arrow keys move between the options; Escape closes and returns focus to +", () => {
    setup();
    const menu = open();
    const all = items(menu);
    fireEvent.keyDown(menu, { key: "ArrowDown" });
    expect(document.activeElement).toBe(all[1]);
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    fireEvent.keyDown(menu, { key: "ArrowUp" });
    expect(document.activeElement).toBe(all[2]);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(plus());
  });

  it("a click outside closes the menu", () => {
    setup();
    open();
    fireEvent.mouseDown(screen.getByRole("button", { name: "outside" }));
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("Plugins opens its submenu on hover and the menu's arrows skip the submenu's items", () => {
    setup();
    const menu = open();
    const entry = within(menu).getByRole("menuitem", { name: "Plugins" });
    fireEvent.mouseEnter(entry.parentElement as HTMLElement);
    expect(entry.className).toContain("active");
    expect(screen.getByRole("menu", { name: "Plugins" })).toBeTruthy();
    entry.focus();
    fireEvent.keyDown(entry, { key: "ArrowDown" });
    expect(document.activeElement).toBe(within(menu).getByRole("menuitemcheckbox", { name: "Create an image" }));
  });

  it("in image mode: upload and plugins are off, Create an image is checked, and a chip turns the mode off", () => {
    const props = setup({ imageMode: true });
    const chip = screen.getByRole("button", { name: "Back to messages" });
    expect(chip.textContent).toContain("Create image");
    fireEvent.click(chip);
    expect(props.onToggleImage).toHaveBeenCalledTimes(1);
    const menu = open();
    expect(within(menu).getByRole("menuitem", { name: "Upload image or file" }).hasAttribute("disabled")).toBe(true);
    expect(within(menu).getByRole("menuitem", { name: "Plugins" }).hasAttribute("disabled")).toBe(true);
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Create an image" }).getAttribute("aria-checked")).toBe(
      "true",
    );
  });

  it("shows no chip outside image mode, and the + is disabled while busy", () => {
    setup({ disabled: true });
    expect(screen.queryByRole("button", { name: "Back to messages" })).toBeNull();
    expect(plus().hasAttribute("disabled")).toBe(true);
  });

  it("while a reply streams only the upload stays available", () => {
    setup({ uploadOnly: true });
    const menu = open();
    expect(within(menu).getByRole("menuitem", { name: "Upload image or file" }).hasAttribute("disabled")).toBe(false);
    expect(within(menu).getByRole("menuitem", { name: "Plugins" }).hasAttribute("disabled")).toBe(true);
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Create an image" }).hasAttribute("disabled")).toBe(true);
  });

  it("offers Save as plugin under Plugins when the chat has messages, off while a reply streams", () => {
    const onSavePlugin = vi.fn();
    setup({ onSavePlugin });
    const menu = open();
    expect(items(menu).map((i) => i.textContent)).toEqual([
      "Upload image or file",
      "Plugins",
      "Save as plugin",
      "Create an image",
    ]);
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Save as plugin" }));
    expect(onSavePlugin).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
    cleanup();
    setup({ onSavePlugin, uploadOnly: true });
    expect(within(open()).getByRole("menuitem", { name: "Save as plugin" }).hasAttribute("disabled")).toBe(true);
  });

  it("names everything in Spanish", () => {
    setup({}, "es");
    fireEvent.click(screen.getByRole("button", { name: "Añadir archivos y más" }));
    expect(items(screen.getByRole("menu")).map((i) => i.textContent)).toEqual([
      "Subir imagen o archivo",
      "Plugins",
      "Crear una imagen",
    ]);
  });
});
