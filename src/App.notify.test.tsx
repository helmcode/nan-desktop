// @vitest-environment jsdom
// Centralized notifications in the shell (helmcode/nan-desktop#54): NaN
// and Helmcode run the session cycle against their own platform, offer the
// "Novedades" bell next to the account chip, and a route CTA to an app view
// opens that view in place.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { emit, invoke, invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import App from "./App";
import { I18nProvider } from "./i18n";
import { es } from "./i18n/es";
import { resetNotifyCycleForTests } from "./notify/cycle";

const ID = "11111111-1111-4111-8111-111111111111";

const LABEL: Record<string, string> = { nan: "NaN", helmcode: "Helmcode", other: "Otra" };

function setup(profile: "nan" | "helmcode" | "other", notify: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {}) {
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: profile, name: LABEL[profile], has_key: true, key_mask: "sk-…abcd" }],
      active_profile: profile,
      active_user: { email: "ana@example.com", realm: "realm-ana" },
    }),
    conversation_list: () => [],
    messages_list: () => [],
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    tools_grant_list: () => [],
    tts_stop: () => undefined,
    skills_list: () => [],
    artifacts_request: () => ({ status: 404, body: {} }),
    ...notify,
  });
  render(
    <I18nProvider initial="es">
      <App />
    </I18nProvider>,
  );
}

beforeEach(() => {
  window.localStorage.clear();
  resetNotifyCycleForTests();
});
afterEach(() => cleanup());

