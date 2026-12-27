// @vitest-environment jsdom
// The shared submenu of the composer's "+" menu: an entry that opens a
// flyout by hover, click or Arrow Right, arrow keys inside it, and the
// switch item its lists are made of.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Submenu, SubmenuAction, SubmenuNote, SubmenuSeparator, SubmenuSwitch } from "./Submenu";

afterEach(cleanup);

function setup(onFirst = vi.fn(), onAction = vi.fn()) {
  const rendered = vi.fn();
  const { unmount } = render(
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
  return { rendered, unmount };
}

const entry = () => screen.getByRole("menuitem", { name: "Things" });
const flyout = () => screen.queryByRole("menu", { name: "Things" });
function advance(ms: number) {
  act(() => {
    vi.advanceTimersByTime(ms);
  });
}

function setupSiblings() {
  render(
    <div role="menu">
      <Submenu icon={null} label="Things">
        {() => <SubmenuNote>First list</SubmenuNote>}
      </Submenu>
      <button type="button" role="menuitem">Other action</button>
      <Submenu icon={null} label="More">
        {() => <SubmenuNote>Second list</SubmenuNote>}
      </Submenu>
    </div>,
  );
  return screen.getByRole("menuitem", { name: "More" });
}

describe("Submenu", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders its list only once opened and closes after the pointer stays outside", () => {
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
    advance(200);
    expect(flyout()).not.toBeNull();
    advance(100);
    expect(flyout()).toBeNull();
  });

  it("keeps the same flyout open when the pointer reaches it during the grace period", () => {
    const onFirst = vi.fn();
    setup(onFirst);
    fireEvent.mouseEnter(entry());
    const menu = screen.getByRole("menu", { name: "Things" });
    fireEvent.mouseLeave(entry());
    advance(200);
    fireEvent.mouseEnter(menu);
    advance(300);
    expect(flyout()).toBe(menu);
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /First/ }));
    expect(onFirst).toHaveBeenCalledOnce();
  });

  it("switches immediately to a sibling even when crossing another row", () => {
    const sibling = setupSiblings();
    fireEvent.mouseEnter(entry());
    fireEvent.mouseLeave(entry(), { relatedTarget: screen.getByRole("menuitem", { name: "Other action" }) });
    advance(100);
    expect(flyout()).not.toBeNull();
    fireEvent.mouseEnter(sibling);
    expect(flyout()).toBeNull();
    const more = screen.getByRole("menu", { name: "More" });
    advance(300);
    expect(screen.getByRole("menu", { name: "More" })).toBe(more);
  });

  it("only opens the last entry when both hover events arrive before a render", () => {
    const sibling = setupSiblings();
    act(() => {
      fireEvent.mouseEnter(entry());
      fireEvent.mouseLeave(entry(), { relatedTarget: sibling });
    });
    expect(screen.getByRole("menu", { name: "More" })).toBeTruthy();
    expect(flyout()).toBeNull();
  });

  it("clears the pending close on unmount", () => {
    const { unmount } = setup();
    fireEvent.mouseEnter(entry());
    fireEvent.mouseLeave(entry());
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("a click toggles it, and a click-opened flyout closes when the pointer leaves", () => {
    setup();
    fireEvent.click(entry());
    expect(flyout()).not.toBeNull();
    fireEvent.click(entry());
    expect(flyout()).toBeNull();
    fireEvent.click(entry());
    fireEvent.mouseLeave(entry().parentElement as HTMLElement);
    advance(300);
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
    advance(300);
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
