// Defence in depth for what a notification may make the app do. The server
// validates CTAs and image URLs (design.md §8); the renderer still refuses
// anything that is not an in-app view, a page of the profile's web, or an
// https URL, and only ever shows images the core saved locally (through the asset protocol:
// the CSP allows no remote image).

import { convertFileSrc } from "@tauri-apps/api/core";
import type { NotifyCta, NotifyImage, NotifyProfile } from "./api";

/** The app views a route CTA can open in place. */
export type NotifyView = "chat" | "settings";

const APP_VIEWS: Record<string, NotifyView> = {
  "/chat": "chat",
  "/settings": "settings",
};

/** Where routes the app has no view for open: the profile's web. */
const WEB_ORIGIN: Record<NotifyProfile, string> = {
  nan: "https://nan.builders",
  helmcode: "https://cloud.helmcode.com",
};

export type CtaTarget = { kind: "view"; view: NotifyView } | { kind: "external"; url: string };

function hasControlOrSpace(s: string): boolean {
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c <= 0x20 || c === 0x7f) return true;
  }
  return false;
}

/** A plain https URL with no credentials, normalized; else null. */
function safeHttpsUrl(raw: string): string | null {
  if (hasControlOrSpace(raw) || raw.includes("\\")) return null;
  try {
    const u = new URL(raw);
    return u.protocol === "https:" && !u.username && !u.password ? u.href : null;
  } catch {
    return null;
  }
}

/**
 * What activating a CTA does, or null to drop it.
 * - route: an app view the desktop has (/chat, /settings) opens in
 *   place; any other in-site path opens on the profile's web in the system
 *   browser.
 * - url: an https URL without credentials opens in the system browser.
 */
export function resolveCta(profile: NotifyProfile, cta: NotifyCta): CtaTarget | null {
  if (cta.kind === "route") {
    const r = cta.route;
    // "/\t/evil" or "/\\evil" could turn protocol-relative: refuse.
    if (typeof r !== "string" || !r.startsWith("/") || r.startsWith("//") || r.includes("\\") || hasControlOrSpace(r)) {
      return null;
    }
    const view = APP_VIEWS[r];
    if (view) return { kind: "view", view };
    const origin = WEB_ORIGIN[profile];
    const url = safeHttpsUrl(`${origin}${r}`);
    return url && new URL(url).origin === origin ? { kind: "external", url } : null;
  }
  if (cta.kind === "url" && typeof cta.url === "string") {
    const url = safeHttpsUrl(cta.url);
    return url ? { kind: "external", url } : null;
  }
  return null;
}

/**
 * The asset URL of an image the core saved, or null. Only an absolute local
 * path is accepted: anything with a scheme (a remote URL the core should
 * have dropped, data:, javascript:...) never reaches an <img>. The file must
 * sit directly in the core's `images/notify` folder, with no `.`/`..`
 * segment, so no other app image (the asset scope is all of `images`) can
 * show here.
 */
export function imageSrc(image: NotifyImage | null): string | null {
  if (!image || typeof image.url !== "string") return null;
  const path = image.url;
  const posix = path.startsWith("/") && !path.startsWith("//");
  const windows = /^[A-Za-z]:\\/.test(path);
  if ((!posix && !windows) || path.includes("://") || hasControlOrSpace(path.replace(/ /g, "x"))) return null;
  const segments = path.split(windows ? /[\\/]/ : "/");
  if (segments.some((segment) => segment === "." || segment === "..")) return null;
  const [file, folder, parent] = segments.slice(-3).reverse();
  if (!file || folder !== "notify" || parent !== "images") return null;
  return convertFileSrc(path);
}
