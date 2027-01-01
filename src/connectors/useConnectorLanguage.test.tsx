import { act, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { I18nProvider, useI18n, type Locale } from "../i18n";
import { useConnectorLanguage } from "./useConnectorLanguage";

const invoke = vi.hoisted(() => vi.fn(() => Promise.resolve()));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

it("sends the app's language to the core, and again when it changes", () => {
  let change: (locale: Locale) => void = () => undefined;
  function Probe() {
    change = useI18n().setLocale;
    useConnectorLanguage();
    return null;
  }
  render(
    <I18nProvider initial="es">
      <Probe />
    </I18nProvider>,
  );
  expect(invoke.mock.calls).toEqual([["connectors_set_language", { language: "es" }]]);
  act(() => change("en"));
  expect(invoke).toHaveBeenLastCalledWith("connectors_set_language", { language: "en" });
});
