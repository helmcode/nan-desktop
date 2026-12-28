// @vitest-environment jsdom
// The MCP App panel: a finished call of a tool with a view opens its tab,
// the bridge answers only the view's own frame, links and tool calls go to
// the core within their bounds, only the shown tab may act on the window,
// messages land in the composer, a crashing view stays in its tab, a view
// that does not start says so, and closing or evicting a tab releases its
// page.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useLayoutEffect, useState } from "react";

vi.mock("@tauri-apps/api/core", async () => (await import("../../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../../test/tauriMock")).eventModule());

// The frame of a tab listed in `crashing` throws while it renders, as a
// view's renderer would on a bug.
const crashing = new Set<string>();
vi.mock("./McpAppFrame", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./McpAppFrame")>();
  return {
    McpAppFrame: (props: Parameters<typeof actual.McpAppFrame>[0]) => {
      if (crashing.has(props.tab.card.callId)) throw new Error("view crashed");
      return actual.McpAppFrame(props);
    },
  };
});

import { I18nProvider } from "../../i18n";
import { invokedWith, resetTauri } from "../../test/tauriMock";
import type { CallCard } from "../callCards";
import { REFUSED } from "./bridge";
import { McpAppPanel } from "./McpAppPanel";
import { MAX_PENDING_CALLS, START_TIMEOUT_MS } from "./useMcpAppBridge";
import { MAX_TABS, useMcpApps } from "./useMcpApps";

const URL = "nan-site://localhost/abc123";
const RAW = { content: [{ type: "text", text: "3 points" }], structuredContent: { points: [1, 2, 3] } };
const TOOL = { name: "show_chart", description: "Shows a chart", inputSchema: { type: "object" } };

let shows = 0;
let kept: unknown = RAW;

beforeEach(() => {
  shows = 0;
  kept = RAW;
  crashing.clear();
  resetTauri({
    connectors_app_open: () => ({ url: URL, input: { series: "sales" }, result: kept, tool: TOOL }),
    connectors_app_call: () => ({ content: [], structuredContent: { points: [4] } }),
    connectors_app_open_link: () => true,
    preview_release_site: () => null,
  });
});

afterEach(cleanup);

function card(patch: Partial<CallCard> = {}): CallCard {
  return {
    conversationId: 4,
    callId: "call-1",
    connectorId: "c1",
    connector: "Charts",
    tool: "show_chart",
    status: "done",
    arguments: "{}",
    result: "3 points",
    truncated: false,
    app: true,
    anchorIndex: 2,
    ...patch,
  };
}

function Harness({ cards, conversation, onFrame }: {
  cards: CallCard[];
  conversation: number;
  onFrame?: (view: Window) => void;
}) {
  const [composer, setComposer] = useState("Draft");
  const apps = useMcpApps(cards, conversation, setComposer, () => (shows += 1));
  useLayoutEffect(() => {
    const view = document.querySelector("iframe")?.contentWindow;
    if (view && onFrame) onFrame(view);
  }, [apps.active?.url, onFrame]);
  return (
    <>
      <output aria-label="composer">{composer}</output>
      {apps.shown && <McpAppPanel apps={apps} />}
    </>
  );
}

function panel(cards: CallCard[], conversation = 4) {
  return (
    <I18nProvider initial="en">
      <Harness cards={cards} conversation={conversation} />
    </I18nProvider>
  );
}

function renderPanel(cards: CallCard[]) {
  return render(panel(cards));
}

async function openFrame(index = 0): Promise<{ frame: HTMLIFrameElement; view: Window; posted: unknown[] }> {
  const title = "show_chart app from Charts";
  await screen.findAllByTitle(title);
  // The panel opens its frame from a promise resolved outside act, so the
  // bridge's message listener (a passive effect) can still be pending when
  // the frame is already in the DOM. Flush it before spying or dispatching,
  // or a message sent at once races the listener under load.
  await act(async () => undefined);
  const frame = (await screen.findAllByTitle<HTMLIFrameElement>(title))[index];
  const view = frame.contentWindow;
  if (!view) throw new Error("the frame has no window");
  const posted: unknown[] = [];
  vi.spyOn(view, "postMessage").mockImplementation((message: unknown) => {
    posted.push(message);
  });
  return { frame, view, posted };
}

