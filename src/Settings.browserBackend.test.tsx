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
const STORE_URL = "https://chromewebstore.google.com/detail/hlekhjngblhcickdlaafkmmjjnljehde";
import { I18nProvider } from "./i18n";
import type { Locale } from "./i18n/locale";
import { Settings } from "./Settings";
import type { SettingsSection } from "./components/UserMenu";
import { emptyWorkspace } from "./test/workspace";
import { stubPermission } from "./test/permission";

beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const workspace = emptyWorkspace();

type Status = Record<string, unknown>;

async function mount({
  backend = "in_app",
  statuses = [{ state: "not_installed" }],
  extensionStatus,
  setBackend = (args) => args?.backend,
  locale = "es",
  focusSection = "browser",
}: {
  backend?: string;
  statuses?: Status[];
  /// Overrides `statuses`: the n-th poll's answer (throw to fail it).
  extensionStatus?: (n: number) => unknown;
  setBackend?: (args: Record<string, unknown> | undefined) => unknown;
  locale?: Locale;
  focusSection?: SettingsSection;
} = {}) {
  // Each poll reads the next status; the last one repeats.
  let read = 0;
  resetTauri({
    tools_settings_get: () => ({ tools_allow_run_command: true, browser_backend: backend }),
    tools_set_browser_backend: setBackend,
    extension_status: () =>
      extensionStatus ? extensionStatus(read++) : statuses[Math.min(read++, statuses.length - 1)],
    memory_settings_get: () => ({ mode: "remote" }),
    app_info: () => ({ version: "0.2.14" }),
    open_external: () => undefined,
    extension_store_url: () => STORE_URL,
  });
  const view = render(
    <I18nProvider initial={locale}>
      <Settings
        profile={{ id: "nan", name: "NaN", has_key: true, key_mask: null }}
        workspace={workspace}
        permission={stubPermission()}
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
const alertLine = () => screen.queryByRole("alert");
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
    // The only choice in the section is where the assistant browses.
    expect(within(section as HTMLElement).getAllByRole("radiogroup")).toHaveLength(1);
    expect(within(section as HTMLElement).queryByRole("radiogroup", { name: "Webs nuevas" })).toBeNull();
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
        // tools_set_browser_backend rejects with the plain string.
        throw "declined";
      },
    });
    await act(async () => {
      fireEvent.click(option("Tu Chrome"));
    });
    expect(invokedWith("tools_set_browser_backend")).toEqual([{ backend: "extension" }]);
    expect(option("Navegador integrado").getAttribute("aria-checked")).toBe("true");
    expect(statusLine()).toBeNull();
    // Cancelling is the user's choice, not a failure: nothing to say.
    expect(alertLine()).toBeNull();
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
    // The extension's own listing, as the core gives it (store_url in
    // native_host/mod.rs), not the store's home page.
    const install = await screen.findByRole("link", { name: "Instalar desde la Chrome Web Store" });
    expect(install.getAttribute("href")).toBe(STORE_URL);
    await act(async () => {
      fireEvent.click(install);
    });
    // Opened in the system browser, never in the app window.
    expect(invokedWith("open_external")).toEqual([{ url: STORE_URL }]);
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

describe("Settings > Browser: loading, failures and edge states (PR #90 UX)", () => {
  it("says it is checking while the first status has not arrived", async () => {
    await mount({ backend: "extension", extensionStatus: () => new Promise(() => {}) });
    // Always mounted while Chrome is chosen, so the first state is announced.
    expect(statusLine()?.getAttribute("role")).toBe("status");
    expect(statusLine()?.textContent).toBe("Comprobando la extensión…");
  });

  it("says it is checking in English too", async () => {
    await mount({ backend: "extension", locale: "en", extensionStatus: () => new Promise(() => {}) });
    expect(statusLine()?.textContent).toBe("Checking the extension…");
  });

  it("keeps the status region mounted when switching to Chrome before the first answer", async () => {
    await mount({ extensionStatus: () => new Promise(() => {}) });
    await act(async () => {
      fireEvent.click(option("Tu Chrome"));
    });
    expect(statusLine()?.getAttribute("role")).toBe("status");
    expect(statusLine()?.textContent).toBe("Comprobando la extensión…");
  });

  it("says the check failed, keeps polling, and a later answer replaces the message", async () => {
    await mount({
      backend: "extension",
      extensionStatus: (n) => {
        if (n === 0) throw new Error("ipc");
        return { state: "connected", ext_version: "0.1.0" };
      },
    });
    expect(statusLine()?.getAttribute("role")).toBe("status");
    expect(statusLine()?.textContent).toBe(
      "No se ha podido comprobar la extensión. Vuelve a intentarlo en un momento.",
    );
    // No Web Store link: we do not know whether it is installed.
    expect(screen.queryByRole("link", { name: /Chrome Web Store/ })).toBeNull();
    await tick();
    expect(invokedWith("extension_status")).toHaveLength(2);
    expect(statusLine()?.textContent).toMatch(/Conectada · versión 0\.1\.0/);
    expect(statusLine()?.textContent).not.toMatch(/No se ha podido comprobar/);
  });

  it("has the English copy for a failed check", async () => {
    await mount({
      backend: "extension",
      locale: "en",
      extensionStatus: () => {
        throw new Error("ipc");
      },
    });
    expect(statusLine()?.textContent).toBe("Couldn't check the extension. Try again in a moment.");
  });

  it("shows just Connected when the extension reports no version", async () => {
    await mount({ backend: "extension", statuses: [{ state: "connected", ext_version: "" }] });
    expect(statusLine()?.textContent).toBe("Conectada");
    cleanup();
    await mount({ backend: "extension", locale: "en", statuses: [{ state: "connected", ext_version: "" }] });
    expect(statusLine()?.textContent).toBe("Connected");
  });

  it("says so when the switch fails for a reason other than declining, and clears it on the next success", async () => {
    let calls = 0;
    await mount({
      setBackend: (args) => {
        calls += 1;
        if (calls === 1) throw "store_failed";
        return args?.backend;
      },
    });
    await act(async () => {
      fireEvent.click(option("Tu Chrome"));
    });
    // Nothing changed, and the user is told.
    expect(option("Navegador integrado").getAttribute("aria-checked")).toBe("true");
    expect(alertLine()?.textContent).toBe("No se ha podido hacer. Vuelve a intentarlo.");
    // Under the radio group.
    const group = where();
    expect(group.nextElementSibling).toBe(alertLine());
    await act(async () => {
      fireEvent.click(option("Tu Chrome"));
    });
    expect(option("Tu Chrome").getAttribute("aria-checked")).toBe("true");
    expect(alertLine()).toBeNull();
  });

  it("has the English copy for a failed switch", async () => {
    await mount({
      locale: "en",
      setBackend: () => {
        throw new Error("boom");
      },
    });
    await act(async () => {
      fireEvent.click(within(where("en")).getByRole("radio", { name: /Your Chrome/ }));
    });
    expect(alertLine()?.textContent).toBe("That did not work. Try again.");
  });
});
