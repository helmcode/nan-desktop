// @vitest-environment jsdom
// Centralized notifications in the desktop app (helmcode/nan-desktop#54):
// the client cycle, the modal's layouts and critical rules, CTA safety,
// image handling (asset URLs only), sanitized markdown and the history.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { invokedWith, resetTauri } from "../test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());

import { I18nProvider } from "../i18n";
import { resetForTests as resetEscapeLayers } from "../escapeLayers";
import { notifyProfile, type HistoryRow, type Notification, type NotifyItem } from "./api";
import { useNotifyUnseen } from "./useNotifyUnseen";
import { clearNotifyCycle, notifyCycleStorageKey, resetNotifyCycleForTests, resetNotifyCycleMemory } from "./cycle";
import { NotifyHistory } from "./NotifyHistory";
import { NotifyHost } from "./NotifyHost";
import { NotifyModal } from "./NotifyModal";
import { imageSrc, resolveCta } from "./safety";

const ID1 = "11111111-1111-4111-8111-111111111111";
const ID2 = "22222222-2222-4222-8222-222222222222";
const ID3 = "33333333-3333-4333-8333-333333333333";
const ID4 = "44444444-4444-4444-8444-444444444444";
const LOCAL = "/Users/ana/Library/Application Support/builders.nan.desktop/images/notify/abc.webp";

function item(over: Partial<NotifyItem> = {}): NotifyItem {
  return { title: "Nuevo modelo", body_md: "Ya **disponible**.", image: null, cta: null, ...over };
}

function notification(over: Partial<Notification> = {}): Notification {
  return {
    id: ID1,
    kind: "changelog",
    priority: "info",
    layout: "single",
    dismissible: true,
    published_at: "2026-11-19T10:00:00Z",
    items: [item()],
    ...over,
  };
}

function wrap(node: ReactNode) {
  return render(<I18nProvider initial="es">{node}</I18nProvider>);
}

beforeEach(() => {
  resetNotifyCycleForTests();
  resetEscapeLayers();
});
afterEach(() => cleanup());

// ---------------------------------------------------------------- safety --

describe("CTA safety", () => {
  it("opens the app's own views in place", () => {
    expect(resolveCta("nan", { label: "x", kind: "route", route: "/chat" })).toEqual({ kind: "view", view: "chat" });
    expect(resolveCta("nan", { label: "x", kind: "route", route: "/settings" })).toEqual({ kind: "view", view: "settings" });
  });

  it("sends /studio to the web: the desktop has no Image Studio any more", () => {
    expect(resolveCta("nan", { label: "x", kind: "route", route: "/studio" })).toEqual({
      kind: "external",
      url: "https://nan.builders/studio",
    });
  });

  it("sends routes the app has no view for to nan.builders in the browser", () => {
    expect(resolveCta("nan", { label: "x", kind: "route", route: "/membership" })).toEqual({
      kind: "external",
      url: "https://nan.builders/membership",
    });
    expect(resolveCta("nan", { label: "x", kind: "route", route: "/chat?x=1" })).toEqual({
      kind: "external",
      url: "https://nan.builders/chat?x=1",
    });
  });

  it("refuses routes that could leave nan.builders", () => {
    for (const route of ["//evil.example", "/\\evil.example", "/\t/evil.example", "https://evil.example", "chat", "", "/@evil.example"]) {
      const target = resolveCta("nan", { label: "x", kind: "route", route });
      if (target?.kind === "external") expect(new URL(target.url).origin).toBe("https://nan.builders");
      else expect(target, route).toBeNull();
    }
    expect(resolveCta("nan", { label: "x", kind: "route", route: "//evil.example" })).toBeNull();
  });

  it("sends Helmcode routes to the Helmcode console, and its own views in place", () => {
    const route = (path: string) => resolveCta("helmcode", { label: "x", kind: "route", route: path });
    expect(route("/settings")).toEqual({ kind: "view", view: "settings" });
    expect(route("/billing")).toEqual({ kind: "external", url: "https://cloud.helmcode.com/billing" });
    expect(route("//evil.example")).toBeNull();
  });

  it("refuses Helmcode routes that could leave cloud.helmcode.com", () => {
    for (const route of [
      "//evil.example",
      "/@evil.example",
      "/\t/evil.example",
      "/\\evil.example",
      "https://evil.example",
      "chat",
      "",
    ]) {
      const target = resolveCta("helmcode", { label: "x", kind: "route", route });
      if (target?.kind === "external") expect(new URL(target.url).origin, route).toBe("https://cloud.helmcode.com");
      else expect(target, route).toBeNull();
    }
  });

  it("opens only plain https URLs externally", () => {
    expect(resolveCta("nan", { label: "x", kind: "url", url: "https://luma.com/nan" })).toEqual({
      kind: "external",
      url: "https://luma.com/nan",
    });
    for (const url of [
      "http://luma.com",
      "javascript:alert(1)",
      "data:text/html,x",
      "https://user:pw@luma.com",
      "https://luma.com@evil.example",
      "file:///etc/passwd",
      " https://luma.com",
      "not a url",
    ]) {
      expect(resolveCta("nan", { label: "x", kind: "url", url }), url).toBeNull();
    }
    expect(resolveCta("nan", { label: "x", kind: "bogus" } as never)).toBeNull();
  });
});

