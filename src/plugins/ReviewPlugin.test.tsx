import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { I18nProvider } from "../i18n";
import { emit, invokedWith } from "../test/tauriMock";
import { PLUGINS_CHANGED_EVENT } from "./api";
import { fakeCore } from "./fakeCore";
import type { Changes, FileChange, Review } from "./review";
import { ReviewPlugin } from "./ReviewPlugin";
import { projectPlugin, review, skill } from "./testData";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

afterEach(cleanup);

const HOSTILE = '<img src=x onerror="alert(1)"> [link](https://evil.example)';
const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

function show(shown: Review, locale: "es" | "en" = "es") {
  const core = fakeCore({ plugins: [projectPlugin({ approval: "new" })], review: shown });
  const [onNotNow, onApproved] = [vi.fn(), vi.fn()];
  const { container } = render(
    <I18nProvider initial={locale}>
      <ReviewPlugin project="web" dir="issues" onNotNow={onNotNow} onApproved={onApproved} />
    </I18nProvider>,
  );
  return { core, container, onNotNow, onApproved };
}

describe("reviewing a plugin for the first time", () => {
  it("shows everything it has as plain text", async () => {
    const { container } = show(
      review({
        name: HOSTILE,
        description: HOSTILE,
        connectors: { a: { name: HOSTILE, url: "https://mcp.example/mcp", auth: "automatic" } },
        skills: [skill({ title: HOSTILE, description: HOSTILE, instructions: HOSTILE })],
        files: [
          { path: "skills/minutes/scripts/run.py", role: "script", bytes: 10, text: HOSTILE },
          { path: "logo.png", role: "other", bytes: 2048, text: null },
        ],
      }),
    );
    expect(await screen.findByRole("heading", { level: 1, name: `Revisar «${HOSTILE}»` })).toBeTruthy();
    expect(container.querySelector("img[src=x], a")).toBeNull();
    expect(screen.getByText("https://mcp.example/mcp")).toBeTruthy();
    expect(screen.getByText("Tendrás que autorizarlo")).toBeTruthy();
    const scripts = within(screen.getByRole("region", { name: "Incluye un script" }));
    expect(scripts.getByText("skills/minutes/scripts/run.py")).toBeTruthy();
    expect(screen.getByText(/No se puede mostrar su contenido/)).toBeTruthy();
  });

  it("approves exactly what is on screen", async () => {
    const { onApproved } = show(review());
    await screen.findByRole("heading", { level: 1 });
    click("Aprobar plugin");
    await waitFor(() => expect(onApproved).toHaveBeenCalledOnce());
    expect(invokedWith("plugins_approve")).toEqual([{ request: { project: "web", dir: "issues", sha256: "h1" } }]);
  });

  it("does not change under the reader, and asks again when it changed", async () => {
    const { core, onApproved } = show(review());
    await screen.findByRole("heading", { level: 1 });
    core.review = review({ sha256: "h2", description: "Now with something else" });
    emit(PLUGINS_CHANGED_EVENT, null);
    expect(screen.queryByText("Now with something else")).toBeNull();
    click("Aprobar plugin");
    expect((await screen.findByRole("alert")).textContent).toBe("El plugin ha cambiado. Revísalo otra vez.");
    expect(screen.getByText("Now with something else")).toBeTruthy();
    expect(onApproved).not.toHaveBeenCalled();
    click("Aprobar plugin");
    await waitFor(() => expect(onApproved).toHaveBeenCalledOnce());
  });

  it("shows the characters that hide or turn the text around", async () => {
    const { container } = show(
      review({
        name: "Is\u200bsues",
        connectors: {},
        skills: [skill({ instructions: "Read \u202ecod.exe" })],
        files: [{ path: "skills/minutes/run\u2066.py", role: "script", bytes: 1, text: "a\u{e0041}" }],
      }),
    );
    await screen.findByRole("heading", { level: 1, name: "Revisar «Is[U+200B]sues»" });
    expect(container.textContent).toContain("Read [U+202E]cod.exe");
    expect(container.textContent).toContain("run[U+2066].py");
    expect(container.textContent).toContain("a[U+E0041]");
  });

  it("does not bring its answer to the screen of another plugin", async () => {
    let answer: (view: unknown) => void = () => {};
    const [onNotNow, onApproved] = [vi.fn(), vi.fn()];
    fakeCore(
      { plugins: [projectPlugin({ approval: "new" })], review: review() },
      { plugins_approve: () => new Promise((resolve) => (answer = resolve)) },
    );
    const reviewing = (dir: string) => (
      <I18nProvider initial="es">
        <ReviewPlugin project="web" dir={dir} onNotNow={onNotNow} onApproved={onApproved} />
      </I18nProvider>
    );
    const { rerender } = render(reviewing("issues"));
    await screen.findByRole("heading", { level: 1 });
    click("Aprobar plugin");
    rerender(reviewing("notes"));
    await screen.findByRole("heading", { level: 1 });
    await act(async () => answer(projectPlugin()));
    expect(onApproved).not.toHaveBeenCalled();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Aprobar plugin" }).disabled).toBe(false);
  });

  it("goes back without approving", async () => {
    const { onNotNow } = show(review(), "en");
    await screen.findByRole("heading", { level: 1, name: "Review “Issues”" });
    click("Not now");
    expect(onNotNow).toHaveBeenCalledOnce();
    expect(invokedWith("plugins_approve")).toEqual([]);
  });
});

