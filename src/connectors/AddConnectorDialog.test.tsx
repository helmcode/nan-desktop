// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

import { I18nProvider } from "../i18n";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { AddConnectorDialog } from "./AddConnectorDialog";
import {
  EMPTY_FORM,
  formFor,
  type AuthorizeOutcome,
  type ConnectorForm,
  type SaveOutcome,
  type SaveRequest,
} from "./types";
import { connector } from "./testData";

beforeEach(() => resetTauri());
afterEach(() => cleanup());

function renderDialog(
  onSave: (request: SaveRequest) => Promise<SaveOutcome>,
  initial: ConnectorForm = EMPTY_FORM,
  otherNames: string[] = [],
) {
  const onSaved = vi.fn();
  const onAuthorized = vi.fn();
  const onClose = vi.fn();
  const save = vi.fn(onSave);
  render(
    <I18nProvider initial="en">
      <AddConnectorDialog
        initial={initial}
        otherNames={otherNames}
        onSave={save}
        onSaved={onSaved}
        onAuthorized={onAuthorized}
        onClose={onClose}
      />
    </I18nProvider>,
  );
  return { save, onSaved, onAuthorized, onClose };
}

const needsSignIn = async (): Promise<SaveOutcome> => ({
  result: "saved",
  id: "c7",
  test: { state: "needs_authorization" },
});

/** An authorization the test finishes with `finish`. */
function pendingAuthorization() {
  let finish: (outcome: AuthorizeOutcome) => void = () => undefined;
  const outcome = new Promise<AuthorizeOutcome>((resolve) => {
    finish = resolve;
  });
  resetTauri({
    connectors_authorize: () => outcome,
    connectors_authorize_cancel: () => {
      finish({ result: "cancelled" });
      return null;
    },
  });
  return { finish: (next: AuthorizeOutcome) => finish(next) };
}

function fill(name: string, url: string) {
  fireEvent.change(screen.getByRole("textbox", { name: "Name" }), {
    target: { value: name },
  });
  fireEvent.change(screen.getByRole("textbox", { name: /Server URL/ }), {
    target: { value: url },
  });
}

const connect = () => fireEvent.click(screen.getByRole("button", { name: "Connect" }));

