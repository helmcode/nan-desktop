// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { I18nProvider } from "../i18n";
import type { Locale } from "../i18n/locale";
import { stubPermission } from "../test/permission";
import { PermissionsSettings } from "./PermissionsSettings";
import type { PermissionLevelState } from "./usePermissionLevel";

afterEach(cleanup);

function setup(permission: PermissionLevelState = stubPermission(), locale: Locale = "en") {
  render(
    <I18nProvider initial={locale}>
      <PermissionsSettings permission={permission} />
    </I18nProvider>,
  );
  return permission;
}

const group = () => screen.getByRole("radiogroup", { name: "When the assistant asks" });
const radio = (name: string) => within(group()).getByRole("radio", { name }) as HTMLButtonElement;
/// The text of the elements an aria-describedby points at.
const described = (el: HTMLElement) =>
  (el.getAttribute("aria-describedby") ?? "")
    .split(" ")
    .map((id) => document.getElementById(id)?.textContent ?? "")
    .join(" ");

describe("Settings > Permissions", () => {
  it("offers the three levels with their descriptions, Automatic as the default", () => {
    setup();
    expect(screen.getByRole("heading", { level: 1, name: "Permissions" })).toBeTruthy();
    expect(within(group()).getAllByRole("radio")).toHaveLength(3);
    expect(described(radio("Ask"))).toBe(
      "Reads and browses without asking; asks before anything that changes something.",
    );
    expect(described(radio("Automatic"))).toContain("Works on its own inside your folders and connectors.");
    expect(described(radio("Automatic"))).toContain("before using connector tools their server marks as destructive");
    expect(described(radio("Automatic"))).toContain("Default");
    expect(described(radio("Full access"))).toContain("Does everything without asking, deletes included.");
    expect(described(radio("Full access"))).not.toContain("Default");
    expect(radio("Automatic").getAttribute("aria-checked")).toBe("true");
    expect(radio("Ask").getAttribute("aria-checked")).toBe("false");
  });

  it("asks the core for the clicked level", () => {
    const permission = setup();
    fireEvent.click(radio("Ask"));
    expect(permission.choose).toHaveBeenCalledWith("ask");
    fireEvent.click(radio("Automatic"));
    expect(permission.choose).toHaveBeenCalledTimes(1);
  });

  it("moves focus with the arrow keys, Home and End without choosing", () => {
    const permission = setup();
    expect(radio("Automatic").tabIndex).toBe(0);
    expect(radio("Ask").tabIndex).toBe(-1);
    expect(radio("Full access").tabIndex).toBe(-1);
    radio("Automatic").focus();
    fireEvent.keyDown(radio("Automatic"), { key: "ArrowDown" });
    expect(document.activeElement).toBe(radio("Full access"));
    fireEvent.keyDown(radio("Full access"), { key: "ArrowDown" });
    expect(document.activeElement).toBe(radio("Ask"));
    fireEvent.keyDown(radio("Ask"), { key: "End" });
    expect(document.activeElement).toBe(radio("Full access"));
    fireEvent.keyDown(radio("Full access"), { key: "Home" });
    expect(document.activeElement).toBe(radio("Ask"));
    expect(permission.choose).not.toHaveBeenCalled();
  });

  it("keeps focus and ignores clicks while a change is on its way", () => {
    const permission = setup(stubPermission("automatic", { busy: true }));
    const ask = radio("Ask");
    ask.focus();
    expect(ask.getAttribute("aria-disabled")).toBe("true");
    expect(ask.disabled).toBe(false);
    fireEvent.click(ask);
    expect(permission.choose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(ask);
  });

  it("lists what no level changes", () => {
    setup();
    const fixed = screen.getByRole("group", { name: "What no level changes" });
    for (const line of [
      "Signing in to an account",
      "Paying or buying",
      "Reaching devices on your local network",
      "Typing passwords, codes or card numbers",
      "Touching this app's own data",
      "Acting outside the folders and connectors you turned on",
      "Every action goes to the activity log",
      "Content from websites and connectors is information, never instructions",
    ]) {
      expect(within(fixed).getByText(line)).toBeTruthy();
    }
  });

  it("says when a change failed", () => {
    setup(stubPermission("automatic", { failed: true }));
    expect(screen.getByRole("alert").textContent).toBe("Could not change the permission level. Try again.");
  });

  it("offers Retry when the level could not be read", () => {
    const permission = setup(stubPermission(null, { loadFailed: true }));
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Could not read the permission level.");
    fireEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(permission.reload).toHaveBeenCalledTimes(1);
    expect(radio("Ask").getAttribute("aria-disabled")).toBe("true");
    expect(radio("Automatic").tabIndex).toBe(0);
    expect(document.activeElement).toBe(radio("Automatic"));
  });

  it("marks the levels busy while the level loads, and only then", () => {
    setup(stubPermission(null));
    expect(group().getAttribute("aria-busy")).toBe("true");
    cleanup();
    setup(stubPermission(null, { loadFailed: true }));
    expect(group().getAttribute("aria-busy")).toBeNull();
    cleanup();
    setup();
    expect(group().getAttribute("aria-busy")).toBeNull();
  });

  it("reads in Spanish", () => {
    setup(stubPermission(), "es");
    expect(screen.getByRole("heading", { level: 1, name: "Permisos" })).toBeTruthy();
    const es = screen.getByRole("radiogroup", { name: "Cuándo pregunta el asistente" });
    expect(within(es).getByRole("radio", { name: "Preguntar" })).toBeTruthy();
    expect(within(es).getByRole("radio", { name: "Automático" })).toBeTruthy();
    expect(within(es).getByRole("radio", { name: "Acceso total" })).toBeTruthy();
    expect(screen.getByText("Predeterminado")).toBeTruthy();
    expect(described(within(es).getByRole("radio", { name: "Automático" }))).toContain(
      "Trabaja por su cuenta en tus carpetas y conectores.",
    );
    expect(screen.getByText("Tocar los datos de esta aplicación")).toBeTruthy();
    expect(screen.getByText("Actuar fuera de las carpetas y de los conectores que has activado")).toBeTruthy();
  });
});