describe("images only via the asset protocol", () => {
  it("turns a local path into an asset URL", () => {
    expect(imageSrc({ url: LOCAL, alt: "", width: 1, height: 1 })).toBe(`asset://localhost/${LOCAL}`);
    expect(
      imageSrc({ url: "C:\\Users\\ana\\AppData\\builders.nan.desktop\\images\\notify\\abc.webp", alt: "", width: 1, height: 1 }),
    ).toMatch(/^asset:\/\/localhost\//);
  });

  it("only shows files inside the notify images folder", () => {
    for (const url of [
      "/Users/ana/Library/Application Support/builders.nan.desktop/images/chat/abc.webp",
      "/Users/ana/Library/Application Support/builders.nan.desktop/images/notify/../chat/abc.webp",
      "/Users/ana/images/notify/../../.ssh/id_rsa",
      "C:\\Users\\ana\\img.webp",
      "C:\\Users\\ana\\images\\notify\\..\\chat\\abc.webp",
      "/images/notify/",
    ]) {
      expect(imageSrc({ url, alt: "", width: 1, height: 1 }), url).toBeNull();
    }
  });

  it("never shows a remote or scripted URL", () => {
    for (const url of [
      "https://assets.nan.builders/notify/abc.webp",
      "http://evil.example/x.png",
      "//evil.example/x.png",
      "data:image/png;base64,AAAA",
      "javascript:alert(1)",
      "asset://localhost/x",
      "relative/x.webp",
      "",
    ]) {
      expect(imageSrc({ url, alt: "", width: 1, height: 1 }), url).toBeNull();
    }
    expect(imageSrc(null)).toBeNull();
  });
});

// ----------------------------------------------------------------- modal --

describe("NotifyModal", () => {
  beforeEach(() => resetTauri({ notify_click: () => undefined, open_external: () => undefined }));

  it("a normal notification is a dialog that Escape, the close button and the backdrop close", () => {
    const onClose = vi.fn();
    wrap(<NotifyModal profile="nan" notification={notification()} onClose={onClose} onOpenView={vi.fn()} />);
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Novedades")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    fireEvent.mouseDown(screen.getByTestId("notify-backdrop"));
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it("a critical notification is an alertdialog only 'Entendido' acknowledges", () => {
    const onClose = vi.fn();
    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({ priority: "critical", dismissible: false })}
        onClose={onClose}
        onOpenView={vi.fn()}
        pending={3}
        onShowAll={vi.fn()}
      />,
    );
    const dialog = screen.getByRole("alertdialog");
    expect(within(dialog).getByText("Aviso importante")).toBeTruthy();
    // A screen reader announces the message itself, not only the heading:
    // focus lands on "Entendido", so the body must be the description.
    const described = document.getElementById(dialog.getAttribute("aria-describedby") ?? "");
    expect(described?.textContent).toContain("Nuevo modelo");
    expect(described?.textContent).toContain("Ya disponible.");
    expect(screen.queryByRole("button", { name: "Cerrar" })).toBeNull();
    expect(screen.queryByText(/Ver todas/)).toBeNull();
    const ack = screen.getByRole("button", { name: "Entendido" });
    expect(document.activeElement).toBe(ack);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.mouseDown(screen.getByTestId("notify-backdrop"));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(ack);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("a non-dismissible normal notification also ignores Escape and the backdrop", () => {
    const onClose = vi.fn();
    wrap(<NotifyModal profile="nan" notification={notification({ dismissible: false })} onClose={onClose} onOpenView={vi.fn()} />);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.mouseDown(screen.getByTestId("notify-backdrop"));
    expect(onClose).not.toHaveBeenCalled();
    // Never trap the member: without ✕/Esc/backdrop, "Entendido" is the way out.
    const ack = screen.getByRole("button", { name: "Entendido" });
    expect(document.activeElement).toBe(ack);
    fireEvent.click(ack);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("keeps Tab inside the card", () => {
    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({ items: [item({ cta: { label: "Abrir", kind: "route", route: "/chat" } })] })}
        onClose={vi.fn()}
        onOpenView={vi.fn()}
      />,
    );
    const close = screen.getByRole("button", { name: "Cerrar" });
    const cta = screen.getByRole("button", { name: /Abrir/ });
    cta.focus();
    fireEvent.keyDown(window, { key: "Tab" });
    expect(document.activeElement).toBe(close);
    fireEvent.keyDown(window, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(cta);
  });

  it("renders the three layouts; images only on the first item, through asset URLs", () => {
    const image = { url: LOCAL, alt: "Captura", width: 1600, height: 900 };
    const { unmount } = wrap(
      <NotifyModal profile="nan" notification={notification({ items: [item({ image })] })} onClose={vi.fn()} onOpenView={vi.fn()} />,
    );
    const img = screen.getByRole("img", { name: "Captura" });
    expect(img.getAttribute("src")).toBe(`asset://localhost/${LOCAL}`);
    unmount();

    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({
          layout: "featured",
          items: [
            item({ title: "Principal", image, cta: { label: "Ir", kind: "route", route: "/settings" } }),
            item({ title: "Secundaria", cta: { label: "Más", kind: "url", url: "https://luma.com/nan" } }),
          ],
        })}
        onClose={vi.fn()}
        onOpenView={vi.fn()}
      />,
    );
    expect(screen.getAllByRole("img")).toHaveLength(1);
    expect(screen.getByRole("button", { name: /Ir/ }).getAttribute("data-cta-style")).toBe("button");
    expect(screen.getByRole("button", { name: /Más/ }).getAttribute("data-cta-style")).toBe("link");
    expect(screen.getByRole("button", { name: /Más/ }).textContent).toContain("(se abre en el navegador)");
    cleanup();

    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({
          layout: "flat",
          items: [item({ title: "Uno", image }), item({ title: "Dos" }), item({ title: "Tres" })],
        })}
        onClose={vi.fn()}
        onOpenView={vi.fn()}
      />,
    );
    expect(screen.getAllByRole("listitem").length).toBeGreaterThanOrEqual(3);
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("does not render a remote image URL", () => {
    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({
          items: [item({ image: { url: "https://assets.nan.builders/notify/a.webp", alt: "x", width: 1, height: 1 } })],
        })}
        onClose={vi.fn()}
        onOpenView={vi.fn()}
      />,
    );
    expect(screen.queryByRole("img")).toBeNull();
  });

  it("renders markdown through the sanitizer, never raw HTML", () => {
    const { container } = wrap(
      <NotifyModal
        profile="nan"
        notification={notification({
          items: [
            item({
              body_md:
                'Hola <script>window.pwned = 1</script><img src=x onerror="window.pwned=1"> [enlace](javascript:alert(1)) ![i](https://evil.example/x.png) **bien** `code`\n\n- uno\n- dos\n\n# Título',
            }),
          ],
        })}
        onClose={vi.fn()}
        onOpenView={vi.fn()}
      />,
    );
    const body = container.ownerDocument.querySelector(".notify-md")!;
    expect(body.querySelector("script, img, a, h1, iframe")).toBeNull();
    expect(body.querySelector("strong")?.textContent).toBe("bien");
    expect(body.querySelector("code")?.textContent).toBe("code");
    expect(body.querySelectorAll("li")).toHaveLength(2);
    expect(body.textContent).toContain("enlace");
    expect(body.textContent).toContain("Título");
    for (const el of Array.from(body.querySelectorAll("*"))) expect(el.attributes).toHaveLength(0);
    expect((window as unknown as { pwned?: number }).pwned).toBeUndefined();
  });

  it("a view CTA records the click, closes a normal notification and opens the view", () => {
    const onClose = vi.fn();
    const onOpenView = vi.fn();
    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({ items: [item({ cta: { label: "Abrir ajustes", kind: "route", route: "/settings" } })] })}
        onClose={onClose}
        onOpenView={onOpenView}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Abrir ajustes/ }));
    expect(invokedWith("notify_click")).toEqual([{ profileId: "nan", id: ID1, item: 0 }]);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onOpenView).toHaveBeenCalledWith("settings");
    expect(invokedWith("open_external")).toEqual([]);
  });

  it("a view CTA in a critical leaves it open until acknowledged", () => {
    const onClose = vi.fn();
    const onOpenView = vi.fn();
    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({
          priority: "critical",
          dismissible: false,
          items: [item({ cta: { label: "Ir al chat", kind: "route", route: "/chat" } })],
        })}
        onClose={onClose}
        onOpenView={onOpenView}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /Ir al chat/ }));
    expect(onOpenView).toHaveBeenCalledWith("chat");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("external CTAs open in the system browser; unknown routes go to nan.builders", () => {
    const onOpenView = vi.fn();
    wrap(
      <NotifyModal
        profile="nan"
        notification={notification({
          layout: "flat",
          items: [
            item({ title: "A", cta: { label: "Evento", kind: "url", url: "https://luma.com/nan" } }),
            item({ title: "B", cta: { label: "Membresía", kind: "route", route: "/membership" } }),
            item({ title: "C", cta: { label: "Malo", kind: "url", url: "javascript:alert(1)" } }),
          ],
        })}
        onClose={vi.fn()}
        onOpenView={onOpenView}
      />,
    );
    expect(screen.queryByRole("button", { name: /Malo/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Evento/ }));
    fireEvent.click(screen.getByRole("button", { name: /Membresía/ }));
    expect(invokedWith("open_external")).toEqual([
      { url: "https://luma.com/nan" },
      { url: "https://nan.builders/membership" },
    ]);
    expect(invokedWith("notify_click")).toEqual([
      { profileId: "nan", id: ID1, item: 0 },
      { profileId: "nan", id: ID1, item: 1 },
    ]);
    expect(onOpenView).not.toHaveBeenCalled();
    // CTAs are buttons: nothing the webview itself could navigate to.
    expect(document.querySelector("a[href]")).toBeNull();
  });

  it("an external CTA says it opens the browser in visible copy, en and es", () => {
    const copies = [
      ["es", "(se abre en el navegador)"],
      ["en", "(opens in your browser)"],
    ] as const;
    for (const [locale, copy] of copies) {
      render(
        <I18nProvider initial={locale}>
          <NotifyModal
            profile="helmcode"
            notification={notification({
              items: [item({ cta: { label: "Ver", kind: "url", url: "https://helmcode.com/blog" } })],
            })}
            onClose={vi.fn()}
            onOpenView={vi.fn()}
          />
        </I18nProvider>,
      );
      const cta = screen.getByRole("button", { name: (name) => name.startsWith("Ver") && name.includes(copy) });
      const hint = cta.querySelector(".notify-cta-browser");
      expect(hint?.textContent?.trim(), locale).toBe(copy);
      // Visible: not the screen-reader-only utility, not aria-hidden.
      expect(hint?.classList.contains("visually-hidden")).toBe(false);
      expect(hint?.getAttribute("aria-hidden")).toBeNull();
      cleanup();
    }
  });

  it("offers 'Ver todas (n)' on a normal notification with something pending", () => {
    const onShowAll = vi.fn();
    wrap(<NotifyModal profile="nan" notification={notification()} onClose={vi.fn()} onOpenView={vi.fn()} pending={2} onShowAll={onShowAll} />);
    fireEvent.click(screen.getByRole("button", { name: "Ver todas (2)" }));
    expect(onShowAll).toHaveBeenCalled();
  });
});

