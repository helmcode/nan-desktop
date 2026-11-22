// @vitest-environment jsdom
// Settings > Browser (SPEC §4.6, F5): "Dónde navega el asistente" chooses the
// built-in browser or the user's Chrome through the extension. With Chrome
// chosen, the section shows the extension's state (polled while the section
// is open, so a fresh install is noticed on its own), a Web Store link when
// there is no extension or it must be updated, and the onboarding steps,
// including Chrome's debugging bar (D20). The core confirms the switch to
// Chrome natively and rejects (`declined`) when the user cancels.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { invokedWith, resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import { EXTENSION_STATUS_POLL_MS } from "./core";
import { EXTENSION_STORE_URL } from "./communityLinks";
import { I18nProvider } from "./i18n";
import type { Locale } from "./i18n/locale";
import { Settings } from "./Settings";
import type { SettingsSection } from "./components/UserMenu";
import type { Workspace } from "./workspace";

beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const workspace: Workspace = {
  folders: [],
  computerWide: null,
  modes: {},
  busy: false,
  error: "",
  clearError: vi.fn(),
  refresh: vi.fn(async () => {}),
  addFolder: vi.fn(async () => true),
  pickFolder: vi.fn(async () => null),
  repickFolder: vi.fn(async () => true),
  setMode: vi.fn(async () => null),
  enableComputerWide: vi.fn(async () => true),
  disableComputerWide: vi.fn(async () => {}),
  removeGrant: vi.fn(async () => {}),
};

type Status = Record<string, unknown>;

async function mount({
  backend = "in_app",
  statuses = [{ state: "not_installed" }],
  setBackend = (args) => args?.backend,
  locale = "es",
  focusSection = "browser",
}: {
  backend?: string;
  statuses?: Status[];
  setBackend?: (args: Record<string, unknown> | undefined) => unknown;
  locale?: Locale;
  focusSection?: SettingsSection;
} = {}) {
  // Each poll reads the next status; the last one repeats.
  let read = 0;
  resetTauri({
    tools_settings_get: () => ({ tools_allow_run_command: true, browser_mode: "ask", browser_backend: backend }),
    tools_set_browser_backend: setBackend,
    extension_status: () => statuses[Math.min(read++, statuses.length - 1)],
    memory_settings_get: () => ({ mode: "remote" }),
    app_info: () => ({ version: "0.2.14" }),
    open_external: () => undefined,
  });
  const view = render(
    <I18nProvider initial={locale}>
      <Settings
        profile={{ id: "nan", name: "NaN", has_key: true, key_mask: null }}
        workspace={workspace}
        voice="ef_dora"
        onVoiceChange={vi.fn()}
        onAskComputerWide={vi.fn()}
        onBack={vi.fn()}
        onSignOut={vi.fn()}
        signingOut={false}
        focusSection={focusSection}
      />
    </I18nProvider>,
  );
  await act(async () => {});
  return view;
}

const where = (locale: Locale = "es") =>
  screen.getByRole("radiogroup", { name: locale === "es" ? "Dónde navega el asistente" : "Where the assistant browses" });
const option = (name: string) => within(where()).getByRole("radio", { name: new RegExp(name) }) as HTMLButtonElement;
const statusLine = () => document.querySelector(".extension-status");
const tick = async (ms = EXTENSION_STATUS_POLL_MS) => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
};

