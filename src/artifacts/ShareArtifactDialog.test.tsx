// @vitest-environment jsdom
// Shared artifacts (F3): the share dialog flows. Scopes per profile, the
// bold risk warning and its required checkbox (Create link disabled until
// it is checked, reset when the risk grows), the success state with copy
// to clipboard, the error copy, and no key material in any log line.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import { I18nProvider } from "../i18n";
import type { Locale } from "../i18n/locale";
import { RISK_VERSION, type ShareSource } from "./artifacts";
import { ShareArtifactDialog } from "./ShareArtifactDialog";

const SOURCE: ShareSource = { kind: "file", path: "/Users/u/proj/informe-q3.pdf" };
const URL_OK = "https://share.helmcode.com/a/AbCdEf0123456789";
const MEMBERS = { items: [{ userId: "u1", email: "ana@acme.com" }, { userId: "u2", email: "bob@acme.com" }] };

type Table = Parameters<typeof resetTauri>[0];

function core(extra: Table = {}): Table {
  return {
    artifacts_request: (args) =>
      args?.path === "/api/members" ? { status: 200, body: MEMBERS } : { status: 200, body: {} },
    artifact_share: () => ({ status: 201, body: { artifact: { id: "0b9c6f1e-2d3a-4b5c-8d7e-9f0a1b2c3d4e" }, url: URL_OK } }),
    open_external: () => null,
    ...extra,
  };
}

function renderDialog({
  profileId = "helmcode",
  availability = "on" as const,
  locale = "en" as Locale,
  table = core(),
  selfEmail = null as string | null,
}: { profileId?: string; availability?: "on" | "paywall"; locale?: Locale; table?: Table; selfEmail?: string | null } = {}) {
  resetTauri(table);
  const props = {
    onClose: vi.fn(),
    onManage: vi.fn(),
    onNotice: vi.fn(),
    onSignIn: vi.fn(),
    onDisabled: vi.fn(),
  };
  render(
    <I18nProvider initial={locale}>
      <ShareArtifactDialog
        profileId={profileId}
        source={SOURCE}
        availability={availability}
        selfEmail={selfEmail}
        {...props}
      />
    </I18nProvider>,
  );
  return props;
}

const create = () => screen.getByRole("button", { name: /Create link|Crear enlace/ });
const accept = () => screen.getByRole("checkbox", { name: /I understand the risk|Entiendo el riesgo/ });

function addEmail(value: string): void {
  const input = screen.getByRole("textbox", { name: /Email addresses|Direcciones de correo/ });
  fireEvent.change(input, { target: { value } });
  fireEvent.keyDown(input, { key: "Enter" });
}

let writeText: ReturnType<typeof vi.fn>;

