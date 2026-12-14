// The brand logo of each catalog service, served as an image file. Logos come
// from Simple Icons (CC0) in the brand's color, and from Wikimedia Commons for
// Slack, Canva and vidIQ.

import atlassian from "./logos/atlassian.svg";
import calendar from "./logos/calendar.svg";
import canva from "./logos/canva.svg";
import docs from "./logos/docs.svg";
import drive from "./logos/drive.svg";
import elevenlabs from "./logos/elevenlabs.svg";
import gmail from "./logos/gmail.svg";
import hubspot from "./logos/hubspot.svg";
import linear from "./logos/linear.svg";
import notion from "./logos/notion.svg";
import sheets from "./logos/sheets.svg";
import slack from "./logos/slack.svg";
import supabase from "./logos/supabase.svg";
import vercel from "./logos/vercel.svg";
import vidiq from "./logos/vidiq.svg";
import type { CatalogKey } from "./catalog";

export const CATALOG_LOGOS: Record<CatalogKey, string> = {
  atlassian,
  calendar,
  canva,
  docs,
  drive,
  elevenlabs,
  gmail,
  hubspot,
  linear,
  notion,
  sheets,
  slack,
  supabase,
  vercel,
  vidiq,
};