// ----------------------------------------------------------------- cycle --

describe("NotifyHost: the session cycle", () => {
  function queue(replies: Array<Notification | null | { error: string }>) {
    const left = [...replies];
    resetTauri({
      notify_unseen: () => {
        const next = left.shift() ?? null;
        if (next && "error" in next) throw { code: next.error };
        return { notification: next, pending: 0 };
      },
      notify_seen: () => undefined,
    });
  }

  it("shows criticals one by one, then one normal, then stops; seen on each close", async () => {
    queue([
      notification({ id: ID1, priority: "critical", dismissible: false, items: [item({ title: "Crítico" })] }),
      notification({ id: ID2, items: [item({ title: "Normal" })] }),
      notification({ id: ID3, items: [item({ title: "Otro" })] }),
    ]);
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByRole("alertdialog");
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await screen.findByText("Normal");
    expect(invokedWith("notify_seen")).toEqual([{ profileId: "nan", id: ID1 }]);
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(2));
    expect(invokedWith("notify_seen")[1]).toEqual({ profileId: "nan", id: ID2 });
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(invokedWith("notify_unseen")).toHaveLength(2);
  });

  it("REQ-9: C1, C2 critical and N1, N2 normal show C1 -> C2 -> N2 and never N1", async () => {
    queue([
      notification({ id: ID1, priority: "critical", dismissible: false, items: [item({ title: "C1" })] }),
      notification({ id: ID2, priority: "critical", dismissible: false, items: [item({ title: "C2" })] }),
      notification({ id: ID3, items: [item({ title: "N2" })] }),
      notification({ id: ID4, items: [item({ title: "N1" })] }),
    ]);
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByText("C1");
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await screen.findByText("C2");
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await screen.findByText("N2");
    expect(screen.getByRole("dialog")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(3));
    await act(async () => {});
    expect(invokedWith("notify_seen").map((a) => (a as { id: string }).id)).toEqual([ID1, ID2, ID3]);
    expect(invokedWith("notify_unseen")).toHaveLength(3);
    expect(screen.queryByText("N1")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("runs once per session: a remount asks nothing", async () => {
    queue([notification()]);
    const { unmount } = wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    unmount();
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await act(async () => {});
    expect(invokedWith("notify_unseen")).toHaveLength(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a new sign-in after the session ended runs the cycle again", async () => {
    queue([notification({ items: [item({ title: "Primera vez" })] }), notification({ id: ID2, items: [item({ title: "Tras volver" })] })]);
    const { unmount } = wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByText("Primera vez");
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    unmount();
    expect(window.sessionStorage.getItem("nan.notify.cycle.realm-a")).toBe("1");
    window.sessionStorage.setItem("unrelated", "keep");
    clearNotifyCycle();
    expect(window.sessionStorage.getItem("nan.notify.cycle.realm-a")).toBeNull();
    expect(window.sessionStorage.getItem("unrelated")).toBe("keep");
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    expect(await screen.findByText("Tras volver")).toBeTruthy();
    expect(invokedWith("notify_unseen")).toHaveLength(2);
  });

  it("a reload of the webview keeps the guard: memory gone, sessionStorage still says done", async () => {
    queue([notification(), notification({ id: ID2 })]);
    const { unmount } = wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByRole("dialog");
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    unmount();
    resetNotifyCycleMemory();
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await act(async () => {});
    expect(invokedWith("notify_unseen")).toHaveLength(1);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a transient failure shows nothing and is not persisted, so a reload tries again", async () => {
    queue([{ error: "offline" }, notification({ items: [item({ title: "Tras recargar" })] })]);
    const { unmount } = wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await waitFor(() => expect(invokedWith("notify_unseen")).toHaveLength(1));
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(window.sessionStorage.getItem(notifyCycleStorageKey("realm-a"))).toBeNull();
    unmount();
    resetNotifyCycleMemory();
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    expect(await screen.findByText("Tras recargar")).toBeTruthy();
  });

  it("unmounting while a notification is open lets the next mount show it again, unseen", async () => {
    queue([notification({ items: [item({ title: "Pendiente" })] }), notification({ items: [item({ title: "Pendiente" })] })]);
    const { unmount } = wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByText("Pendiente");
    unmount();
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    expect(await screen.findByText("Pendiente")).toBeTruthy();
    expect(invokedWith("notify_unseen")).toHaveLength(2);
    expect(invokedWith("notify_seen")).toEqual([]);
  });

  it("another account gets its own cycle", async () => {
    queue([notification({ items: [item({ title: "De A" })] }), notification({ id: ID2, items: [item({ title: "De B" })] })]);
    const { unmount } = wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByText("De A");
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    unmount();
    wrap(<NotifyHost profile="nan" userKey="realm-b" onOpenView={vi.fn()} />);
    expect(await screen.findByText("De B")).toBeTruthy();
    expect(invokedWith("notify_unseen")).toHaveLength(2);
  });

  it("a critical cannot be dismissed with Escape", async () => {
    queue([notification({ priority: "critical", dismissible: false })]);
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByRole("alertdialog");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    expect(invokedWith("notify_seen")).toEqual([]);
  });

  it("unavailable (module off / no channel): nothing shown, nothing marked", async () => {
    queue([{ error: "unavailable" }]);
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await act(async () => {});
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(invokedWith("notify_seen")).toEqual([]);
  });

  it("stops after 3 criticals in one session when the server keeps answering new ones", async () => {
    const ids = [ID1, ID2, ID3, ID4];
    let turn = 0;
    resetTauri({
      notify_unseen: () => ({
        notification: notification({
          id: ids[turn] ?? ID4,
          priority: "critical",
          dismissible: false,
          items: [item({ title: `Crítico ${turn + 1}` })],
        }),
        pending: 0,
      }),
      notify_seen: () => {
        turn += 1;
      },
    });
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByText("Crítico 1");
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await screen.findByText("Crítico 2");
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await screen.findByText("Crítico 3");
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await waitFor(() => expect(invokedWith("notify_unseen")).toHaveLength(4));
    await act(async () => {});
    expect(screen.queryByText("Crítico 4")).toBeNull();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(invokedWith("notify_seen")).toHaveLength(3);
    // The cap ends the cycle for this session: a reload does not resume it.
    expect(window.sessionStorage.getItem(notifyCycleStorageKey("realm-a"))).toBe("1");
  });

  it("stops when a critical whose seen failed comes back", async () => {
    const critical = notification({ priority: "critical", dismissible: false });
    resetTauri({
      notify_unseen: () => ({ notification: critical, pending: 0 }),
      notify_seen: () => {
        throw { code: "offline" };
      },
    });
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} />);
    await screen.findByRole("alertdialog");
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await waitFor(() => expect(invokedWith("notify_unseen")).toHaveLength(2));
    await act(async () => {});
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("'Ver todas' acknowledges the shown one and opens the history", async () => {
    resetTauri({
      notify_unseen: () => ({ notification: notification(), pending: 3 }),
      notify_seen: () => undefined,
    });
    const onShowAll = vi.fn();
    wrap(<NotifyHost profile="nan" userKey="realm-a" onOpenView={vi.fn()} onShowAll={onShowAll} />);
    fireEvent.click(await screen.findByRole("button", { name: "Ver todas (3)" }));
    expect(onShowAll).toHaveBeenCalled();
    await waitFor(() => expect(invokedWith("notify_seen")).toEqual([{ profileId: "nan", id: ID1 }]));
  });
});

// ------------------------------------------------------------ unseen hook --

describe("useNotifyUnseen", () => {
  it("a profile change drops the previous profile's dot until the new one answers", async () => {
    resetTauri({
      notify_unseen: (args) =>
        args?.profileId === "nan" ? { notification: notification(), pending: 0 } : new Promise(() => {}),
    });
    const { result, rerender } = renderHook(
      ({ profile }: { profile: "nan" | "helmcode" }) => useNotifyUnseen(profile),
      { initialProps: { profile: "nan" } },
    );
    await waitFor(() => expect(result.current.unseen).toBe(true));
    expect(result.current.available).toBe(true);
    rerender({ profile: "helmcode" });
    expect(result.current.available).toBe(false);
    expect(result.current.unseen).toBe(false);
  });
});

// --------------------------------------------------------------- history --

describe("Helmcode profile", () => {
  it("only NaN and Helmcode have notifications", () => {
    expect(["nan", "helmcode", "other", "", null].map(notifyProfile)).toEqual(["nan", "helmcode", null, null, null]);
  });

  it("every call goes to the Helmcode platform", async () => {
    const historyRow: HistoryRow = {
      id: ID1,
      kind: "changelog",
      priority: "info",
      published_at: "2026-11-19T10:00:00Z",
      title: "Nuevo modelo",
      extra: 0,
      seen_at: null,
    };
    const note = notification({ items: [item({ cta: { label: "Abrir", kind: "url", url: "https://helmcode.com/" } })] });
    resetTauri({
      notify_unseen: () => ({ notification: note, pending: 0 }),
      notify_seen: () => undefined,
      notify_click: () => undefined,
      notify_history: () => ({ items: [historyRow], next_cursor: null }),
      notify_get: () => ({ ...note, seen_at: "2026-11-19T10:00:00Z" }),
      open_external: () => undefined,
    });
    const host = wrap(<NotifyHost profile="helmcode" userKey="realm-h" onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Abrir/ }));
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    host.unmount();
    wrap(<NotifyHistory profile="helmcode" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Nuevo modelo/ }));
    await waitFor(() => expect(invokedWith("notify_get")).toHaveLength(1));
    for (const command of ["notify_unseen", "notify_click", "notify_seen", "notify_history", "notify_get"]) {
      expect(invokedWith(command)[0], command).toMatchObject({ profileId: "helmcode" });
    }
  });
});

