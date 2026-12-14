//! R20-D sandboxed website preview: how a website `write_website` built is
//! shown with its styles, images and scripts, isolated from the app.
//!
//! Why a custom scheme and not `srcdoc` / `blob:` / `data:`: those frames
//! inherit the APP's Content-Security-Policy (`script-src 'self'`), so the
//! site's inline scripts would never run in a release build (they would in
//! dev, whose CSP allows inline scripts: a trap). A document served from
//! its own scheme gets its own policy instead, and the core sets it.
//!
//! The flow:
//! 1. `preview_read_file` reads a file. Only when the core's gating marker
//!    says it is a website `write_website` wrote this session
//!    ([`crate::tools::ToolsState::is_tool_website`]: `website-*.html`,
//!    inside the session temp folders, byte-for-byte what the tool
//!    validated) does it [`SiteRegistry::register`] those exact bytes under
//!    a random token and reply `selfContainedWebsite: true` + `siteUrl`.
//!    The renderer cannot ask for this mode; it only receives it.
//! 2. The renderer shows `siteUrl` in `<iframe sandbox="allow-scripts">`
//!    (no `allow-same-origin`: an opaque origin, so the site's scripts
//!    reach neither the app DOM, nor storage, nor cookies, nor the Tauri
//!    bridge).
//! 3. [`respond`] serves the registered bytes for `nan-site://localhost/<token>`
//!    (`http://nan-site.localhost/<token>` on Windows) with [`SITE_CSP`] as a
//!    response HEADER (the document cannot loosen it) plus a CSP `sandbox`
//!    directive, and the same policy as a `<meta>` when the document has none
//!    ([`preview_html`]). No network: `connect-src 'none'`, `default-src
//!    'none'`, only inline code, `data:` assets and local media blobs.
//!
//! R22: a user's own `.html` / `.htm` file (any granted file the preview
//! opens, not only a tool website) is ALSO rendered for real, through the
//! very same scheme, header, sandbox and frame, but as a separate class:
//! [`SiteRegistry::register_document`]. Those tokens are ephemeral: the
//! renderer releases one when its preview closes
//! ([`SiteRegistry::release_document`]), they live in their own small
//! ring (opening user files can never evict a tool website, and a release
//! can never drop one), and they never set `selfContainedWebsite`.
//! Why real rendering of an arbitrary file is safe here: the guarantees
//! above never depended on the marker. The marker only proves WHO wrote
//! the bytes; the isolation (opaque origin, no Tauri bridge, no storage,
//! no network, no popups, no forms, no top navigation) comes from the
//! sandbox and the header policy. Only sites and documents get the save
//! helper. MCP App views use their own policy under the same sandbox.
//!
//! The handler never touches the disk: it only serves bytes the preview
//! command already read through every grant check. Nothing here logs.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tauri::http;

/// The custom URI scheme the sandboxed site preview is served from.
pub const SCHEME: &str = "nan-site";

/// The policy every previewed site runs under: nothing loads from
/// anywhere, inline code, `data:` assets and local media blobs.
pub const SITE_CSP: &str = "default-src 'none'; script-src 'unsafe-inline' data:; \
style-src 'unsafe-inline' data:; img-src data:; font-src data:; media-src data: blob:; \
connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'";

/// How many sites the registry keeps (the preview shows one at a time; a
/// few let the pane go back and forth without a re-read). Each is at most
/// the 8 MiB preview cap.
pub const MAX_SITES: usize = 4;

/// How many user HTML documents (R22, the ephemeral class) the registry
/// keeps at once. The renderer releases each one on close; the ring is the
/// backstop when it does not (a crash, a reload). Each is at most the
/// 8 MiB preview cap.
pub const MAX_DOCUMENTS: usize = 4;

/// R-V1: how many assembled video previews the registry keeps at once (the
/// side panel's and the Videos editor's). Each is at most
/// `crate::video::preview::MAX_PREVIEW_BYTES`; the renderer releases each
/// one when its player unmounts, the ring is the backstop.
pub const MAX_VIDEOS: usize = 3;

