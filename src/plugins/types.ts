// The shapes the core sends and receives (src-tauri/src/plugins) and the
// pure helpers of the plugin screens.

import { catalogEntryFor, type CatalogKey } from "../connectors/catalog";
import type { ConnectorView, DraftWire, Invalid, TestResult } from "../connectors/types";
import type { SkillFileEntry } from "../skills/skills";

/** An installed plugin, or one being created. */
export type Owner = { scope: "app"; id: string } | { scope: "draft"; id: string };

export interface SkillView {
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
  dir: string | null;
  name: string;
  description: string | null;
  enabled: boolean;
  connectors: ConnectorView[];
  skills: SkillView[];
  created_at: number;
  updated_at: number;
};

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

export interface Listed {
  plugins: PluginView[];
  unreadable: Unreadable[];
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
  | { kind: "pick"; source: "folder" | "file" };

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
  return { scope: plugin.scope, id: plugin.id };
}

export function pieceCount(plugin: PluginView): number {
  return plugin.connectors.length + plugin.skills.length;
}

export type PluginStatus =
  | { kind: "off" }
  | { kind: "authorize"; names: string[] }
  | { kind: "failed"; names: string[] }
  | { kind: "connecting" }
  | { kind: "connected" };

/** What the plugin says about itself: the first of these that is true of
 *  any of its connectors. One with only skills has nothing to say. */
export function statusOf(plugin: PluginView): PluginStatus | null {
  if (!plugin.enabled) return { kind: "off" };
  if (plugin.connectors.length === 0) return null;
  const named = (state: string): string[] =>
    plugin.connectors.filter((connector) => connector.status.state === state).map((connector) => connector.name);
  const waiting = named("needs_authorization");
  if (waiting.length > 0) return { kind: "authorize", names: waiting };
  const failed = named("error");
  if (failed.length > 0) return { kind: "failed", names: failed };
  if (named("connected").length < plugin.connectors.length) return { kind: "connecting" };
  return { kind: "connected" };
}

/** `url` with its scheme and host in lowercase and without the port that
 *  the scheme already means. */
function normalized(url: string): string | null {
  try {
    return new URL(url.trim()).href;
  } catch {
    return null;
  }
}

/** The name of a plugin other than `except` that uses the address `url`. */
export function pluginUsing(url: string, plugins: readonly PluginView[], except: string): string | null {
  const wanted = normalized(url);
  if (wanted === null) return null;
  const uses = (plugin: PluginView): boolean =>
    plugin.id !== except && plugin.connectors.some((connector) => normalized(connector.url) === wanted);
  return plugins.find(uses)?.name ?? null;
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
