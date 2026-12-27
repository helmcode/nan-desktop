// R20-D: the sandboxed preview of a website write_website built; R22: of
// ANY HTML file the user previews (an ephemeral "document" token the pane
// releases on close). The core decides a file qualifies and its class
// (src-tauri/src/site_preview.rs) and serves its bytes from its own scheme
// with a no-network CSP header; here the frame is sandboxed with scripts
// only. Not srcdoc: it would inherit the APP's CSP (inline scripts blocked
// in release, the app's network allowances instead of none). Never allow-same-origin: the site gets
// an opaque origin, so its scripts reach neither this app's DOM, nor its
// storage, nor its cookies, nor the Tauri bridge.
//
// jsdom has no real frames, origins or CSP, so the tests pin the sandbox
// attribute, the core's flag and the policy text. Release checklist (real
// app, every OS): build a site with write_website whose script tries
//   1. window.parent.document / window.top.__TAURI_INTERNALS__ (must throw
//      a SecurityError: opaque origin),
//   2. window.__TAURI_INTERNALS__.invoke("profiles_load") and
//      fetch("ipc://localhost/profiles_load") / fetch("http://ipc.localhost/profiles_load")
//      (no bridge in the frame; fetch blocked by connect-src 'none'),
//   3. localStorage / document.cookie (SecurityError),
//   4. fetch("https://example.com") and new Image().src = "https://example.com/x.png"
//      (CSP violations in the console, no request leaves the machine),
// and check its inline styles, data: images and scripts DO render and run.
// Also open nan-site://localhost/<token> as a top-level URL from devtools:
// the CSP header's sandbox directive keeps it an opaque origin there too.
// R22 (user HTML, real app, every OS): grant a folder and preview
//   5. a large styled report (~160 KB, e.g. deepinfer.html) - it renders
//      as a page (styles, tables), whole, scrolls to its last line;
//   6. a user .html running the probes 1-4 above - same results as a
//      tool website (the isolation does not depend on the marker);
//   7. a page with <a href="https://..."> and target=_blank links and
//      <form action>: clicking opens nothing (no popups, no forms, no top
//      navigation); external <img src="https://..."> and <link> CSS show
//      nothing and send no request;
//   8. close the pane, then load the old nan-site URL from devtools: 404
//      (the document token was released); a write_website site still
//      serves after a user document closes.

import { invoke } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef, useState } from "react";
import { useT } from "../i18n";

// Save requests must pass through the app and its native dialog.
export const SITE_SANDBOX = "allow-scripts";
const MAX_BYTES = 20 * 1024 * 1024;

type Offer = { name: string; bytesB64: string };
type Download = {
  offer?: Offer;
  saving?: boolean;
  error?: "siteInvalid" | "siteExists" | "siteFailed" | "siteBusy";
};

function readOffer(data: unknown): Download | null {
  if (!data || typeof data !== "object" || !("type" in data)) return null;
  if (data.type === "site-download-error") return { error: "siteInvalid" };
  if (data.type !== "site-download" || !("name" in data) || !("bytesB64" in data)) return null;
  const { name, bytesB64 } = data;
  if (typeof name !== "string" || name.length > 255 || typeof bytesB64 !== "string") return null;
  const clean = name.replace(/[\u0000-\u001f\u007f\u202a-\u202e\u2066-\u2069]/g, "").trim();
  if (!clean || !bytesB64 || bytesB64.length % 4) return null;
  const padding = bytesB64.endsWith("==") ? 2 : bytesB64.endsWith("=") ? 1 : 0;
  if (bytesB64.length / 4 * 3 - padding > MAX_BYTES) return { error: "siteInvalid" };
  if (/[^A-Za-z0-9+/]/.test(bytesB64.slice(0, bytesB64.length - padding))) return null;
  return { offer: { name: clean, bytesB64 } };
}

export function SitePreview({ url, name, onReady }: { url: string; name: string; onReady?: (ready: boolean) => void }) {
  useLayoutEffect(() => {
    onReady?.(true);
    return () => onReady?.(false);
  }, [onReady]);
  // A new document must not inherit a pending file or a previous frame's window.
  return <SiteFrame key={url} url={url} name={name} />;
}

function SiteFrame({ url, name }: { url: string; name: string }) {
  const t = useT();
  const frame = useRef<HTMLIFrameElement>(null);
  const [pending, setPending] = useState<Download | null>(null);

  useLayoutEffect(() => {
    if (pending) return;
    function receive(event: MessageEvent) {
      if (!event.source || event.source !== frame.current?.contentWindow || event.origin !== "null") return;
      const next = readOffer(event.data);
      if (next) setPending(current => current ?? next);
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [pending]);

  async function save() {
    if (!pending?.offer || pending.saving) return;
    const { offer } = pending;
    setPending({ offer, saving: true });
    try {
      // Both a successful save and cancelling the native dialog finish this request.
      await invoke<boolean>("site_download_save", { siteUrl: url, ...offer });
      setPending(null);
    } catch (error) {
      if (error === "invalid") setPending({ error: "siteInvalid" });
      else setPending({ offer, error: error === "exists" ? "siteExists" : error === "busy" ? "siteBusy" : "siteFailed" });
    }
  }

  return (
    <figure className="preview-site">
      <figcaption className="visually-hidden">{t.preview.siteCaption}</figcaption>
      {pending && (
        <div className="preview-download" aria-live="polite">
          {pending.error && <span role="alert">{t.preview[pending.error]}</span>}
          {pending.offer && (
            <button type="button" className="btn btn-sm btn-secondary" disabled={pending.saving} onClick={save}>
              <bdi>{t.preview.siteSave(pending.offer.name)}</bdi>
            </button>
          )}
          <button type="button" className="btn btn-sm btn-ghost" disabled={pending.saving} onClick={() => setPending(null)}>
            {t.app.cancel}
          </button>
        </div>
      )}
      <iframe
        ref={frame}
        className="preview-site-frame"
        src={url}
        sandbox={SITE_SANDBOX}
        referrerPolicy="no-referrer"
        title={t.preview.siteFrame(name)}
      />
    </figure>
  );
}