beforeEach(() => {
  writeText = vi.fn(async () => {});
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
});

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("ShareArtifactDialog: scopes", () => {
  it("enterprise offers members, the whole org and public, never free emails (R21)", async () => {
    renderDialog();
    const radios = screen.getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value);
    expect(radios).toEqual(["members", "org", "public"]);
    // Starts on the member picker; there is no email field on any scope.
    expect((screen.getByRole("radio", { name: /Team members/ }) as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByRole("textbox", { name: /Email addresses/ })).toBeNull();
    for (const name of [/Everyone in your organization/, /Public/]) {
      fireEvent.click(screen.getByRole("radio", { name }));
      expect(screen.queryByRole("textbox", { name: /Email addresses/ })).toBeNull();
    }
    await waitFor(() => expect(invokedWith("artifacts_request")).toHaveLength(1));
  });

  it("community offers NaN members by email and public, and never asks for members", () => {
    renderDialog({ profileId: "nan" });
    const radios = screen.getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value);
    expect(radios).toEqual(["emails", "public"]);
    expect(screen.getByRole("radio", { name: "Specific NaN members (by email)" })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "Email addresses" })).toBeTruthy();
    expect(screen.getByText(/They need a NaN account and will sign in to open the link/)).toBeTruthy();
    expect(invokedWith("artifacts_request")).toHaveLength(0);
  });

  it("no verification codes anywhere in the community email flow (R21)", () => {
    for (const locale of ["en", "es"] as const) {
      renderDialog({ profileId: "nan", locale });
      addEmail("ana@example.com");
      const text = screen.getByRole("dialog").textContent ?? "";
      expect(text).not.toMatch(/c[oó]digo|\bcode\b|verif|OTP/i);
      expect(text).toMatch(locale === "en" ? /signing in with your NaN accounts/ : /iniciando sesión con vuestra cuenta de NaN/);
      cleanup();
    }
  });

  it("opens prefilled with the file name, focus on Cancel", () => {
    renderDialog({ profileId: "nan" });
    expect(screen.getByRole("dialog")).toBeTruthy();
    expect((screen.getByLabelText("Title") as HTMLInputElement).value).toBe("informe-q3.pdf");
    expect(document.activeElement?.textContent).toBe("Cancel");
    expect(create().hasAttribute("disabled")).toBe(true);
  });

  it("expiry options follow the scope", () => {
    renderDialog();
    const options = () =>
      Array.from(screen.getByRole("combobox").querySelectorAll("option")).map((o) => o.textContent);
    expect(options()).toEqual(["7 days", "30 days", "90 days", "No expiry"]);
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    expect(options()).toEqual(["1 day", "7 days", "30 days"]);
    fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
    expect(options()).toEqual(["7 days", "30 days", "90 days", "No expiry"]);
  });

  it("org scope shares without a warning", async () => {
    renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
    expect(screen.queryByTestId("artifact-risk")).toBeNull();
    expect(create().hasAttribute("disabled")).toBe(false);
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    const meta = invokedWith("artifact_share")[0]?.meta as Record<string, unknown>;
    expect(meta).toEqual({ title: "informe-q3.pdf", scope: "org", emails: [], member_ids: [], expires_days: 90, notify: false });
  });

  it("'No expiry' reaches the core as expires_days 0, not null (null = server default)", async () => {
    renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
    const select = screen.getByRole("combobox") as HTMLSelectElement;
    const never = Array.from(select.querySelectorAll("option")).find((o) => o.textContent === "No expiry");
    fireEvent.change(select, { target: { value: never?.value } });
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    const meta = invokedWith("artifact_share")[0]?.meta as Record<string, unknown>;
    expect(meta.expires_days).toBe(0);
  });

  it("members scope picks from the org list and sends user ids", async () => {
    renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Team members/ }));
    const bob = await screen.findByRole("checkbox", { name: "bob@acme.com" });
    expect(create().hasAttribute("disabled")).toBe(true);
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "bo" } });
    expect(screen.queryByRole("checkbox", { name: "ana@acme.com" })).toBeNull();
    fireEvent.click(bob);
    expect(screen.getByText("1 member selected")).toBeTruthy();
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect((invokedWith("artifact_share")[0]?.meta as Record<string, unknown>).member_ids).toEqual(["u2"]);
  });
});

describe("ShareArtifactDialog: the member picker excludes me (R20-B)", () => {
  it("the signed-in user is never offered as a recipient", async () => {
    renderDialog({ selfEmail: "Ana@Acme.com" });
    fireEvent.click(screen.getByRole("radio", { name: /Team members/ }));
    expect(await screen.findByRole("checkbox", { name: "bob@acme.com" })).toBeTruthy();
    expect(screen.queryByRole("checkbox", { name: "ana@acme.com" })).toBeNull();
    // Searching for myself finds nobody.
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "ana" } });
    expect(screen.getByText("No members match.")).toBeTruthy();
  });

  it("an org where I am the only member says there is nobody else to pick", async () => {
    renderDialog({
      selfEmail: "ana@acme.com",
      table: core({
        artifacts_request: (args) =>
          args?.path === "/api/members"
            ? { status: 200, body: { items: [{ userId: "u1", email: "ana@acme.com" }] } }
            : { status: 200, body: {} },
      }),
    });
    fireEvent.click(screen.getByRole("radio", { name: /Team members/ }));
    expect(await screen.findByText("There is nobody else in your organization yet.")).toBeTruthy();
    expect(screen.queryAllByRole("checkbox", { name: /@acme.com/ })).toHaveLength(0);
  });
});

