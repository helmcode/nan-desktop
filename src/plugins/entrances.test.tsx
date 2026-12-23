// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { I18nProvider } from "../i18n";
import { ProjectProvider } from "../projects/ProjectProvider";
import { writeProjects } from "../projects/store";
import { fakeCore } from "./fakeCore";
import { PluginsLink } from "./PluginsLink";
import { PluginsSettings } from "./PluginsSettings";
import { plugin, PROJECTS, projectPlugin } from "./testData";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

const none = () => undefined;

beforeEach(() => localStorage.clear());
afterEach(cleanup);

it.each([
  [false, "Plugins"],
  [true, "Plugins: hay algo por revisar en este proyecto"],
])("says in its name whether there is something to review: %s", (toReview, name) => {
  render(
    <I18nProvider initial="es">
      <PluginsLink active={false} collapsed toReview={toReview} onOpen={none} />
    </I18nProvider>,
  );
  expect(screen.getByRole("button", { name })).toBeTruthy();
});

it("counts in Settings those of the projects that work", async () => {
  writeProjects("nan", "ana", PROJECTS);
  fakeCore({
    plugins: [plugin(), projectPlugin(), projectPlugin({ dir: "new", approval: "new" })],
  });
  render(
    <I18nProvider initial="es">
      <ProjectProvider profileId="nan" realm="ana">
        <PluginsSettings onBack={none} onOpen={none} />
      </ProjectProvider>
    </I18nProvider>,
  );
  expect(await screen.findByText("2 plugins instalados")).toBeTruthy();
  expect(screen.getByText("1 en toda la app y 1 en proyectos")).toBeTruthy();
});
