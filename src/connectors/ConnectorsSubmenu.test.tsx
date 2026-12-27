// @vitest-environment jsdom
// The "Connectors" entry of the composer's "+" menu.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { ComposerAddMenu } from "../composer/ComposerAddMenu";
import { I18nProvider } from "../i18n";
import { EMPTY_VIEW } from "../skills/team";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { connector, snapshot } from "./testData";
import type { Snapshot } from "./types";

let current: Snapshot;

beforeEach(() => {
  current = snapshot({
    connectors: [
      connector(),
      connector({ id: "c2", name: "mail", origin: "org", owner: false, enabled: false, status: { state: "off" } }),
      connector({ id: "c3", name: "Wiki", origin: "shared", owner: false, status: { state: "needs_authorization" } }),
      connector({
        id: "c4",
        name: "Tracker",
        status: { state: "error", reason: "unreachable" },
      }),
    ],
  });
  resetTauri({
    connectors_list: () => current,
    connectors_change: () => current,
  });
});

afterEach(cleanup);

function setup(withConnectors = true) {
  const onManageConnectors = vi.fn();
  render(
    <I18nProvider initial="en">
      <ComposerAddMenu
        imageMode={false}
        skills={{ skills: [], team: EMPTY_VIEW, onConnected: vi.fn(), onCreate: vi.fn(), onManage: vi.fn() }}
        disabled={false}
        uploadOnly={false}
        onUpload={vi.fn()}
        onToggleImage={vi.fn()}
        onManageConnectors={withConnectors ? onManageConnectors : undefined}
      />
    </I18nProvider>,
  );
  fireEvent.click(screen.getByRole("button", { name: "Add files and more" }));
  return onManageConnectors;
}

async function expand(): Promise<HTMLElement> {
  fireEvent.click(screen.getByRole("menuitem", { name: "Connectors" }));
  return screen.findByRole("menu", { name: "Connectors" });
}