describe("Settings > Browser: where the assistant browses", () => {
  it("is its own section, titled Navegador, starting on the built-in browser", async () => {
    await mount();
    const section = screen.getByRole("heading", { level: 1, name: "Navegador" }).closest("section");
    expect(section?.getAttribute("aria-labelledby")).toBe("browser-title");
    expect(option("Navegador integrado").getAttribute("aria-checked")).toBe("true");
    expect(option("Tu Chrome \\(extensión\\)").getAttribute("aria-checked")).toBe("false");
    // Nothing about the extension while the built-in browser is chosen.
    expect(statusLine()).toBeNull();
    expect(invokedWith("extension_status")).toEqual([]);
    // The browser permission moved here, next to the choice it qualifies.
    expect(within(section as HTMLElement).getByRole("radiogroup", { name: "Webs nuevas" })).toBeTruthy();
  });

  it("switches to Chrome through the core and shows the extension's state", async () => {
    await mount();
    await act(async () => {
      fireEvent.click(option("Tu Chrome"));
    });
    expect(invokedWith("tools_set_browser_backend")).toEqual([{ backend: "extension" }]);
    expect(option("Tu Chrome").getAttribute("aria-checked")).toBe("true");
    expect(statusLine()?.getAttribute("role")).toBe("status");
    expect(statusLine()?.textContent).toMatch(/No encontramos la extensión NaN en tu Chrome/);
  });

  it("stays on the built-in browser when the user declines the native confirmation", async () => {
    await mount({
      setBackend: () => {
        throw new Error("declined");
      },
    });
    await act(async () => {
      fireEvent.click(option("Tu Chrome"));
    });
    expect(invokedWith("tools_set_browser_backend")).toEqual([{ backend: "extension" }]);
    expect(option("Navegador integrado").getAttribute("aria-checked")).toBe("true");
    expect(statusLine()).toBeNull();
  });

  it("goes back to the built-in browser without a confirmation and stops polling", async () => {
    await mount({ backend: "extension" });
    expect(invokedWith("extension_status")).toHaveLength(1);
    await act(async () => {
      fireEvent.click(option("Navegador integrado"));
    });
    expect(invokedWith("tools_set_browser_backend")).toEqual([{ backend: "in_app" }]);
    expect(statusLine()).toBeNull();
    await tick(EXTENSION_STATUS_POLL_MS * 3);
    expect(invokedWith("extension_status")).toHaveLength(1);
  });

  it("offers the Web Store and the onboarding steps when there is no extension", async () => {
    await mount({ backend: "extension" });
    const install = screen.getByRole("link", { name: "Instalar desde la Chrome Web Store" });
    expect(install.getAttribute("href")).toBe(EXTENSION_STORE_URL);
    await act(async () => {
      fireEvent.click(install);
    });
    // Opened in the system browser, never in the app window.
    expect(invokedWith("open_external")).toEqual([{ url: EXTENSION_STORE_URL }]);
    const steps = screen.getByRole("list", { name: "Cómo se usa" });
    const items = within(steps).getAllByRole("listitem").map((item) => item.textContent ?? "");
    expect(items).toHaveLength(4);
    expect(items[0]).toMatch(/Instala la extensión NaN en Chrome/);
    expect(items[1]).toMatch(/se conecta sola/);
    // D20: Chrome's debugging bar is expected, and cancelling it has a cost.
    expect(items[2]).toMatch(/está depurando este navegador/);
    expect(items[2]).toMatch(/Si pulsas Cancelar/);
    // debugger_unavailable, framed without blaming DevTools.
    expect(items[3]).toMatch(/otra herramienta de depuración/);
    expect(items[3]).toMatch(/página protegida de Chrome/);
    expect(items[3]).toMatch(/cancelado el aviso/);
  });

  it("notices a fresh install on its own while the section is open", async () => {
    await mount({
      backend: "extension",
      statuses: [{ state: "not_installed" }, { state: "connected", ext_version: "0.1.0" }],
    });
    expect(statusLine()?.textContent).toMatch(/No encontramos/);
    await tick();
    expect(statusLine()?.textContent).toMatch(/Conectada · versión 0\.1\.0/);
    // Connected: no install link, the steps stay as a reference.
    expect(screen.queryByRole("link", { name: /Chrome Web Store/ })).toBeNull();
    expect(screen.getByRole("list", { name: "Cómo se usa" })).toBeTruthy();
  });

  it("only polls while the Browser section is the open one", async () => {
    await mount({ backend: "extension", focusSection: "memory" });
    await tick(EXTENSION_STATUS_POLL_MS * 3);
    expect(invokedWith("extension_status")).toEqual([]);
  });

  it("stops polling when Settings closes", async () => {
    const view = await mount({ backend: "extension" });
    await tick();
    const seen = invokedWith("extension_status").length;
    expect(seen).toBe(2);
    view.unmount();
    await tick(EXTENSION_STATUS_POLL_MS * 3);
    expect(invokedWith("extension_status")).toHaveLength(seen);
  });

  it("explains a disconnected extension", async () => {
    await mount({ backend: "extension", statuses: [{ state: "disconnected" }] });
    expect(statusLine()?.textContent).toMatch(/está instalada pero no conectada/);
    expect(screen.queryByRole("link", { name: /Chrome Web Store/ })).toBeNull();
  });

  it("says which side to update when the versions do not match", async () => {
    await mount({ backend: "extension", statuses: [{ state: "incompatible", ext_version: "9.0.0", update: "app" }] });
    expect(statusLine()?.textContent).toMatch(/Actualiza la app NaN/);
    expect(screen.queryByRole("link", { name: /Chrome Web Store/ })).toBeNull();
    cleanup();
    await mount({
      backend: "extension",
      statuses: [{ state: "incompatible", ext_version: "0.0.1", update: "extension" }],
    });
    expect(statusLine()?.textContent).toMatch(/La extensión necesita actualizarse/);
    expect(screen.getByRole("link", { name: "Actualizar en la Chrome Web Store" })).toBeTruthy();
  });

  it("has the English copy", async () => {
    await mount({ backend: "extension", locale: "en", statuses: [{ state: "connected", ext_version: "0.1.0" }] });
    expect(screen.getByRole("heading", { level: 1, name: "Browser" })).toBeTruthy();
    expect(within(where("en")).getByRole("radio", { name: /Your Chrome \(extension\)/ }).getAttribute("aria-checked")).toBe(
      "true",
    );
    expect(statusLine()?.textContent).toMatch(/Connected · version 0\.1\.0/);
    const steps = within(screen.getByRole("list", { name: "How it works" })).getAllByRole("listitem");
    expect(steps[2].textContent).toMatch(/is debugging this browser/);
    expect(steps[3].textContent).toMatch(/another debugging tool/);
  });
});
