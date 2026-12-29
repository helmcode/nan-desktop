// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { connector } from "../connectors/testData";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { invokedWith } from "../test/tauriMock";
import { fakeCore } from "./fakeCore";
import { PluginsView } from "./PluginsView";
import { plugin, PROJECTS } from "./testData";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

beforeEach(() => localStorage.clear());
afterEach(cleanup);

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const dialog = () => within(screen.getByRole("dialog"));

async function open(): Promise<void> {
  render(
    <I18nProvider initial="es">
      <ProjectProvider profileId="nan" realm="ana">
        <PluginsView onClose={() => undefined} onOpenProject={() => undefined} />
      </ProjectProvider>
    </I18nProvider>,
  );
  fireEvent.click(await screen.findByRole("tab", { name: "Disponibles" }));
}

it("installs one in the whole app and goes on to authorize it", async () => {
  const core = fakeCore({ test: { state: "needs_authorization" } });
  await open();
  click("Instalar Linear");
  expect(dialog().getByRole<HTMLInputElement>("radio", { name: /En toda la app/ }).checked).toBe(true);
  fireEvent.click(dialog().getByRole("button", { name: "Instalar" }));
  await screen.findByRole("heading", { level: 1, name: "Linear" });
  await waitFor(() => expect(invokedWith("connectors_authorize")).toHaveLength(1));
  expect(core.plugins).toMatchObject([{ scope: "app", name: "Linear" }]);
});

it("offers only a project for one that is in the whole app", async () => {
  writeProjects("nan", "ana", PROJECTS);
  fakeCore({ plugins: [plugin({ connectors: [connector({ url: "https://mcp.linear.app/mcp" })] })] });
  await open();
  await screen.findByText("Instalado");
  expect(screen.queryByRole("button", { name: "Instalar Linear" })).toBeNull();
  click("Instalar Linear en un proyecto");
  const picker = dialog().getByRole("combobox", { name: "Proyecto" });
  expect(picker.textContent).toBe("Web");
  const scroll = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = vi.fn();
  try {
    fireEvent.keyDown(picker, { key: "Enter" });
    const option = await screen.findByRole("option", { name: /Loose/ });
    expect(option.getAttribute("aria-disabled")).toBe("true");
    fireEvent.keyDown(option, { key: "Escape" });
    expect(screen.getByRole("dialog")).toBeTruthy();
  } finally { HTMLElement.prototype.scrollIntoView = scroll; }
});

it("asks for the client of a service that needs the user's own", async () => {
  fakeCore({ test: { state: "needs_authorization" } });
  await open();
  click("Instalar GitHub");
  const install = dialog().getByRole<HTMLButtonElement>("button", { name: "Instalar" });
  expect(install.disabled).toBe(true);
  fireEvent.change(dialog().getByLabelText(/ID de cliente OAuth/), { target: { value: "my-client" } });
  fireEvent.click(install);
  await waitFor(() => expect(invokedWith("plugins_connector_save")).toHaveLength(1));
  expect(JSON.stringify(invokedWith("plugins_connector_save"))).toContain("my-client");
});

it("asks before Escape drops what was written", async () => {
  fakeCore({});
  await open();
  click("Instalar GitHub");
  fireEvent.change(dialog().getByLabelText(/ID de cliente OAuth/), { target: { value: "my-client" } });
  fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
  expect(screen.getByRole("alertdialog", { name: "¿Cerrar sin guardar?" })).toBeTruthy();
});

it("needs no client for a service that is used with a token", async () => {
  fakeCore({});
  await open();
  click("Instalar GitHub");
  fireEvent.click(dialog().getByLabelText("Token bearer"));
  fireEvent.change(dialog().getByLabelText("Token"), { target: { value: "a-token" } });
  fireEvent.click(dialog().getByRole("button", { name: "Instalar" }));
  await waitFor(() => expect(invokedWith("plugins_draft_commit")).toHaveLength(1));
});

it("says why it could not connect, and stays open", async () => {
  fakeCore({ test: { state: "failed", reason: "unreachable" } });
  await open();
  click("Instalar Linear");
  fireEvent.click(dialog().getByRole("button", { name: "Instalar" }));
  expect(await dialog().findByRole("alert")).toBeTruthy();
  expect(dialog().getByRole("button", { name: "Instalar" })).toBeTruthy();
});