describe("notifications in the shell", () => {
  it.each(["nan", "helmcode"] as const)("%s shows the session's notification; a route CTA opens the app view", async (profile) => {
    let shown = false;
    setup(profile, {
      notify_unseen: () => {
        const reply = shown
          ? { notification: null, pending: 0 }
          : {
              notification: {
                id: ID,
                kind: "changelog",
                priority: "info",
                layout: "single",
                dismissible: true,
                published_at: "2026-11-19T10:00:00Z",
                items: [
                  {
                    title: "Ajustes nuevos",
                    body_md: "Mira los **ajustes**.",
                    image: null,
                    cta: { label: "Abrir ajustes", kind: "route", route: "/settings" },
                  },
                ],
              },
              pending: 0,
            };
        return reply;
      },
      notify_seen: () => {
        shown = true;
      },
      notify_click: () => undefined,
    });
    await screen.findByText("Ajustes nuevos");
    fireEvent.click(screen.getByRole("button", { name: /Abrir ajustes/ }));
    expect(invokedWith("notify_click")).toEqual([{ profileId: profile, id: ID, item: 0 }]);
    await waitFor(() => expect(invokedWith("notify_seen")).toEqual([{ profileId: profile, id: ID }]));
    expect(invokedWith("notify_unseen").every((args) => args?.profileId === profile)).toBe(true);
    expect(await screen.findByRole("navigation", { name: es.settings.sections })).toBeTruthy();
    expect(screen.queryByText("Ajustes nuevos")).toBeNull();
  });

  it.each(["nan", "helmcode"] as const)("%s offers the 'Novedades' bell, with a dot while unseen, opening the history", async (profile) => {
    setup(profile, {
      notify_unseen: () => ({ notification: null, pending: 2 }),
      notify_history: () => ({
        items: [
          {
            id: ID,
            kind: "event",
            priority: "info",
            published_at: "2026-11-19T10:00:00Z",
            title: "Meetup",
            extra: 0,
            seen_at: null,
          },
        ],
        next_cursor: null,
      }),
    });
    await screen.findByRole("textbox", { name: "Mensaje" });
    const bell = await screen.findByRole("button", { name: "Novedades (sin ver)" });
    expect(bell.getAttribute("aria-haspopup")).toBe("dialog");
    expect(bell.querySelector("[data-unseen-dot]")).toBeTruthy();
    // The account menu no longer carries the entry: the bell replaces it.
    fireEvent.click(screen.getByRole("button", { name: /Menú de la cuenta/ }));
    await screen.findByRole("menuitem", { name: "Cerrar sesión" });
    expect(screen.queryByRole("menuitem", { name: /Novedades/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Menú de la cuenta/ }));
    fireEvent.click(bell);
    expect(await screen.findByRole("dialog", { name: "Historial de novedades" })).toBeTruthy();
    expect(await screen.findByRole("button", { name: /Meetup/ })).toBeTruthy();
    // Closing the history returns focus to the bell it came from.
    fireEvent.click(screen.getByRole("button", { name: "Cerrar novedades" }));
    expect(screen.queryByRole("dialog", { name: "Historial de novedades" })).toBeNull();
    expect(document.activeElement).toBe(bell);
  });

  it.each(["nan", "helmcode"] as const)("%s with the module off shows no modal and no bell", async (profile) => {
    setup(profile, {
      notify_unseen: () => {
        throw { code: "unavailable" };
      },
    });
    await screen.findByRole("textbox", { name: "Mensaje" });
    await waitFor(() => expect(invokedWith("notify_unseen").length).toBeGreaterThan(0));
    await act(async () => {});
    expect(screen.queryByRole("button", { name: /^Novedades/ })).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a profile without notifications mounts no bell and calls no notify command", async () => {
    setup("other");
    await screen.findByRole("textbox", { name: "Mensaje" });
    await act(async () => {});
    expect(invoke.mock.calls.filter(([cmd]) => String(cmd).startsWith("notify_"))).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: /Menú de la cuenta/ }));
    await screen.findByRole("menuitem", { name: "Cerrar sesión" });
    expect(screen.queryByRole("button", { name: /^Novedades/ })).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("signing out and back in within the same app run shows the cycle again", async () => {
    const state = { signedIn: true };
    let pending: { id: string; title: string } | null = { id: ID, title: "Aviso 1" };
    resetTauri({
      profiles_load: () =>
        state.signedIn
          ? {
              profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
              active_profile: "nan",
              active_user: { email: "ana@example.com", realm: "realm-ana" },
            }
          : { profiles: [{ id: "nan", name: "NaN", has_key: false, key_mask: null }], active_profile: null, active_user: null },
      conversation_list: () => [],
      messages_list: () => [],
      memory_sync: () => false,
      models_list: () => ["deepseek-v4-flash"],
      tools_grant_list: () => [],
      tts_stop: () => undefined,
      skills_list: () => [],
      artifacts_request: () => ({ status: 404, body: {} }),
      device_login_start: () => undefined,
      device_logout: () => {
        state.signedIn = false;
      },
      notify_unseen: () =>
        pending
          ? {
              notification: {
                id: pending.id,
                kind: "changelog",
                priority: "critical",
                layout: "single",
                dismissible: false,
                published_at: "2026-11-19T10:00:00Z",
                items: [{ title: pending.title, body_md: "Lee esto.", image: null, cta: null }],
              },
              pending: 0,
            }
          : { notification: null, pending: 0 },
      notify_seen: () => {
        pending = null;
      },
    });
    render(
      <I18nProvider initial="es">
        <App />
      </I18nProvider>,
    );
    await screen.findByText("Aviso 1");
    fireEvent.click(screen.getByRole("button", { name: "Entendido" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByText("Aviso 1")).toBeNull());

    fireEvent.click(await screen.findByRole("button", { name: /Menú de la cuenta/ }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Cerrar sesión" }));
    await waitFor(() => expect(invokedWith("device_logout")).toHaveLength(1));
    fireEvent.click(await screen.findByRole("button", { name: /NaN/ }));
    await waitFor(() => expect(invokedWith("device_login_start").length).toBeGreaterThan(0));
    state.signedIn = true;
    pending = { id: "22222222-2222-4222-8222-222222222222", title: "Aviso 2" };
    await act(async () => {
      emit("device://approved", { key_alias: "desktop", profile_id: "nan", fresh_realm: false });
    });
    expect(await screen.findByText("Aviso 2")).toBeTruthy();
  });

  it("the bell dot goes away once the cycle marks the only unseen notification seen", async () => {
    let unseen = true;
    setup("nan", {
      notify_unseen: () =>
        unseen
          ? {
              notification: {
                id: ID,
                kind: "changelog",
                priority: "info",
                layout: "single",
                dismissible: true,
                published_at: "2026-11-19T10:00:00Z",
                items: [{ title: "Solo una", body_md: "Hola.", image: null, cta: null }],
              },
              pending: 0,
            }
          : { notification: null, pending: 0 },
      notify_seen: () => {
        unseen = false;
      },
    });
    await screen.findByText("Solo una");
    expect(screen.getByRole("button", { name: "Novedades (sin ver)" })).toBeTruthy();
    expect(document.querySelector("[data-unseen-dot]")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cerrar" }));
    await waitFor(() => expect(invokedWith("notify_seen")).toHaveLength(1));
    await waitFor(() => expect(document.querySelector("[data-unseen-dot]")).toBeNull());
    expect(screen.getByRole("button", { name: "Novedades" })).toBeTruthy();
  });

  it("a transient unseen failure still offers the bell, without a dot", async () => {
    setup("nan", {
      notify_unseen: () => {
        throw { code: "offline" };
      },
    });
    await screen.findByRole("textbox", { name: "Mensaje" });
    await waitFor(() => expect(invokedWith("notify_unseen").length).toBeGreaterThan(0));
    expect(await screen.findByRole("button", { name: "Novedades" })).toBeTruthy();
    expect(document.querySelector("[data-unseen-dot]")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("a history answering unavailable closes and the bell goes away", async () => {
    setup("nan", {
      notify_unseen: () => ({ notification: null, pending: 0 }),
      notify_history: () => {
        throw { code: "unavailable" };
      },
    });
    await screen.findByRole("textbox", { name: "Mensaje" });
    fireEvent.click(await screen.findByRole("button", { name: "Novedades" }));
    await waitFor(() => expect(invokedWith("notify_history")).toHaveLength(1));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Historial de novedades" })).toBeNull());
    expect(screen.queryByRole("button", { name: /^Novedades/ })).toBeNull();
  });
});
