// @vitest-environment jsdom
// Connector call cards, the no-tools notice and the connector suggestion,
// fed by the core's events.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { I18nProvider } from "../i18n";
import { emit, invokedWith, resetTauri } from "../test/tauriMock";
import { CONNECTOR_CALL_EVENT, CONNECTOR_NOTICE_EVENT } from "./api";
import { ConnectorCallCards } from "./ConnectorCallCards";
import { snapshot } from "./testData";
import { useConnectorCalls } from "./useConnectorCalls";

let changeFails = false;
let declines = false;
let history: unknown[] = [];
let opened: string[] = [];

beforeEach(() => {
  changeFails = false;
  declines = false;
  history = [];
  opened = [];
  resetTauri({
    connectors_change: () => {
      if (declines) return Promise.reject("declined");
      if (changeFails) throw new Error("refused");
      return snapshot();
    },
    connectors_call_history: () => history,
  });
});

afterEach(cleanup);

/** Conversation 4 with messages 10 and 11: the place before message 11
 *  (stored calls of reply 11) and the end (live calls). */
function Chat() {
  const messages = [{ id: 10 }, { id: 11 }];
  const calls = useConnectorCalls((id) => (id === 4 ? 2 : null), 4);
  return (
    <>
      <ConnectorCallCards calls={calls} conversationId={4} slot={1} messages={messages} />
      <ConnectorCallCards
        calls={calls}
        conversationId={4}
        slot={2}
        messages={messages}
        onOpenApp={(card) => opened.push(card.callId)}
      />
    </>
  );
}

function renderChat() {
  render(
    <I18nProvider initial="en">
      <Chat />
    </I18nProvider>,
  );
}

function call(callId: string, status: string, patch: Record<string, unknown> = {}) {
  act(() =>
    emit(CONNECTOR_CALL_EVENT, {
      conversation_id: 4,
      call_id: callId,
      connector_id: "c1",
      connector: "Docs",
      tool: "search",
      status,
      destructive: false,
      arguments: '{\n  "q": "invoices"\n}',
      result: null,
      truncated: false,
      ...patch,
    }),
  );
}

describe("connector call cards", () => {
  it("shows a call as it runs, with its arguments and result on demand", () => {
    renderChat();
    call("a", "approval");
    expect(screen.queryByText("search · Docs")).toBeNull();
    call("a", "running");
    expect(screen.getByText("search · Docs")).toBeTruthy();
    expect(screen.getByText("Running…")).toBeTruthy();
    call("a", "done", { result: "3 invoices", truncated: true });
    expect(screen.getByText("Done")).toBeTruthy();
    fireEvent.click(screen.getByText("search · Docs"));
    expect(screen.getByText(/"q": "invoices"/)).toBeTruthy();
    expect(screen.getByText("3 invoices")).toBeTruthy();
    expect(screen.getByText(/only its first part/)).toBeTruthy();
  });

  it("offers to open the view of a finished app call only", () => {
    renderChat();
    call("a", "running", { app: true });
    call("b", "done");
    expect(screen.queryByRole("button", { name: /Open the search app/ })).toBeNull();
    call("a", "done", { app: true });
    fireEvent.click(screen.getByRole("button", { name: "Open the search app" }));
    expect(opened).toEqual(["a"]);
  });

  it("shows a view's own call only while it runs, and never offers to open it", () => {
    renderChat();
    call("app-1", "running", { app: true });
    expect(screen.getByText("search · Docs")).toBeTruthy();
    call("app-1", "done", { app: true, result: "3 invoices" });
    expect(screen.queryByText("search · Docs")).toBeNull();
    expect(screen.queryByRole("button", { name: /Open the search app/ })).toBeNull();
    call("app-2", "error", { result: "no such item" });
    expect(screen.queryByText("search · Docs")).toBeNull();
  });

  it("shows errors and denials", () => {
    renderChat();
    call("a", "error", { result: "no such item" });
    call("b", "denied");
    expect(screen.getByText("Failed")).toBeTruthy();
    expect(screen.getByText("Denied")).toBeTruthy();
    expect(screen.getByText("Error")).toBeTruthy();
  });

  it("tells when the model could not use connectors, once, until dismissed", () => {
    renderChat();
    act(() => emit(CONNECTOR_NOTICE_EVENT, { conversation_id: 4, kind: "no_tools" }));
    act(() => emit(CONNECTOR_NOTICE_EVENT, { conversation_id: 4, kind: "no_tools" }));
    expect(screen.getAllByText(/could not be offered/)).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss suggestion" }));
    expect(screen.queryByText(/could not be offered/)).toBeNull();
  });

  it("ends a running call as interrupted when the reply stops", () => {
    renderChat();
    call("a", "running");
    act(() => emit("chat://stopped", { conversation_id: 4, reason: "user_stop" }));
    expect(screen.getByText("Interrupted")).toBeTruthy();
    expect(screen.queryByText("Running…")).toBeNull();
  });

  it("shows the stored calls of the conversation's replies", async () => {
    history = [
      {
        message_id: 11,
        calls: [
          {
            conversation_id: 4,
            call_id: "old",
            connector_id: "c1",
            connector: "Docs",
            tool: "fetch",
            status: "done",
            destructive: false,
            arguments: "{}",
            result: "stored result",
            truncated: false,
          },
        ],
      },
    ];
    renderChat();
    expect(await screen.findByText("fetch · Docs")).toBeTruthy();
    expect(invokedWith("connectors_call_history")).toEqual([{ request: { conversation_id: 4 } }]);
    fireEvent.click(screen.getByText("fetch · Docs"));
    expect(screen.getByText("stored result")).toBeTruthy();
  });
});

describe("the connector suggestion", () => {
  function suggest(): void {
    renderChat();
    for (const id of ["a", "b", "c"]) {
      call(id, "approval");
      call(id, "running");
    }
  }

  it("allows the connector for good", async () => {
    suggest();
    expect(screen.getByText(/approving many Docs calls/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Always allow" }));
    await screen.findByText(/Docs no longer asks/);
    expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "set_mode", id: "c1", mode: "allow" } }]);
  });

  it("allows the connector for this session", async () => {
    suggest();
    fireEvent.click(screen.getByRole("button", { name: "Only this session" }));
    await screen.findByText(/Docs will not ask until you quit the app/);
    expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "allow_for_session", id: "c1" } }]);
  });

  it("stays open without an error when the user declines the confirmation", async () => {
    declines = true;
    suggest();
    fireEvent.click(screen.getByRole("button", { name: "Always allow" }));
    await waitFor(() => expect(invokedWith("connectors_change")).toHaveLength(1));
    await act(async () => undefined);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "Always allow" })).not.toHaveProperty("disabled", true);
  });

  it("stays open and says so when the change fails", async () => {
    changeFails = true;
    suggest();
    fireEvent.click(screen.getByRole("button", { name: "Always allow" }));
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Always allow" })).toBeTruthy();
  });
});