describe("the Connectors submenu", () => {
  it("is absent without a way to manage connectors, and loads nothing until expanded", () => {
    setup(false);
    expect(screen.queryByRole("menuitem", { name: "Connectors" })).toBeNull();
    cleanup();
    setup();
    expect(screen.getByRole("menuitem", { name: "Connectors" }).getAttribute("aria-expanded")).toBe("false");
    expect(invokedWith("connectors_list")).toHaveLength(0);
  });

  it("lists every visible connector with its switch, origin and status", async () => {
    setup();
    const menu = await expand();
    await within(menu).findByRole("menuitemcheckbox", { name: /Docs/ });
    const docs = within(menu).getByRole("menuitemcheckbox", { name: /Docs/ });
    expect(docs.getAttribute("aria-checked")).toBe("true");
    const mail = within(menu).getByRole("menuitemcheckbox", { name: /mail/ });
    expect(mail.getAttribute("aria-checked")).toBe("false");
    expect(mail.textContent).toContain("Organization");
    expect(mail.textContent).toContain("M");
    expect(within(menu).getByRole("menuitemcheckbox", { name: /Wiki/ }).textContent).toContain("Shared");
    expect(within(menu).getByRole("menuitem", { name: "Wiki: Needs authorization" })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Tracker: Can't connect" })).toBeTruthy();
  });

  it("locks the unauthorized no-auth switch off and keeps the settings shortcut available", async () => {
    current = snapshot({
      connectors: [connector({ auth: "none", status: { state: "needs_authorization" } })],
    });
    const manage = setup();
    const menu = await expand();
    const docs = await within(menu).findByRole("menuitemcheckbox", { name: /Docs/ });
    expect(docs.getAttribute("aria-checked")).toBe("false");
    expect(docs).toHaveProperty("disabled", true);
    docs.click();
    expect(invokedWith("connectors_change")).toEqual([]);
    expect(invokedWith("connectors_authorize")).toEqual([]);
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Docs: Needs authorization" }));
    expect(manage).toHaveBeenCalledOnce();
  });

  it("shows an unauthorized automatic connector off, and its switch opens the browser to authorize it", async () => {
    current = snapshot({
      connectors: [connector({ name: "Notes", auth: "automatic", status: { state: "needs_authorization" } })],
    });
    resetTauri({ connectors_list: () => current, connectors_authorize: () => new Promise(() => undefined) });
    setup();
    const menu = await expand();
    const notes = await within(menu).findByRole("menuitemcheckbox", { name: /Notes/ });
    expect(notes.getAttribute("aria-checked")).toBe("false");
    expect(within(menu).queryByRole("menuitem", { name: "Notes: Authorize" })).toBeNull();
    fireEvent.click(notes);
    await waitFor(() => expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c1" } }]));
    expect(invokedWith("connectors_change")).toEqual([]);
    expect(await screen.findByText("Waiting for you to finish in the browser…")).toBeTruthy();
  });

  it("opens on hover and closes after the pointer stays outside", async () => {
    setup();
    const entry = screen.getByRole("menuitem", { name: "Connectors" });
    fireEvent.mouseEnter(entry.parentElement ?? entry);
    const menu = await screen.findByRole("menu", { name: "Connectors" });
    expect(entry.getAttribute("aria-expanded")).toBe("true");
    await within(menu).findByRole("menuitemcheckbox", { name: /Docs/ });
    fireEvent.mouseLeave(entry.parentElement ?? entry);
    expect(screen.getByRole("menu", { name: "Connectors" })).toBe(menu);
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Connectors" })).toBeNull());
  });

  it("shows the logo of a catalog service, and the initial otherwise", async () => {
    current = snapshot({
      connectors: [connector({ name: "My Notion", url: "https://mcp.notion.com/mcp/" }), connector({ id: "c2", name: "mail" })],
    });
    setup();
    const menu = await expand();
    const notion = await within(menu).findByRole("menuitemcheckbox", { name: /My Notion/ });
    expect(notion.querySelector("img.connector-menu-logo")).not.toBeNull();
    const mail = within(menu).getByRole("menuitemcheckbox", { name: /mail/ });
    expect(mail.querySelector("img")).toBeNull();
    expect(mail.textContent).toContain("M");
  });

  it("opens beside the menu with the keyboard, and Arrow Left goes back", async () => {
    setup();
    const entry = screen.getByRole("menuitem", { name: "Connectors" });
    entry.focus();
    fireEvent.keyDown(entry, { key: "ArrowRight" });
    const menu = await screen.findByRole("menu", { name: "Connectors" });
    expect(menu.className).toContain("submenu-flyout");
    const docs = await within(menu).findByRole("menuitemcheckbox", { name: /Docs/ });
    await waitFor(() => expect(document.activeElement).toBe(docs));
    fireEvent.keyDown(docs, { key: "ArrowDown" });
    expect(document.activeElement).toBe(within(menu).getByRole("menuitemcheckbox", { name: /mail/ }));
    fireEvent.keyDown(document.activeElement ?? docs, { key: "ArrowLeft" });
    expect(screen.queryByRole("menu", { name: "Connectors" })).toBeNull();
    expect(document.activeElement).toBe(entry);
    expect(entry.getAttribute("aria-expanded")).toBe("false");
  });

  it("turns a connector on or off without closing the menu", async () => {
    setup();
    const menu = await expand();
    fireEvent.click(await within(menu).findByRole("menuitemcheckbox", { name: /mail/ }));
    await waitFor(() =>
      expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "set_enabled", id: "c2", enabled: true } }]),
    );
    expect(screen.getByRole("menu", { name: "Connectors" })).toBeTruthy();
  });

  it("opens Settings from a status and from Manage connectors", async () => {
    const onManage = setup();
    const menu = await expand();
    fireEvent.click(await within(menu).findByRole("menuitem", { name: "Wiki: Needs authorization" }));
    expect(onManage).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Add files and more" }));
    fireEvent.click(within(await expand()).getByRole("menuitem", { name: "Manage connectors" }));
    expect(onManage).toHaveBeenCalledTimes(2);
  });

  it("opens the add dialog over the window", async () => {
    setup();
    const menu = await expand();
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Add connector" }));
    expect(screen.queryByRole("menu")).toBeNull();
    expect(await screen.findByRole("dialog", { name: "Add connector" })).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Cancel" })[0]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says how the connector added from the menu connected, until Done", async () => {
    resetTauri({
      connectors_list: () => current,
      connectors_save: () => ({
        result: "saved",
        id: "c9",
        test: { state: "connected", tools: [{ name: "a", title: null, description: null }] },
      }),
    });
    setup();
    fireEvent.click(within(await expand()).getByRole("menuitem", { name: "Add connector" }));
    fireEvent.change(await screen.findByRole("textbox", { name: "Name" }), { target: { value: "Notes" } });
    fireEvent.change(screen.getByRole("textbox", { name: /Server URL/ }), {
      target: { value: "https://notes.example/mcp" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect((await screen.findByText("Notes: Connected · 1 tool")).getAttribute("role")).toBe("status");
    const done = screen.getByRole("button", { name: "Done" });
    expect(document.activeElement).toBe(done);
    fireEvent.click(done);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("authorizes an automatic connector from its switch in a dialog that outlives the menu", async () => {
    current = snapshot({
      connectors: [connector({ id: "c5", name: "Notes", auth: "automatic", status: { state: "needs_authorization" } })],
    });
    resetTauri({
      connectors_list: () => current,
      connectors_authorize: () => ({ result: "rejected" }),
    });
    const onManage = setup();
    const menu = await expand();
    fireEvent.click(await within(menu).findByRole("menuitemcheckbox", { name: /Notes/ }));
    expect(screen.queryByRole("menu")).toBeNull();
    const dialog = screen.getByRole("dialog", { name: "Authorize" });
    expect(await within(dialog).findByText("The server did not authorize the app.")).toBeTruthy();
    expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c5" } }]);
    expect(onManage).not.toHaveBeenCalled();
  });

  it("leads to the client ID in Advanced when the server does not register apps", async () => {
    current = snapshot({
      connectors: [connector({ id: "c5", name: "Notes", auth: "automatic", status: { state: "needs_authorization" } })],
    });
    resetTauri({
      connectors_list: () => current,
      connectors_authorize: () => ({ result: "no_registration" }),
    });
    setup();
    const menu = await expand();
    fireEvent.click(await within(menu).findByRole("menuitemcheckbox", { name: /Notes/ }));
    const dialog = screen.getByRole("dialog");
    expect(await within(dialog).findByRole("heading", { name: "Edit connector" })).toBeTruthy();
    expect(within(dialog).getByText(/Set an OAuth client ID in Advanced/)).toBeTruthy();
    expect(within(dialog).getByLabelText(/OAuth client ID/)).toBeTruthy();
  });

  it("waits for the browser in the dialog, where it can be cancelled", async () => {
    current = snapshot({
      connectors: [connector({ id: "c5", name: "Notes", auth: "automatic", status: { state: "needs_authorization" } })],
    });
    resetTauri({
      connectors_list: () => current,
      connectors_authorize: () => new Promise(() => undefined),
      connectors_authorize_cancel: () => null,
    });
    setup();
    fireEvent.click(await within(await expand()).findByRole("menuitemcheckbox", { name: /Notes/ }));
    const dialog = screen.getByRole("dialog");
    expect(await within(dialog).findByRole("status")).toBeTruthy();
    const [, cancel] = within(dialog).getAllByRole("button", { name: "Cancel" });
    fireEvent.click(cancel);
    expect(invokedWith("connectors_authorize_cancel")).toEqual([{ request: { id: "c5" } }]);
  });

  it("shows the empty state and the tool warning", async () => {
    current = snapshot({ connectors: [], enabled_tools: 41 });
    setup();
    const menu = await expand();
    expect(await within(menu).findByText("You have no connectors yet.")).toBeTruthy();
    expect(within(menu).getByRole("note").textContent).toContain("41 tools are on");
  });
});
