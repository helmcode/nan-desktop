// The text for a refusal of the plugin commands.

import type { TestResult } from "../connectors/types";
import type { Strings } from "../i18n";
import { folderErrorText } from "../skills/skills";
import { visible } from "./review";
import type { PluginStrings } from "./strings";
import type { Approval, Owner, PluginError } from "./types";

function asPluginError(err: unknown): PluginError | null {
  if (typeof err !== "object" || err === null || !("code" in err)) return null;
  return typeof err.code === "string" ? { ...err, code: err.code } : null;
}

function invalidText(p: PluginStrings, err: PluginError): string {
  const e = p.errors;
  const tooLong = err.reason === "too_long";
  switch (err.field) {
    case "name":
      return tooLong ? e.nameLong : e.nameRequired;
    case "description":
      return tooLong ? e.descriptionLong : e.generic;
    case "pieces":
      return e.piecesRequired;
    case "connectors":
      return err.reason === "too_many" ? e.tooManyConnectors : e.generic;
    case "skills":
      return err.reason === "too_many" ? e.tooManySkills : e.generic;
    case "destination":
      return e.destination;
    case "source":
      return p.import.source[err.reason === "catalog" || err.reason === "archive" || err.reason === "manifest" ? err.reason : "nothing"];
    default:
      return e.generic;
  }
}

/** Why a plugin of a project has to be reviewed. */
export function reviewReason(p: PluginStrings, approval: Approval): string {
  return approval === "changed" ? p.review.changed : p.review.firstTime;
}

/** The code of a refusal of the core. */
export function errorCode(err: unknown): string | null {
  return asPluginError(err)?.code ?? null;
}

/** Whether the plugin is no longer the one that was on screen. */
export function isStale(err: unknown): boolean {
  return errorCode(err) === "stale";
}

/** `scope` is that of the plugin, once it is known. */
export function pluginErrorText(t: Strings, p: PluginStrings, err: unknown, scope?: Owner["scope"]): string {
  const e = p.errors;
  const core = asPluginError(err);
  switch (core?.code) {
    case "invalid":
      return invalidText(p, core);
    case "path_invalid":
      if (core.path === "plugin.json") return e.wholePlugin;
      return core.path ? e.path(visible(core.path)) : e.generic;
    case "newer_format":
      return e.newer;
    case "skill":
      return visible(folderErrorText(t, core.error));
    case "too_large":
      return e.tooLarge;
    case "secret_detected":
      return e.secret(visible(core.path ?? ""));
    case "stale":
      return e.stale;
    case "vault":
      return e.vault;
    case "not_found":
      return e.notFound;
    case "read_only":
      return scope === "project" ? e.projectReadOnly : e.readOnly;
    case "no_folder":
      return e.noFolder;
    default:
      return e.generic;
  }
}

/** Why a plugin of the list can't be read. */
export function unreadableText(p: PluginStrings, reason: PluginError): string {
  const e = p.errors;
  const cause = reason.code === "unreadable" ? asPluginError(reason.reason) : reason;
  if (cause?.code === "newer_format") return e.newer;
  return cause?.code === "missing_folder" ? e.missing : e.damaged;
}

/** Why the core could not connect to a service, or `null` if it could. */
export function testFailureText(t: Strings, test: TestResult): string | null {
  const c = t.connectors;
  if (test.state === "needs_authorization") return c.dialog.needsAuthorization;
  return test.state === "failed" ? c.dialog.failed(c.reason[test.reason]) : null;
}
