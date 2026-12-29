import { describe, expect, it, vi } from "vitest";
import { en } from "../i18n/en";
import { es } from "../i18n/es";
import { CATALOG, catalogEntryFor, catalogForm, matches, notAdded } from "./catalog";
import { CATALOG_LOGOS } from "./catalogLogos";
import { connector } from "./testData";

describe("the connector catalog", () => {
  it("lists each service once, at an https address", () => {
    expect(CATALOG.length).toBeGreaterThan(0);
    expect(new Set(CATALOG.map((entry) => entry.key)).size).toBe(CATALOG.length);
    for (const entry of CATALOG) {
      expect(new URL(entry.url).protocol).toBe("https:");
      expect(catalogEntryFor(entry.url)).toBe(entry);
    }
  });

  it("requires an OAuth client for GitHub and registers automatically for Mailchimp", () => {
    expect(catalogEntryFor("https://api.githubcopilot.com/mcp/")).toMatchObject({
      key: "github",
      setup: "own_client",
    });
    expect(catalogEntryFor("https://mcp.mailchimp.com/mcp")).toMatchObject({
      key: "mailchimp",
      setup: "automatic",
    });
  });

  it("describes every entry in both languages", () => {
    for (const entry of CATALOG) {
      expect(en.connectors.catalog.about[entry.key].trim()).toBeTruthy();
      expect(es.connectors.catalog.about[entry.key].trim()).toBeTruthy();
    }
  });

  it("provides a logo for every service except those shown with initials", () => {
    const initials = CATALOG.filter((entry) => !CATALOG_LOGOS[entry.key]);
    expect(initials.map((entry) => entry.key).sort()).toEqual(["pipedrive"]);
    expect(CATALOG_LOGOS.posthog_eu).toBe(CATALOG_LOGOS.posthog);
    expect(CATALOG_LOGOS.intercom_eu).toBe(CATALOG_LOGOS.intercom);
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

it("prefills a public Google desktop ID only for bundled Google services", () => {
  vi.stubEnv("VITE_GOOGLE_DESKTOP_CLIENT_ID", "123-test.apps.googleusercontent.com");
  try {
    const gmail = CATALOG.find(entry => entry.key === "gmail")!;
    expect(catalogForm(gmail).oauthClientId).toBe("123-test.apps.googleusercontent.com");
    expect(catalogForm({ ...gmail, url: "https://example.org" }).oauthClientId).toBe("");
  } finally {
    vi.unstubAllEnvs();
  }
});