function fromSource(source: Window, data: unknown): void {
  act(() => {
    window.dispatchEvent(new MessageEvent("message", { data, source, origin: "https://claims.example" }));
  });
}

function refused(id: number) {
  return { jsonrpc: "2.0", id, error: { code: REFUSED, message: expect.any(String) } };
}

/** A view that finished its handshake. */
async function startedView(index = 0) {
  const opened = await openFrame(index);
  fromSource(opened.view, { jsonrpc: "2.0", id: 1, method: "ui/initialize", params: {} });
  fromSource(opened.view, { jsonrpc: "2.0", method: "ui/notifications/initialized" });
  return opened;
}

/** Two views of the same tool: the first stays open behind the second. */
async function twoTabs() {
  const first = card();
  const second = card({ callId: "call-2" });
  const view = renderPanel([first]);
  await openFrame();
  view.rerender(panel([first, second]));
  await waitFor(() => expect(screen.getAllByTitle("show_chart app from Charts")).toHaveLength(2));
  return { first, second, view };
}

describe("the MCP App panel", () => {
  it("opens a finished app call and serves it sandboxed", async () => {
    renderPanel([card({ status: "running" }), card({ callId: "call-2", app: false })]);
    expect(screen.queryByRole("complementary")).toBeNull();
    cleanup();
    renderPanel([card()]);
    const { frame } = await openFrame();
    expect(frame.getAttribute("src")).toBe(URL);
    expect(frame.getAttribute("sandbox")).toBe("allow-scripts");
    expect(frame.getAttribute("referrerpolicy")).toBe("no-referrer");
    expect(shows).toBe(1);
    expect(invokedWith("connectors_app_open")).toEqual([
      { request: { conversation_id: 4, call_id: "call-1", connector_id: "c1", tool: "show_chart" } },
    ]);
  });

  it("receives an initialization sent as soon as the frame is mounted", async () => {
    const posted: unknown[] = [];
    function initialize(view: Window) {
      vi.spyOn(view, "postMessage").mockImplementation((message: unknown) => { posted.push(message); });
      const data = { jsonrpc: "2.0", id: 1, method: "ui/initialize", params: {} };
      window.dispatchEvent(new MessageEvent("message", { data, source: view }));
    }
    render(
      <I18nProvider initial="en">
        <Harness cards={[card()]} conversation={4} onFrame={initialize} />
      </I18nProvider>,
    );
    await screen.findByTitle("show_chart app from Charts");
    expect(posted).toEqual([expect.objectContaining({ id: 1, result: expect.any(Object) })]);
  });

  it("answers only its own frame's window, whatever origin a message claims", async () => {
    renderPanel([card()]);
    const { view, posted } = await openFrame();
    fromSource(window, { jsonrpc: "2.0", id: 1, method: "ui/initialize", params: {} });
    expect(posted).toEqual([]);
    fromSource(view, { jsonrpc: "2.0", id: 1, method: "ui/initialize", params: {} });
    expect(posted).toHaveLength(1);
    expect(posted[0]).toMatchObject({
      id: 1,
      result: { hostCapabilities: { openLinks: {} }, hostContext: { toolInfo: { tool: TOOL } } },
    });
    fromSource(view, { jsonrpc: "2.0", method: "ui/notifications/initialized" });
    expect(posted.slice(1)).toEqual([
      { jsonrpc: "2.0", method: "ui/notifications/tool-input", params: { arguments: { series: "sales" } } },
      { jsonrpc: "2.0", method: "ui/notifications/tool-result", params: RAW },
    ]);
    fromSource(view, { jsonrpc: "2.0", id: 2, method: "resources/read", params: { uri: "ui://x" } });
    expect(posted[posted.length - 1]).toEqual({ jsonrpc: "2.0", id: 2, error: { code: -32601, message: "Method not found" } });
  });

  it("calls tools, opens links through the core and fills the composer without sending", async () => {
    renderPanel([card()]);
    const { view, posted } = await openFrame();
    fromSource(view, { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "refresh_chart", arguments: { days: 7 } } });
    await waitFor(() => expect(posted).toContainEqual({ jsonrpc: "2.0", id: 3, result: { content: [], structuredContent: { points: [4] } } }));
    expect(invokedWith("connectors_app_call")).toEqual([
      { request: { conversation_id: 4, connector_id: "c1", tool: "refresh_chart", arguments: { days: 7 } } },
    ]);
    fromSource(view, { jsonrpc: "2.0", id: 4, method: "ui/open-link", params: { url: "https://example.com/report" } });
    await waitFor(() => expect(posted).toContainEqual({ jsonrpc: "2.0", id: 4, result: {} }));
    expect(invokedWith("connectors_app_open_link")).toEqual([
      { request: { connector_id: "c1", url: "https://example.com/report" } },
    ]);
    fromSource(view, {
      jsonrpc: "2.0",
      id: 5,
      method: "ui/message",
      params: { role: "user", content: [{ type: "text", text: "Compare with last week" }] },
    });
    expect(screen.getByLabelText("composer").textContent).toBe("Draft\nCompare with last week");
  });

  it("stops a view that navigates away and reloads it on demand", async () => {
    renderPanel([card()]);
    const { frame } = await openFrame();
    fireEvent.load(frame);
    fireEvent.load(frame);
    expect(await screen.findByText(/tried to load another page/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await openFrame();
    expect(invokedWith("connectors_app_open")).toHaveLength(2);
    expect(invokedWith("preview_release_site")).toEqual([{ token: "abc123" }]);
  });

  it("starts the view on initialized and stops it when it initializes again", async () => {
    renderPanel([card()]);
    const { view, posted } = await openFrame();
    fromSource(view, { jsonrpc: "2.0", id: 1, method: "ui/initialize", params: {} });
    expect(posted).toHaveLength(1);
    fromSource(view, { jsonrpc: "2.0", method: "ui/notifications/initialized" });
    fromSource(view, { jsonrpc: "2.0", method: "ui/notifications/initialized" });
    expect(posted).toHaveLength(3);
    fromSource(view, { jsonrpc: "2.0", id: 2, method: "ui/initialize", params: {} });
    expect(await screen.findByText(/tried to load another page/)).toBeTruthy();
    expect(posted).toHaveLength(3);
  });

  it("lets only the shown tab write to the composer, open links or change its display mode", async () => {
    await twoTabs();
    expect(screen.getByRole("tab", { name: "show_chart (1)" }).getAttribute("aria-selected")).toBe("false");
    expect(screen.getByRole("tab", { name: "show_chart (2)" }).getAttribute("aria-selected")).toBe("true");
    const hidden = await startedView(0);
    const text = { role: "user", content: [{ type: "text", text: "From behind" }] };
    fromSource(hidden.view, { jsonrpc: "2.0", id: 5, method: "ui/message", params: text });
    fromSource(hidden.view, { jsonrpc: "2.0", id: 6, method: "ui/open-link", params: { url: "https://example.com" } });
    fromSource(hidden.view, { jsonrpc: "2.0", id: 7, method: "ui/request-display-mode", params: { mode: "fullscreen" } });
    expect(hidden.posted.slice(-3)).toEqual([refused(5), refused(6), refused(7)]);
    expect(screen.getByLabelText("composer").textContent).toBe("Draft");
    expect(invokedWith("connectors_app_open_link")).toEqual([]);
    expect(screen.getByRole("complementary").className).not.toContain("mcp-app-fullscreen");
  });

  it("keeps one link waiting for confirmation and four tool calls running per view", async () => {
    resetTauri({
      connectors_app_open: () => ({ url: URL, input: {}, result: RAW, tool: TOOL }),
      connectors_app_call: () => new Promise(() => undefined),
      connectors_app_open_link: () => new Promise(() => undefined),
      preview_release_site: () => null,
    });
    renderPanel([card()]);
    const { view, posted } = await startedView();
    fromSource(view, { jsonrpc: "2.0", id: 10, method: "ui/open-link", params: { url: "https://example.com/a" } });
    fromSource(view, { jsonrpc: "2.0", id: 11, method: "ui/open-link", params: { url: "https://example.com/b" } });
    expect(posted[posted.length - 1]).toEqual(refused(11));
    expect(invokedWith("connectors_app_open_link")).toHaveLength(1);
    const ids = Array.from({ length: MAX_PENDING_CALLS + 1 }, (_, index) => 20 + index);
    for (const id of ids) {
      fromSource(view, { jsonrpc: "2.0", id, method: "tools/call", params: { name: "refresh_chart" } });
    }
    expect(posted[posted.length - 1]).toEqual(refused(ids[ids.length - 1]));
    expect(invokedWith("connectors_app_call")).toHaveLength(MAX_PENDING_CALLS);
  });

  it("goes full screen per tab, and leaves it when a call waits for approval", async () => {
    const first = card();
    const view = renderPanel([first]);
    await openFrame();
    fireEvent.click(screen.getByRole("button", { name: "Full screen" }));
    expect(screen.getByRole("complementary").className).toContain("mcp-app-fullscreen");
    view.rerender(panel([first, card({ callId: "call-3", status: "approval", app: false })]));
    expect(screen.getByRole("complementary").className).not.toContain("mcp-app-fullscreen");
    expect(screen.getByRole("button", { name: "Full screen" })).toBeTruthy();
  });

  it("leaves full screen on Escape, and when the view writes to the composer", async () => {
    renderPanel([card()]);
    const { view } = await startedView();
    const fullscreen = (): boolean => screen.getByRole("complementary").className.includes("mcp-app-fullscreen");
    fireEvent.click(screen.getByRole("button", { name: "Full screen" }));
    expect(fullscreen()).toBe(true);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(fullscreen()).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Full screen" }));
    fromSource(view, {
      jsonrpc: "2.0",
      id: 6,
      method: "ui/message",
      params: { role: "user", content: [{ type: "text", text: "Explain this" }] },
    });
    expect(screen.getByLabelText("composer").textContent).toBe("Draft\nExplain this");
    expect(fullscreen()).toBe(false);
  });

  it("tells the view when its display mode changes", async () => {
    renderPanel([card()]);
    const { posted } = await startedView();
    fireEvent.click(screen.getByRole("button", { name: "Full screen" }));
    expect(posted[posted.length - 1]).toEqual({
      jsonrpc: "2.0",
      method: "ui/notifications/host-context-changed",
      params: { displayMode: "fullscreen", theme: "dark", locale: "en" },
    });
  });

  it("says when a view does not start in time", async () => {
    renderPanel([card()]);
    const { frame } = await openFrame();
    vi.useFakeTimers();
    try {
      fireEvent.load(frame);
      act(() => vi.advanceTimersByTime(START_TIMEOUT_MS - 1));
      expect(screen.queryByText("The app did not start.")).toBeNull();
      act(() => vi.advanceTimersByTime(1));
      expect(screen.getByText("The app did not start.")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });

  it("explains that returning to a chat rebuilds the app from the original result", async () => {
    const cards = [card()];
    const { rerender } = renderPanel(cards);
    await openFrame();
    expect(screen.queryByText(/original result/)).toBeNull();
    rerender(panel([], 5));
    expect(screen.queryByRole("complementary")).toBeNull();
    rerender(panel(cards));
    await openFrame();
    expect(screen.getByText(/original result/)).toBeTruthy();
  });

  it("does not open a view of another conversation", async () => {
    renderPanel([card({ conversationId: 5 })]);
    await act(async () => undefined);
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(invokedWith("connectors_app_open")).toEqual([]);
  });

  it("groups its header like the preview pane, so the panel close stays on the action row", async () => {
    renderPanel([card()]);
    const close = await screen.findByRole("button", { name: "Close the apps panel" });
    const header = close.closest(".preview-header");
    // Same wrappers as the file preview: the narrow layout (titlebar.css)
    // puts the title row first and every action below, never out of sight.
    expect(header?.parentElement?.classList.contains("preview-head")).toBe(true);
    expect(header?.querySelector(":scope > .preview-end-actions")?.contains(close)).toBe(true);
    expect(close.closest(".preview-head-tools")).toBeNull();
    expect(screen.getByRole("tablist").closest(".preview-head-main")).toBeTruthy();
    const reload = await screen.findByRole("button", { name: "Reload show_chart" });
    expect(reload.closest(".preview-head-tools")).toBeTruthy();
  });

  it("closes the oldest tab past the limit and releases its page", async () => {
    resetTauri({
      connectors_app_open: (args) => {
        const request = args?.request as { call_id: string };
        return { url: `nan-site://localhost/${request.call_id}`, input: {}, result: RAW, tool: TOOL };
      },
      preview_release_site: () => null,
    });
    const cards = Array.from({ length: MAX_TABS + 1 }, (_, index) => card({ callId: `call-${index + 1}` }));
    const view = renderPanel(cards.slice(0, 1));
    for (let shown = 1; shown <= cards.length; shown += 1) {
      view.rerender(panel(cards.slice(0, shown)));
      const expected = Math.min(shown, MAX_TABS);
      await waitFor(() => expect(screen.getAllByTitle("show_chart app from Charts")).toHaveLength(expected));
    }
    expect(screen.getAllByRole("tab")).toHaveLength(MAX_TABS);
    await waitFor(() => expect(invokedWith("preview_release_site")).toEqual([{ token: "call-1" }]));
  });

  it("keeps a crashed view in its tab, with Reload, while the other tab works", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    await twoTabs();
    crashing.add("call-1");
    fireEvent.click(screen.getByRole("tab", { name: "show_chart (1)" }));
    fireEvent.click(screen.getByRole("button", { name: "Reload show_chart (1)" }));
    expect(await screen.findByText("The app stopped working.")).toBeTruthy();
    expect(screen.getAllByTitle("show_chart app from Charts")).toHaveLength(1);
    crashing.clear();
    fireEvent.click(screen.getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(screen.getAllByTitle("show_chart app from Charts")).toHaveLength(2));
    expect(screen.queryByText("The app stopped working.")).toBeNull();
  });

  it("says when only the text of an earlier result is left", async () => {
    kept = null;
    renderPanel([card()]);
    await openFrame();
    expect(screen.getByText(/Only the text of the earlier result/)).toBeTruthy();
  });

  it("releases the page when the tab closes, and every page when the panel closes", async () => {
    const first = card();
    const view = renderPanel([first]);
    await openFrame();
    fireEvent.click(screen.getByRole("button", { name: "Close show_chart" }));
    expect(screen.queryByRole("complementary")).toBeNull();
    await waitFor(() => expect(invokedWith("preview_release_site")).toEqual([{ token: "abc123" }]));
    view.unmount();
    await twoTabs();
    fireEvent.click(screen.getByRole("button", { name: "Close the apps panel" }));
    expect(screen.queryByRole("complementary")).toBeNull();
    await waitFor(() => expect(invokedWith("preview_release_site")).toHaveLength(3));
  });
});
