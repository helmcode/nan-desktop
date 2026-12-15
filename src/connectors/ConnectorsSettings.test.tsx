// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { I18nProvider } from "../i18n";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { ConnectorsSettings } from "./ConnectorsSettings";
import type { Snapshot } from "./types";
import { connector, snapshot } from "./testData";

let current: Snapshot;

beforeEach(() => {
  current = snapshot();
  resetTauri({
    connectors_list: () => current,
    connectors_change: () => current,
    connectors_save: () => ({
      result: "saved",
      id: "c2",
      test: {
        state: "connected",
        tools: [{ name: "a", title: null, description: null }],
      },
    }),
  });
});

afterEach(() => cleanup());

function renderSection(locale: "en" | "es" = "en") {
  const onBack = vi.fn();
  render(
    <I18nProvider initial={locale}>
      <ConnectorsSettings onBack={onBack} />
    </I18nProvider>,
  );
  return { onBack };
}

async function card(name = "Docs") {
  return (await screen.findByText(name)).closest("li") as HTMLElement;
}

describe("ConnectorsSettings", () => {
  it("distinguishes active tools from the full listing on a collapsed card", async () => {
    current = snapshot({
      connectors: [connector(), connector({ id: "c9", name: "Team", origin: "org", owner: false })],
    });
    renderSection();
    const docs = await card();
    expect(within(docs).getByText("Connected · 2 tools")).toBeTruthy();
    expect(within(docs).getByText("1 active tool").tagName).toBe("SUMMARY");
    expect(screen.queryByText("Team")).toBeNull();
  });

  it("labels the enabled subset in Spanish at the tool warning limit", async () => {
    const tools = Array.from({ length: 41 }, (_, index) => ({
      name: `tool_${index}`, title: null, description: null, enabled: index !== 0,
    }));
    current = snapshot({ connectors: [connector({ tools })], enabled_tools: 40 });
    renderSection("es");
    const docs = await card();
    expect(within(docs).getByText("Conectado · 41 herramientas")).toBeTruthy();
    expect(within(docs).getByText("40 herramientas activas")).toBeTruthy();
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("shows why a connector is not connected and offers Reconnect", async () => {
    current = snapshot({
      connectors: [
        connector({
          status: { state: "error", reason: "credentials_rejected" },
        }),
      ],
    });
    renderSection();
    const docs = await card();
    expect(within(docs).getByText("The server rejected the credentials.")).toBeTruthy();
    fireEvent.click(within(docs).getByRole("button", { name: "Reconnect" }));
    await waitFor(() =>
      expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "reconnect", id: "c1" } }]),
    );
  });

  it("sends switch, tool, refresh and sign out changes", async () => {
    renderSection();
    const docs = await card();
    fireEvent.click(within(docs).getByRole("switch", { name: "Use Docs" }));
    fireEvent.click(within(docs).getByRole("switch", { name: "Use the fetch tool" }));
    fireEvent.click(within(docs).getByRole("button", { name: "Refresh tools" }));
    fireEvent.click(within(docs).getByRole("button", { name: "Sign out" }));
    await waitFor(() => expect(invokedWith("connectors_change")).toHaveLength(4));
    expect(invokedWith("connectors_change").map((args) => args?.change)).toEqual([
      { kind: "set_enabled", id: "c1", enabled: false },
      { kind: "set_tool", id: "c1", tool: "fetch", enabled: true },
      { kind: "refresh_tools", id: "c1" },
      { kind: "sign_out", id: "c1" },
    ]);
  });

  it("locks a connector with no authentication off when the server requires authorization", async () => {
    current = snapshot({
      connectors: [connector({ auth: "none", status: { state: "needs_authorization" } })],
    });
    renderSection();
    const docs = await card();
    const toggle = within(docs).getByRole("switch", { name: "Use Docs" });
    expect(toggle).toHaveProperty("checked", false);
    expect(toggle).toHaveProperty("disabled", true);
    expect(within(docs).getByText("Edit this connector to change its authentication method.")).toBeTruthy();
    expect(within(docs).queryByRole("button", { name: "Reconnect" })).toBeNull();
    toggle.click();
    expect(invokedWith("connectors_change")).toEqual([]);
    expect(invokedWith("connectors_authorize")).toEqual([]);
  });

  it("shows an unauthorized automatic connector off, and its switch authorizes it", async () => {
    current = snapshot({
      connectors: [connector({ auth: "automatic", status: { state: "needs_authorization" } })],
    });
    resetTauri({
      connectors_list: () => current,
      connectors_authorize: () => ({ result: "authorized" }),
    });
    renderSection();
    const docs = await card();
    expect(within(docs).queryByRole("button", { name: "Authorize" })).toBeNull();
    const toggle = within(docs).getByRole("switch", { name: "Use Docs" });
    expect(toggle).toHaveProperty("checked", false);
    fireEvent.click(toggle);
    await waitFor(() => expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c1" } }]));
    expect(invokedWith("connectors_change")).toEqual([]);
  });

  it("shows no permission selector", async () => {
    renderSection();
    const docs = await card();
    expect(within(docs).queryByRole("radiogroup")).toBeNull();
    expect(screen.queryByRole("radiogroup")).toBeNull();
    expect(screen.queryByRole("radio")).toBeNull();
  });

  it("asks before deleting in a dialog that Escape and Cancel dismiss", async () => {
    renderSection();
    const docs = await card();
    const remove = within(docs).getByRole("button", { name: "Delete" });
    remove.focus();
    fireEvent.click(remove);
    let confirm = screen.getByRole("alertdialog", { name: "Delete" });
    expect(within(confirm).getByText(/Delete Docs\? Its saved credentials are removed too/)).toBeTruthy();
    expect(document.activeElement).toBe(within(confirm).getByRole("button", { name: "Cancel" }));
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(document.activeElement).toBe(remove);
    fireEvent.click(remove);
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Cancel" }));
    expect(invokedWith("connectors_change")).toEqual([]);
    fireEvent.click(remove);
    confirm = screen.getByRole("alertdialog");
    fireEvent.click(within(confirm).getByRole("button", { name: "Delete" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await waitFor(() => expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "delete", id: "c1" } }]));
  });

  it("warns above the tool limit", async () => {
    current = snapshot({ enabled_tools: 41 });
    renderSection();
    expect(await screen.findByText(/41 tools are on\. Above 40/)).toBeTruthy();
  });

  it("adds a connector and reports its tools", async () => {
    current = snapshot({ connectors: [] });
    renderSection();
    expect(await screen.findByText("You have no connectors yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add connector" }));
    const dialog = screen.getByRole("dialog", { name: "Add connector" });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Name" }), {
      target: { value: "Wiki" },
    });
    fireEvent.change(within(dialog).getByRole("textbox", { name: /Server URL/ }), {
      target: { value: "https://wiki.example/mcp" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    expect(await screen.findByText("Wiki: Connected · 1 tool")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("clears the connection notice when the saved connector is switched off", async () => {
    current = snapshot({ connectors: [connector({ id: "c2" })] });
    renderSection();
    const docs = await card();
    fireEvent.click(within(docs).getByRole("button", { name: "Edit" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Connect" }));
    await screen.findByText("Docs: Connected · 1 tool");
    current = snapshot({ connectors: [connector({ id: "c2", enabled: false, status: { state: "off" } })] });
    fireEvent.click(within(docs).getByRole("switch", { name: "Use Docs" }));
    await within(docs).findByText("Off");
    expect(screen.queryByText("Docs: Connected · 1 tool")).toBeNull();
  });

  it("opens Edit with the connector's settings", async () => {
    renderSection();
    const docs = await card();
    const edit = within(docs).getByRole("button", { name: "Edit" });
    expect(edit.textContent).toBe("");
    expect(edit.getAttribute("title")).toBe("Edit");
    expect(within(docs).getByRole("button", { name: "Delete" }).textContent).toBe("");
    fireEvent.click(edit);
    const dialog = screen.getByRole("dialog", { name: "Edit connector" });
    expect(within(dialog).getByRole("textbox", { name: "Name" })).toHaveProperty("value", "Docs");
  });

  it("authorizes an automatic connector from its switch and reports how it ended", async () => {
    current = snapshot({
      connectors: [connector({ auth: "automatic", status: { state: "needs_authorization" } })],
    });
    resetTauri({
      connectors_list: () => current,
      connectors_authorize: () => ({ result: "timed_out" }),
    });
    renderSection();
    const docs = await card();
    expect(within(docs).queryByText(/authorization expired/)).toBeNull();
    expect(within(docs).queryByRole("button", { name: "Reconnect" })).toBeNull();
    expect(invokedWith("connectors_authorize")).toEqual([]);
    fireEvent.click(within(docs).getByRole("switch", { name: "Use Docs" }));
    expect(await within(docs).findByText("Authorization took too long. Try again.")).toBeTruthy();
    expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c1" } }]);
  });

  it("offers Authorize again on a connected automatic connector and cancels the wait", async () => {
    current = snapshot({ connectors: [connector({ auth: "automatic" })] });
    let finish: () => void = () => undefined;
    resetTauri({
      connectors_list: () => current,
      connectors_authorize: () =>
        new Promise((resolve) => {
          finish = () => resolve({ result: "cancelled" });
        }),
      connectors_authorize_cancel: () => {
        finish();
        return null;
      },
    });
    renderSection();
    const docs = await card();
    fireEvent.click(within(docs).getByRole("button", { name: "Authorize again" }));
    expect(await within(docs).findByText("Waiting for you to finish in the browser…")).toBeTruthy();
    fireEvent.click(within(docs).getByRole("button", { name: "Cancel" }));
    expect(await within(docs).findByText("Authorization cancelled.")).toBeTruthy();
    expect(invokedWith("connectors_authorize_cancel")).toEqual([{ request: { id: "c1" } }]);
  });

  it("closes the dialog with a notice once a new connector is authorized", async () => {
    current = snapshot({ connectors: [] });
    resetTauri({
      connectors_list: () => current,
      connectors_save: () => ({ result: "saved", id: "c2", test: { state: "needs_authorization" } }),
      connectors_authorize: () => ({ result: "authorized" }),
    });
    renderSection();
    await screen.findByText("You have no connectors yet.");
    fireEvent.click(screen.getByRole("button", { name: "Add connector" }));
    const dialog = screen.getByRole("dialog", { name: "Add connector" });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Name" }), { target: { value: "Wiki" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: /Server URL/ }), {
      target: { value: "https://wiki.example/mcp" },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Connect" }));
    fireEvent.click(await screen.findByRole("button", { name: "Continue in browser" }));
    expect(await screen.findByText("Wiki is authorized.")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says when the list cannot load", async () => {
    resetTauri({
      connectors_list: () => {
        throw new Error("boom");
      },
    });
    renderSection();
    expect(await screen.findByText("Could not load your connectors. Try again in a moment.")).toBeTruthy();
  });

  it("connects a catalog service straight to authorization, without the form", async () => {
    let authorized: () => void = () => undefined;
    resetTauri({
      connectors_list: () => current,
      connectors_save: () => ({ result: "saved", id: "c7", test: { state: "needs_authorization" } }),
      connectors_authorize: () =>
        new Promise((resolve) => {
          authorized = () => resolve({ result: "authorized" });
        }),
    });
    renderSection();
    const list = await screen.findByRole("list", { name: "Available connectors" });
    const notion = within(list).getByText("Notion").closest("li") as HTMLElement;
    fireEvent.click(within(notion).getByRole("button", { name: "Connect Notion" }));
    const dialog = await screen.findByRole("dialog", { name: "Authorize" });
    expect(within(dialog).queryByRole("textbox")).toBeNull();
    const [save] = invokedWith("connectors_save") as Array<{ request: { draft: { name: string; url: string } } }>;
    expect(save.request.draft).toMatchObject({ name: "Notion", url: "https://mcp.notion.com/mcp" });
    await waitFor(() => expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c7" } }]));
    expect(await within(dialog).findByText(/Waiting for you to finish in the browser/)).toBeTruthy();
    authorized();
    expect(await screen.findByText("Notion is authorized.")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it.each([
    ["Linear", "https://mcp.linear.app/mcp"],
    ["Sentry", "https://mcp.sentry.dev/mcp"],
  ])("fills the add form when %s can't connect directly from the catalog", async (name, url) => {
    resetTauri({
      connectors_list: () => current,
      connectors_save: () => ({ result: "failed", test: { state: "failed", reason: "unreachable" } }),
    });
    renderSection();
    const list = await screen.findByRole("list", { name: "Available connectors" });
    fireEvent.click(within(list).getByRole("button", { name: `Connect ${name}` }));
    const dialog = await screen.findByRole("dialog", { name: "Add connector" });
    expect(within(dialog).getByRole("textbox", { name: "Name" })).toHaveProperty("value", name);
    expect(within(dialog).getByRole("textbox", { name: /Server URL/ })).toHaveProperty("value", url);
  });

  it("shows each connector card with the logo of its service, or its initial", async () => {
    current = snapshot({
      connectors: [
        connector({ id: "c1", name: "Notion", url: "https://mcp.notion.com/mcp" }),
        connector({ id: "c2", name: "Docs", url: "https://docs.example.com/mcp" }),
      ],
    });
    resetTauri({ connectors_list: () => current });
    renderSection();
    const notion = (await screen.findByRole("switch", { name: "Use Notion" })).closest("li") as HTMLElement;
    expect(notion.querySelector("img.connector-menu-logo")?.getAttribute("src")).toMatch(/notion/);
    const docs = screen.getByRole("switch", { name: "Use Docs" }).closest("li") as HTMLElement;
    expect(docs.querySelector("img")).toBeNull();
    expect(docs.querySelector(".connector-letter")?.textContent).toBe("D");
  });

  it("shows the initial for services without a logo in the catalog and on saved cards", async () => {
    current = snapshot({ connectors: [connector({ name: "Pipedrive", url: "https://mcp.pipedrive.ai/mcp" })] });
    renderSection();
    const monday = await card("monday.com");
    expect(monday.querySelector("img")).toBeNull();
    expect(monday.querySelector(".connector-letter")?.textContent).toBe("M");
    const pipedrive = await card("Pipedrive");
    expect(pipedrive.querySelector("img")).toBeNull();
    expect(pipedrive.querySelector(".connector-letter")?.textContent).toBe("P");
  });

  it("shows the brand logo when available in the catalog", async () => {
    renderSection();
    const list = await screen.findByRole("list", { name: "Available connectors" });
    const notion = within(list).getByText("Notion").closest("li") as HTMLElement;
    expect(notion.querySelector("img.connector-logo")?.getAttribute("src")).toMatch(/notion/);
  });

  it("filters the catalog by name, company or description", async () => {
    renderSection();
    const list = await screen.findByRole("list", { name: "Available connectors" });
    const search = screen.getByRole("searchbox", { name: "Search connectors" });
    fireEvent.change(search, { target: { value: "google" } });
    const names = within(list)
      .getAllByRole("listitem")
      .map((item) => item.querySelector(".connector-catalog-name")?.textContent);
    expect(names).toEqual(["Gmail", "Google Drive", "Google Calendar", "Google Sheets", "Google Docs", "Google Analytics"]);
    fireEvent.change(search, { target: { value: "jira" } });
    expect(within(list).getByText("Atlassian")).toBeTruthy();
    fireEvent.change(search, { target: { value: "nothing like this" } });
    expect(within(list).queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.getByText("No connectors match your search.")).toBeTruthy();
  });
});
