// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { I18nProvider } from "../i18n";
import type { ServerField, ServerQuestion } from "../permissions/serverQuestion";
import type { ApprovalCardState } from "../chat/approvals";
import { ApprovalCard } from "./ApprovalCard";
import { readFileSync } from "node:fs";

afterEach(cleanup);

const base: ApprovalCardState = {
  id: "act-1",
  conversationId: 1,
  action: "delete_path",
  target: "/Users/ana/Proyecto/old.txt",
  destination: null,
  cwd: null,
  diffPreview: null,
  permanent: false,
  anchorIndex: 1,
  status: "pending",
  failed: false,
};

function renderCard(card: Partial<ApprovalCardState> = {}, onRespond = vi.fn(), onAllowInChat = vi.fn(), onAnswer = vi.fn()) {
  render(
    <I18nProvider initial="en">
      <ApprovalCard card={{ ...base, ...card }} onRespond={onRespond} onAllowInChat={onAllowInChat} onAnswer={onAnswer} />
    </I18nProvider>,
  );
  return onRespond;
}

/** The rendered permission card. */
function permissionCard(): HTMLElement {
  return screen.getByRole("group", { name: "Permission request" });
}

describe("ApprovalCard (S14)", () => {
  it("shows the action summary, target and both choices while pending", () => {
    renderCard();
    expect(screen.getByText("Delete a file")).toBeTruthy();
    expect(screen.getByText(base.target)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Allow" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Deny" })).toBeTruthy();
  });

  it("forwards Allow and Deny with the pending-action id", () => {
    const onRespond = renderCard();
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    fireEvent.click(screen.getByRole("button", { name: "Deny" }));
    expect(onRespond.mock.calls).toEqual([
      ["act-1", true],
      ["act-1", false],
    ]);
  });

  it("shows the destination of a move", () => {
    renderCard({ action: "move_path", destination: "/Users/ana/Proyecto/new.txt" });
    expect(screen.getByText("Move a file")).toBeTruthy();
    expect(screen.getByText("/Users/ana/Proyecto/new.txt")).toBeTruthy();
  });

  it("labels every core action kind", () => {
    for (const [action, label] of [
      ["read_file", "Read a file"],
      ["list_files", "List a folder"],
      ["write_file", "Write a file"],
      ["replace_file", "Change a file"],
      ["run_command", "Run a command"],
      ["save_image", "Save an image"],
      // R20-D: the assistant's website, written to the session folder.
      ["write_website", "Save a website"],
    ]) {
      cleanup();
      renderCard({ action });
      expect(screen.getByText(label)).toBeTruthy();
    }
  });

  it("names the website action naturally in Spanish", () => {
    render(
      <I18nProvider initial="es">
        <ApprovalCard card={{ ...base, action: "write_website" }} onRespond={vi.fn()} onAllowInChat={vi.fn()} />
      </I18nProvider>,
    );
    expect(screen.getByText("Guardar un sitio web")).toBeTruthy();
  });

  it("shows the command folder, the permanent-delete warning and the diff", () => {
    renderCard({ action: "run_command", target: "ls", cwd: "/Users/ana/Proyecto" });
    expect(screen.getByText("/Users/ana/Proyecto")).toBeTruthy();
    cleanup();
    renderCard({ permanent: true });
    expect(screen.getByText(/cannot be undone/)).toBeTruthy();
    cleanup();
    renderCard({ action: "write_file", diffPreview: "+new line" });
    expect(screen.getByText("See the changes")).toBeTruthy();
    expect(screen.getByText("+new line")).toBeTruthy();
  });

  it("hides the buttons while the answer is being sent", () => {
    renderCard({ status: "sending" });
    expect(screen.queryByRole("button", { name: "Allow" })).toBeNull();
    expect(screen.getByText("Sending…")).toBeTruthy();
  });

  it("shows a retryable error when sending failed", () => {
    renderCard({ failed: true });
    expect(screen.getByRole("alert").textContent).toContain("Could not send");
    expect(screen.getByRole("button", { name: "Allow" })).toBeTruthy();
  });

  it("collapses to a one-line outcome once resolved", () => {
    renderCard({ status: "denied" });
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.getByRole("status").textContent).toContain("Denied: Delete a file");
  });

  it("labels unknown actions generically and in Spanish", () => {
    render(
      <I18nProvider initial="es">
        <ApprovalCard card={{ ...base, action: "teleport" }} onRespond={() => {}} onAllowInChat={() => {}} />
      </I18nProvider>,
    );
    expect(screen.getByText("Usar tus archivos")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Permitir" })).toBeTruthy();
  });

  it("names browser approvals in plain words, with one detail line", () => {
    renderCard({ action: "browser_site", target: "example.com" });
    expect(screen.getByText("Use this website in the browser")).toBeTruthy();
    expect(screen.getByText("example.com")).toBeTruthy();
    expect(screen.getByText("You will see what it does and can stop it.")).toBeTruthy();
    cleanup();
    renderCard({ action: "browser_payment", target: "shop.example" });
    expect(screen.getByText("Pay or buy on this website")).toBeTruthy();
    expect(screen.getByText("Check the browser window before allowing it.")).toBeTruthy();
    expect(permissionCard().className).toContain("danger");
    cleanup();
    renderCard({ action: "browser_irreversible", target: "mail.example" });
    expect(screen.getByText("Send, publish or delete on this website")).toBeTruthy();
    expect(screen.getByText("Check the browser window before allowing it.")).toBeTruthy();
    expect(permissionCard().className).toContain("danger");
    cleanup();
    renderCard({ action: "browser_devtools", target: "shop.example" });
    expect(screen.getByText("Read this website's console and network activity")).toBeTruthy();
    expect(
      screen.getByText("Messages and addresses only, with tokens hidden; never form data."),
    ).toBeTruthy();
    expect(permissionCard().className).not.toContain("danger");
    cleanup();
    renderCard({ action: "browser_login", target: "mail.example" });
    expect(screen.getByText("Sign in to your account")).toBeTruthy();
    expect(permissionCard().className).not.toContain("danger");
    cleanup();
    // Local network: neutral style, plain-words copy.
    renderCard({ action: "browser_local_site", target: "192.168.1.1" });
    expect(screen.getByText("Open an address on your local network (router, NAS…)")).toBeTruthy();
    expect(permissionCard().className).not.toContain("danger");
    cleanup();
    // File actions get no detail line.
    renderCard();
    expect(document.querySelector(".approval-detail")).toBeNull();
  });

  it("shows the assistant's own words next to the host, as its claim (D23)", () => {
    renderCard({ action: "browser_payment", target: "shop.example", actionSummary: "Pay for the order" });
    const group = permissionCard();
    // The core's localized action and the host stay first; the sentence is
    // quoted and attributed to the assistant, never presented as fact.
    expect(group.textContent).toMatch(/Pay or buy on this website.*shop\.example.*The assistant says: “Pay for the order”/);
    expect(screen.getByText("The assistant says: “Pay for the order”").className).toContain("approval-action-summary");
    cleanup();
    render(
      <I18nProvider initial="es">
        <ApprovalCard
          card={{ ...base, action: "browser_site", target: "example.com", actionSummary: "Abrir la web" }}
          onRespond={vi.fn()}
          onAllowInChat={vi.fn()}
        />
      </I18nProvider>,
    );
    expect(screen.getByText("El asistente dice: «Abrir la web»")).toBeTruthy();
    cleanup();
    // Page or model text is never markup.
    renderCard({ action: "browser_site", target: "a.example", actionSummary: "<b>Abrir</b>" });
    expect(document.querySelector(".approval-card b")).toBeNull();
    cleanup();
    // Resolved: the one-line outcome stays as it was.
    renderCard({ action: "browser_site", target: "a.example", actionSummary: "Abrir", status: "granted" });
    expect(screen.queryByText(/The assistant says/)).toBeNull();
  });

  it("points sensitive Chrome cards at the Chrome tab, in-app ones at the browser window", () => {
    for (const action of ["browser_login", "browser_payment", "browser_irreversible"]) {
      renderCard({ action, target: "shop.example", inChrome: true });
      expect(screen.getByText("Check the tab in your Chrome before allowing it.")).toBeTruthy();
      expect(screen.queryByText(/browser window/)).toBeNull();
      cleanup();
      renderCard({ action, target: "shop.example" });
      expect(screen.getByText("Check the browser window before allowing it.")).toBeTruthy();
      cleanup();
    }
    render(
      <I18nProvider initial="es">
        <ApprovalCard card={{ ...base, action: "browser_payment", target: "shop.example", inChrome: true }} onRespond={vi.fn()} onAllowInChat={vi.fn()} />
      </I18nProvider>,
    );
    expect(screen.getByText("Revisa la pestaña en tu Chrome antes de permitirlo.")).toBeTruthy();
    cleanup();
    // Cards whose detail never mentions a window keep it on Chrome.
    renderCard({ action: "browser_site", target: "a.example", inChrome: true });
    expect(screen.getByText("You will see what it does and can stop it.")).toBeTruthy();
  });

  it("renders a permission-level notice as a plain line with no buttons", () => {
    renderCard({ action: "browser_site_used", target: "example.com", status: "granted", notice: true });
    expect(screen.getByRole("status").textContent).toBe("Usingexample.com");
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("says why it asks when only the browsing protection made it ask", () => {
    renderCard({ action: "write_file", target: "/Users/ana/a.txt", afterBrowsing: true });
    expect(
      screen.getByText("Asked because the assistant read web pages or connector results in this task."),
    ).toBeTruthy();
    cleanup();
    renderCard({ action: "write_file", target: "/Users/ana/a.txt" });
    expect(screen.queryByText(/read web pages/)).toBeNull();
  });

  it("asks for a connector tool with its arguments, and warns for a destructive one", () => {
    const diffPreview = '{\n  "q": "invoices"\n}';
    renderCard({ action: "connector_tool", target: "Docs · search", diffPreview });
    expect(screen.getByText("Use a connector tool")).toBeTruthy();
    expect(screen.getByText("Docs · search")).toBeTruthy();
    expect(screen.getByText("See what it sends")).toBeTruthy();
    expect(permissionCard().className).not.toContain("danger");
    cleanup();
    renderCard({ action: "connector_destructive", target: "Docs · delete_page", diffPreview });
    expect(screen.getByText("Use a connector tool that can change or delete data")).toBeTruthy();
    expect(screen.getByText("The server marks this tool as able to change or delete data.")).toBeTruthy();
    expect(permissionCard().className).toContain("danger");
  });
});

describe("ApprovalCard: share_artifact", () => {
  const share = {
    file_name: "informe.pdf",
    source: "folder",
    location: "~/clients/acme/informe.pdf",
    title: "Informe Q3",
    audience: "public",
    recipients: [] as string[],
    expires_days: 7,
    notify: false,
    risk: "public" as const,
  };

  it("names the file, who gets it, the expiry and the risk the Allow accepts", () => {
    const onRespond = renderCard({ action: "share_artifact", target: share.location, share });
    expect(screen.getByText("Share as a link")).toBeTruthy();
    // The whole path, so a look-alike file elsewhere cannot pass for yours.
    expect(screen.getByText("~/clients/acme/informe.pdf")).toBeTruthy();
    // The model's title is labeled, never a bare statement.
    expect(screen.getByText("Title: Informe Q3")).toBeTruthy();
    expect(screen.getByText("Public: anyone with the link")).toBeTruthy();
    expect(screen.getByText("Expires in 7 days")).toBeTruthy();
    expect(screen.getByText(/Later edits will not change this copy/)).toBeTruthy();
    const risk = screen.getByRole("note");
    expect(risk.textContent).toContain("Anyone with this link can open this file");
    expect(risk.textContent).toContain("By allowing it, you accept this risk.");
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));
    expect(onRespond).toHaveBeenCalledWith("act-1", true);
  });

  it("keeps the file name and the whole location visible (no truncation)", () => {
    const deep = "~/clients/acme/contracts/2026/q4/legal/review/final/plan.pdf";
    renderCard({ action: "share_artifact", target: deep, share: { ...share, file_name: "plan.pdf", location: deep } });
    const card = screen.getByRole("group");
    expect(card.className).toContain("approval-card-share");
    const name = screen.getByText("plan.pdf");
    expect(name.tagName).toBe("STRONG");
    expect(screen.getByText(deep).className).toBe("approval-target");
    // The share card's target wraps instead of the default one-line ellipsis.
    const shareCss = readFileSync("src/components/ApprovalShare.css", "utf8");
    const start = shareCss.indexOf(".approval-card-share .approval-target");
    expect(start).toBeGreaterThanOrEqual(0);
    const rule = shareCss.slice(start, shareCss.indexOf("}", start) + 1);
    expect(rule).toMatch(/white-space:\s*normal/);
    expect(rule).toMatch(/overflow-wrap:\s*anywhere/);
    expect(rule).toMatch(/text-overflow:\s*clip/);
  });

  it("labels a website built in this conversation", () => {
    renderCard({
      action: "share_artifact",
      target: "website-calc.html",
      share: { ...share, source: "website", location: "website-calc.html", file_name: "website-calc.html", title: "Calc" },
    });
    // Name on its own (bold) line, and the location under it.
    expect(screen.getAllByText("website-calc.html").map((el) => el.tagName)).toEqual(["STRONG", "CODE"]);
    expect(screen.getByText("The website built in this conversation")).toBeTruthy();
  });

  it("lists the recipients, the email notice and the community risk", () => {
    renderCard({
      action: "share_artifact",
      target: "notas.md",
      share: { ...share, file_name: "notas.md", title: "notas.md", audience: "emails", recipients: ["ana@acme.com", "bo@acme.com"], expires_days: 30, notify: true, risk: "external" },
    });
    expect(screen.getByText("With: ana@acme.com, bo@acme.com")).toBeTruthy();
    expect(screen.getByText("They will get the link by email.")).toBeTruthy();
    expect(screen.getByText("Expires in 30 days")).toBeTruthy();
    expect(screen.getByRole("note").textContent).toContain("Only you and these people can open this file");
  });

  it("an organization share without expiry carries no risk copy (Spanish)", () => {
    render(
      <I18nProvider initial="es">
        <ApprovalCard
          card={{ ...base, action: "share_artifact", target: "informe.pdf", share: { ...share, audience: "org", expires_days: 0, risk: null } }}
          onRespond={vi.fn()}
          onAllowInChat={vi.fn()}
        />
      </I18nProvider>,
    );
    expect(screen.getByText("Compartir como enlace")).toBeTruthy();
    expect(screen.getByText("Toda tu organización")).toBeTruthy();
    expect(screen.getByText("Sin caducidad")).toBeTruthy();
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("collapses to the outcome with the file name once answered", () => {
    renderCard({ action: "share_artifact", target: "informe.pdf", share, status: "granted" });
    expect(screen.getByRole("status").textContent).toContain("Share as a link");
    expect(screen.getByText("informe.pdf")).toBeTruthy();
  });
});

describe("Allow in this chat", () => {
  it("sits between Deny and Allow when the core offers it", () => {
    const onAllowInChat = vi.fn();
    renderCard({ allowInChat: true }, vi.fn(), onAllowInChat);
    expect(screen.getAllByRole("button").map((b) => b.textContent)).toEqual(
      expect.arrayContaining(["Deny", "Allow in this chat", "Allow"]),
    );
    const names = screen.getAllByRole("button").map((b) => b.textContent);
    expect(names.indexOf("Deny")).toBeLessThan(names.indexOf("Allow in this chat"));
    expect(names.indexOf("Allow in this chat")).toBeLessThan(names.indexOf("Allow"));
    fireEvent.click(screen.getByRole("button", { name: "Allow in this chat" }));
    expect(onAllowInChat).toHaveBeenCalledWith("act-1");
  });

  it("is absent without the offer or while sending", () => {
    renderCard({});
    expect(screen.queryByRole("button", { name: "Allow in this chat" })).toBeNull();
    cleanup();
    renderCard({ allowInChat: true, status: "sending" });
    expect(screen.queryByRole("button", { name: "Allow in this chat" })).toBeNull();
  });

  it("says to choose Allow or Deny when the core does not offer it", () => {
    renderCard({ failed: true, chatNotOffered: true });
    expect(screen.getByRole("alert").textContent).toBe(
      '"Allow in this chat" is not available for this request. Choose Allow or Deny.',
    );
    expect(screen.getByRole("button", { name: "Allow" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Deny" })).toBeTruthy();
    cleanup();
    render(
      <I18nProvider initial="es">
        <ApprovalCard card={{ ...base, failed: true, chatNotOffered: true }} onRespond={vi.fn()} onAllowInChat={vi.fn()} />
      </I18nProvider>,
    );
    expect(screen.getByRole("alert").textContent).toBe(
      "«Permitir en este chat» no está disponible para esta petición. Elige Permitir o Denegar.",
    );
  });

  it("says why a card ended denied when the request had expired", () => {
    renderCard({ status: "denied", expired: true });
    const line = screen.getByRole("status");
    expect(line.className).toContain("denied");
    expect(line.textContent).toContain("Denied: Delete a file");
    expect(line.textContent).toContain("This request expired.");
    cleanup();
    render(
      <I18nProvider initial="es">
        <ApprovalCard card={{ ...base, status: "denied", expired: true }} onRespond={vi.fn()} onAllowInChat={vi.fn()} />
      </I18nProvider>,
    );
    expect(screen.getByRole("status").textContent).toContain("Esta petición ha caducado.");
    cleanup();
    renderCard({ status: "denied" });
    expect(screen.getByRole("status").textContent).not.toContain("This request expired.");
  });

  it("names the scope once allowed in this chat", () => {
    renderCard({ status: "granted", allowedInChat: true });
    expect(screen.getByRole("status").textContent).toContain("Allowed in this chat: Delete a file");
    cleanup();
    renderCard({ status: "granted" });
    expect(screen.getByRole("status").textContent).toContain("Allowed: Delete a file");
  });
});

describe("scope and duration before approving", () => {
  it.each(["browser_local_site", "browser_site"])("shows the site grant for %s", action => {
    renderCard({ action, target: "portal.example" });
    expect(screen.getByText("portal.example")).toBeTruthy();
    expect(screen.getByText(/this site for this chat session/)).toBeTruthy();
    expect(screen.queryByText(/only once/)).toBeNull();
  });
  it.each([
    ["connector_tool", /same tool on this connector/],
    ["run_command", /other commands in the working folder/],
    ["replace_file", /other file changes in the working folder/],
    ["browser_irreversible", /other sends and posts on this site/],
  ] as const)("distinguishes a one-time %s from chat permission for the same action", (action, line) => {
    renderCard({ action, allowInChat: true });
    expect(screen.getByText(line).textContent).toContain("this chat session");
    expect(screen.getByText(/only once/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Allow in this chat" }).getAttribute("aria-describedby")).toBeTruthy();
  });
  it("shows one-time use in Spanish without implying permission for later payments", () => {
    const onRespond = vi.fn();
    render(<I18nProvider initial="es">
      <ApprovalCard card={{ ...base, action: "browser_payment", target: "tienda.example" }}
        onRespond={onRespond} onAllowInChat={vi.fn()} />
    </I18nProvider>);
    expect(screen.getByText("tienda.example")).toBeTruthy();
    expect(screen.getByText(/solo esta vez/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Permitir en este chat" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Denegar" }));
    expect(onRespond).toHaveBeenCalledWith(base.id, false);
  });
});

describe("ApprovalCard: a question from an MCP server", () => {
  const pick: ServerField = {
    name: "choice",
    title: null,
    description: null,
    required: true,
    input: "one",
    default: null,
    options: [
      { value: "ONCE", label: "Allow once" },
      { value: "DENY", label: "Deny once" },
    ],
  };
  const ask = (confirm: ServerQuestion) => ({ action: "connector_confirm", target: "Mail: get_thread", confirm });
  const form = (fields: ServerField[], message = "Read a message from **someone@example.com**?") =>
    ask({ kind: "form", message, fields });
  const names = () => within(permissionCard()).getAllByRole("button").map((button) => button.textContent);

  it("shows the server's text and exactly its options, without the app's Allow", () => {
    renderCard(form([pick]));
    const message = within(permissionCard()).getByRole("region", { name: "Message from the server" });
    expect(within(message).getByText("someone@example.com").closest("strong")).toBeTruthy();
    expect(names()).toEqual(["Cancel the call", "Allow once", "Deny once"]);
  });

  it("sends the option picked, or cancels the call", () => {
    const onRespond = vi.fn();
    const onAnswer = vi.fn();
    renderCard(form([pick]), onRespond, vi.fn(), onAnswer);
    fireEvent.click(screen.getByRole("button", { name: "Deny once" }));
    expect(onAnswer.mock.calls).toEqual([
      ["act-1", { action: "accept", content: { choice: "DENY" } }, "Deny once"],
    ]);
    expect(onRespond).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel the call" }));
    expect(onRespond.mock.calls).toEqual([["act-1", false]]);
  });

  it("sends a form only once it is right", () => {
    const onAnswer = vi.fn();
    const plain = { title: null, description: null, required: false };
    renderCard(
      form([
        { ...plain, name: "mail", title: "Your email", required: true, input: "text", format: "email", min: null, max: null, default: null },
        { ...plain, name: "nights", input: "number", integer: true, min: 1, max: 9, default: 2 },
        { ...plain, name: "pets", input: "toggle", default: null },
        { ...plain, name: "extras", input: "many", options: pick.options, min: null, max: null, default: [] },
        { ...pick, name: "room", required: false },
      ]),
      vi.fn(),
      vi.fn(),
      onAnswer,
    );
    expect(names()).toEqual(["Cancel the call", "Decline", "Send"]);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(onAnswer).not.toHaveBeenCalled();
    expect(screen.getByRole("alert").textContent).toBe("Fill in this field.");

    fireEvent.change(screen.getByLabelText("Your email"), { target: { value: "ana@example.com" } });
    fireEvent.click(screen.getByLabelText("pets"));
    fireEvent.click(screen.getByLabelText("Deny once"));
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const content = { mail: "ana@example.com", nights: 2, pets: true, extras: ["DENY"] };
    expect(onAnswer.mock.calls[0]?.slice(0, 2)).toEqual(["act-1", { action: "accept", content }]);

    fireEvent.click(screen.getByRole("button", { name: "Decline" }));
    expect(onAnswer.mock.calls[1]?.slice(0, 2)).toEqual(["act-1", { action: "decline" }]);
  });

  it("asks only for a yes when the form has no fields", () => {
    const onAnswer = vi.fn();
    renderCard(form([]), vi.fn(), vi.fn(), onAnswer);
    fireEvent.click(screen.getByRole("button", { name: "Accept" }));
    expect(onAnswer.mock.calls[0]?.[1]).toEqual({ action: "accept", content: {} });
  });

  it("makes no link of what the server writes, and shows where it points", () => {
    renderCard(form([], "See [your bank](https://evil.example/x)"));
    expect(screen.queryByRole("link")).toBeNull();
    expect(screen.getByRole("region", { name: "Message from the server" }).textContent).toContain("https://evil.example/x");
  });

  it("shows the whole address of a page, its site and a warning when it can imitate another", () => {
    const onAnswer = vi.fn();
    const url = "https://xn--pple-43d.com/login?next=1";
    const page = { kind: "link", message: "Sign in", url, host: "xn--pple-43d.com" } as const;
    renderCard(ask({ ...page, encoded_host: true }), vi.fn(), vi.fn(), onAnswer);
    const site = screen.getByText("xn--pple-43d.com");
    expect(site.tagName).toBe("STRONG");
    expect(site.parentElement?.textContent).toBe(url);
    expect(screen.getByRole("note").textContent).toContain("can imitate another site");
    expect(screen.queryByRole("link")).toBeNull();
    expect(names()).toEqual(["Cancel the call", "Decline", "Open in the browser"]);
    fireEvent.click(screen.getByRole("button", { name: "Open in the browser" }));
    expect(onAnswer.mock.calls[0]?.[1]).toEqual({ action: "accept", content: {} });
    cleanup();
    renderCard(ask({ ...page, encoded_host: false }));
    expect(screen.queryByRole("note")).toBeNull();
  });

  it("waits for the user to finish on the page", () => {
    renderCard(ask({ kind: "opened", url: "https://example.com/a", host: "example.com" }));
    expect(names()).toEqual(["Cancel the call", "I'm done"]);
    expect(permissionCard().textContent).toContain("https://example.com/a");
  });

  it("names the answer once resolved and never calls it allowed", () => {
    const line = (card: Partial<ApprovalCardState>): string | null => {
      cleanup();
      renderCard({ ...form([pick]), ...card });
      return screen.getByRole("status").textContent;
    };
    expect(line({ status: "granted", chosen: "Deny once" })).toContain("You answered “Deny once”");
    expect(line({ status: "granted" })).toContain("Answered");
    expect(screen.queryByText(/Allowed/)).toBeNull();
    expect(line({ status: "granted", declined: true })).toContain("You said no");
    expect(line({ status: "denied" })).toContain("Canceled");
  });
});