/// R-V1 (round 25): how many layout-check documents (a project assembled at
/// one aspect plus the layout probe) the registry keeps at once. Their own
/// ring, so a check never evicts the preview a player is showing. The
/// renderer checks one aspect at a time and releases each document when
/// its hidden frame reports; the ring is the backstop.
pub const MAX_PROBES: usize = 2;

/// How many MCP App views (a connector's `ui://` page) the registry keeps
/// at once. Each carries its own policy, built from the domains its
/// server declared; the renderer releases each one when its tab closes.
pub const MAX_APPS: usize = 8;

/// A registered page: its token, its bytes and the policy it is served
/// under ([`SITE_CSP`] for every class but the MCP App views).
struct Entry {
    token: String,
    bytes: Arc<Vec<u8>>,
    csp: Arc<str>,
}

type Ring = Mutex<VecDeque<Entry>>;

/// Bytes registered for the sandboxed preview, by random token, one ring
/// per class: `sites` (tool websites, pinned by the `write_website`
/// marker), `documents` (a user's own HTML), `videos` (assembled video
/// previews), `probes` (layout-check documents) and `apps` (MCP App views,
/// each with its own policy). Every class but `sites` is ephemeral.
#[derive(Default)]
pub struct SiteRegistry {
    sites: Ring,
    documents: Ring,
    videos: Ring,
    probes: Ring,
    apps: Ring,
}

fn push(ring: &Ring, bytes: Vec<u8>, csp: Arc<str>, max: usize) -> String {
    let token = uuid::Uuid::new_v4().simple().to_string();
    if let Ok(mut entries) = ring.lock() {
        entries.push_back(Entry {
            token: token.clone(),
            bytes: Arc::new(bytes),
            csp,
        });
        while entries.len() > max {
            entries.pop_front();
        }
    }
    token
}

fn find(ring: &Ring, token: &str) -> Option<(Arc<Vec<u8>>, Arc<str>)> {
    let entries = ring.lock().ok()?;
    entries
        .iter()
        .find(|entry| entry.token == token)
        .map(|entry| (entry.bytes.clone(), entry.csp.clone()))
}

fn site_csp() -> Arc<str> {
    Arc::from(SITE_CSP)
}

impl SiteRegistry {
    /// Register a site's (already gated) bytes; returns its fresh token.
    /// The oldest site is forgotten past [`MAX_SITES`].
    pub fn register(&self, bytes: Vec<u8>) -> String {
        push(&self.sites, bytes, site_csp(), MAX_SITES)
    }

    /// R22: register a user's own HTML document (already read through
    /// every grant check) in the ephemeral class; returns its fresh token.
    /// The oldest document is forgotten past [`MAX_DOCUMENTS`]; tool sites
    /// are never touched.
    pub fn register_document(&self, bytes: Vec<u8>) -> String {
        push(&self.documents, bytes, site_csp(), MAX_DOCUMENTS)
    }

    /// R-V1: register an assembled video preview (the core built it from
    /// a validated project) in its own ephemeral class; returns its token.
    pub fn register_video(&self, bytes: Vec<u8>) -> String {
        push(&self.videos, bytes, site_csp(), MAX_VIDEOS)
    }

    /// R-V1 (round 25): register a layout-check document in its own
    /// ephemeral class; returns its token. Released like a video preview.
    pub fn register_probe(&self, bytes: Vec<u8>) -> String {
        push(&self.probes, bytes, site_csp(), MAX_PROBES)
    }

    /// Register an MCP App view with the policy it is served under (the
    /// header and the meta); returns its token. Released like a document.
    pub fn register_app(&self, bytes: Vec<u8>, csp: String) -> String {
        push(&self.apps, bytes, Arc::from(csp), MAX_APPS)
    }

