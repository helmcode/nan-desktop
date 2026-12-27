// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { I18nProvider } from "../i18n";
import { stubPermission } from "../test/permission";
import { LevelChip } from "./LevelChip";
import { usePermissionLevel, type PermissionLevelState } from "./usePermissionLevel";

afterEach(cleanup);

function setup(permission: PermissionLevelState = stubPermission()) {
  render(
    <I18nProvider initial="en">
      <button type="button">outside</button>
      <LevelChip permission={permission} />
    </I18nProvider>,
  );
  return permission;
}

const chip = (level = "Automatic") => screen.getByRole("button", { name: `Permission level: ${level}` });
const popover = () => screen.getByRole("dialog", { name: "Permission level" });

function Live() {
  const permission = usePermissionLevel();
  return <LevelChip permission={permission} />;
}

describe("composer permission chip", () => {
  it("renders nothing until the level is known", () => {
    setup(stubPermission(null));
    expect(screen.queryByRole("button", { name: /Permission level/ })).toBeNull();
  });

  it("opens the three levels and focuses the current one", () => {
    setup();
    expect(chip().getAttribute("aria-haspopup")).toBe("dialog");
    fireEvent.click(chip());
    expect(chip().getAttribute("aria-expanded")).toBe("true");
    expect(chip().getAttribute("aria-controls")).toBe(popover().id);
    expect(within(popover()).getAllByRole("radio")).toHaveLength(3);
    expect(document.activeElement).toBe(within(popover()).getByRole("radio", { name: "Automatic" }));
  });

  it("names the levels once, through the popover", () => {
    setup();
    fireEvent.click(chip());
    const group = within(popover()).getByRole("radiogroup");
    expect(group.getAttribute("aria-label")).toBeNull();
    expect(group.getAttribute("aria-labelledby")).toBeNull();
  });

  it("closes and returns focus to the chip once the core answers", async () => {
    const permission = setup();
    fireEvent.click(chip());
    await act(async () => {
      fireEvent.click(within(popover()).getByRole("radio", { name: "Ask" }));
    });
    expect(permission.choose).toHaveBeenCalledWith("ask");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(chip());
  });

  it("stays open with an alert when the change fails", async () => {
    setup(stubPermission("automatic", { failed: true, choose: vi.fn(async () => false) }));
    fireEvent.click(chip());
    await act(async () => {
      fireEvent.click(within(popover()).getByRole("radio", { name: "Full access" }));
    });
    expect(screen.queryByRole("dialog")).not.toBeNull();
    expect(within(popover()).getByRole("alert").textContent).toBe(
      "Could not change the permission level. Try again.",
    );
  });

  it("clears the failed change when the popover closes (real hook)", async () => {
    resetTauri({
      permissions_get_level: () => "automatic",
      permissions_set_level: () => {
        throw { kind: "io", message: "disk" };
      },
    });
    render(
      <I18nProvider initial="en">
        <Live />
      </I18nProvider>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "Permission level: Automatic" }));
    await act(async () => {
      fireEvent.click(within(popover()).getByRole("radio", { name: "Ask" }));
    });
    expect(within(popover()).getByRole("alert").textContent).toBe(
      "Could not change the permission level. Try again.",
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(chip());
    expect(within(popover()).queryByRole("alert")).toBeNull();
  });

  it("closes on Escape, a click outside, or focus leaving the chip", () => {
    setup();
    fireEvent.click(chip());
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(chip());

    fireEvent.click(chip());
    fireEvent.mouseDown(screen.getByRole("button", { name: "outside" }));
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(chip());
    const ask = within(popover()).getByRole("radio", { name: "Ask" });
    fireEvent.focusOut(ask, { relatedTarget: within(popover()).getByRole("radio", { name: "Full access" }) });
    expect(screen.queryByRole("dialog")).not.toBeNull();
    fireEvent.focusOut(ask, { relatedTarget: null });
    expect(screen.queryByRole("dialog")).not.toBeNull();
    fireEvent.focusOut(ask, { relatedTarget: screen.getByRole("button", { name: "outside" }) });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("ignores clicks while a change is on its way, without losing focus", () => {
    setup(stubPermission("automatic", { busy: true }));
    chip().focus();
    expect(chip().getAttribute("aria-disabled")).toBe("true");
    expect((chip() as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(chip());
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(chip());
  });

  it("returns focus to the chip after a slow core answers (real hook)", async () => {
    let settle: (level: string) => void = () => {};
    resetTauri({
      permissions_get_level: () => "automatic",
      permissions_set_level: () =>
        new Promise((resolve) => {
          settle = resolve;
        }),
    });
    render(
      <I18nProvider initial="en">
        <Live />
      </I18nProvider>,
    );
    fireEvent.click(await screen.findByRole("button", { name: "Permission level: Automatic" }));
    const ask = within(popover()).getByRole("radio", { name: "Ask" });
    ask.focus();
    fireEvent.click(ask);
    await waitFor(() => expect(invokedWith("permissions_set_level")).toEqual([{ level: "ask" }]));
    expect(chip().getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(ask);
    await act(async () => {
      settle("ask");
    });
    const settled = await screen.findByRole("button", { name: "Permission level: Ask" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(settled.getAttribute("aria-disabled")).toBeNull();
    expect(document.activeElement).toBe(settled);
  });
});