describe("ShareArtifactDialog: risk warning and consent", () => {
  it("public shows the bold warning and Create link waits for the checkbox", async () => {
    renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    const risk = screen.getByTestId("artifact-risk");
    const alert = within(risk).getByRole("alert");
    expect(alert.querySelector("strong")?.textContent).toContain("Anyone with this link can open this file");
    expect(create().hasAttribute("disabled")).toBe(true);
    fireEvent.click(accept());
    expect(create().hasAttribute("disabled")).toBe(false);
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    const meta = invokedWith("artifact_share")[0]?.meta as Record<string, unknown>;
    expect(meta.risk_ack).toEqual({ kind: "public", version: RISK_VERSION });
    expect(meta.expires_days).toBe(7);
  });

  it("the acceptance resets when another recipient is added or the scope turns public", () => {
    renderDialog({ profileId: "nan" });
    addEmail("eve@other.io");
    fireEvent.click(accept());
    expect((accept() as HTMLInputElement).checked).toBe(true);
    addEmail("zed@else.io");
    expect((accept() as HTMLInputElement).checked).toBe(false);
    fireEvent.click(accept());
    // Removing one keeps it.
    fireEvent.click(screen.getByRole("button", { name: "Remove zed@else.io" }));
    expect((accept() as HTMLInputElement).checked).toBe(true);
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    expect((accept() as HTMLInputElement).checked).toBe(false);
    expect(create().hasAttribute("disabled")).toBe(true);
  });

  it("community: every email share carries the warning", async () => {
    renderDialog({ profileId: "nan" });
    addEmail("Ana@Example.com, bob@x.io");
    expect(screen.getByText("ana@example.com")).toBeTruthy();
    expect(screen.getByTestId("artifact-risk").textContent).toContain(
      "Only you and these people can open this file, by signing in with your NaN accounts.",
    );
    expect(create().hasAttribute("disabled")).toBe(true);
    fireEvent.click(accept());
    expect(create().hasAttribute("disabled")).toBe(false);
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    const meta = invokedWith("artifact_share")[0]?.meta as Record<string, unknown>;
    expect(meta.emails).toEqual(["ana@example.com", "bob@x.io"]);
    expect(meta.risk_ack).toEqual({ kind: "external", version: RISK_VERSION });
    expect(meta.notify).toBe(true);
  });

  it("a server 422 risk_ack_required shows the warning again, unchecked", async () => {
    let calls = 0;
    renderDialog({
      table: core({
        artifact_share: () => {
          calls += 1;
          return calls === 1
            ? { status: 422, body: { error: "risk_ack_required" } }
            : { status: 201, body: { url: URL_OK } };
        },
      }),
      profileId: "nan",
    });
    addEmail("ana@acme.com");
    fireEvent.click(accept());
    fireEvent.click(create());
    const problem = await screen.findByTestId("artifact-problem");
    expect(problem.textContent).toContain("The warning still needs your acceptance");
    expect((accept() as HTMLInputElement).checked).toBe(false);
    expect(create().hasAttribute("disabled")).toBe(true);
    fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect((invokedWith("artifact_share")[1]?.meta as Record<string, unknown>).risk_ack).toEqual({
      kind: "external",
      version: RISK_VERSION,
    });
  });

  it("a possible secret needs its own explicit confirmation", async () => {
    let calls = 0;
    renderDialog({
      table: core({
        artifact_share: () => {
          calls += 1;
          if (calls === 1) throw { code: "possible_secret", detail: "possible_secret" };
          return { status: 201, body: { url: URL_OK } };
        },
      }),
    });
    fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
    fireEvent.click(create());
    const secret = await screen.findByTestId("artifact-secret");
    expect(secret.querySelector("strong")?.textContent).toContain("password or access key");
    expect(create().hasAttribute("disabled")).toBe(true);
    fireEvent.click(within(secret).getByRole("checkbox"));
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect((invokedWith("artifact_share")[1]?.meta as Record<string, unknown>).secret_ack).toBe(true);
  });

  it("Spanish copy: bold warning and the acceptance text", () => {
    renderDialog({ profileId: "nan", locale: "es" });
    fireEvent.click(screen.getByRole("radio", { name: /Público/ }));
    expect(screen.getByTestId("artifact-risk").querySelector("strong")?.textContent).toContain(
      "Cualquiera con este enlace podrá abrir este archivo",
    );
    expect(accept()).toBeTruthy();
    expect(create().hasAttribute("disabled")).toBe(true);
  });
});