    /// R22: forget a document token (its preview closed); R-V1: or a video
    /// preview's. Only the ephemeral classes are affected: a tool site's
    /// token is left alone. Returns whether something was dropped.
    pub fn release_document(&self, token: &str) -> bool {
        let mut dropped = false;
        for ring in [&self.documents, &self.videos, &self.probes, &self.apps] {
            if let Ok(mut entries) = ring.lock() {
                let before = entries.len();
                entries.retain(|entry| entry.token != token);
                dropped |= entries.len() != before;
            }
        }
        dropped
    }

    pub(crate) fn allows_download(&self, url: &str) -> bool {
        let Some(token) = url.strip_prefix(&site_url("")) else {
            return false;
        };
        valid_token(token) && matches!(self.page(token), Some((_, _, true)))
    }

    // Only sites and HTML documents get the save helper and permission to save.
    fn page(&self, token: &str) -> Option<(Arc<Vec<u8>>, Arc<str>, bool)> {
        [
            (&self.sites, true),
            (&self.documents, true),
            (&self.videos, false),
            (&self.probes, false),
            (&self.apps, false),
        ]
        .into_iter()
        .find_map(|(ring, can_save)| find(ring, token).map(|(bytes, csp)| (bytes, csp, can_save)))
    }

    /// Forget every site, document, video, probe and view (a realm switch).
    pub fn clear(&self) {
        for ring in [
            &self.sites,
            &self.documents,
            &self.videos,
            &self.probes,
            &self.apps,
        ] {
            if let Ok(mut entries) = ring.lock() {
                entries.clear();
            }
        }
    }
}

/// R22: the token a site URL ends with (what the renderer hands back to
/// release a document). `None` for anything that is not exactly 32
/// lowercase hex characters.
pub fn valid_token(token: &str) -> bool {
    token.len() == 32
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The URL the renderer loads a registered site from. Windows WebView2
/// serves custom schemes as `http://<scheme>.localhost`.
pub fn site_url(token: &str) -> String {
    if cfg!(windows) {
        format!("http://{SCHEME}.localhost/{token}")
    } else {
        format!("{SCHEME}://localhost/{token}")
    }
}

/// Whether the document already declares a CSP `<meta>`.
fn has_csp_meta(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("<meta") {
        let tag = &rest[at..];
        let end = tag.find('>').unwrap_or(tag.len());
        let tag = &tag[..end];
        if tag.contains("http-equiv") && tag.contains("content-security-policy") {
            return true;
        }
        rest = &rest[at + 5..];
    }
    false
}

/// End (byte index just past `>`) of the first `<name ...>` opening tag
/// (case-insensitive, `name` followed by whitespace, `/` or `>`).
fn after_open_tag(html: &str, name: &str) -> Option<usize> {
    let lower = html.to_ascii_lowercase();
    let needle = format!("<{name}");
    let mut from = 0;
    while let Some(found) = lower[from..].find(&needle) {
        let start = from + found;
        let next = lower[start + needle.len()..].chars().next();
        if matches!(next, Some(c) if c == '>' || c == '/' || c.is_ascii_whitespace()) {
            return lower[start..].find('>').map(|end| start + end + 1);
        }
        from = start + needle.len();
    }
    None
}

/// The document with `csp` (the policy its token is served under) as a
/// `<meta http-equiv>` at the very top of its head, ONLY when it declares
/// none of its own (the response header enforces `csp` regardless, and
/// policies only ever tighten). Insert the meta and optional save helper
/// after `<head>`, else after `<html>`, else after the doctype, else first.
pub(crate) fn preview_html(html: &str, csp: &str, can_save: bool) -> String {
    let meta = if has_csp_meta(html) {
        String::new()
    } else {
        format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">")
    };
    let helper = if can_save {
        concat!("<script>", include_str!("site_download.js"), "</script>")
    } else {
        ""
    };
    let at = after_open_tag(html, "head")
        .or_else(|| after_open_tag(html, "html"))
        .or_else(|| after_open_tag(html, "!doctype"))
        .unwrap_or(0);
    let mut out = String::with_capacity(html.len() + meta.len() + helper.len());
    out.push_str(&html[..at]);
    out.push_str(&meta);
    out.push_str(helper);
    out.push_str(&html[at..]);
    out
}

