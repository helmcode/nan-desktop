// The shapes the core sends and receives (src-tauri/src/plugins) and the
// pure helpers of the plugin screens.

import { catalogEntryFor, type CatalogKey } from "../connectors/catalog";
import type { ConnectorView, DraftWire, Invalid, TestResult } from "../connectors/types";
import type { SkillFileEntry } from "../skills/skills";

/** A plugin of the app, one of a project by its folder name, or one being
 *  created. */
export type Owner =
  | { scope: "app"; id: string }
  | { scope: "project"; project: string; dir: string }
  | { scope: "draft"; id: string };

/** Only the approved plugins of a project work. The app's always are. */
export type Approval = "new" | "changed" | "approved";

export interface SkillView {
  /** What a chat picks it by. */
  id: string | null;
  /** Its folder: unique in the plugin. */
  name: string;
  title: string;
  description: string;
  instructions: string;
  /** Only the user picks it: the model does not load it. */
  manual: boolean;
  files: SkillFileEntry[];
}

export type PluginView = Owner & {
  /** The version of the files, to give back with a change. */
  base: string | null;
  /** The name of its folder. */
  folder: string | null;
  name: string;
  description: string | null;
  enabled: boolean;
  approval: Approval;
  /** In the folder that older versions read, until it is edited. */
  legacy: boolean;
  connectors: ConnectorView[];
  skills: SkillView[];
  created_at: number;
  updated_at: number;
};

/** A plugin being created. */
export type Draft = PluginView & { scope: "draft" };

/** A refusal of the core. */
export interface PluginError {
  code: string;
  field?: string;
  /** What is wrong with `field`, or why the plugin cannot be read. */
  reason?: string | PluginError;
  path?: string;
  name?: string;
  error?: unknown;
}

export interface Unreadable {
  id: string;
  dir: string | null;
  reason: PluginError;
}

/** A connector or a skill of an older version that is not a plugin yet. The
 *  core tries again the next time it starts. */
export interface Unmigrated {
  piece: "connector" | "skill";
  id: string;
  name: string | null;
  reason: PluginError;
}

export interface Listed {
  plugins: PluginView[];
  unreadable: Unreadable[];
  failed: Unmigrated[];
  /** Whether some were connectors and skills of older versions. */
  migrated: boolean;
}

/** The plugins of one project, approved or not. */
export interface InProject {
  project: string;
  plugins: PluginView[];
  unreadable: { dir: string; reason: PluginError }[];
  /** Why the project's folder could not be read at all. */
  error: PluginError | null;
}

/** Every plugin of the app and of its projects. */
export interface Installed extends Listed {
  projects: InProject[];
}

export type ConnectorSaved =
  | { result: "saved"; id: string; test: TestResult; plugin: PluginView }
  | { result: "invalid"; errors: Invalid[] }
  | { result: "not_saved"; test: TestResult };

export interface SaveConnector {
  owner: Owner;
  base: string | null;
  draft: DraftWire;
  /** Keep the connector although it does not connect. */
  force: boolean;
}

export interface AddedFile {
  name: string;
  /** Base64. */
  data: string;
}

export type SkillRequest =
  | {
      kind: "form";
      /** The skill being edited. */
      name: string | null;
      title: string;
      description: string;
      instructions: string;
      added: AddedFile[];
      removed: string[];
    }
  | { kind: "pick"; source: "folder" | "file" }
  | ChatSkill;

/** The skill that a card of a chat offers. */
export interface ChatSkill {
  kind: "chat";
  conversation_id: number;
  message_id: number;
  path: string;
}

/** The text of a skill written in a chat. */
export interface SkillText {
  kind: "text";
  title: string;
  description: string;
  instructions: string;
  /** What the user should know about it, if anything. */
  hint: string | null;
}

/** The skill that a plugin being created starts with. */
export type Seed = ChatSkill | SkillText;

export interface SaveSkill {
  owner: Owner;
  base: string | null;
  skill: SkillRequest;
}

export type Piece = { kind: "connector"; id: string } | { kind: "skill"; name: string };

export interface RemovePiece {
  owner: Owner;
  base: string;
  piece: Piece;
}

export const MAX_PLUGIN_NAME = 120;
export const MAX_PLUGIN_DESCRIPTION = 1024;

export function ownerOf(plugin: PluginView): Owner {
  if (plugin.scope !== "project") return { scope: plugin.scope, id: plugin.id };
  const { scope, project, dir } = plugin;
  return { scope, project, dir };
}

/** The id of a plugin of the app, else null. */
export function appIdOf(plugin: PluginView): string | null {
  return plugin.scope === "app" ? plugin.id : null;
}

/** Tells an owner from any other. */
export function keyOf(owner: Owner): string {
  return JSON.stringify(owner.scope === "project" ? [owner.project, owner.dir] : [owner.id]);
}

/** Whether there is something to show of the project. */
export function hasPlugins({ plugins, unreadable, error }: InProject): boolean {
  return plugins.length + unreadable.length > 0 || error !== null;
}