describe("ShareArtifactDialog: emails", () => {
  function rejectWith(body: unknown) {
    return core({ artifact_share: () => ({ status: 422, body }) });
  }

  it("an email that is not a NaN user is named and marked (R21)", async () => {
    renderDialog({ profileId: "nan", table: rejectWith({ error: "recipient_not_user", emails: ["eve@x.io"] }) });
    addEmail("ana@x.io, eve@x.io");
    fireEvent.click(accept());
    fireEvent.click(create());
    const problem = await screen.findByTestId("artifact-problem");
    expect(problem.textContent).toBe('"eve@x.io" is not a NaN user. Remove it to create the link.');
    const chips = screen.getByRole("list", { name: "Email addresses" });
    expect(within(chips).getAllByText("Not on NaN")).toHaveLength(1);
    expect(within(chips).getByText("Not on NaN").closest("li")?.textContent).toContain("eve@x.io");
    // Removing it clears the mark and the message.
    fireEvent.click(screen.getByRole("button", { name: "Remove eve@x.io" }));
    expect(screen.queryByText("Not on NaN")).toBeNull();
    expect(screen.queryByTestId("artifact-problem")).toBeNull();
  });

  it("without the list, the generic copy; Spanish reads naturally", async () => {
    renderDialog({ profileId: "nan", locale: "es", table: rejectWith({ error: "recipient_not_member" }) });
    addEmail("eve@x.io");
    fireEvent.click(accept());
    fireEvent.click(create());
    const problem = await screen.findByTestId("artifact-problem");
    expect(problem.textContent).toContain("Alguno de esos correos no es de un usuario de NaN.");
  });

  it("an unnamed rejection keeps its message while chips are removed, until the next submit", async () => {
    renderDialog({ profileId: "nan", table: rejectWith({ error: "recipient_not_user" }) });
    addEmail("ana@x.io, eve@x.io, bob@x.io");
    fireEvent.click(accept());
    fireEvent.click(create());
    const problem = await screen.findByTestId("artifact-problem");
    const generic = problem.textContent;
    expect(generic).toBeTruthy();
    // The server did not say which one: any could still be the bad one.
    fireEvent.click(screen.getByRole("button", { name: "Remove ana@x.io" }));
    expect(screen.getByTestId("artifact-problem").textContent).toBe(generic);
    fireEvent.click(screen.getByRole("button", { name: "Remove eve@x.io" }));
    expect(screen.getByTestId("artifact-problem").textContent).toBe(generic);
    // Only the next submit settles it.
    resetTauri(core());
    if (!(accept() as HTMLInputElement).checked) fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
  });

  it("a named rejection survives removing an accepted email and clears with the last rejected one", async () => {
    renderDialog({ profileId: "nan", table: rejectWith({ error: "recipient_not_user", emails: ["eve@x.io"] }) });
    addEmail("ana@x.io, eve@x.io");
    fireEvent.click(accept());
    fireEvent.click(create());
    const text = '"eve@x.io" is not a NaN user. Remove it to create the link.';
    expect((await screen.findByTestId("artifact-problem")).textContent).toBe(text);
    fireEvent.click(screen.getByRole("button", { name: "Remove ana@x.io" }));
    expect(screen.getByTestId("artifact-problem").textContent).toBe(text);
    fireEvent.click(screen.getByRole("button", { name: "Remove eve@x.io" }));
    expect(screen.queryByTestId("artifact-problem")).toBeNull();
  });

  it("names several rejected emails in Spanish", async () => {
    renderDialog({
      profileId: "nan",
      locale: "es",
      table: rejectWith({ error: "recipient_not_user", emails: ["a@x.io", "b@x.io"] }),
    });
    addEmail("a@x.io, b@x.io");
    fireEvent.click(accept());
    fireEvent.click(create());
    const problem = await screen.findByTestId("artifact-problem");
    expect(problem.textContent).toBe("Estos correos no son de usuarios de NaN: a@x.io, b@x.io. Quítalos para crear el enlace.");
    expect(screen.getAllByText("No está en NaN")).toHaveLength(2);
  });

  it("keeps an invalid address in the input with an error", () => {
    renderDialog({ profileId: "nan" });
    addEmail("nope");
    expect(screen.getByText('"nope" is not a valid email address.')).toBeTruthy();
    expect((screen.getByRole("textbox", { name: "Email addresses" }) as HTMLInputElement).value).toBe("nope");
  });

  it("pasting a list splits it", () => {
    renderDialog({ profileId: "nan" });
    const input = screen.getByRole("textbox", { name: "Email addresses" });
    fireEvent.paste(input, { clipboardData: { getData: () => "a@x.io; b@y.io" } });
    expect(screen.getByText("a@x.io")).toBeTruthy();
    expect(screen.getByText("b@y.io")).toBeTruthy();
  });
});

