import { expect, it, vi } from "vitest";
import { catalogForm, CATALOG } from "../connectors/catalog";
import { invokedWith } from "../test/tauriMock";
import { install } from "./available";
import { fakeCore } from "./fakeCore";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

const linear = catalogForm(CATALOG.find((entry) => entry.key === "linear")!);
const about = { name: "Linear", description: "Issues", project: null };

it("creates a plugin with the connector and says whether to authorize it", async () => {
  const core = fakeCore({ test: { state: "needs_authorization" } });
  const done = await install(about, [linear]);
  expect(done).toMatchObject({ result: "installed", authorize: "c-Linear", plugin: { name: "Linear", description: "Issues" } });
  expect(core.plugins).toHaveLength(1);
});

it.each([
  ["the server does not answer", { plugins_connector_save: () => ({ result: "not_saved", test: { state: "failed", reason: "unreachable" } }) }, "not_connected"],
  ["the core finds a wrong field", { plugins_connector_save: () => ({ result: "invalid", errors: [] }) }, "invalid"],
])("installs nothing and leaves no draft if %s", async (_, handlers, result) => {
  const core = fakeCore({}, handlers);
  expect((await install(about, [linear])).result).toBe(result);
  expect(core.plugins).toEqual([]);
  expect(core.draft).toBeNull();
});

it("leaves no draft if the plugin cannot be created", async () => {
  const refuse = () => {
    throw { code: "vault" };
  };
  fakeCore({}, { plugins_draft_commit: refuse });
  await expect(install(about, [linear])).rejects.toEqual({ code: "vault" });
  expect(invokedWith("plugins_draft_discard")).toHaveLength(1);
});
