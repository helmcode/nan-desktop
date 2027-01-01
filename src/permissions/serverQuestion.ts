// What an MCP server asks the user during a call, as the core sends it, and
// the answer that goes back.

/// A question from an MCP server (`Question` in the core). The texts and the
/// options are the server's, never the app's.
export type ServerQuestion =
  /// Fields to fill in; without any, the user only accepts or declines.
  /// `message` is Markdown.
  | { kind: "form"; message: string; fields: ServerField[] }
  /// A page to open. `encoded_host`: an internationalized name, which can
  /// imitate another one.
  | { kind: "link"; message: string; url: string; host: string; encoded_host: boolean }
  /// The page is open and the call waits for the user to finish there.
  | { kind: "opened"; url: string; host: string };

export interface ServerChoice {
  value: string;
  label: string;
}

/// One field of a form. Limits are inclusive.
export type ServerField = {
  name: string;
  title: string | null;
  description: string | null;
  required: boolean;
} & (
  | {
      input: "text";
      format: "email" | "uri" | "date" | "date-time" | null;
      min: number | null;
      max: number | null;
      default: string | null;
    }
  | { input: "number"; integer: boolean; min: number | null; max: number | null; default: number | null }
  | { input: "toggle"; default: boolean | null }
  | { input: "one"; options: ServerChoice[]; default: string | null }
  | { input: "many"; options: ServerChoice[]; min: number | null; max: number | null; default: string[] }
);

export type ServerValue = string | number | boolean | string[];

/// The user's answer: the form's values by field name (none for a page), or
/// a no the server is told about.
export type ServerAnswer = { action: "accept"; content: Record<string, ServerValue> } | { action: "decline" };
