// Settings → Connectors: the shapes the core sends and receives
// (src-tauri/src/connectors) and the pure helpers the dialog and the cards
// use. Secrets only travel renderer → core inside a save request; the core
// never sends them back.

export type AuthKind = "automatic" | "bearer" | "headers" | "none";
export type Origin = "mine" | "shared" | "org";
export type FailReason = "unreachable" | "credentials_rejected" | "not_mcp" | "missing_credentials" | "other";

export type ConnectorStatus =
  | { state: "off" }
  /** On, in a project that is not in use. */
  | { state: "idle" }
  | { state: "connecting" }
  | { state: "connected" }
  | { state: "needs_authorization" }
  | { state: "error"; reason: FailReason };

export interface ToolView extends ToolInfo {
  enabled: boolean;
}

/** Advanced → OAuth of an automatic connector. Unset fields are left out. */
export interface OAuthView {
  client_id?: string;
  scopes?: string[];
  /** A client secret is saved (its value never leaves the core). */
  has_secret?: boolean;
}

export interface ConnectorView {
  id: string;
  name: string;
  url: string;
  origin: Origin;
  owner: boolean;
  auth: AuthKind;
  header_names: string[];
  oauth: OAuthView;
  enabled: boolean;
  status: ConnectorStatus;
  tools: ToolView[];
}

export interface Snapshot {
  connectors: ConnectorView[];
  enabled_tools: number;
  tool_warning_limit: number;
}

export interface ToolInfo {
  name: string;
  title: string | null;
  description: string | null;
}

export type TestResult =
  | { state: "connected"; tools: ToolInfo[] }
  | { state: "needs_authorization" }
  | { state: "failed"; reason: FailReason }
  | { state: "skipped" };

/** Field errors use `name`, `url`, `bearer`, `headers`,
 *  `headers.<i>.name`, `headers.<i>.value`, `oauth_client_id`,
 *  `oauth_client_secret` and `scopes`. */
export type InvalidCode =
  "required" | "too_long" | "taken" | "not_https" | "invalid" | "reserved" | "duplicate" | "personal_only";

export interface Invalid {
  field: string;
  code: InvalidCode;
}

export type SaveOutcome =
  | { result: "saved"; id: string; test: TestResult }
  | { result: "invalid"; errors: Invalid[] }
  | { result: "not_saved"; test: TestResult };

export interface HeaderInput {
  name: string;
  value: string | null;
}

/** The wire form of the dialog (`Draft` in validate.rs). A null secret
 *  on an existing connector keeps the stored one. */
export interface DraftWire {
  id: string | null;
  name: string;
  url: string;
  auth: AuthKind;
  bearer: string | null;
  headers: HeaderInput[];
  oauth_client_id: string | null;
  oauth_client_secret: string | null;
  /** Space-separated. */
  scopes: string | null;
}

export interface SaveRequest {
  draft: DraftWire;
  force: boolean;
}

export type Change =
  | { kind: "set_enabled"; id: string; enabled: boolean }
  | { kind: "set_tool"; id: string; tool: string; enabled: boolean }
  | { kind: "reconnect"; id: string }
  | { kind: "refresh_tools"; id: string }
  | { kind: "sign_out"; id: string }
  | { kind: "delete"; id: string };

/** How an authorization in the browser ended (`AuthorizeOutcome` in
 *  src-tauri/src/connectors/oauth/mod.rs). */
export type AuthorizeOutcome =
  | { result: "authorized" }
  | { result: "cancelled" }
  | { result: "timed_out" }
  | { result: "rejected" }
  | { result: "refused"; error: string }
  | { result: "no_registration" }
  | { result: "failed" }
  | { result: "limited"; retry_after_secs: number };

export const MAX_NAME_LEN = 50;
/** Longest OAuth client ID, client secret or scope list the core takes. */
export const MAX_OAUTH_LEN = 1024;

/** One header row as the dialog edits it. */
export interface HeaderRow {
  name: string;
  value: string;
}

/** The dialog's editable state. Secrets start blank, also when editing. */
export interface ConnectorForm {
  id: string | null;
  name: string;
  url: string;
  auth: AuthKind;
  bearer: string;
  headers: HeaderRow[];
  oauthClientId: string;
  oauthClientSecret: string;
  scopes: string;
  /** Only personal connectors take a client secret. */
  personal: boolean;
  /** A client secret is saved for `oauthClientId`. */
  clientSecretSaved: boolean;
}

export const EMPTY_FORM: ConnectorForm = {
  id: null,
  name: "",
  url: "",
  auth: "automatic",
  bearer: "",
  headers: [{ name: "", value: "" }],
  oauthClientId: "",
  oauthClientSecret: "",
  scopes: "",
  personal: true,
  clientSecretSaved: false,
};

