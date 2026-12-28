// What the core found in a folder or a zip picked to import
// (src-tauri/src/plugins/import.rs), and the text of what is not added.

import type { Strings } from "../i18n";
import { folderErrorText } from "../skills/skills";
import type { ConnectorSpec, ReviewedFile, ReviewedSkill } from "./review";
import type { PluginStrings } from "./strings";

export type Part =
  | "commands"
  | "agents"
  | "hooks"
  | "lsp"
  | "output_styles"
  | "workflows"
  | "bin"
  | "themes"
  | "monitors"
  | "channels";

export type ServerReason =
  | "local"
  | "transport"
  | "command"
  | "setting"
  | "bundle"
  | "invalid"
  | "secret"
  | "too_many";

export type LeftOut =
  | { kind: "part"; part: Part; count: number }
  | { kind: "server"; name: string; reason: ServerReason }
  | { kind: "skill"; name: string; error: unknown }
  | { kind: "too_many_skills"; names: string[] }
  | { kind: "files"; skill: string; paths: string[] }
  | { kind: "settings"; names: string[] }
  | { kind: "dependencies"; names: string[] }
  | { kind: "path"; path: string; reason: "outside" | "missing" | "unreadable" };

/** Something to know about a piece that is added. */
export type Notice = { kind: "skill_needs_more"; skill: string } | { kind: "sign_in"; connector: string };

export interface Preview {
  /** To send back to install it. Null if nothing in it can be used. */
  id: string | null;
  source: "plugin" | "claude" | "skill";
  name: string;
  description: string | null;
  connectors: Record<string, ConnectorSpec>;
  skills: ReviewedSkill[];
  files: ReviewedFile[];
  /** The skills, by name, that do not say when to use them. */
  undescribed: string[];
  left_out: LeftOut[];
  notices: Notice[];
}

/** A reviewed plugin to install. */
export interface Import {
  id: string;
  name: string;
  description: string;
  /** When to use each skill that does not say, by name. */
  when: Record<string, string>;
  /** Null for the whole app. */
  project: string | null;
}

export interface NotAdded {
  what: string;
  why: string;
}

/** One line for each thing that is not added. The parts that this app has
 *  not go together in the first one. */
export function notAdded(t: Strings, p: PluginStrings, leftOut: readonly LeftOut[]): NotAdded[] {
  const s = p.import;
  const parts: string[] = [];
  const lines: NotAdded[] = [];
  for (const one of leftOut) {
    switch (one.kind) {
      case "part":
        parts.push(s.part[one.part](one.count));
        break;
      case "server":
        lines.push({ what: s.server(one.name), why: one.reason === "too_many" ? p.errors.tooManyConnectors : s.reason[one.reason] });
        break;
      case "skill":
        lines.push({ what: s.skill(one.name), why: folderErrorText(t, one.error) });
        break;
      case "too_many_skills":
        lines.push(...one.names.map((name) => ({ what: s.skill(name), why: p.errors.tooManySkills })));
        break;
      case "files":
        lines.push({ what: s.files(one.skill, one.paths), why: s.filesWhy });
        break;
      case "settings":
        lines.push({ what: s.settings(one.names), why: s.mayNeed });
        break;
      case "dependencies":
        lines.push({ what: s.dependencies(one.names), why: s.mayNeed });
        break;
      case "path":
        lines.push({ what: one.path, why: s.path[one.reason] });
        break;
    }
  }
  return parts.length === 0 ? lines : [{ what: s.parts(parts), why: s.unsupported }, ...lines];
}
