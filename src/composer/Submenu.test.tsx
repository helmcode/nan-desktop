// @vitest-environment jsdom
// The shared submenu of the composer's "+" menu: an entry that opens a
// flyout by hover, click or Arrow Right, arrow keys inside it, and the
// switch item its lists are made of.
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Submenu, SubmenuAction, SubmenuNote, SubmenuSeparator, SubmenuSwitch } from "./Submenu";

afterEach(cleanup);

function setup(onFirst = vi.fn(), onAction = vi.fn()) {
  const rendered = vi.fn();
  render(
    <div role="menu">
      <Submenu icon={<svg data-testid="entry-icon" />} label="Things">
        {(focusFirst) => {
          rendered(focusFirst);
          return (
            <>
              <SubmenuSwitch
                icon={<svg data-testid="row-icon" />}
                label="First"
                detail="Needs attention"
                aside="Team"
                on
                autoFocus={focusFirst}
                onClick={onFirst}
              />
              <SubmenuSwitch label="Second" on={false} onClick={vi.fn()} />
              <SubmenuNote>Nothing else</SubmenuNote>
              <SubmenuSeparator />
              <SubmenuAction icon={<svg />} label="Manage" onClick={onAction} />
            </>
          );
        }}
      </Submenu>
    </div>,
  );
  return { rendered };
}

const entry = () => screen.getByRole("menuitem", { name: "Things" });
const flyout = () => screen.queryByRole("menu", { name: "Things" });

describe("Submenu", () => {
  it("renders its list only once opened, and hover opens and closes it", () => {
    const { rendered } = setup();
    expect(entry().getAttribute("aria-haspopup")).toBe("menu");
    expect(entry().getAttribute("aria-expanded")).toBe("false");
    expect(flyout()).toBeNull();
    expect(rendered).not.toHaveBeenCalled();
    const root = entry().parentElement as HTMLElement;
    fireEvent.mouseEnter(root);
    expect(entry().getAttribute("aria-expanded")).toBe("true");
    expect(flyout()).not.toBeNull();
    expect(rendered).toHaveBeenLastCalledWith(false);
    fireEvent.mouseLeave(root);
    expect(flyout()).toBeNull();
  });

  it("a click toggles it, and a click-opened flyout closes when the pointer leaves", () => {
    setup();
    fireEvent.click(entry());
    expect(flyout()).not.toBeNull();
    fireEvent.click(entry());
    expect(flyout()).toBeNull();
    fireEvent.click(entry());
    fireEvent.mouseLeave(entry().parentElement as HTMLElement);
    expect(flyout()).toBeNull();
  });

  it("Arrow Right opens it focusing the first item, arrows move, Arrow Left goes back to the entry", () => {
    const { rendered } = setup();
    entry().focus();
    fireEvent.keyDown(entry(), { key: "ArrowRight" });
    expect(rendered).toHaveBeenLastCalledWith(true);
    const first = screen.getByRole("menuitemcheckbox", { name: /First/ });
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByRole("menuitemcheckbox", { name: /Second/ }));
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowDown" });
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Manage" }));
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowDown" });
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(first, { key: "ArrowUp" });
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Manage" }));
    // Pointer leaving does not close a flyout opened by keyboard.
    fireEvent.mouseLeave(entry().parentElement as HTMLElement);
    expect(flyout()).not.toBeNull();
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowLeft" });
    expect(flyout()).toBeNull();
    expect(document.activeElement).toBe(entry());
  });

  it("a disabled entry does not open", () => {
    render(
      <Submenu icon={null} label="Off" disabled>
        {() => <SubmenuNote>never</SubmenuNote>}
      </Submenu>,
    );
    const off = screen.getByRole("menuitem", { name: "Off" }) as HTMLButtonElement;
    expect(off.disabled).toBe(true);
    fireEvent.mouseEnter(off.parentElement as HTMLElement);
    expect(screen.queryByText("never")).toBeNull();
  });
});

describe("SubmenuSwitch", () => {
  it("is a menu checkbox with its icon, label, detail and aside, and runs its handler", () => {
    const onFirst = vi.fn();
    setup(onFirst);
    fireEvent.click(entry());
    const first = screen.getByRole("menuitemcheckbox", { name: /First/ });
    expect(first.getAttribute("aria-checked")).toBe("true");
    expect(first.textContent).toContain("Needs attention");
    expect(first.textContent).toContain("Team");
    expect(first.querySelector('[data-testid="row-icon"]')).not.toBeNull();
    expect(first.querySelector(".submenu-switch.on")).not.toBeNull();
    const second = screen.getByRole("menuitemcheckbox", { name: /Second/ });
    expect(second.getAttribute("aria-checked")).toBe("false");
    expect(second.querySelector(".submenu-switch.on")).toBeNull();
    fireEvent.click(first);
    expect(onFirst).toHaveBeenCalledTimes(1);
  });

  it("a busy switch says so and ignores clicks", () => {
    const onClick = vi.fn();
    render(<SubmenuSwitch label="Busy" on busy onClick={onClick} />);
    const busy = screen.getByRole("menuitemcheckbox", { name: "Busy" });
    expect(busy.getAttribute("aria-busy")).toBe("true");
    fireEvent.click(busy);
    expect(onClick).not.toHaveBeenCalled();
  });
});
