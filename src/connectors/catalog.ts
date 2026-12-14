// Known services that publish a remote MCP server, with its address ready.
// `setup` says whether the server registers the app by itself ("automatic")
// or needs an OAuth client ID that the user creates with the service.

import { EMPTY_FORM, type ConnectorForm, type ConnectorView } from "./types";

export type CatalogKey =
  | "gmail"
  | "drive"
  | "calendar"
  | "sheets"
  | "docs"
  | "slack"
  | "zoom"
  | "canva"
  | "notion"
  | "atlassian"
  | "supabase"
  | "elevenlabs"
  | "hubspot"
  | "vidiq"
  | "linear"
  | "vercel"
  | "github"
  | "figma"
  | "sentry"
  | "posthog"
  | "posthog_eu"
  | "stripe"
  | "asana"
  | "monday"
  | "airtable"
  | "factorial"
  | "pipedrive"
  | "intercom"
  | "intercom_eu"
  | "google_analytics"
  | "meta_ads"
  | "brevo"
  | "mailchimp";

export interface CatalogEntry {
  key: CatalogKey;
  name: string;
  publisher: string;
  url: string;
  setup: "automatic" | "own_client";
}

export const CATALOG: readonly CatalogEntry[] = [
  { key: "notion", name: "Notion", publisher: "Notion", url: "https://mcp.notion.com/mcp", setup: "automatic" },
  { key: "linear", name: "Linear", publisher: "Linear", url: "https://mcp.linear.app/mcp", setup: "automatic" },
  {
    key: "atlassian",
    name: "Atlassian",
    publisher: "Atlassian",
    url: "https://mcp.atlassian.com/v2/mcp",
    setup: "automatic",
  },
  { key: "monday", name: "monday.com", publisher: "monday.com", url: "https://mcp.monday.com/mcp", setup: "automatic" },
  { key: "airtable", name: "Airtable", publisher: "Airtable", url: "https://mcp.airtable.com/mcp", setup: "automatic" },
  { key: "figma", name: "Figma", publisher: "Figma", url: "https://mcp.figma.com/mcp", setup: "automatic" },
  { key: "supabase", name: "Supabase", publisher: "Supabase", url: "https://mcp.supabase.com/mcp", setup: "automatic" },
  { key: "sentry", name: "Sentry", publisher: "Sentry", url: "https://mcp.sentry.dev/mcp", setup: "automatic" },
  { key: "posthog", name: "PostHog", publisher: "PostHog", url: "https://mcp.posthog.com/mcp", setup: "automatic" },
  {
    key: "posthog_eu",
    name: "PostHog (EU)",
    publisher: "PostHog",
    url: "https://mcp-eu.posthog.com/mcp",
    setup: "automatic",
  },
  { key: "stripe", name: "Stripe", publisher: "Stripe", url: "https://mcp.stripe.com", setup: "automatic" },
  {
    key: "factorial",
    name: "Factorial",
    publisher: "Factorial",
    url: "https://mcp.factorialhr.com",
    setup: "automatic",
  },
  {
    key: "pipedrive",
    name: "Pipedrive",
    publisher: "Pipedrive",
    url: "https://mcp.pipedrive.ai/mcp",
    setup: "automatic",
  },
  { key: "intercom", name: "Intercom", publisher: "Intercom", url: "https://mcp.intercom.com/mcp", setup: "automatic" },
  {
    key: "intercom_eu",
    name: "Intercom (EU)",
    publisher: "Intercom",
    url: "https://mcp.eu.intercom.com/mcp",
    setup: "automatic",
  },
  { key: "brevo", name: "Brevo", publisher: "Brevo", url: "https://mcp.brevo.com/v1/brevo/mcp", setup: "automatic" },
  {
    key: "mailchimp",
    name: "Mailchimp",
    publisher: "Mailchimp",
    url: "https://mcp.mailchimp.com/mcp",
    setup: "automatic",
  },
  { key: "meta_ads", name: "Meta Ads", publisher: "Meta", url: "https://mcp.facebook.com/ads", setup: "automatic" },
  { key: "vidiq", name: "vidIQ", publisher: "vidIQ", url: "https://mcp.vidiq.com/mcp", setup: "automatic" },
  { key: "github", name: "GitHub", publisher: "GitHub", url: "https://api.githubcopilot.com/mcp/", setup: "own_client" },
  { key: "vercel", name: "Vercel", publisher: "Vercel", url: "https://mcp.vercel.com", setup: "own_client" },
  {
    key: "elevenlabs",
    name: "ElevenLabs",
    publisher: "ElevenLabs",
    url: "https://api.elevenlabs.io/v1/mcp",
    setup: "own_client",
  },
  { key: "gmail", name: "Gmail", publisher: "Google", url: "https://gmailmcp.googleapis.com/mcp/v1", setup: "own_client" },
  {
    key: "drive",
    name: "Google Drive",
    publisher: "Google",
    url: "https://drivemcp.googleapis.com/mcp/v1",
    setup: "own_client",
  },
  {
    key: "calendar",
    name: "Google Calendar",
    publisher: "Google",
    url: "https://calendarmcp.googleapis.com/mcp/v1",
    setup: "own_client",
  },
  {
    key: "sheets",
    name: "Google Sheets",
    publisher: "Google",
    url: "https://sheetsmcp.googleapis.com/mcp/v1",
    setup: "own_client",
  },
  {
    key: "docs",
    name: "Google Docs",
    publisher: "Google",
    url: "https://docsmcp.googleapis.com/mcp/v1",
    setup: "own_client",
  },
  {
    key: "google_analytics",
    name: "Google Analytics",
    publisher: "Google",
    url: "https://analyticsdata.googleapis.com/mcp/v1",
    setup: "own_client",
  },
  { key: "slack", name: "Slack", publisher: "Slack", url: "https://mcp.slack.com/mcp", setup: "own_client" },
  {
    key: "zoom",
    name: "Zoom",
    publisher: "Zoom",
    url: "https://mcp.zoom.us/mcp/zoom/streamable",
    setup: "own_client",
  },
  { key: "asana", name: "Asana", publisher: "Asana", url: "https://mcp.asana.com/v2/mcp", setup: "own_client" },
  { key: "hubspot", name: "HubSpot", publisher: "HubSpot", url: "https://mcp.hubspot.com", setup: "own_client" },
  { key: "canva", name: "Canva", publisher: "Canva", url: "https://api.canva.com/connect/v1/mcp", setup: "own_client" },
];

/** The add form for a catalog entry: its name and address, authorized automatically. */
export function catalogForm(entry: CatalogEntry): ConnectorForm {
  return { ...EMPTY_FORM, name: entry.name, url: entry.url };
}

function sameAddress(a: string, b: string): boolean {
  return a.trim().replace(/\/+$/, "").toLowerCase() === b.trim().replace(/\/+$/, "").toLowerCase();
}

/** The catalog entry whose address is `url`, if any. */
export function catalogEntryFor(url: string): CatalogEntry | undefined {
  return CATALOG.find((entry) => sameAddress(url, entry.url));
}

/** The catalog entries whose address none of `connectors` uses. */
export function notAdded(connectors: readonly ConnectorView[]): CatalogEntry[] {
  return CATALOG.filter((entry) => !connectors.some((connector) => sameAddress(connector.url, entry.url)));
}

function fold(text: string): string {
  return text
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase();
}

/** Whether `query` appears in the entry's name, company or description `about`; a blank query matches all. */
export function matches(entry: CatalogEntry, query: string, about: string): boolean {
  const wanted = fold(query.trim());
  if (wanted === "") return true;
  return [entry.name, entry.publisher, about].some((text) => fold(text).includes(wanted));
}
