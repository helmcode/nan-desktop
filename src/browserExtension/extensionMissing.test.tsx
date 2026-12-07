import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

const STORE_URL = "https://chromewebstore.google.com/detail/hlekhjngblhcickdlaafkmmjjnljehde";
import { I18nProvider } from "../i18n";
import { emit, invokedWith, resetTauri } from "../test/tauriMock";
import { EXTENSION_MISSING_EVENT, normalizeMissing, normalizeStoreUrl } from "./api";
import { ExtensionMissingCards } from "./ExtensionMissingCards";
import { addMissing, cardsAt, dismissMissing, type MissingCard } from "./extensionMissing";
import { useExtensionMissing } from "./useExtensionMissing";

const notInstalled: MissingCard = { conversationId: 4, status: { state: "not_installed" }, anchorIndex: 2 };

describe("extension missing state", () => {
  it("keeps one card per conversation, at the place of the first failure", () => {
    let cards = addMissing([], { conversationId: 4, status: { state: "not_installed" } }, 2);
    cards = addMissing(cards, { conversationId: 4, status: { state: "disconnected" } }, 5);
    cards = addMissing(cards, { conversationId: 7, status: { state: "disconnected" } }, null);
    expect(cards).toEqual([
      { conversationId: 4, status: { state: "disconnected" }, anchorIndex: 2 },
      { conversationId: 7, status: { state: "disconnected" }, anchorIndex: null },
    ]);
  });

  it("shows a dismissed card again at the next failure", () => {
    const dismissed = dismissMissing([notInstalled], 4);
    expect(dismissed).toEqual([]);
    expect(addMissing(dismissed, { conversationId: 4, status: { state: "not_installed" } }, 6)[0].anchorIndex).toBe(6);
  });

  it("places a card after its anchor, and one without anchor at the end", () => {
    const end: MissingCard = { conversationId: 4, status: { state: "disconnected" }, anchorIndex: null };
    expect(cardsAt([notInstalled], 4, 2, 5)).toEqual([notInstalled]);
    expect(cardsAt([notInstalled], 4, 3, 5)).toEqual([]);
    expect(cardsAt([notInstalled], 9, 2, 5)).toEqual([]);
    expect(cardsAt([{ ...notInstalled, anchorIndex: 8 }], 4, 5, 5)).toHaveLength(1);
    expect(cardsAt([end], 4, 5, 5)).toEqual([end]);
    expect(cardsAt([end], 4, 4, 5)).toEqual([]);
  });

  it("reads the core's event and ignores a connected or malformed one", () => {
    expect(normalizeMissing({ conversation_id: 3, state: "not_installed" })).toEqual({
      conversationId: 3,
      status: { state: "not_installed" },
    });
    expect(
      normalizeMissing({ conversation_id: 3, state: "incompatible", ext_version: "0.1.0", update: "extension" }),
    ).toEqual({ conversationId: 3, status: { state: "incompatible", ext_version: "0.1.0", update: "extension" } });
    expect(normalizeMissing({ conversation_id: 3, state: "connected", ext_version: "1.0.0" })).toBeNull();
    expect(normalizeMissing({ state: "not_installed" })).toBeNull();
  });
});

describe("the store address", () => {
  it("is taken from the core only when it is an https address", () => {
    expect(normalizeStoreUrl(STORE_URL)).toBe(STORE_URL);
    expect(normalizeStoreUrl("http://example.com/")).toBeNull();
    expect(normalizeStoreUrl(42)).toBeNull();
  });
});

describe("ExtensionMissingCards", () => {
  beforeEach(() => resetTauri({ open_external: () => null, extension_store_url: () => STORE_URL }));
  afterEach(cleanup);

  const show = (card: MissingCard) => {
    const onOpenSettings = vi.fn();
    const onDismiss = vi.fn();
    render(
      <I18nProvider initial="es">
        <ExtensionMissingCards cards={[card]} onOpenSettings={onOpenSettings} onDismiss={onDismiss} />
      </I18nProvider>,
    );
    return { onOpenSettings, onDismiss };
  };

  it("names the extension and installs it from the Chrome Web Store", async () => {
    const { onOpenSettings, onDismiss } = show(notInstalled);
    expect(screen.getByRole("group").textContent).toContain("«NaN»");
    fireEvent.click(await screen.findByRole("button", { name: /Instalar en Chrome/ }));
    expect(invokedWith("open_external")).toEqual([{ url: STORE_URL }]);
    fireEvent.click(screen.getByRole("button", { name: /Abrir ajustes del navegador/ }));
    expect(onOpenSettings).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: /Descartar/ }));
    expect(onDismiss).toHaveBeenCalledWith(4);
  });

  it("asks to open Chrome when the extension is installed but not connected", async () => {
    show({ ...notInstalled, status: { state: "disconnected" } });
    await waitFor(() => expect(invokedWith("extension_store_url")).toHaveLength(1));
    expect(screen.getByRole("group").textContent).toContain("Abre Chrome");
    expect(screen.queryByRole("button", { name: /Instalar en Chrome/ })).toBeNull();
    expect(screen.getByRole("button", { name: /Abrir ajustes del navegador/ })).toBeTruthy();
  });

  it("offers the store only when the extension is the side to update", async () => {
    show({ ...notInstalled, status: { state: "incompatible", ext_version: "0.1.0", update: "extension" } });
    expect(await screen.findByRole("button", { name: /Actualizar en Chrome/ })).toBeTruthy();
    cleanup();
    show({ ...notInstalled, status: { state: "incompatible", ext_version: "9.0.0", update: "app" } });
    expect(screen.getByRole("group").textContent).toContain("Actualiza la app NaN");
    expect(screen.queryByRole("button", { name: /Chrome/ })).toBeNull();
  });

  it("does not ask the core for the store address while there is no card", async () => {
    render(
      <I18nProvider initial="es">
        <ExtensionMissingCards cards={[]} onOpenSettings={() => {}} onDismiss={() => {}} />
        <ExtensionMissingCards cards={[]} onOpenSettings={() => {}} onDismiss={() => {}} />
      </I18nProvider>,
    );
    await act(async () => {});
    expect(invokedWith("extension_store_url")).toHaveLength(0);
    expect(screen.queryByRole("group")).toBeNull();
  });
});

describe("useExtensionMissing", () => {
  beforeEach(() => resetTauri());

  it("adds a card when the core reports a missing extension, and dismisses it", async () => {
    const { result } = renderHook(() => useExtensionMissing((id) => (id === 4 ? 3 : null)));
    await act(async () => {});
    act(() => emit(EXTENSION_MISSING_EVENT, { conversation_id: 4, state: "not_installed" }));
    expect(result.current.cards).toEqual([{ ...notInstalled, anchorIndex: 3 }]);
    act(() => result.current.dismiss(4));
    expect(result.current.cards).toEqual([]);
  });
});
