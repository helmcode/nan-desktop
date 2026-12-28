import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Project } from "../projects/store";
import { invokedWith, resetTauri } from "../test/tauriMock";
import { fakeCore } from "./fakeCore";
import { PROJECTS } from "./testData";
import { useOnScreen } from "./useOnScreen";

vi.mock("@tauri-apps/api/core", async () => (await import("../test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("../test/tauriMock")).eventModule());

afterEach(() => {
  cleanup();
  resetTauri();
});

const web = PROJECTS.find(({ id }) => id === "web")!;
const other: Project = { ...web, id: "other" };

function Screen({ project }: { project: Project | null }) {
  useOnScreen(project);
  return null;
}

const told = () => invokedWith("plugins_show_projects").map((call) => call?.request);
const last = async (projects: string[]) => waitFor(() => expect(told().slice(-1)).toEqual([{ projects }]));

it("tells the core every project on screen, until the last screen of each one closes", async () => {
  fakeCore({}, { plugins_show_projects: () => null });
  const chat = render(<Screen project={web} />);
  await last(["web"]);
  const page = render(<Screen project={other} />);
  await last(["web", "other"]);
  page.rerender(<Screen project={web} />);
  await last(["web"]);
  chat.unmount();
  await last(["web"]);
  page.unmount();
  await last([]);
});

it("says nothing of a project without a folder", async () => {
  fakeCore({}, { plugins_show_projects: () => null });
  render(<Screen project={{ ...web, folderGrantId: undefined }} />);
  render(<Screen project={null} />);
  await Promise.resolve();
  expect(told()).toEqual([]);
});
