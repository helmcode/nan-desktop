import { describe, expect, it } from "vitest";
import {
  checkForm,
  EMPTY_FORM,
  formFor,
  overToolLimit,
  sameOrigin,
  toDraft,
  type ConnectorView,
  type Snapshot,
} from "./types";

const view: ConnectorView = {
  id: "c1",
  name: "Docs",
  url: "https://docs.example/mcp",
  origin: "mine",
  owner: true,
  auth: "headers",
  header_names: ["X-Api-Key"],
  oauth: {},
  enabled: true,
  permission_mode: "ask",
  status: { state: "connected" },
  tools: [],
};

describe("checkForm", () => {
  it("requires a name and a URL", () => {
    expect(checkForm(EMPTY_FORM, [])).toEqual([
      { field: "name", code: "required" },
      { field: "url", code: "required" },
    ]);
  });

  it("limits the name to 50 characters and keeps it unique ignoring case", () => {
    const url = "https://x.example/mcp";
    expect(checkForm({ ...EMPTY_FORM, name: "a".repeat(50), url }, [])).toEqual([]);
    expect(checkForm({ ...EMPTY_FORM, name: "a".repeat(51), url }, [])).toEqual([{ field: "name", code: "too_long" }]);
    expect(checkForm({ ...EMPTY_FORM, name: " docs ", url }, ["Docs"])).toEqual([{ field: "name", code: "taken" }]);
  });

  it("takes https anywhere and http only on localhost", () => {
    const named = { ...EMPTY_FORM, name: "Local" };
    expect(checkForm({ ...named, url: "http://localhost:3000/mcp" }, [])).toEqual([]);
    expect(checkForm({ ...named, url: "http://127.0.0.1/mcp" }, [])).toEqual([]);
    expect(checkForm({ ...named, url: "http://example.com/mcp" }, [])).toEqual([{ field: "url", code: "not_https" }]);
    expect(checkForm({ ...named, url: "ftp://example.com" }, [])).toEqual([{ field: "url", code: "invalid" }]);
    expect(checkForm({ ...named, url: "not a url" }, [])).toEqual([{ field: "url", code: "invalid" }]);
  });

  it("checks the OAuth client ID and scopes of automatic authentication", () => {
    const named = { ...EMPTY_FORM, name: "Docs", url: "https://docs.example/mcp" };
    expect(
      checkForm({ ...named, oauthClientId: "app", oauthClientSecret: "s", scopes: " read  write:all " }, []),
    ).toEqual([]);
    expect(checkForm({ ...named, oauthClientSecret: "s" }, [])).toEqual([
      { field: "oauth_client_id", code: "required" },
    ]);
    expect(checkForm({ ...named, oauthClientId: "my app" }, [])).toEqual([
      { field: "oauth_client_id", code: "invalid" },
    ]);
    expect(checkForm({ ...named, scopes: 'read "bad"' }, [])).toEqual([{ field: "scopes", code: "invalid" }]);
    expect(checkForm({ ...named, auth: "bearer", scopes: 'read "bad"' }, [])).toEqual([]);
  });
});

describe("toDraft", () => {
  it("sends only the chosen auth's secrets, trimmed, blanks as null", () => {
    const form = {
      ...EMPTY_FORM,
      name: " Docs ",
      url: " https://docs.example/mcp ",
      auth: "bearer" as const,
      bearer: " tok ",
      headers: [{ name: "X-Key", value: "secret" }],
    };
    expect(toDraft(form)).toMatchObject({
      id: null,
      name: "Docs",
      url: "https://docs.example/mcp",
      auth: "bearer",
      bearer: "tok",
      headers: [],
    });
    expect(toDraft({ ...form, auth: "headers" })).toMatchObject({
      bearer: null,
      headers: [{ name: "X-Key", value: "secret" }],
    });
  });

  it("drops empty header rows and keeps a named row with a blank value", () => {
    const form = {
      ...EMPTY_FORM,
      auth: "headers" as const,
      headers: [
        { name: "", value: "" },
        { name: "X-Key", value: "" },
      ],
    };
    expect(toDraft(form).headers).toEqual([{ name: "X-Key", value: null }]);
  });

  it("sends the OAuth settings only for automatic authentication, the secret only when personal", () => {
    const form = {
      ...EMPTY_FORM,
      oauthClientId: " app ",
      oauthClientSecret: " s3cret ",
      scopes: " read write ",
    };
    expect(toDraft(form)).toMatchObject({
      oauth_client_id: "app",
      oauth_client_secret: "s3cret",
      scopes: "read write",
    });
    expect(toDraft({ ...form, personal: false }).oauth_client_secret).toBeNull();
    expect(toDraft({ ...form, auth: "bearer" })).toMatchObject({
      oauth_client_id: null,
      oauth_client_secret: null,
      scopes: null,
    });
    expect(toDraft(EMPTY_FORM)).toMatchObject({ oauth_client_id: null, oauth_client_secret: null, scopes: null });
  });
});

describe("formFor", () => {
  it("fills the settings of a stored connector and never a secret", () => {
    expect(formFor(view)).toEqual({
      id: "c1",
      name: "Docs",
      url: "https://docs.example/mcp",
      auth: "headers",
      bearer: "",
      headers: [{ name: "X-Api-Key", value: "" }],
      oauthClientId: "",
      oauthClientSecret: "",
      scopes: "",
      personal: true,
      clientSecretSaved: false,
    });
  });

  it("fills the OAuth settings and says whether a client secret is saved", () => {
    const automatic: ConnectorView = {
      ...view,
      auth: "automatic",
      origin: "shared",
      oauth: { client_id: "app", scopes: ["read", "write"], has_secret: true },
    };
    expect(formFor(automatic)).toMatchObject({
      oauthClientId: "app",
      oauthClientSecret: "",
      scopes: "read write",
      personal: false,
      clientSecretSaved: true,
    });
  });
});

describe("sameOrigin", () => {
  it("compares scheme, host and port", () => {
    expect(sameOrigin("https://a.example/mcp", "https://a.example:443/other")).toBe(true);
    expect(sameOrigin("https://a.example", "http://a.example")).toBe(false);
    expect(sameOrigin("https://a.example", "https://a.example:8443")).toBe(false);
    expect(sameOrigin("https://a.example", "https://b.example")).toBe(false);
    expect(sameOrigin("https://a.example", "not a url")).toBe(false);
  });
});

describe("overToolLimit", () => {
  it("warns only above the limit", () => {
    const snapshot: Snapshot = {
      connectors: [],
      default_mode: "ask",
      enabled_tools: 40,
      tool_warning_limit: 40,
    };
    expect(overToolLimit(snapshot)).toBe(false);
    expect(overToolLimit({ ...snapshot, enabled_tools: 41 })).toBe(true);
  });
});
