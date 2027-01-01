// The form an MCP server asks the user to fill in: what each field starts
// with, and the answer its values make. The core checks the answer again.

import type { ServerField, ServerValue } from "./serverQuestion";

/// What a control holds: text for texts, numbers and lists of one.
export type Draft = string | boolean | string[];
export type Drafts = Record<string, Draft>;

/// Why a field cannot be sent.
export type FieldProblem =
  | { kind: "required" | "email" | "uri" | "date" | "number" | "integer" }
  | { kind: "min" | "max" | "minLength" | "maxLength" | "minItems" | "maxItems"; limit: number };

/// Longest text the core takes, in characters.
const MAX_TEXT = 10_000;
/// The most options shown as buttons or as a list without a dropdown.
const MAX_BUTTONS = 12;

const DATE = /^\d{4}-\d{2}-\d{2}$/;

/// A moment as a date and time control writes it: local, without offset.
function localMoment(text: string): string {
  const moment = new Date(text);
  if (Number.isNaN(moment.getTime())) return "";
  const pad = (n: number): string => String(n).padStart(2, "0");
  const day = [String(moment.getFullYear()).padStart(4, "0"), pad(moment.getMonth() + 1), pad(moment.getDate())];
  return `${day.join("-")}T${pad(moment.getHours())}:${pad(moment.getMinutes())}`;
}

function firstDraft(field: ServerField): Draft {
  switch (field.input) {
    case "toggle":
      return field.default === true;
    case "many":
      return field.options.map((option) => option.value).filter((value) => field.default.includes(value));
    case "one":
      return field.options.some((option) => option.value === field.default) ? (field.default ?? "") : "";
    case "number":
      return field.default === null ? "" : String(field.default);
    case "text":
      if (field.default === null) return "";
      if (field.format === "date-time") return localMoment(field.default);
      if (field.format === "date") return DATE.test(field.default) ? field.default : "";
      return field.default;
  }
}

/// The server's defaults; one a field cannot hold is left out.
export function firstDrafts(fields: ServerField[]): Drafts {
  return Object.fromEntries(fields.map((field) => [field.name, firstDraft(field)]));
}

type Read = { value?: ServerValue } | { problem: FieldProblem };

function readText(field: ServerField & { input: "text" }, text: string): Read {
  const length = [...text].length;
  const max = Math.min(field.max ?? MAX_TEXT, MAX_TEXT);
  if (length > max && field.format !== "date-time") return { problem: { kind: "maxLength", limit: max } };
  if (field.min !== null && length < field.min && field.format !== "date-time") {
    return { problem: { kind: "minLength", limit: field.min } };
  }
  switch (field.format) {
    case "email":
      return /^[^\s@]+@[^\s@]+$/.test(text) ? { value: text } : { problem: { kind: "email" } };
    case "uri":
      return URL.canParse(text) ? { value: text } : { problem: { kind: "uri" } };
    case "date":
      return DATE.test(text) ? { value: text } : { problem: { kind: "date" } };
    case "date-time": {
      const moment = new Date(text);
      return Number.isNaN(moment.getTime()) ? { problem: { kind: "date" } } : { value: moment.toISOString() };
    }
    default:
      return { value: text };
  }
}

function readNumber(field: ServerField & { input: "number" }, text: string): Read {
  const number = Number(text);
  if (!Number.isFinite(number)) return { problem: { kind: "number" } };
  if (field.integer && !Number.isSafeInteger(number)) return { problem: { kind: "integer" } };
  if (field.min !== null && number < field.min) return { problem: { kind: "min", limit: field.min } };
  if (field.max !== null && number > field.max) return { problem: { kind: "max", limit: field.max } };
  return { value: number };
}

function read(field: ServerField, draft: Draft | undefined): Read {
  if (field.input === "toggle") return { value: draft === true };
  if (field.input === "many") {
    const picked = Array.isArray(draft) ? draft : [];
    if (picked.length === 0 && !field.required) return {};
    if (field.min !== null && picked.length < field.min) return { problem: { kind: "minItems", limit: field.min } };
    if (field.max !== null && picked.length > field.max) return { problem: { kind: "maxItems", limit: field.max } };
    return { value: picked };
  }
  const text = typeof draft === "string" ? draft : "";
  const blank = field.input === "text" && !field.format ? text === "" : text.trim() === "";
  if (blank) return field.required ? { problem: { kind: "required" } } : {};
  if (field.input === "one") return { value: text };
  return field.input === "number" ? readNumber(field, text.trim()) : readText(field, text);
}

/// The values to send, or what is wrong by field name. An optional field
/// left empty is not sent.
export function readForm(
  fields: ServerField[],
  drafts: Drafts,
): { content: Record<string, ServerValue> } | { problems: Record<string, FieldProblem> } {
  const content: [string, ServerValue][] = [];
  const problems: [string, FieldProblem][] = [];
  for (const field of fields) {
    const result = read(field, drafts[field.name]);
    if ("problem" in result) problems.push([field.name, result.problem]);
    else if (result.value !== undefined) content.push([field.name, result.value]);
  }
  if (problems.length > 0) return { problems: Object.fromEntries(problems) };
  return { content: Object.fromEntries(content) };
}

/// The only field of a form that one click answers: a required list of one
/// short enough to show as buttons.
export function buttonsField(fields: ServerField[]): (ServerField & { input: "one" }) | null {
  const [field] = fields;
  if (fields.length !== 1 || !field || field.input !== "one" || !field.required) return null;
  return field.options.length <= MAX_BUTTONS ? field : null;
}
