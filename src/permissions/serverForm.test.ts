import { describe, expect, it } from "vitest";
import type { ServerField } from "./serverQuestion";
import { buttonsField, firstDrafts, readForm, type Draft } from "./serverForm";

const plain = { name: "f", title: null, description: null, required: true };
type Text = ServerField & { input: "text" };
type Numeric = ServerField & { input: "number" };
type One = ServerField & { input: "one" };
type Many = ServerField & { input: "many" };
const text = (more: Partial<Text> = {}): Text => ({
  ...plain, input: "text", format: null, min: null, max: null, default: null, ...more,
});
const number = (more: Partial<Numeric> = {}): Numeric => ({
  ...plain, input: "number", integer: false, min: null, max: null, default: null, ...more,
});
const options = ["a", "b", "c"].map((value) => ({ value, label: value.toUpperCase() }));
const one = (more: Partial<One> = {}): One => ({ ...plain, input: "one", options, default: null, ...more });
const many = (more: Partial<Many> = {}): Many => ({
  ...plain, input: "many", options, min: null, max: null, default: [], ...more,
});

const read = (field: ServerField, draft: Draft) => readForm([field], { f: draft });
const value = (v: unknown) => ({ content: { f: v } });
const problem = (kind: string, limit?: number) => ({ problems: { f: limit === undefined ? { kind } : { kind, limit } } });

describe("serverForm", () => {
  it("starts with the server's defaults, without those a field cannot hold", () => {
    const first = (field: ServerField) => firstDrafts([field]).f;
    expect(first(text({ default: "hi" }))).toBe("hi");
    expect(first(text({ format: "date", default: "tomorrow" }))).toBe("");
    expect(first(number({ default: 2.5 }))).toBe("2.5");
    expect(first({ ...plain, input: "toggle", default: true })).toBe(true);
    expect(first(one({ default: "b" }))).toBe("b");
    expect(first(one({ default: "z" }))).toBe("");
    expect(first(many({ default: ["c", "z", "a"] }))).toEqual(["a", "c"]);
  });

  it("sends a moment back as the same one", () => {
    const field = text({ format: "date-time", default: "2027-01-31T09:30:00Z" });
    expect(readForm([field], firstDrafts([field]))).toEqual(value("2027-01-31T09:30:00.000Z"));
  });

  it("leaves out what is optional and empty, and asks for what is not", () => {
    for (const field of [text(), number(), one()]) {
      expect(read(field, "")).toEqual(problem("required"));
      expect(read({ ...field, required: false }, "")).toEqual({ content: {} });
    }
    expect(read(many({ required: false, min: 2 }), [])).toEqual({ content: {} });
    expect(read({ ...plain, input: "toggle", default: null }, false)).toEqual(value(false));
  });

  it("checks each kind of text and its length in characters", () => {
    expect(read(text({ min: 2, max: 2 }), "👍👍")).toEqual(value("👍👍"));
    expect(read(text({ min: 2 }), "a")).toEqual(problem("minLength", 2));
    expect(read(text({ max: 2 }), "abc")).toEqual(problem("maxLength", 2));
    expect(read(text({ format: "email" }), "ana")).toEqual(problem("email"));
    expect(read(text({ format: "email" }), "ana@example.com")).toEqual(value("ana@example.com"));
    expect(read(text({ format: "uri" }), "example")).toEqual(problem("uri"));
    expect(read(text({ format: "uri" }), "https://example.com")).toEqual(value("https://example.com"));
    expect(read(text({ format: "date" }), "2027-01-31")).toEqual(value("2027-01-31"));
  });

  it("checks numbers and lists against their limits", () => {
    expect(read(number(), "x")).toEqual(problem("number"));
    expect(read(number({ integer: true }), "1.5")).toEqual(problem("integer"));
    expect(read(number({ min: 1 }), "0")).toEqual(problem("min", 1));
    expect(read(number({ max: 5 }), "6")).toEqual(problem("max", 5));
    expect(read(number(), " 2.5 ")).toEqual(value(2.5));
    expect(read(many({ min: 2 }), ["a"])).toEqual(problem("minItems", 2));
    expect(read(many({ max: 1 }), ["a", "b"])).toEqual(problem("maxItems", 1));
    expect(read(many(), ["a", "b"])).toEqual(value(["a", "b"]));
  });

  it("offers buttons only for a single required list that is short", () => {
    expect(buttonsField([one()])?.name).toBe("f");
    expect(buttonsField([one({ required: false })])).toBeNull();
    expect(buttonsField([one(), text()])).toBeNull();
    expect(buttonsField([])).toBeNull();
    const long = Array.from({ length: 13 }, (_, n) => ({ value: `${n}`, label: `${n}` }));
    expect(buttonsField([one({ options: long })])).toBeNull();
  });
});
