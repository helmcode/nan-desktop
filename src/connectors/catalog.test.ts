import { describe, expect, it } from "vitest";
import { en } from "../i18n/en";
import { es } from "../i18n/es";
import { CATALOG, catalogForm, matches, notAdded } from "./catalog";
import { connector } from "./testData";

describe("the connector catalog", () => {
  it("lists each service once, at an https address", () => {
    expect(CATALOG.length).toBeGreaterThan(0);
    expect(new Set(CATALOG.map((entry) => entry.key)).size).toBe(CATALOG.length);
    expect(new Set(CATALOG.map((entry) => entry.url)).size).toBe(CATALOG.length);
    for (const entry of CATALOG) expect(new URL(entry.url).protocol).toBe("https:");
  });

  it("describes every entry in both languages", () => {
    for (const entry of CATALOG) {
      expect(en.connectors.catalog.about[entry.key]).toBeTruthy();
      expect(es.connectors.catalog.about[entry.key]).toBeTruthy();
    }
  });

  it("fills the add form with the entry's name and address", () => {
    const entry = CATALOG[0];
    const form = catalogForm(entry);
    expect(form).toMatchObject({ id: null, name: entry.name, url: entry.url, auth: "automatic", personal: true });
  });

  it("leaves out the entries already added, by address", () => {
    const [first, ...rest] = CATALOG;
    const added = [connector({ url: `${first.url}/` })];
    expect(notAdded(added).map((entry) => entry.key)).toEqual(rest.map((entry) => entry.key));
  });

  it("matches a query against name, company and description, ignoring case and accents", () => {
    const notion = CATALOG.find((entry) => entry.key === "notion");
    if (!notion) throw new Error("Notion is in the catalog");
    expect(matches(notion, "NOT", "")).toBe(true);
    expect(matches(notion, "  ", "")).toBe(true);
    expect(matches(notion, "espacio", "Busca y actualiza tu espacio de trabajo")).toBe(true);
    expect(matches(notion, "trabajó", "trabajo")).toBe(true);
    expect(matches(notion, "slack", "workspace")).toBe(false);
  });
});