describe("ShareArtifactDialog: success", () => {
  async function shareOrg() {
    const props = renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    return props;
  }

  it("shows the link focused, copies it and confirms", async () => {
    const props = await shareOrg();
    const field = screen.getByLabelText("Link") as HTMLInputElement;
    expect(field.value).toBe(URL_OK);
    expect(field.readOnly).toBe(true);
    // Focus lands in a passive effect after the success view commits, which
    // can run after findByText resolved: wait for it (same assertion).
    await waitFor(() => expect(document.activeElement).toBe(field));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    });
    expect(writeText).toHaveBeenCalledWith(URL_OK);
    expect(props.onNotice).toHaveBeenCalledWith("success", "Link copied");
    expect(screen.getByRole("status").textContent).toBe("Link copied");
  });

  it("shows, copies and opens exactly the server's url, never one built client-side", async () => {
    // Nothing about this url is derivable from the id, the tenant or the
    // API base: any reconstruction would differ from it.
    const opaque = "https://links.example.test/s/Zz9-opaque_token?sig=abc%2F1#frag";
    const props = renderDialog({
      table: core({
        artifact_share: () => ({
          status: 201,
          body: { artifact: { id: "11111111-2222-4333-8444-555555555555", url: "https://share.helmcode.com/a/other" }, url: opaque },
        }),
      }),
    });
    fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect((screen.getByLabelText("Link") as HTMLInputElement).value).toBe(opaque);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    });
    expect(writeText).toHaveBeenCalledWith(opaque);
    fireEvent.click(screen.getByRole("button", { name: /Open in browser/ }));
    expect(invokedWith("open_external")[0]).toEqual({ url: opaque });
    expect(props.onNotice).toHaveBeenCalledWith("success", "Link copied");
  });

  it("a reply without an https url is an error, not a reconstructed link", async () => {
    for (const body of [
      { artifact: { id: "11111111-2222-4333-8444-555555555555" } },
      { artifact: { id: "11111111-2222-4333-8444-555555555555" }, url: "http://share.helmcode.com/a/tok" },
    ]) {
      renderDialog({ table: core({ artifact_share: () => ({ status: 201, body }) }) });
      fireEvent.click(screen.getByRole("radio", { name: /Everyone in your organization/ }));
      fireEvent.click(create());
      await screen.findByTestId("artifact-problem");
      expect(screen.queryByText("Your link is ready")).toBeNull();
      expect(screen.queryByLabelText("Link")).toBeNull();
      cleanup();
    }
  });

  it("a clipboard failure says how to copy by hand", async () => {
    await shareOrg();
    writeText.mockRejectedValueOnce(new Error("denied"));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    });
    expect(screen.getByRole("alert").textContent).toContain("Select it and copy it by hand");
  });

  it("opens in the browser and goes to Manage links", async () => {
    const props = await shareOrg();
    fireEvent.click(screen.getByRole("button", { name: /Open in browser/ }));
    expect(invokedWith("open_external")[0]).toEqual({ url: URL_OK });
    fireEvent.click(screen.getByRole("button", { name: "Manage links" }));
    expect(props.onManage).toHaveBeenCalled();
  });

  it("a restricted link tells the sharer they can open it too, and offers Open and Copy (R21-b)", async () => {
    await shareOrg();
    const note = screen.getByTestId("artifact-access");
    expect(note.textContent).toBe("You and the people you shared it with can open this link by signing in with your account.");
    expect(screen.getByRole("button", { name: /Open in browser/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copy" })).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/only the recipient/i);
  });

  it("Spanish: the sharer and the people it is shared with can open it, natural copy (R21-b)", async () => {
    renderDialog({ profileId: "nan", locale: "es" });
    addEmail("ana@example.com");
    expect(screen.getByTestId("artifact-risk").textContent).toContain(
      "Solo tú y estas personas podréis abrir este archivo, iniciando sesión con vuestra cuenta de NaN.",
    );
    fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Tu enlace está listo");
    const note = screen.getByTestId("artifact-access").textContent ?? "";
    expect(note).toBe("Tú y las personas con las que lo compartes podéis abrir este enlace iniciando sesión con vuestra cuenta.");
    expect(note).not.toContain("—");
    expect(screen.getByRole("button", { name: /Abrir en el navegador/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copiar" })).toBeTruthy();
  });

  it("a public link says anyone can open it, not the account note", async () => {
    renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect(screen.queryByTestId("artifact-access")).toBeNull();
  });

  it("a public link repeats the reminder", async () => {
    renderDialog();
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect(screen.getByText("Anyone with this link can open the file.").tagName).toBe("STRONG");
  });
});

describe("ShareArtifactDialog: errors", () => {
  async function failWith(reply: () => unknown, profileId = "helmcode") {
    const props = renderDialog({ profileId, table: core({ artifact_share: reply }) });
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    fireEvent.click(accept());
    fireEvent.click(create());
    return props;
  }

  it.each([
    [{ status: 413, body: { error: "too_large" } }, "too large to share (8 MB at most)"],
    [{ status: 415, body: { error: "unsupported_type" } }, "This file type cannot be shared"],
    [{ status: 409, body: { error: "quota_exceeded" } }, "limit of shared links"],
    [{ status: 429, body: null }, "Too many attempts"],
    [{ status: 500, body: "<html>" }, "Something went wrong"],
  ])("server %j reads friendly copy", async (reply, text) => {
    await failWith(() => reply);
    expect((await screen.findByTestId("artifact-problem")).textContent).toContain(text);
  });

  it("an expired session offers to sign in again", async () => {
    const props = await failWith(() => {
      throw { code: "no_session", detail: "no_session" };
    });
    const line = await screen.findByTestId("artifact-problem");
    fireEvent.click(within(line).getByRole("button", { name: "Sign in again" }));
    expect(props.onSignIn).toHaveBeenCalled();
  });

  it("a 404 means the feature is off: the caller hides it", async () => {
    const props = await failWith(() => ({ status: 404, body: null }));
    expect((await screen.findByTestId("artifact-problem")).textContent).toContain("not available");
    expect(props.onDisabled).toHaveBeenCalled();
  });

  it("entitlement_required switches to the membership copy", async () => {
    await failWith(() => ({ status: 403, body: { error: "entitlement_required" } }), "nan");
    expect(await screen.findByText("Sharing links is part of the membership")).toBeTruthy();
  });

  it("a file outside the grants reads as such", async () => {
    await failWith(() => {
      throw { code: "source_refused", detail: "source_refused", reason: "no_grant" };
    });
    expect((await screen.findByTestId("artifact-problem")).textContent).toContain("working folders");
  });
});

describe("ShareArtifactDialog: paywall and Escape", () => {
  it("paywall availability shows the membership copy instead of the form", () => {
    const props = renderDialog({ profileId: "nan", availability: "paywall" });
    expect(screen.getByText("Sharing links is part of the membership")).toBeTruthy();
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.queryByRole("button", { name: "Done" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Got it" }));
    expect(props.onClose).toHaveBeenCalled();
  });

  it("Escape cancels", () => {
    const props = renderDialog({ profileId: "nan" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(props.onClose).toHaveBeenCalled();
  });
});

describe("ShareArtifactDialog: no key material in logs", () => {
  it("nothing sk-like, no Bearer and no link reaches the console", async () => {
    const lines: string[] = [];
    for (const level of ["log", "info", "warn", "error", "debug"] as const) {
      vi.spyOn(console, level).mockImplementation((...args: unknown[]) => {
        lines.push(args.map((arg) => (typeof arg === "string" ? arg : JSON.stringify(arg))).join(" "));
      });
    }
    renderDialog({
      table: core({
        artifact_share: () => ({
          status: 201,
          body: { artifact: { id: "0b9c6f1e-2d3a-4b5c-8d7e-9f0a1b2c3d4e" }, url: URL_OK, debug: "sk-hke_LEAKLEAKLEAK" },
        }),
      }),
    });
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    const joined = lines.join("\n");
    expect(joined).not.toMatch(/sk-/);
    expect(joined).not.toMatch(/bearer/i);
    expect(joined).not.toContain(URL_OK);
    // The dialog never renders anything but the https link from the reply.
    expect(document.body.textContent).not.toContain("sk-hke_");
  });
});

describe("ShareArtifactDialog: members unavailable copy", () => {
  const cases: Array<[Locale, RegExp, string]> = [
    ["en", /Team members/, "Could not load your team. Share with your whole organization or try again later."],
    ["es", /Miembros del equipo/, "No se pudo cargar tu equipo. Comparte con toda la organización o vuelve a intentarlo más tarde."],
  ];
  for (const [locale, radio, copy] of cases) {
    it(`${locale}: a failed members list says so instead of an empty picker`, async () => {
      renderDialog({ locale, table: core({ artifacts_request: () => ({ status: 500, body: null }) }) });
      fireEvent.click(screen.getByRole("radio", { name: radio }));
      const alert = await screen.findByText(copy);
      expect(alert.getAttribute("role")).toBe("alert");
      expect(screen.queryByRole("searchbox")).toBeNull();
    });
  }
});

// R20-A audit: opening the dialog never throws, whatever the members list
// answers (empty, unreadable, unavailable) and in every scope.
describe("ShareArtifactDialog: first open never throws (R20-A)", () => {
  const answers: Array<[string, unknown]> = [
    ["an empty members list", { status: 200, body: { items: [] } }],
    ["a null members list", { status: 200, body: { items: null } }],
    ["a failed members list", { status: 500, body: null }],
    ["no reply at all", undefined],
  ];
  for (const [name, reply] of answers) {
    it(`${name}: every scope renders`, async () => {
      renderDialog({ table: core({ artifacts_request: () => reply }) });
      for (const scope of [/Team members/, /Everyone in your organization/, /Public/]) {
        fireEvent.click(screen.getByRole("radio", { name: scope }));
      }
      fireEvent.click(screen.getByRole("radio", { name: /Team members/ }));
      // Whatever the list said, the members field settles (no endless loading).
      await waitFor(() => expect(screen.queryByText(/Loading members/i)).toBeNull());
      expect(screen.getByRole("dialog", { name: "Share as a link" })).toBeTruthy();
    });
  }
});

describe("ShareArtifactDialog: snapshot details", () => {
  const summary = () => screen.getByRole("region", { name: "Link details" }).textContent;

  it("reviews the selected people and duration together, then uses only the returned snapshot and expiry dates", async () => {
    const created = "2026-03-08T15:05:00Z";
    const expires = "2026-04-07T15:05:00Z";
    renderDialog({
      table: core({
        artifact_share: () => ({ status: 201, body: {
          artifact: { id: "123", created_at: created, expires_at: expires }, url: URL_OK,
        } }),
      }),
    });
    fireEvent.click(await screen.findByRole("checkbox", { name: "bob@acme.com" }));
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "30" } });
    expect(summary()).toContain("You and bob@acme.com");
    expect(summary()).not.toContain("ana@acme.com");
    expect(summary()).toContain("Expires in 30 days");
    expect(summary()).toContain(new Intl.DateTimeFormat("en", { dateStyle: "medium" }).format(new Date()));
    expect(summary()).toContain("Later edits will not change this copy");
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    const format = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });
    expect(summary()).toContain("You and bob@acme.com");
    expect(summary()).toContain("Copy created " + format.format(new Date(created)));
    expect(summary()).toContain("Expires " + format.format(new Date(expires)));
    expect(summary()).not.toContain("Expires in");
  });

  it("updates the audience when switching to public and distinguishes the requested duration from missing dates", async () => {
    renderDialog({ profileId: "nan" });
    addEmail("ana@example.com");
    expect(summary()).toContain("You and ana@example.com");
    fireEvent.click(screen.getByRole("radio", { name: /Public/ }));
    expect(summary()).not.toContain("ana@example.com");
    expect(summary()).toContain("anyone with the link");
    expect(summary()).toContain("Expires in 7 days");
    fireEvent.click(accept());
    fireEvent.click(create());
    await screen.findByText("Your link is ready");
    expect(summary()).toContain("Requested duration: 7 days");
    expect(summary()).not.toMatch(/Copy created|No expiry|Invalid Date/);
  });

  it("shows a Spanish review for a perpetual organization link", async () => {
    renderDialog({ locale: "es" });
    fireEvent.click(screen.getByRole("radio", { name: /Toda tu organización/ }));
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "0" } });
    const text = screen.getByRole("region", { name: "Detalles del enlace" }).textContent;
    expect(text).toContain("Toda tu organización");
    expect(text).toContain("Sin caducidad");
    expect(text).toContain("Los cambios posteriores no se reflejarán en esta copia");
    await waitFor(() => expect(invokedWith("artifacts_request")).toHaveLength(1));
  });
});