/** The form to edit a stored connector: its settings, never its secrets. */
export function formFor(connector: ConnectorView): ConnectorForm {
  return {
    id: connector.id,
    name: connector.name,
    url: connector.url,
    auth: connector.auth,
    bearer: "",
    headers:
      connector.header_names.length > 0
        ? connector.header_names.map((name) => ({ name, value: "" }))
        : [{ name: "", value: "" }],
    oauthClientId: connector.oauth.client_id ?? "",
    oauthClientSecret: "",
    scopes: (connector.oauth.scopes ?? []).join(" "),
    personal: connector.origin === "mine",
    clientSecretSaved: connector.oauth.has_secret === true,
  };
}

function blankToNull(value: string): string | null {
  const trimmed = value.trim();
  return trimmed === "" ? null : trimmed;
}

/** The request body for a form. Only the chosen auth's secrets are sent. */
export function toDraft(form: ConnectorForm): DraftWire {
  const automatic = form.auth === "automatic";
  return {
    id: form.id,
    name: form.name.trim(),
    url: form.url.trim(),
    auth: form.auth,
    bearer: form.auth === "bearer" ? blankToNull(form.bearer) : null,
    headers:
      form.auth === "headers"
        ? form.headers
            .filter((row) => row.name.trim() !== "" || row.value.trim() !== "")
            .map((row) => ({
              name: row.name.trim(),
              value: blankToNull(row.value),
            }))
        : [],
    oauth_client_id: automatic ? blankToNull(form.oauthClientId) : null,
    oauth_client_secret: automatic && form.personal ? blankToNull(form.oauthClientSecret) : null,
    scopes: automatic ? blankToNull(form.scopes) : null,
  };
}

/** RFC 6749 scope tokens: printable ASCII except `"` and `\`. */
const SCOPE_TOKEN = /^[\x21\x23-\x5B\x5D-\x7E]+$/;

function checkOAuth(form: ConnectorForm, errors: Invalid[]): void {
  const clientId = form.oauthClientId.trim();
  if (/\s/.test(clientId)) errors.push({ field: "oauth_client_id", code: "invalid" });
  else if (clientId === "" && form.personal && form.oauthClientSecret.trim() !== "") {
    errors.push({ field: "oauth_client_id", code: "required" });
  }
  if (!form.scopes.split(/\s+/).every((scope) => scope === "" || SCOPE_TOKEN.test(scope))) {
    errors.push({ field: "scopes", code: "invalid" });
  }
}

function isLoopback(host: string): boolean {
  return host === "localhost" || host === "127.0.0.1";
}

/** Whether two URLs share scheme, host and port, as the core decides
 *  whether stored secrets may stay. Unparseable URLs never do. */
export function sameOrigin(a: string, b: string): boolean {
  try {
    return new URL(a.trim()).origin === new URL(b.trim()).origin;
  } catch {
    return false;
  }
}

/** The checks the dialog can make before asking the core (which repeats
 *  them all). `others` are the names of the other visible connectors. */
export function checkForm(form: ConnectorForm, others: readonly string[]): Invalid[] {
  const errors: Invalid[] = [];
  const name = form.name.trim();
  if (name === "") errors.push({ field: "name", code: "required" });
  else if ([...name].length > MAX_NAME_LEN) errors.push({ field: "name", code: "too_long" });
  else if (others.some((other) => other.toLowerCase() === name.toLowerCase())) {
    errors.push({ field: "name", code: "taken" });
  }
  const url = form.url.trim();
  if (url === "") {
    errors.push({ field: "url", code: "required" });
  } else {
    let parsed: URL | null = null;
    try {
      parsed = new URL(url);
    } catch {
      parsed = null;
    }
    if (!parsed || (parsed.protocol !== "https:" && parsed.protocol !== "http:")) {
      errors.push({ field: "url", code: "invalid" });
    } else if (parsed.protocol === "http:" && !isLoopback(parsed.hostname)) {
      errors.push({ field: "url", code: "not_https" });
    }
  }
  if (form.auth === "automatic") checkOAuth(form, errors);
  return errors;
}

/** The first error of a field, if any. */
export function errorFor(errors: readonly Invalid[], field: string): InvalidCode | null {
  return errors.find((error) => error.field === field)?.code ?? null;
}

/** Whether an approval action is a connector tool call
 *  (`connector_tool`, `connector_destructive`). */
export function isConnectorAction(action: string): boolean {
  return action.startsWith("connector_");
}

/** An automatic connector that cannot be used until it is authorized in the
 *  browser: its switch shows off, and turning it on starts the authorization. */
export function awaitsAuthorization(connector: ConnectorView): boolean {
  return connector.auth === "automatic" && connector.status.state === "needs_authorization";
}

/** Whether the total of enabled tools is past the point where the model
 *  starts picking worse. */
export function overToolLimit(snapshot: Snapshot): boolean {
  return snapshot.enabled_tools > snapshot.tool_warning_limit;
}