describe("AddConnectorDialog", () => {
  it("checks the name and URL before asking the core", () => {
    const { save } = renderDialog(async () => ({ result: "invalid", errors: [] }), EMPTY_FORM, ["Docs"]);
    fill("docs", "http://example.com/mcp");
    connect();
    expect(screen.getByText("You already have a connector with this name.")).toBeTruthy();
    expect(screen.getByText(/Use an https:\/\/ address/)).toBeTruthy();
    expect(save).not.toHaveBeenCalled();
  });

  it("defaults to Automatic auth and reports the tools once connected", async () => {
    const { save, onSaved } = renderDialog(async () => ({
      result: "saved",
      id: "c1",
      test: {
        state: "connected",
        tools: [{ name: "search", title: null, description: null }],
      },
    }));
    expect(screen.getByRole("radio", { name: "Automatic" })).toHaveProperty("checked", true);
    fill(" Docs ", "https://docs.example/mcp");
    connect();
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith("Docs", expect.objectContaining({ state: "connected" })));
    expect(save.mock.calls[0][0]).toMatchObject({
      force: false,
      draft: {
        name: "Docs",
        url: "https://docs.example/mcp",
        auth: "automatic",
        bearer: null,
      },
    });
  });

  it("offers Save anyway after a failed test and then saves without testing", async () => {
    let calls = 0;
    const { save, onSaved } = renderDialog(async () => {
      calls += 1;
      return calls === 1
        ? {
            result: "not_saved",
            test: { state: "failed", reason: "unreachable" },
          }
        : { result: "saved", id: "c1", test: { state: "skipped" } };
    });
    fill("Docs", "https://docs.example/mcp");
    connect();
    expect(await screen.findByText("Could not connect. The server cannot be reached.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Save anyway" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
    expect(save.mock.calls[1][0].force).toBe(true);
  });

  it("explains a server that asks to sign in", async () => {
    renderDialog(async () => ({
      result: "not_saved",
      test: { state: "needs_authorization" },
    }));
    fill("Docs", "https://docs.example/mcp");
    connect();
    expect(await screen.findByText(/The server asks you to sign in/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save anyway" })).toBeTruthy();
  });

  it("shows the core's field errors", async () => {
    renderDialog(async () => ({
      result: "invalid",
      errors: [{ field: "headers.0.name", code: "reserved" }],
    }));
    fill("Docs", "https://docs.example/mcp");
    fireEvent.click(screen.getByRole("radio", { name: "Custom headers" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Header 1 name" }), {
      target: { value: "Host" },
    });
    connect();
    expect(await screen.findByText("The app sets this header itself.")).toBeTruthy();
  });

  it("edits without showing a stored secret and keeps it when left blank", async () => {
    const { save } = renderDialog(
      async () => ({
        result: "saved",
        id: "c1",
        test: { state: "connected", tools: [] },
      }),
      formFor(connector()),
    );
    expect(screen.getByRole("heading", { name: "Edit connector" })).toBeTruthy();
    const token = screen.getByLabelText("Token");
    expect(token.getAttribute("placeholder")).toBe("Leave blank to keep the saved value");
    expect(token).toHaveProperty("value", "");
    connect();
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(save.mock.calls[0][0].draft).toMatchObject({
      id: "c1",
      auth: "bearer",
      bearer: null,
    });
  });

  it("asks for the secret again when the URL moves to another origin", async () => {
    renderDialog(async () => ({ result: "invalid", errors: [] }), formFor(connector()));
    const url = screen.getByRole("textbox", { name: /Server URL/ });
    fireEvent.change(url, { target: { value: "https://docs.example/other" } });
    expect(screen.getByLabelText("Token").getAttribute("placeholder")).toBe("Leave blank to keep the saved value");
    fireEvent.change(url, { target: { value: "https://elsewhere.example/mcp" } });
    expect(screen.getByLabelText("Token").getAttribute("placeholder")).toBe("");
  });

  it("asks to authorize a saved automatic connector and opens the browser only on click", async () => {
    const browser = pendingAuthorization();
    const { onSaved, onAuthorized } = renderDialog(needsSignIn);
    fill("Docs", "https://docs.example/mcp");
    connect();
    expect(await screen.findByRole("heading", { name: "Authorize" })).toBeTruthy();
    expect(screen.getByText(/Docs asks you to sign in/)).toBeTruthy();
    expect(invokedWith("connectors_authorize")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Continue in browser" }));
    expect(await screen.findByText("Waiting for you to finish in the browser…")).toBeTruthy();
    expect(invokedWith("connectors_authorize")).toEqual([{ request: { id: "c7" } }]);
    browser.finish({ result: "authorized" });
    await waitFor(() => expect(onAuthorized).toHaveBeenCalledWith("Docs"));
    expect(onSaved).not.toHaveBeenCalled();
  });

  it("moves focus to the authorize step and describes it", async () => {
    renderDialog(needsSignIn);
    fill("Docs", "https://docs.example/mcp");
    connect();
    const continueInBrowser = await screen.findByRole("button", { name: "Continue in browser" });
    expect(document.activeElement).toBe(continueInBrowser);
    const dialog = screen.getByRole("dialog");
    const describedBy = dialog.getAttribute("aria-describedby") ?? "";
    expect(document.getElementById(describedBy)?.textContent).toMatch(/Docs asks you to sign in/);
  });

  it("shows which header box takes the name and which the value", () => {
    renderDialog(needsSignIn);
    fireEvent.click(screen.getByRole("radio", { name: "Custom headers" }));
    expect(screen.getByLabelText("Header 1 name").getAttribute("placeholder")).toBe("Name, e.g. X-API-Key");
    expect(screen.getByLabelText("Header 1 value").getAttribute("placeholder")).toBe("Value");
  });

  it("cancels the wait and says so, then lets the user try again", async () => {
    pendingAuthorization();
    renderDialog(needsSignIn);
    fill("Docs", "https://docs.example/mcp");
    connect();
    fireEvent.click(await screen.findByRole("button", { name: "Continue in browser" }));
    await screen.findByText("Waiting for you to finish in the browser…");
    fireEvent.click(screen.getAllByRole("button", { name: "Cancel" })[1]);
    expect(await screen.findByText("Authorization cancelled.")).toBeTruthy();
    expect(invokedWith("connectors_authorize_cancel")).toEqual([{ request: { id: "c7" } }]);
    expect(screen.getByRole("button", { name: "Continue in browser" })).toHaveProperty("disabled", false);
  });

  it.each([
    [{ result: "timed_out" }, "Authorization took too long. Try again."],
    [{ result: "rejected" }, "The server did not authorize the app."],
    [
      { result: "refused", error: "invalid_request" },
      "The server refused the authorization (invalid_request). With your own OAuth client ID, check that it allows http://127.0.0.1/callback on any port.",
    ],
    [{ result: "failed" }, "Authorization failed. Try again in a moment."],
    [{ result: "limited", retry_after_secs: 30 }, "Too many attempts. Try again in 30 s."],
  ] as Array<[AuthorizeOutcome, string]>)("explains an authorization that ended as %o", async (outcome, text) => {
    resetTauri({ connectors_authorize: () => outcome });
    renderDialog(needsSignIn);
    fill("Docs", "https://docs.example/mcp");
    connect();
    fireEvent.click(await screen.findByRole("button", { name: "Continue in browser" }));
    expect(await screen.findByText(text)).toBeTruthy();
  });

  it("goes back to Advanced when the server registers no apps, and saves the client ID on the same connector", async () => {
    resetTauri({ connectors_authorize: () => ({ result: "no_registration" }) });
    const { save } = renderDialog(needsSignIn, EMPTY_FORM, ["Docs"]);
    fill("Docs", "https://docs.example/mcp");
    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Wiki" } });
    connect();
    const continueInBrowser = await screen.findByRole("button", { name: "Continue in browser" });
    expect(document.querySelector("form.connector-form")).toHaveProperty("hidden", true);
    expect(screen.queryByRole("textbox", { name: "Name" })).toBeNull();
    fireEvent.click(continueInBrowser);
    expect(await screen.findByText(/Set an OAuth client ID in Advanced/)).toBeTruthy();
    expect(document.querySelector("form.connector-form")).toHaveProperty("hidden", false);
    expect(screen.getByRole("textbox", { name: "Name" })).toHaveProperty("value", "Wiki");
    expect(screen.getByRole("textbox", { name: /Server URL/ })).toHaveProperty("value", "https://docs.example/mcp");
    const clientId = screen.getByRole("textbox", { name: /OAuth client ID/ });
    fireEvent.change(clientId, { target: { value: "app" } });
    fireEvent.change(screen.getByLabelText("OAuth client secret"), { target: { value: "s3cret" } });
    connect();
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
    expect(save.mock.calls[1][0].draft).toMatchObject({
      id: "c7",
      name: "Wiki",
      oauth_client_id: "app",
      oauth_client_secret: "s3cret",
    });
  });

  it("shows Advanced only for automatic authentication, and no client secret on a shared connector", () => {
    const shared = formFor(
      connector({ auth: "automatic", origin: "shared", oauth: { client_id: "app", scopes: ["read"] } }),
    );
    renderDialog(async () => ({ result: "invalid", errors: [] }), shared);
    expect(screen.getByRole("textbox", { name: /OAuth client ID/ })).toHaveProperty("value", "app");
    expect(screen.getByRole("textbox", { name: /Scopes/ })).toHaveProperty("value", "read");
    expect(screen.queryByLabelText("OAuth client secret")).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: "Bearer token" }));
    expect(screen.queryByRole("textbox", { name: /OAuth client ID/ })).toBeNull();
  });

  it("keeps a saved client secret only for the same client ID", () => {
    const saved = formFor(connector({ auth: "automatic", oauth: { client_id: "app", has_secret: true } }));
    renderDialog(async () => ({ result: "invalid", errors: [] }), saved);
    const secret = screen.getByLabelText("OAuth client secret");
    expect(secret.getAttribute("placeholder")).toBe("Leave blank to keep the saved value");
    fireEvent.change(screen.getByRole("textbox", { name: /OAuth client ID/ }), { target: { value: "other" } });
    expect(secret.getAttribute("placeholder")).toBe("");
  });

  it("removes a new connector that leaves the dialog unauthorized", async () => {
    resetTauri({ connectors_authorize: () => ({ result: "cancelled" }) });
    const { onClose } = renderDialog(needsSignIn);
    fill("Docs", "https://docs.example/mcp");
    connect();
    fireEvent.click(await screen.findByRole("button", { name: "Continue in browser" }));
    expect(await screen.findByText("Authorization cancelled.")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
    await waitFor(() => expect(invokedWith("connectors_change")).toEqual([{ change: { kind: "delete", id: "c7" } }]));
  });

  it("keeps a new connector once it is authorized", async () => {
    resetTauri({ connectors_authorize: () => ({ result: "authorized" }) });
    const { onAuthorized } = renderDialog(needsSignIn);
    fill("Docs", "https://docs.example/mcp");
    connect();
    fireEvent.click(await screen.findByRole("button", { name: "Continue in browser" }));
    await waitFor(() => expect(onAuthorized).toHaveBeenCalledWith("Docs"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(invokedWith("connectors_change")).toEqual([]);
  });

  it("never removes a saved connector it was opened to authorize", () => {
    const onClose = vi.fn();
    render(
      <I18nProvider initial="en">
        <AddConnectorDialog
          initial={formFor(connector({ auth: "automatic", status: { state: "needs_authorization" } }))}
          authorizeFirst
          otherNames={[]}
          onSave={vi.fn()}
          onSaved={vi.fn()}
          onAuthorized={vi.fn()}
          onClose={onClose}
        />
      </I18nProvider>,
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
    expect(invokedWith("connectors_change")).toEqual([]);
  });

  it("closes on Escape", () => {
    const { onClose } = renderDialog(async () => ({
      result: "invalid",
      errors: [],
    }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });
});
