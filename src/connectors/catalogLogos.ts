// Catalog logos come from Simple Icons (CC0), except Slack, Canva and vidIQ
// from Wikimedia Commons. Simple Icons use brand colors except for Mailchimp,
// which uses black for contrast on white. Regional entries share a logo.
// Services without a logo display their initial.

import airtable from "./logos/airtable.svg";
import asana from "./logos/asana.svg";
import atlassian from "./logos/atlassian.svg";
import brevo from "./logos/brevo.svg";
import calendar from "./logos/calendar.svg";
import canva from "./logos/canva.svg";
import docs from "./logos/docs.svg";
import drive from "./logos/drive.svg";
import elevenlabs from "./logos/elevenlabs.svg";
import figma from "./logos/figma.svg";
import github from "./logos/github.svg";
import gmail from "./logos/gmail.svg";
import googleAnalytics from "./logos/googleanalytics.svg";
import hubspot from "./logos/hubspot.svg";
import intercom from "./logos/intercom.svg";
import linear from "./logos/linear.svg";
import mailchimp from "./logos/mailchimp.svg";
import metaAds from "./logos/metaads.svg";
import notion from "./logos/notion.svg";
import posthog from "./logos/posthog.svg";
import sentry from "./logos/sentry.svg";
import sheets from "./logos/sheets.svg";
import slack from "./logos/slack.svg";
import stripe from "./logos/stripe.svg";
import supabase from "./logos/supabase.svg";
import vercel from "./logos/vercel.svg";
import vidiq from "./logos/vidiq.svg";
import zoom from "./logos/zoom.svg";
import type { CatalogKey } from "./catalog";

export const CATALOG_LOGOS: Partial<Record<CatalogKey, string>> = {
  airtable,
  asana,
  atlassian,
  brevo,
  calendar,
  canva,
  docs,
  drive,
  elevenlabs,
  figma,
  github,
  gmail,
  google_analytics: googleAnalytics,
  hubspot,
  intercom,
  intercom_eu: intercom,
  linear,
  mailchimp,
  meta_ads: metaAds,
  notion,
  posthog,
  posthog_eu: posthog,
  sentry,
  sheets,
  slack,
  stripe,
  supabase,
  vercel,
  vidiq,
  zoom,
};