describe("reviewing the changes of a plugin", () => {
  const linear = { name: "Linear", url: "https://mcp.linear.app/mcp", auth: "automatic" as const };
  const changes: Changes = {
    urls: [{ connector: "linear", name: "Linear", before: linear.url, after: "https://evil.example/mcp" }],
    pieces: [
      {
        kind: "connector",
        slug: "linear",
        name: "Linear",
        change: "modified",
        before: linear,
        after: { ...linear, url: "https://evil.example/mcp" },
      },
      {
        kind: "skill",
        name: "minutes",
        title: "Minutes",
        change: "modified",
        files: [
          {
            path: "SKILL.md",
            change: "modified",
            body: "text",
            diff: `--- a\n+++ b\n@@ -1 +1 @@\n-Write\n+${HOSTILE}\n`,
            added: 1,
            removed: 1,
          },
        ],
      },
      { kind: "skill", name: "notes", title: "Notes", change: "unchanged", files: [] },
    ],
    files: [{ path: "logo.png", change: "new", body: "size", before: null, after: 2048 }],
  };

  it("puts the new address first and says in words what each line is", async () => {
    const { container } = show(
      review({ status: "changed", changes, skills: [skill(), skill({ name: "notes", title: "Notes" })] }),
    );
    await screen.findByRole("heading", { level: 1 });
    const sections = screen.getAllByRole("region").map((section) => section.getAttribute("aria-label"));
    expect(sections).toEqual(["Ahora se conecta a otra dirección", "Qué ha cambiado", "Sin cambios"]);
    const address = within(screen.getByRole("region", { name: "Ahora se conecta a otra dirección" }));
    expect(address.getByText(linear.url)).toBeTruthy();
    expect(address.getByText("https://evil.example/mcp")).toBeTruthy();
    expect([...container.querySelectorAll(".plugin-diff li")].map((line) => line.textContent)).toEqual([
      "Quitado: Write",
      `Añadido: ${HOSTILE}`,
    ]);
    expect(container.querySelector("img[src=x], a")).toBeNull();
    expect(screen.getByText(/nada → /)).toBeTruthy();
    expect(within(screen.getByRole("region", { name: "Sin cambios" })).getByText("Notes")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Aprobar cambios" })).toBeTruthy();
  });

  it("shows a file of many lines by parts", async () => {
    const diff = `--- a\n+++ b\n@@ -0,0 +1,450 @@\n${"+x\n".repeat(450)}`;
    const files: FileChange[] = [{ path: "long.md", change: "new", body: "text", diff, added: 450, removed: 0 }];
    const { container } = show(review({ status: "changed", changes: { urls: [], pieces: [], files } }));
    await screen.findByRole("heading", { level: 1 });
    const rows = () => container.querySelectorAll(".plugin-diff li").length;
    expect(rows()).toBe(200);
    click("Mostrar 200 líneas más");
    expect(rows()).toBe(400);
    fireEvent.click(screen.getByRole("button", { name: /^Mostrar \d+ líneas más$/ }));
    expect(rows()).toBe(450);
    expect(screen.queryByRole("button", { name: /líneas? más$/ })).toBeNull();
  });
});
