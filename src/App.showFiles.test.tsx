// @vitest-environment jsdom
// File chips under a reply come only from its recorded artifacts (files the
// core wrote and files the assistant named with show_files): absolute paths
// in the reply text never become chips.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { resetTauri } from "./test/tauriMock";

vi.mock("@tauri-apps/api/core", async () => (await import("./test/tauriMock")).coreModule());
vi.mock("@tauri-apps/api/event", async () => (await import("./test/tauriMock")).eventModule());

import App from "./App";
import { I18nProvider } from "./i18n";
import type { Artifact, ChatMessageRow } from "./types";

const DIR = "/Users/ana/probando desktop";

function setup(content: string, artifacts?: Artifact[]) {
  const rows: ChatMessageRow[] = [
    { id: 1, conversation_id: 7, role: "user", content: "hazlo", model: null, created_at: "", partial: false, media_path: null, sources: [] },
    { id: 2, conversation_id: 7, role: "assistant", content, model: null, created_at: "", partial: false, media_path: null, sources: [], artifacts },
  ];
  resetTauri({
    profiles_load: () => ({
      profiles: [{ id: "nan", name: "NaN", has_key: true, key_mask: "sk-…abcd" }],
      active_profile: "nan",
    }),
    conversation_list: () => [{ id: 7, title: "Chat", updated_at: "", last_message: null }],
    messages_list: () => rows,
    memory_sync: () => false,
    models_list: () => ["deepseek-v4-flash"],
    // The folder is granted, so paths in the text are inside the user's
    // working folders: they still get no chip.
    tools_grant_list: () => [
      { id: "g1", canonical_path: "/Users/ana", granted_at: "", profile_id: "nan", scope: "folder" },
    ],
    tts_stop: () => undefined,
    skills_list: () => [],
    artifacts_request: () => ({ status: 401, body: null }),
  });
  render(
    <I18nProvider initial="es">
      <App />
    </I18nProvider>,
  );
}

beforeEach(() => window.localStorage.clear());
afterEach(() => cleanup());

describe("file chips (show_files)", () => {
  it("limits a stored reply to its first three distinct file chips", async () => {
    const names = ["a Δ", "a Δ", "b", "c", "d", "e"];
    setup("Listo.", names.map((name) => ({ path: `${DIR}/${name}.md`, kind: "file" })));
    const group = await screen.findByRole("group", { name: "Archivos" });
    fireEvent.click(within(group).getByRole("button", { name: /Archivos/ }));
    const chips = within(group).getAllByRole("button", { name: /^Abrir la vista previa: / });
    expect(chips.map((chip) => chip.title)).toEqual([
      `${DIR}/a Δ.md`, `${DIR}/b.md`, `${DIR}/c.md`,
    ]);
  });

  it("a reply that lists paths in its text but has no artifacts shows no file chips", async () => {
    setup(`Listo:\n${DIR}/a.md\n${DIR}/b.md\n\`/Users/ana/c.pdf\``);
    await screen.findByText(/Listo/);
    expect(screen.queryByRole("group", { name: "Archivos" })).toBeNull();
  });

  it("shows one chip per artifact, in order, without duplicates, with the full path as tooltip", async () => {
    setup("Listo.", [
      { path: `${DIR}/report.md`, kind: "file" },
      { path: "/Users/ana/notas.txt", kind: "file" },
      { path: `${DIR}/report.md`, kind: "file" },
    ]);
    const group = await screen.findByRole("group", { name: "Archivos" });
    fireEvent.click(within(group).getByRole("button", { name: /Archivos/ }));
    const chips = within(group).getAllByRole("button", { name: /^Abrir la vista previa: / });
    expect(chips.map((chip) => chip.getAttribute("aria-label"))).toEqual([
      "Abrir la vista previa: report.md",
      "Abrir la vista previa: notas.txt",
    ]);
    expect(chips[0].getAttribute("title")).toBe(`${DIR}/report.md`);
  });
});
