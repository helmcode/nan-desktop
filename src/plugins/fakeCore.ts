// A stand-in for the plugin commands of the core, for the screen tests:
// it keeps the plugins in memory and announces each change.

import { connector } from "../connectors/testData";
import type { ConnectorStatus, DraftWire, TestResult } from "../connectors/types";
import { emit, resetTauri } from "../test/tauriMock";
import { PLUGINS_CHANGED_EVENT } from "./api";
import type { Preview } from "./importing";
import type { Review } from "./review";
import { plugin, preview, projectPlugin, review, skill } from "./testData";
import { keyOf, ownerOf, type InProject, type Owner, type Piece, type PluginView, type SkillRequest, type Unmigrated, type Unreadable } from "./types";

type Handler = (args: Record<string, unknown> | undefined) => unknown;

export interface FakeCore {
  /** Those of the app and of its projects. */
  plugins: PluginView[];
  unreadable: Unreadable[];
  failed: Unmigrated[];
  migrated: boolean;
  /** What is wrong in a project: a damaged plugin or its whole folder. */
  damaged: Partial<InProject> & { project?: string };
  review: Review;
  draft: PluginView | null;
  /** What the user picks to import; null is a dialog they close. */
  picked: Preview | null;
  /** Whether the user picks where to save a file, or closes the dialog. */
  exported: boolean;
  /** What connecting to a server gives. */
  test: TestResult;
}

interface Request {
  id: string;
  project: string | null;
  projects: string[];
  dir: string;
  sha256: string;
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
  const core: FakeCore = {
    plugins: [],
    unreadable: [],
    failed: [],
    migrated: false,
    damaged: {},
    review: review(),
    draft: null,
    picked: preview(),
    exported: true,
    test: { state: "connected", tools: [] },
    ...patch,
  };
  const asked = (args: Record<string, unknown> | undefined): Request => args?.request as Request;
  const is = (owner: Owner) => (one: PluginView) => keyOf(ownerOf(one)) === keyOf(owner);
  const at = (owner: Owner): PluginView => {
    const found = owner.scope === "draft" ? core.draft : core.plugins.find(is(owner));
    if (!found) throw { code: "not_found" };
    return found;
  };
  const put = (owner: Owner, change: Partial<Omit<PluginView, keyof Owner>>): PluginView => {
    const next: PluginView = { ...at(owner), ...change };
    if (owner.scope === "draft") core.draft = next;
    else core.plugins = core.plugins.map((one) => (is(owner)(one) ? next : one));
    emit(PLUGINS_CHANGED_EVENT, null);
    return next;
  };
  const without = (owner: Owner): void => {
    core.plugins = core.plugins.filter((one) => !is(owner)(one));
  };

  let drafts = 0;

  resetTauri({
    plugins_list: () => {
      const { plugins, unreadable, failed, migrated } = core;
      return { plugins: plugins.filter((one) => one.scope === "app"), unreadable, failed, migrated };
    },
    plugins_in_projects: (args) =>
      asked(args).projects.map((project) => ({
        project,
        plugins: core.plugins.filter((one) => one.scope === "project" && one.project === project),
        unreadable: [],
        error: null,
        ...(core.damaged.project === project ? core.damaged : {}),
      })),
    plugins_review: () => core.review,
    plugins_approve: (args) => {
      const { project, dir, sha256 } = asked(args);
      if (sha256 !== core.review.sha256) throw { code: "stale" };
      return put({ scope: "project", project: project ?? "", dir }, { approval: "approved" });
    },
    plugins_get: (args) => at(args?.owner as Owner),
    plugins_draft_open: () => {
      core.draft = {
        ...plugin({ name: "", description: null, folder: null, connectors: [], skills: [] }),
        scope: "draft",
        id: `d${++drafts}`,
      };
      return core.draft;
    },
    plugins_draft_discard: (args) => {
      if (core.draft?.scope === "draft" && core.draft.id === (args?.request as Request).id) core.draft = null;
    },
    plugins_draft_commit: (args) => {
      const { id, name, description, project } = asked(args);
      const { base, connectors, skills } = at({ scope: "draft", id });
      const pieces = { base, name, description, connectors, skills };
      const made = project === null ? plugin({ id, ...pieces }) : { ...projectPlugin({ dir: id, ...pieces }), project };
      core.plugins = [...core.plugins, made];
      core.draft = null;
      return made;
    },
    plugins_import_pick: () => core.picked,
    plugins_import_commit: (args) => {
      const { id, name, description, project } = asked(args);
      if (id !== core.picked?.id) throw { code: "not_found" };
      const made = project === null ? plugin({ id, name, description }) : { ...projectPlugin({ dir: id, name, description }), project };
      core.plugins = [...core.plugins, made];
      return made;
    },
    plugins_export: () => core.exported,
    plugins_copy_to_project: (args) => {
      const { owner, project } = asked(args);
      const { name, description, skills, connectors } = at(owner);
      const made = { ...projectPlugin({ dir: "a-copy", name, description, skills, connectors }), project: project ?? "" };
      core.plugins = [...core.plugins, made];
      return made;
    },
    plugins_update: (args) => {
      const { owner, name, description } = asked(args);
      return put(owner, { name, description });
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
      if (asks.kind !== "form") return put(owner, { skills: [...at(owner).skills, skill({ name: "picked", title: "Picked" })] });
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
      const { owner, enabled } = asked(args);
      put(owner, { enabled });
    },
    plugins_delete: (args) => {
      const { owner } = asked(args);
      without(owner);
      core.unreadable = core.unreadable.filter((one) => owner.scope !== "app" || one.id !== owner.id);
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