/// The protocol handler's reply for a request `path` (`/<token>`). Only
/// `GET` of a registered token is served; everything else is a 404 with no
/// body. A site that is not valid UTF-8 (never the case for a gated one)
/// is served unmodified under the same header.
pub fn respond(registry: &SiteRegistry, method: &str, path: &str) -> http::Response<Vec<u8>> {
    let not_found = || {
        http::Response::builder()
            .status(404)
            .header("Cache-Control", "no-store")
            .body(Vec::new())
            .unwrap_or_default()
    };
    if method != "GET" {
        return not_found();
    }
    let token = path.trim_start_matches('/');
    if token.is_empty() || token.contains('/') {
        return not_found();
    }
    let Some((bytes, csp, can_save)) = registry.page(token) else {
        return not_found();
    };
    let body = match std::str::from_utf8(&bytes) {
        Ok(html) => preview_html(html, &csp, can_save).into_bytes(),
        Err(_) => bytes.to_vec(),
    };
    http::Response::builder()
        .status(200)
        .header("Content-Type", "text/html; charset=utf-8")
        .header(
            "Content-Security-Policy",
            format!("{csp}; sandbox allow-scripts"),
        )
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap_or_else(|_| not_found())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\">\
<title>Pan</title></head><body><h1>Pan</h1><script>document.title='x'</script></body></html>";

    fn body(response: &http::Response<Vec<u8>>) -> String {
        String::from_utf8(response.body().clone()).expect("utf8")
    }

    #[test]
    fn only_a_current_site_or_document_can_request_a_save() {
        let reg = SiteRegistry::default();
        let data = || SITE.as_bytes().to_vec();
        let site = reg.register(data());
        let doc = reg.register_document(data());
        assert!(reg.allows_download(&site_url(&site)));
        assert!(reg.allows_download(&site_url(&doc)));
        assert!(!reg.allows_download(&format!("https://example.test/{site}")));
        assert!(!reg.allows_download(&format!("{}?x", site_url(&site))));
        for token in [reg.register_video(data()), reg.register_probe(data())] {
            assert!(!reg.allows_download(&site_url(&token)));
            assert_eq!(
                body(&respond(&reg, "GET", &format!("/{token}"))),
                preview_html(SITE, SITE_CSP, false)
            );
        }
        reg.release_document(&doc);
        assert!(!reg.allows_download(&site_url(&doc)));
        reg.clear();
        assert!(!reg.allows_download(&site_url(&site)));
    }

    #[test]
    fn the_policy_allows_only_local_assets() {
        for directive in [
            "default-src 'none'",
            "script-src 'unsafe-inline' data:",
            "style-src 'unsafe-inline' data:",
            "img-src data:",
            "connect-src 'none'",
            "frame-src 'none'",
            "form-action 'none'",
        ] {
            assert!(SITE_CSP.contains(directive), "{directive}");
        }
        assert!(!SITE_CSP.contains("http"), "no remote source anywhere");
        assert!(!SITE_CSP.contains('*'));
    }

    #[test]
    fn injects_the_meta_at_the_top_of_the_head_when_the_document_has_none() {
        let out = preview_html(SITE, SITE_CSP, false);
        let meta = format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{SITE_CSP}\">");
        assert!(out.starts_with(&format!(
            "<!doctype html><html lang=\"es\"><head>{meta}<meta charset"
        )));
        // Before any script, so it governs all of them.
        assert!(out.find(&meta).expect("meta") < out.find("<script").expect("script"));
        assert_eq!(out.replace(&meta, ""), SITE, "nothing else changes");
    }

    #[test]
    fn places_the_meta_where_the_parser_opens_the_head_without_a_head_tag() {
        let meta = format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{SITE_CSP}\">");
        assert_eq!(
            preview_html("<HTML><body>hi</body></HTML>", SITE_CSP, false),
            format!("<HTML>{meta}<body>hi</body></HTML>")
        );
        assert_eq!(
            preview_html("<!DOCTYPE html><p>hi", SITE_CSP, false),
            format!("<!DOCTYPE html>{meta}<p>hi")
        );
        assert_eq!(
            preview_html("<p>hi</p>", SITE_CSP, false),
            format!("{meta}<p>hi</p>")
        );
        // <header> is not <head>; <html> follows the doctype.
        assert_eq!(
            preview_html(
                "<!doctype html><html><body><header>x</header>",
                SITE_CSP,
                false
            ),
            format!("<!doctype html><html>{meta}<body><header>x</header>")
        );
    }

    #[test]
    fn keeps_the_documents_own_policy_untouched() {
        let own = "<html><head><META HTTP-EQUIV='Content-Security-Policy' content=\"default-src 'none'\"></head></html>";
        assert_eq!(preview_html(own, SITE_CSP, false), own);
    }

    #[test]
    fn serves_a_registered_site_with_the_policy_as_a_header_and_a_sandbox() {
        let registry = SiteRegistry::default();
        let token = registry.register(SITE.as_bytes().to_vec());
        let response = respond(&registry, "GET", &format!("/{token}"));
        assert_eq!(response.status(), 200);
        let headers = response.headers();
        assert_eq!(headers["Content-Type"], "text/html; charset=utf-8");
        let csp = headers["Content-Security-Policy"].to_str().expect("csp");
        assert!(csp.starts_with(SITE_CSP));
        assert!(csp.contains("media-src data: blob:;"));
        assert!(
            csp.ends_with("; sandbox allow-scripts"),
            "opaque origin even top level"
        );
        assert!(!csp.contains("allow-same-origin"));
        assert_eq!(headers["X-Content-Type-Options"], "nosniff");
        assert_eq!(headers["Cache-Control"], "no-store");
        assert_eq!(body(&response), preview_html(SITE, SITE_CSP, true));
        assert!(body(&response).contains("site-download"));
        assert!(body(&response).ends_with(&SITE[SITE.find("<title>").unwrap()..]));
    }

    #[test]
    fn a_site_with_its_own_meta_policy_still_gets_the_header_policy() {
        let registry = SiteRegistry::default();
        let own =
            "<head><meta http-equiv=\"content-security-policy\" content=\"connect-src *\"></head>";
        let token = registry.register(own.as_bytes().to_vec());
        let response = respond(&registry, "GET", &format!("/{token}"));
        assert!(body(&response).ends_with(&own[6..]), "meta untouched");
        let csp = response.headers()["Content-Security-Policy"]
            .to_str()
            .expect("csp");
        assert!(
            csp.contains("connect-src 'none'"),
            "the header still forbids the network"
        );
    }

    #[test]
    fn unknown_tokens_other_methods_and_odd_paths_are_404_without_a_body() {
        let registry = SiteRegistry::default();
        let token = registry.register(SITE.as_bytes().to_vec());
        for (method, path) in [
            ("GET", "/".to_string()),
            ("GET", "/nope".to_string()),
            ("GET", format!("/{token}/x")),
            ("GET", format!("/../{token}")),
            ("POST", format!("/{token}")),
        ] {
            let response = respond(&registry, method, &path);
            assert_eq!(response.status(), 404, "{method} {path}");
            assert!(response.body().is_empty());
        }
    }

    #[test]
    fn tokens_are_random_and_the_registry_keeps_only_the_latest_sites() {
        let registry = SiteRegistry::default();
        let first = registry.register(b"<p>1</p>".to_vec());
        let tokens: Vec<String> = (0..MAX_SITES)
            .map(|i| registry.register(format!("<p>{i}</p>").into_bytes()))
            .collect();
        assert_ne!(first, tokens[0]);
        assert_eq!(first.len(), 32);
        assert_eq!(
            respond(&registry, "GET", &format!("/{first}")).status(),
            404,
            "evicted"
        );
        for token in &tokens {
            assert_eq!(
                respond(&registry, "GET", &format!("/{token}")).status(),
                200
            );
        }
        registry.clear();
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[0])).status(),
            404
        );
    }

    #[test]
    fn a_user_document_is_served_exactly_like_a_site_header_sandbox_and_meta() {
        let registry = SiteRegistry::default();
        let token = registry.register_document(SITE.as_bytes().to_vec());
        let response = respond(&registry, "GET", &format!("/{token}"));
        assert_eq!(response.status(), 200);
        let csp = response.headers()["Content-Security-Policy"]
            .to_str()
            .expect("csp");
        assert_eq!(csp, format!("{SITE_CSP}; sandbox allow-scripts"));
        assert!(csp.contains("connect-src 'none'"), "no network");
        assert!(csp.contains("script-src 'unsafe-inline'"), "scripts run");
        assert!(!csp.contains("allow-same-origin"));
        assert_eq!(body(&response), preview_html(SITE, SITE_CSP, true));
        assert!(body(&response).contains("site-download"));
        assert!(body(&response).ends_with(&SITE[SITE.find("<title>").unwrap()..]));
    }

    #[test]
    fn a_large_document_is_served_whole() {
        // The owner's report (a ~159 KB styled report): nothing is cut.
        let mut html =
            String::from("<!doctype html><html><head><style>p{color:#333}</style></head><body>");
        while html.len() < 200 * 1024 {
            html.push_str("<p>Row of the research report with enough text to add up.</p>");
        }
        html.push_str("<p id=\"end\">THE END</p></body></html>");
        let registry = SiteRegistry::default();
        let token = registry.register_document(html.clone().into_bytes());
        let served = body(&respond(&registry, "GET", &format!("/{token}")));
        assert_eq!(served, preview_html(&html, SITE_CSP, true));
        assert!(served.ends_with(&html[html.find("<style>").unwrap()..]));
        assert!(served.ends_with("<p id=\"end\">THE END</p></body></html>"));
    }

    #[test]
    fn documents_are_ephemeral_and_never_touch_tool_sites() {
        let registry = SiteRegistry::default();
        let site = registry.register(b"<p>site</p>".to_vec());
        let doc = registry.register_document(b"<p>doc</p>".to_vec());
        assert_ne!(site, doc);
        // Releasing a site token through the document path is a no-op.
        assert!(!registry.release_document(&site));
        assert_eq!(respond(&registry, "GET", &format!("/{site}")).status(), 200);
        // Releasing the document drops it (and only once).
        assert!(registry.release_document(&doc));
        assert!(!registry.release_document(&doc));
        assert_eq!(respond(&registry, "GET", &format!("/{doc}")).status(), 404);
        // A flood of documents never evicts a tool site.
        let docs: Vec<String> = (0..MAX_DOCUMENTS + 3)
            .map(|i| registry.register_document(format!("<p>{i}</p>").into_bytes()))
            .collect();
        assert_eq!(respond(&registry, "GET", &format!("/{site}")).status(), 200);
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", docs[0])).status(),
            404
        );
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", docs[docs.len() - 1])).status(),
            200
        );
        // A realm switch forgets both classes.
        registry.clear();
        assert_eq!(respond(&registry, "GET", &format!("/{site}")).status(), 404);
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", docs[docs.len() - 1])).status(),
            404
        );
    }

    #[test]
    fn only_a_32_char_lowercase_hex_token_is_valid() {
        let registry = SiteRegistry::default();
        assert!(valid_token(&registry.register_document(Vec::new())));
        for bad in [
            "",
            "abc",
            "0123456789ABCDEF0123456789abcdef",
            "../0123456789abcdef0123456789ab",
            "0123456789abcdef0123456789abcdeg",
        ] {
            assert!(!valid_token(bad), "{bad}");
        }
    }

    #[test]
    fn the_url_names_only_the_scheme_and_the_token() {
        let url = site_url("abc");
        if cfg!(windows) {
            assert_eq!(url, "http://nan-site.localhost/abc");
        } else {
            assert_eq!(url, "nan-site://localhost/abc");
        }
    }

    #[test]
    fn video_previews_are_served_like_sites_released_on_close_and_bounded() {
        let registry = SiteRegistry::default();
        let site = registry.register(SITE.as_bytes().to_vec());
        let video = registry.register_video(b"<p>film</p>".to_vec());
        let response = respond(&registry, "GET", &format!("/{video}"));
        assert_eq!(response.status(), 200);
        let csp = response.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap();
        assert!(csp.contains("connect-src 'none'") && csp.ends_with("sandbox allow-scripts"));
        assert!(registry.release_document(&video));
        assert_eq!(
            respond(&registry, "GET", &format!("/{video}")).status(),
            404
        );
        // Releasing never drops a tool website.
        assert!(!registry.release_document(&site));
        let tokens: Vec<String> = (0..MAX_VIDEOS + 2)
            .map(|i| registry.register_video(format!("<p>{i}</p>").into_bytes()))
            .collect();
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[0])).status(),
            404
        );
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[MAX_VIDEOS + 1])).status(),
            200
        );
        assert_eq!(respond(&registry, "GET", &format!("/{site}")).status(), 200);
        registry.clear();
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[MAX_VIDEOS + 1])).status(),
            404
        );
    }

    #[test]
    fn layout_probes_have_their_own_ring_and_never_evict_a_player_preview() {
        let registry = SiteRegistry::default();
        let player = registry.register_video(b"<p>film</p>".to_vec());
        let probes: Vec<String> = (0..MAX_PROBES + 3)
            .map(|i| registry.register_probe(format!("<p>probe {i}</p>").into_bytes()))
            .collect();
        // Many checks later the player's document is still served.
        assert_eq!(
            respond(&registry, "GET", &format!("/{player}")).status(),
            200
        );
        let last = &probes[MAX_PROBES + 2];
        let response = respond(&registry, "GET", &format!("/{last}"));
        assert_eq!(response.status(), 200);
        let csp = response.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap();
        assert!(csp.contains("connect-src 'none'") && csp.ends_with("sandbox allow-scripts"));
        // Bounded, released on report, cleared on a realm switch.
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", probes[0])).status(),
            404
        );
        assert!(registry.release_document(last));
        assert_eq!(respond(&registry, "GET", &format!("/{last}")).status(), 404);
        registry.clear();
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", probes[MAX_PROBES + 1])).status(),
            404
        );
    }

    #[test]
    fn an_app_is_served_under_its_own_policy_released_and_bounded() {
        let registry = SiteRegistry::default();
        let site = registry.register(SITE.as_bytes().to_vec());
        let policy = "default-src 'none'; connect-src https://api.example.com";
        let app = registry.register_app(
            b"<html><head></head><p>app</p></html>".to_vec(),
            policy.into(),
        );
        let response = respond(&registry, "GET", &format!("/{app}"));
        assert_eq!(response.status(), 200);
        let csp = response.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap();
        assert_eq!(csp, format!("{policy}; sandbox allow-scripts"));
        assert!(body(&response).contains(&format!("content=\"{policy}\"")));
        assert!(!registry.allows_download(&site_url(&app)));
        assert!(!body(&response).contains("site-download"));
        // A site keeps the closed policy.
        let response = respond(&registry, "GET", &format!("/{site}"));
        let csp = response.headers()["Content-Security-Policy"]
            .to_str()
            .unwrap();
        assert!(csp.starts_with(SITE_CSP));
        assert!(registry.release_document(&app));
        assert_eq!(respond(&registry, "GET", &format!("/{app}")).status(), 404);
        let tokens: Vec<String> = (0..MAX_APPS + 1)
            .map(|i| registry.register_app(format!("<p>{i}</p>").into_bytes(), policy.into()))
            .collect();
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[0])).status(),
            404
        );
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[MAX_APPS])).status(),
            200
        );
        assert_eq!(respond(&registry, "GET", &format!("/{site}")).status(), 200);
        registry.clear();
        assert_eq!(
            respond(&registry, "GET", &format!("/{}", tokens[MAX_APPS])).status(),
            404
        );
    }
}
