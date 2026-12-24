// The focus stays in the dialog, also while it works with every control off.

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Tabs } from "../plugins/Tabs";
import { useDialogFocus } from "./useDialogFocus";

function Box({ busy, more = false, tabs = false }: { busy: boolean; more?: boolean; tabs?: boolean }) {
  const ref = useDialogFocus<HTMLDivElement>(undefined, busy);
  return (
    <div ref={ref} role="dialog">
      {tabs && (
        <Tabs
          label="Tabs"
          tabs={[
            { key: "a", text: "A" },
            { key: "b", text: "B" },
          ]}
          active="b"
          disabled={busy}
          onPick={() => {}}
        >
          {null}
        </Tabs>
      )}
      <button disabled={busy}>First</button>
      {more && (
        <details>
          <summary>More</summary>
          <button>Inside</button>
        </details>
      )}
    </div>
  );
}

/** Whether the dialog handled the key itself. */
function tab(shiftKey = false): boolean {
  return !fireEvent.keyDown(document.activeElement ?? document.body, { key: "Tab", shiftKey });
}

afterEach(cleanup);

describe("useDialogFocus", () => {
  it("goes round the controls that can be seen", () => {
    render(<Box busy={false} more />);
    const [first, more] = [screen.getByText("First"), screen.getByText("More")];
    expect(document.activeElement).toBe(first);
    expect(tab(true)).toBe(true);
    expect(document.activeElement).toBe(more);
    expect(tab()).toBe(true);
    expect(document.activeElement).toBe(first);
  });

  it("starts and ends on the picked tab, the one that Tab reaches", () => {
    render(<Box busy={false} tabs />);
    const picked = screen.getByRole("tab", { name: "B" });
    expect(document.activeElement).toBe(picked);
    expect(tab(true)).toBe(true);
    expect(document.activeElement).toBe(screen.getByText("First"));
    expect(tab()).toBe(true);
    expect(document.activeElement).toBe(picked);
  });

  it.each([
    ["buttons", false, "First"],
    ["tabs", true, "B"],
  ])("holds the focus while every control is disabled: %s", (_, tabs, first) => {
    const { rerender } = render(<Box busy={false} tabs={tabs} />);
    rerender(<Box busy tabs={tabs} />);
    const dialog = screen.getByRole("dialog");
    for (const back of [false, true]) {
      expect(document.activeElement).toBe(dialog);
      expect(tab(back)).toBe(true);
    }
    rerender(<Box busy={false} tabs={tabs} />);
    expect(document.activeElement).toBe(screen.getByText(first));
  });
});