describe("NotifyHistory", () => {
  function rowOf(id: string, title: string, seen: boolean, extra = 0): HistoryRow {
    return { id, kind: "event", priority: "info", published_at: "2026-11-19T10:00:00Z", title, extra, seen_at: seen ? "2026-11-19T11:00:00Z" : null };
  }

  it("pages with the server cursor and shows the unseen dot", async () => {
    resetTauri({
      notify_history: (args) =>
        args?.cursor
          ? { items: [rowOf(ID3, "Tercera", true)], next_cursor: null }
          : { items: [rowOf(ID1, "Primera", false, 2), rowOf(ID2, "Segunda", true)], next_cursor: "Y3Vyc29y" },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    const first = await screen.findByRole("button", { name: /Primera/ });
    expect(first.textContent).toContain("+2");
    expect(first.textContent).toContain("Sin ver");
    expect(first.querySelector("[data-unseen-dot]")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Segunda/ }).querySelector("[data-unseen-dot]")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Cargar más" }));
    await screen.findByRole("button", { name: /Tercera/ });
    expect(invokedWith("notify_history")).toEqual([
      { profileId: "nan", cursor: null, limit: 20 },
      { profileId: "nan", cursor: "Y3Vyc29y", limit: 20 },
    ]);
    expect(screen.queryByRole("button", { name: "Cargar más" })).toBeNull();
  });

  it("reopens a notification and marks an unseen one seen on close", async () => {
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID1, "Primera", false)], next_cursor: null }),
      notify_get: () => notification({ id: ID1, seen_at: null, items: [item({ title: "Detalle" })] }),
      notify_seen: () => undefined,
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Primera/ }));
    await screen.findByText("Detalle");
    expect(invokedWith("notify_get")).toEqual([{ profileId: "nan", id: ID1 }]);
    fireEvent.click(screen.getAllByRole("button", { name: "Cerrar" })[0]);
    await waitFor(() => expect(invokedWith("notify_seen")).toEqual([{ profileId: "nan", id: ID1 }]));
    expect(screen.getByRole("button", { name: /Primera/ }).querySelector("[data-unseen-dot]")).toBeNull();
  });

  it("Escape closes the reopened notification first, then the panel", async () => {
    const onClose = vi.fn();
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID2, "Vista", true)], next_cursor: null }),
      notify_get: () => notification({ id: ID2, seen_at: "2026-11-19T11:00:00Z", items: [item({ title: "Detalle" })] }),
    });
    wrap(<NotifyHistory profile="nan" onClose={onClose} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Vista/ }));
    await screen.findByText("Detalle");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByText("Detalle")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(invokedWith("notify_seen")).toEqual([]);
  });

  it("a notification that is gone leaves the list, says so and keeps focus in the panel", async () => {
    let listed = true;
    resetTauri({
      notify_history: () => ({
        items: listed ? [rowOf(ID1, "Primera", true), rowOf(ID2, "Segunda", true)] : [rowOf(ID2, "Segunda", true)],
        next_cursor: "Y3Vyc29y",
      }),
      notify_get: () => {
        // The server hides it from the history too from now on.
        listed = false;
        throw { code: "not_found" };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    const gone = await screen.findByRole("button", { name: /Primera/ });
    gone.focus();
    fireEvent.click(gone);
    const note = await screen.findByText("Esta novedad ya no está disponible.");
    expect(note.closest("[role=status]")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Primera/ })).toBeNull();
    // No reload: the list (and its loaded pages) stays, without a loading flash.
    expect(screen.queryByText("Cargando novedades…")).toBeNull();
    expect(invokedWith("notify_history")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Cargar más" })).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: /Segunda/ }));
  });

  it("the last notification gone leaves focus on the panel", async () => {
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID1, "Primera", true)], next_cursor: null }),
      notify_get: () => {
        throw { code: "not_found" };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    const only = await screen.findByRole("button", { name: /Primera/ });
    only.focus();
    fireEvent.click(only);
    await screen.findByText("Esta novedad ya no está disponible.");
    expect(document.activeElement).toBe(screen.getByRole("dialog", { name: "Historial de novedades" }));
  });

  it("a failed seen puts the dot back and the next close posts it again", async () => {
    let fail = true;
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID1, "Primera", false)], next_cursor: null }),
      notify_get: () => notification({ id: ID1, seen_at: null, items: [item({ title: "Detalle" })] }),
      notify_seen: () => {
        if (fail) throw { code: "offline" };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Primera/ }));
    await screen.findByText("Detalle");
    fireEvent.click(screen.getAllByRole("button", { name: "Cerrar" })[0]);
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /Primera/ }).querySelector("[data-unseen-dot]")).toBeTruthy(),
    );
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: /Primera/ }));
    await screen.findByText("Detalle");
    fireEvent.click(screen.getAllByRole("button", { name: "Cerrar" })[0]);
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(2));
    await act(async () => {});
    expect(screen.getByRole("button", { name: /Primera/ }).querySelector("[data-unseen-dot]")).toBeNull();
  });

  it("a failed 'Load more' offers a retry, and a repeated row is not duplicated", async () => {
    let fail = true;
    resetTauri({
      notify_history: (args) => {
        if (!args?.cursor) return { items: [rowOf(ID1, "Primera", true), rowOf(ID2, "Segunda", true)], next_cursor: "Y3Vyc29y" };
        if (fail) throw { code: "offline" };
        return { items: [rowOf(ID2, "Segunda", true), rowOf(ID3, "Tercera", true)], next_cursor: null };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Cargar más" }));
    expect(await screen.findByText("No se pudieron cargar más novedades.")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Primera/ })).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Reintentar" }));
    await screen.findByRole("button", { name: /Tercera/ });
    expect(screen.getAllByRole("button", { name: /Segunda/ })).toHaveLength(1);
    expect(screen.queryByText("No se pudieron cargar más novedades.")).toBeNull();
    expect(invokedWith("notify_history")).toHaveLength(3);
  });

  it("'Load more' answering unavailable hides the feature", async () => {
    const onUnavailable = vi.fn();
    resetTauri({
      notify_history: (args) => {
        if (args?.cursor) throw { code: "unavailable" };
        return { items: [rowOf(ID1, "Primera", true)], next_cursor: "Y3Vyc29y" };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={onUnavailable} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Cargar más" }));
    await waitFor(() => expect(onUnavailable).toHaveBeenCalledTimes(1));
  });

  it("a reopen that fails offline offers a retry on its row", async () => {
    let fail = true;
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID1, "Primera", true)], next_cursor: null }),
      notify_get: () => {
        if (fail) throw { code: "offline" };
        return notification({ id: ID1, seen_at: "2026-11-19T11:00:00Z", items: [item({ title: "Detalle" })] });
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Primera/ }));
    expect(await screen.findByText("No se pudo abrir la novedad.")).toBeTruthy();
    expect(screen.queryByText("Detalle")).toBeNull();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Reintentar" }));
    expect(await screen.findByText("Detalle")).toBeTruthy();
    expect(screen.queryByText("No se pudo abrir la novedad.")).toBeNull();
  });

  it("a reopen answering unavailable hides the feature", async () => {
    const onUnavailable = vi.fn();
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID1, "Primera", true)], next_cursor: null }),
      notify_get: () => {
        throw { code: "unavailable" };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={onUnavailable} onOpenView={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: /Primera/ }));
    await waitFor(() => expect(onUnavailable).toHaveBeenCalledTimes(1));
    expect(screen.queryByText("No se pudo abrir la novedad.")).toBeNull();
  });

  it("a reopened critical with a view CTA stays until 'Entendido', then the panel closes", async () => {
    const onClose = vi.fn();
    const onOpenView = vi.fn();
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID1, "Crítica", false)], next_cursor: null }),
      notify_get: () =>
        notification({
          id: ID1,
          priority: "critical",
          dismissible: false,
          seen_at: null,
          items: [item({ title: "Detalle", cta: { label: "Ir al chat", kind: "route", route: "/chat" } })],
        }),
      notify_click: () => undefined,
      notify_seen: () => undefined,
    });
    wrap(<NotifyHistory profile="nan" onClose={onClose} onUnavailable={vi.fn()} onOpenView={onOpenView} />);
    fireEvent.click(await screen.findByRole("button", { name: /Crítica/ }));
    fireEvent.click(await screen.findByRole("button", { name: /Ir al chat/ }));
    expect(onOpenView).toHaveBeenCalledWith("chat");
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("alertdialog")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(invokedWith("notify_seen")).toEqual([{ profileId: "nan", id: ID1 }]));
  });

  it("unavailable hides the feature", async () => {
    const onUnavailable = vi.fn();
    resetTauri({
      notify_history: () => {
        throw { code: "unavailable" };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={onUnavailable} onOpenView={vi.fn()} />);
    await waitFor(() => expect(onUnavailable).toHaveBeenCalled());
  });

  it("a failed first load offers a retry", async () => {
    let fail = true;
    resetTauri({
      notify_history: () => {
        if (fail) throw { code: "offline" };
        return { items: [], next_cursor: null };
      },
    });
    wrap(<NotifyHistory profile="nan" onClose={vi.fn()} onUnavailable={vi.fn()} onOpenView={vi.fn()} />);
    expect(await screen.findByText("No se pudieron cargar las novedades.")).toBeTruthy();
    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "Reintentar" }));
    expect(await screen.findByText("Todavía no tienes novedades.")).toBeTruthy();
  });

  it("a view CTA in a reopened notification opens the view and closes the panel", async () => {
    const onClose = vi.fn();
    const onOpenView = vi.fn();
    resetTauri({
      notify_history: () => ({ items: [rowOf(ID2, "Vista", true)], next_cursor: null }),
      notify_get: () =>
        notification({
          id: ID2,
          seen_at: "2026-11-19T11:00:00Z",
          items: [item({ title: "Detalle", cta: { label: "Abrir ajustes", kind: "route", route: "/settings" } })],
        }),
      notify_click: () => undefined,
    });
    wrap(<NotifyHistory profile="nan" onClose={onClose} onUnavailable={vi.fn()} onOpenView={onOpenView} />);
    fireEvent.click(await screen.findByRole("button", { name: /Vista/ }));
    fireEvent.click(await screen.findByRole("button", { name: /Abrir ajustes/ }));
    expect(onOpenView).toHaveBeenCalledWith("settings");
    expect(onClose).toHaveBeenCalled();
  });
});