type Titled = readonly { id: string; title: string }[];

export function titleOf(id: string, projects: Titled): string {
  return projects.find((project) => project.id === id)?.title ?? "";
}

/** The title of the project the plugin is in. Null for the whole app. */
export function projectOf(plugin: Owner, projects: Titled): string | null {
  return plugin.scope === "project" ? titleOf(plugin.project, projects) : null;
}

/** The plugins that work or that the user can turn on. */
export function usable(installed: Installed): PluginView[] {
  const inProjects = installed.projects.flatMap((project) => project.plugins);
  return [...installed.plugins, ...inProjects.filter((plugin) => plugin.approval === "approved")];
}

/** Whether the plugin works, unless another takes its place. */
export function works(plugin: PluginView): boolean {
  return plugin.enabled && plugin.approval === "approved";
}

/** The folder names of the app's plugins whose place in the project is taken:
 *  one of the project that works goes before the app's of the same name. */
export function takenBy(project: readonly PluginView[]): Set<string | null> {
  return new Set(project.filter(works).map((plugin) => plugin.folder));
}

/** The titles of the projects where one of their own takes the place of
 *  `plugin`, of the app. */
export function replacedIn(plugin: PluginView, all: readonly PluginView[], projects: Titled): string[] {
  if (plugin.scope !== "app") return [];
  const there = (id: string) => all.filter((other) => other.scope === "project" && other.project === id);
  return projects.filter(({ id }) => takenBy(there(id)).has(plugin.folder)).map(({ title }) => title);
}

/** The plugins of the app that work in the project. */
export function workingIn(app: readonly PluginView[], project: readonly PluginView[]): PluginView[] {
  const taken = takenBy(project);
  return app.filter((plugin) => works(plugin) && !taken.has(plugin.folder));
}

export function pieceCount(plugin: PluginView): number {
  return plugin.connectors.length + plugin.skills.length;
}

export type PluginStatus =
  | { kind: "review" }
  | { kind: "off" }
  | { kind: "authorize"; names: string[] }
  | { kind: "failed"; names: string[] }
  | { kind: "connecting" }
  | { kind: "connected" };

/** What the plugin says about itself: the first of these that is true of
 *  any of its connectors. One with only skills, or in a project that is not
 *  in use, has nothing to say. */
export function statusOf(plugin: PluginView): PluginStatus | null {
  if (plugin.approval !== "approved") return { kind: "review" };
  if (!plugin.enabled) return { kind: "off" };
  if (plugin.connectors.length === 0) return null;
  const named = (state: string): string[] =>
    plugin.connectors.filter((connector) => connector.status.state === state).map((connector) => connector.name);
  const waiting = named("needs_authorization");
  if (waiting.length > 0) return { kind: "authorize", names: waiting };
  const failed = named("error");
  if (failed.length > 0) return { kind: "failed", names: failed };
  if (named("idle").length > 0) return null;
  if (named("connected").length < plugin.connectors.length) return { kind: "connecting" };
  return { kind: "connected" };
}

/** `url` with its scheme and host in lowercase and without the port that
 *  the scheme already means. */
export function normalized(url: string): string | null {
  try {
    return new URL(url.trim()).href;
  } catch {
    return null;
  }
}

/** Whether a connector of the plugin uses the address `url`. */
export function uses(plugin: PluginView, url: string): boolean {
  const wanted = normalized(url);
  return wanted !== null && plugin.connectors.some((connector) => normalized(connector.url) === wanted);
}

/** The name of a plugin other than `except` that uses the address `url`. */
export function pluginUsing(url: string, plugins: readonly PluginView[], except?: Owner): string | null {
  const other = (plugin: PluginView): boolean => !except || keyOf(ownerOf(plugin)) !== keyOf(except);
  return plugins.find((plugin) => other(plugin) && uses(plugin, url))?.name ?? null;
}

/** A field of the create screen. `typed` tells what the user wrote from
 *  what was taken from a piece. */
export interface Field {
  value: string;
  typed: boolean;
}

export interface Details {
  name: Field;
  description: Field;
}

export const NO_DETAILS: Details = {
  name: { value: "", typed: false },
  description: { value: "", typed: false },
};

function filled(field: Field, text: string, max: number): Field {
  return field.typed ? field : { value: [...text].slice(0, max).join(""), typed: false };
}

/** The details after the pieces of `plugin` changed: its only piece names
 *  it, except in the fields the user edited. `about` has the catalog's
 *  descriptions. */
export function detailsFrom(details: Details, plugin: PluginView, about: Record<CatalogKey, string>): Details {
  if (pieceCount(plugin) > 1) return details;
  const [connector] = plugin.connectors;
  const [skill] = plugin.skills;
  const entry = connector && catalogEntryFor(connector.url);
  const name = connector?.name ?? skill?.title ?? "";
  const description = entry ? about[entry.key] : (skill?.description ?? "");
  return {
    name: filled(details.name, name, MAX_PLUGIN_NAME),
    description: filled(details.description, description, MAX_PLUGIN_DESCRIPTION),
  };
}
