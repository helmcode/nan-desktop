// A stand-in for the plugin commands of the core, for the screen tests:
// it keeps the plugins in memory and announces each change.

import { connector } from "../connectors/testData";
import type { ConnectorStatus, DraftWire, TestResult } from "../connectors/types";
import { emit, resetTauri } from "../test/tauriMock";
import { PLUGINS_CHANGED_EVENT } from "./api";
import { plugin, skill } from "./testData";
import type { Owner, Piece, PluginView, SkillRequest, Unreadable } from "./types";

type Handler = (args: Record<string, unknown> | undefined) => unknown;

export interface FakeCore {
  plugins: PluginView[];
  unreadable: Unreadable[];
  draft: PluginView | null;
  /** What connecting to a server gives. */
  test: TestResult;
}

interface Request {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  owner: Owner;
  piece: Piece;
  draft: DraftWire;
  force: boolean;
  skill: SkillRequest;
}

function statusAfter(test: TestResult): ConnectorStatus {
  if (test.state === "failed") return { state: "error", reason: test.reason };
  return { state: test.state === "needs_authorization" ? "needs_authorization" : "connected" };
}

export function fakeCore(patch: Partial<FakeCore> = {}, handlers: Record<string, Handler> = {}): FakeCore {
  const core: FakeCore = { plugins: [], unreadable: [], draft: null, test: { state: "connected", tools: [] }, ...patch };
  const asked = (args: Record<string, unknown> | undefined): Request => args?.request as Request;
  const at = (owner: Owner): PluginView => {
    const found = owner.scope === "draft" ? core.draft : core.plugins.find((one) => one.id === owner.id);
    if (!found) throw { code: "not_found" };
    return found;
  };
  const put = (owner: Owner, change: Partial<PluginView>): PluginView => {
    const next: PluginView = { ...at(owner), ...change };
    if (owner.scope === "draft") core.draft = next;
    else core.plugins = core.plugins.map((one) => (one.id === owner.id ? next : one));
    emit(PLUGINS_CHANGED_EVENT, null);
    return next;
  };
  const app = (id: string): Owner => ({ scope: "app", id });

  resetTauri({
    plugins_list: () => ({ plugins: core.plugins, unreadable: core.unreadable }),
    plugins_get: (args) => at(args?.owner as Owner),
    plugins_draft_open: () => {
      core.draft = plugin({ scope: "draft", id: "d1", name: "", description: null, connectors: [], skills: [] });
      return core.draft;
    },
    plugins_draft_discard: () => {
      core.draft = null;
    },
    plugins_draft_commit: (args) => {
      const { id, name, description } = asked(args);
      const made: PluginView = { ...at({ scope: "draft", id }), scope: "app", name, description };
      core.plugins = [...core.plugins, made];
      core.draft = null;
      return made;
    },
    plugins_update: (args) => {
      const { id, name, description } = asked(args);
      return put(app(id), { name, description });
    },
    plugins_connector_save: (args) => {
      const { owner, draft, force } = asked(args);
      const { test } = core;
      const saved = test.state === "connected" || (test.state === "needs_authorization" && draft.auth === "automatic");
      if (!saved && !force) return { result: "not_saved", test };
      const id = draft.id ?? `c-${draft.name}`;
      const view = connector({
        id,
        name: draft.name,
        url: draft.url,
        auth: draft.auth,
        status: statusAfter(test),
      });
      const others = at(owner).connectors.filter((one) => one.id !== id);
      return { result: "saved", id, test, plugin: put(owner, { connectors: [...others, view] }) };
    },
    plugins_skill_save: (args) => {
      const { owner, skill: asks } = asked(args);
      if (asks.kind === "pick") return put(owner, { skills: [...at(owner).skills, skill({ name: "picked", title: "Picked" })] });
      const name = asks.name ?? "written";
      const { title, description, instructions } = asks;
      const others = at(owner).skills.filter((one) => one.name !== name);
      return put(owner, { skills: [...others, skill({ name, title, description, instructions })] });
    },
    plugins_piece_remove: (args) => {
      const { owner, piece } = asked(args);
      const { connectors, skills } = at(owner);
      return piece.kind === "connector"
        ? put(owner, { connectors: connectors.filter((one) => one.id !== piece.id) })
        : put(owner, { skills: skills.filter((one) => one.name !== piece.name) });
    },
    plugins_set_enabled: (args) => {
      const { id, enabled } = asked(args);
      put(app(id), { enabled });
    },
    plugins_delete: (args) => {
      const { id } = asked(args);
      core.plugins = core.plugins.filter((one) => one.id !== id);
      core.unreadable = core.unreadable.filter((one) => one.id !== id);
      emit(PLUGINS_CHANGED_EVENT, null);
    },
    plugins_reveal: () => undefined,
    connectors_change: () => ({ connectors: [], enabled_tools: 0, tool_warning_limit: 40 }),
    connectors_authorize: () => ({ result: "authorized" }),
    connectors_authorize_cancel: () => undefined,
    ...handlers,
  });
  return core;
}
