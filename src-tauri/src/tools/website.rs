//! `write_website` (R20-D): the model builds a small static website from
//! the chat as ONE self-contained HTML document.
//!
//! A compiled site can be selected in place by its exact output path
//! from this turn. Otherwise the model sends a title and HTML (assets as
//! `data:` URIs only). Before anything is written the document is checked
//! here ([`validate_html`]): text without NUL bytes, at most
//! [`MAX_WEBSITE_BYTES`], and NOTHING fetched from the network: every
//! `src`/`href`/`srcset`/`action`/... attribute must be a fragment or a
//! `data:` URI (plus `mailto:`/`tel:` links), CSS may not `@import` or
//! `url()` anything but `data:`, and inline scripts may not mention a
//! remote URL. A site that passes works anywhere, offline, in the sandboxed
//! page a shared link serves.
//!
//! The write itself goes through the core's write rules (propose, the
//! permission level, execute) into the conversation's session temp
//! folder as `website-<slug>.html` (`tools::write_website_in`), and the file
//! is declared the turn's deliverable (`tools::declare_outputs`), so the
//! preview opens it and the header offers Share.

use serde::Deserialize;

/// The tool name the model calls.
pub const TOOL_NAME: &str = "write_website";

/// Largest website (the preview and share cap).
pub const MAX_WEBSITE_BYTES: usize = 8 * 1024 * 1024;

/// Longest title kept (characters).
pub const MAX_TITLE_CHARS: usize = 120;

/// Longest file-name slug (bytes, ASCII).
const MAX_SLUG: usize = 60;

/// What the model is told about building websites (appended to the system
/// prompt, like the other always-on tools' guidance).
pub const GUIDANCE: &str = "Building a website:\n\
- When the user asks for a web page, landing page, mini site or any small static \
website, call write_website with a short title and the COMPLETE HTML document. \
The app saves it in this conversation's temporary folder and opens it in the \
preview, where they can share it as a link.\n\
- Build ONE self-contained file: all CSS inside <style>, all JavaScript inside \
<script>, every image, icon or font as a data: URI (inline SVG is fine). Nothing may \
load from the network: no external stylesheets, scripts, fonts, CDNs, analytics, \
iframes or remote images, and no links to other sites or pages (use #section anchors \
for navigation). The app refuses a document that references a remote URL.\n\
- It must work offline in a sandboxed page: no forms that submit anywhere, no \
fetch/XHR, no localStorage. Make it responsive (a viewport meta tag, flexible \
layout) and readable, in the user's language.\n\
- For a large site or a kit with downloads or videos, assemble the complete HTML \
locally with a build script in your workspace. Then call write_website with title \
and path (the exact absolute HTML output path from this turn) INSTEAD of html. \
Never send large base64 strings through tool calls. The final file limit is 8 MiB. \
Use data: media and download links with data: or blob: URLs. Do not share a link \
unless the user asks. Never deliver separate head/body fragments.\n\
- To edit, use the same title with updated html or rebuild and pass the new path.\n\
- After the call, tell the user in one short sentence that the site is ready in the \
preview, with the path from the tool result.\n\
\n\
Artifacts are complete web apps:\n\
- When the user asks for an artifact (\"artifact\", \"artefacto\") or for an app, web \
app, dashboard, calculator, game, quiz, tracker, converter, simulator, visualization \
or any interactive tool, ALWAYS build it with write_website as a COMPLETE, polished, \
interactive single-file web app, never a sketch, a mockup or a code snippet in the \
chat.\n\
- Every feature it shows must really work, in plain JavaScript with in-memory state: \
real calculations, filters, forms that update the page, keyboard support, \
empty and error states. Charts and icons as inline SVG or canvas.\n\
- It runs sandboxed: no localStorage, sessionStorage, cookies, fetch, XHR, WebSockets \
or external libraries, and no popups. Embed any data it needs in the \
script; state lives while the page is open.\n\
- Make it responsive (works on a phone), accessible (semantic HTML, labels, focus \
styles, enough contrast) and visually polished, in the user's language.";

/// The arguments the model sends.
#[derive(Debug, Deserialize)]
struct Args {
    title: String,
    html: Option<String>,
    path: Option<String>,
}

#[derive(Debug)]
pub enum Input {
    Inline(WebsiteDraft),
    Compiled(String),
}

/// A validated website, ready to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebsiteDraft {
    pub title: String,
    pub html: String,
}

impl WebsiteDraft {
    /// The file name it is written as: `website-<slug>.html`.
    pub fn file_name(&self) -> String {
        format!("website-{}.html", slug(&self.title))
    }
}

/// The OpenAI function definition offered on every reply.
pub fn tool_definition() -> serde_json::Value {
    serde_json::json!({ "type": "function", "function": {
        "name": TOOL_NAME,
        "description": "Build a small static website, or a complete interactive web app (what the user calls an artifact), as ONE self-contained HTML file (inline CSS and JS, assets as data: URIs, nothing loaded from the network). Provide exactly one of html or path. The app opens the page, where it can be shared as a link.",
        "parameters": { "type": "object", "properties": {
            "title": { "type": "string", "description": "Short title of the site, in the user's language (names the file)." },
            "html": { "type": "string", "description": "The complete HTML document, from <!doctype html> to </html>, fully self-contained." },
            "path": { "type": "string", "description": "Instead of html, the exact absolute .html or .htm output file built this turn (up to 8 MiB)." }
        }, "required": ["title"] }
    }})
}

/// Parse and validate a tool call.
pub fn parse_draft(arguments: &str) -> Result<Input, String> {
    let args: Args = serde_json::from_str(arguments)
        .map_err(|_| "write_website needs title and either html or path".to_string())?;
    let title: String = args
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect();
    if title.is_empty() {
        return Err("title is empty".into());
    }
    match (args.html, args.path) {
        (Some(html), None) => {
            validate_html(&html)?;
            Ok(Input::Inline(WebsiteDraft { title, html }))
        }
        (None, Some(path)) if crate::preview::is_html_path(std::path::Path::new(&path)) => {
            Ok(Input::Compiled(path))
        }
        _ => Err("provide either html or the path to one compiled HTML file".into()),
    }
}

/// Select an existing build output, never copy or rewrite it. A path is
/// only a reference to a file already produced in this reply. Recheck
/// active grants, the byte cap and the same offline rules as inline sites.
pub(crate) fn compiled(
    dir: &std::path::Path,
    state: &super::ToolsState,
    profile_id: &str,
    conversation_id: i64,
    path: &str,
    writes: &super::Writes,
) -> Result<super::ToolOutcome, super::Rejection> {
    use super::Rejection;
    // A build output can be selected before it has a chat chip.
    let output = std::path::Path::new(path);
    if !writes.get_key_value(output).is_some_and(|(file, version)| {
        file.as_os_str() == output.as_os_str()
            && super::FileVersion::read(file).as_ref() == Some(version)
    }) {
        return Err(Rejection::new(
            "invalid",
            "use the exact HTML output path from this turn",
        ));
    }
    let store = super::effective_store(
        &super::load_store(dir)?,
        state,
        profile_id,
        Some(conversation_id),
    )?;
    let bytes = crate::preview::read_granted_bytes(
        &store,
        profile_id,
        path,
        crate::realm::root_of(dir),
        std::env::home_dir().as_deref(),
    )?;
    let html = std::str::from_utf8(&bytes)
        .map_err(|_| Rejection::new("invalid", "the website must be UTF-8"))?;
    validate_html(html).map_err(|message| Rejection::new("invalid", message))?;
    let mut has_root = false;
    let mut has_body = false;
    for_each_tag(html, &lower(html), |name, _| {
        has_root |= name == "html";
        has_body |= name == "body";
        Ok(())
    })
    .map_err(|message| Rejection::new("invalid", message))?;
    if !(has_root && has_body) {
        return Err(Rejection::new(
            "invalid",
            "use the assembled HTML page with <html> and <body>, not a fragment",
        ));
    }
    Ok(super::ToolOutcome {
        action: TOOL_NAME.into(),
        summary: "Website ready".into(),
        produced: vec![path.to_string()],
        ..Default::default()
    })
}

/// A file-name slug: ASCII letters and digits (accents folded), words
/// joined by `-`, at most [`MAX_SLUG`] bytes; `site` when nothing is left.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in title.chars().flat_map(fold_accent) {
        if c.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c.to_ascii_lowercase());
            if out.len() >= MAX_SLUG {
                break;
            }
        } else {
            dash = true;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "site".into() } else { out }
}

/// Spanish (and common Latin) accents to their base letter.
fn fold_accent(c: char) -> Vec<char> {
    let base = match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'Á' | 'À' | 'Ä' | 'Â' | 'Ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
        'ñ' | 'Ñ' => 'n',
        'ç' | 'Ç' => 'c',
        other => other,
    };
    vec![base]
}

/// URL-carrying attributes: each value must stay inside the document.
const URL_ATTRIBUTES: &[&str] = &[
    "src",
    "href",
    "srcset",
    "action",
    "formaction",
    "poster",
    "data",
    "background",
    "cite",
    "xlink:href",
    "ping",
    "manifest",
    "codebase",
    "longdesc",
    "lowsrc",
    "dynsrc",
    "imagesrcset",
];

/// Remote-looking URL starts, wherever they appear in a script or CSS.
const REMOTE_MARKERS: &[&str] = &["http://", "https://", "ws://", "wss://", "ftp://"];

/// What "stays inside the document" means for one kind of document: the
/// website (everything inline, `data:` only) or a video project (R-V1:
/// relative `assets/` files too). The tokenizer and every other check are
/// shared, so both kinds refuse the network the same way.
pub(crate) struct UrlPolicy {
    /// Whether a URL attribute value (`name` lowercased, value as written
    /// with the scheme-hiding entities decoded) stays local.
    pub local_value: fn(&str, &str) -> bool,
    /// Whether the text right after a CSS `url(` (lowercased, leading
    /// quotes and spaces trimmed) stays local.
    pub css_url_local: fn(&str) -> bool,
    /// The refusal message for the model.
    pub refused: fn(&str) -> String,
}

/// The website policy: inline only (`data:` URIs, `#anchors`).
const WEBSITE_POLICY: UrlPolicy = UrlPolicy {
    local_value,
    css_url_local: website_css_url_local,
    refused,
};

fn website_css_url_local(rest: &str) -> bool {
    rest.starts_with("data:") || rest.starts_with('#')
}

/// Why a document was refused, worded for the model (it may retry).
fn refused(what: &str) -> String {
    format!(
        "{what}. The website must be ONE self-contained file: inline every style, script, \
         image and font (assets as data: URIs) and use #anchors instead of links."
    )
}

/// Whether an attribute value stays inside the document.
fn local_value(name: &str, value: &str) -> bool {
    let v = value.trim().to_ascii_lowercase();
    if name == "srcset" || name == "imagesrcset" {
        // Candidates are comma-separated, and data: URIs carry commas: the
        // set must start with a data: URI and name no remote URL at all.
        return v.is_empty()
            || v.starts_with("data:") && !REMOTE_MARKERS.iter().any(|m| v.contains(m));
    }
    v.is_empty()
        || v.starts_with('#')
        || v.starts_with("data:")
        || (name == "href" && (v.starts_with("mailto:") || v.starts_with("tel:")))
}

/// ASCII-lowercase copy (byte offsets preserved, so slices line up).
fn lower(html: &str) -> String {
    html.to_ascii_lowercase()
}

/// Attributes whose value is a whole HTML document (rendered as-is by the
/// browser): the value is validated like the top-level document.
const MARKUP_ATTRIBUTES: &[&str] = &["srcdoc"];

/// How deep `srcdoc` documents may nest before the app refuses them.
const MAX_SRCDOC_DEPTH: usize = 2;

/// Check a whole document: size, text, and no network reference.
pub fn validate_html(html: &str) -> Result<(), String> {
    if html.trim().is_empty() {
        return Err("html is empty".into());
    }
    if html.len() > MAX_WEBSITE_BYTES {
        return Err(format!(
            "the website is {} bytes; the limit is {MAX_WEBSITE_BYTES} (8 MiB). Use smaller images.",
            html.len()
        ));
    }
    if html.contains('\0') {
        return Err("html contains NUL bytes; it must be text".into());
    }
    check_document(html, 0, &WEBSITE_POLICY)
}

/// The network checks of [`validate_html`] (no size or text checks) under
/// another [`UrlPolicy`] (video projects).
pub(crate) fn check_network(html: &str, policy: &UrlPolicy) -> Result<(), String> {
    check_document(html, 0, policy)
}

/// The network checks for one document (the top level, or a `srcdoc`).
fn check_document(html: &str, depth: usize, policy: &UrlPolicy) -> Result<(), String> {
    let low = lower(html);
    check_attributes(html, &low, depth, policy)?;
    check_blocks(
        &low,
        "<script",
        "</script>",
        "an inline script references a remote URL",
        policy,
    )?;
    check_blocks(
        &low,
        "<style",
        "</style>",
        "a stylesheet references a remote URL",
        policy,
    )?;
    check_css(&low, policy)?;
    if low.contains("<base") {
        return Err((policy.refused)("a <base> element is not allowed"));
    }
    Ok(())
}

/// One attribute of a tag: byte ranges of its name and value.
struct Attribute {
    name: (usize, usize),
    value: (usize, usize),
}

/// Tokenize the tag starting at `low[start] == '<'` the way the HTML
/// tokenizer does: a `>` inside a quoted attribute value does not end the
/// tag, while a quote anywhere else (an attribute name) is plain text.
/// Returns the index of the closing `>` (or the document length) and every
/// attribute (a boolean one with an empty value).
fn scan_tag(low: &str, start: usize) -> (usize, Vec<Attribute>) {
    let b = low.as_bytes();
    let ws = |c: u8| matches!(c, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ');
    let mut attributes = Vec::new();
    // The tag name: up to whitespace, `/` or `>` (`</` is part of it).
    let mut i = start + 1;
    if b.get(i) == Some(&b'/') {
        i += 1;
    }
    while i < b.len() && !ws(b[i]) && b[i] != b'/' && b[i] != b'>' {
        i += 1;
    }
    loop {
        // Before an attribute name.
        while i < b.len() && (ws(b[i]) || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' {
            return (i, attributes);
        }
        // The attribute name (a leading `=` belongs to it, as in browsers).
        let name_start = i;
        i += 1;
        while i < b.len() && !ws(b[i]) && !matches!(b[i], b'/' | b'>' | b'=') {
            i += 1;
        }
        let name = (name_start, i);
        // After the name: only `=` introduces a value.
        while i < b.len() && ws(b[i]) {
            i += 1;
        }
        if b.get(i) != Some(&b'=') {
            // A boolean attribute (`muted`, `autoplay`): no value.
            attributes.push(Attribute {
                name,
                value: (name.1, name.1),
            });
            continue;
        }
        i += 1;
        while i < b.len() && ws(b[i]) {
            i += 1;
        }
        let value = match b.get(i) {
            Some(&q @ (b'"' | b'\'')) => {
                let from = i + 1;
                let to = low[from..].find(q as char).map_or(b.len(), |at| from + at);
                i = (to + 1).min(b.len());
                (from, to)
            }
            Some(b'>') | None => continue,
            _ => {
                let from = i;
                while i < b.len() && !ws(b[i]) && b[i] != b'>' {
                    i += 1;
                }
                (from, i)
            }
        };
        attributes.push(Attribute { name, value });
    }
}

/// Every `name=value` attribute of every tag, for the URL attributes.
fn check_attributes(html: &str, low: &str, depth: usize, policy: &UrlPolicy) -> Result<(), String> {
    for_each_tag(html, low, |_, attributes| {
        for (name, value) in attributes {
            check_attribute(name, value, depth, policy)?;
        }
        Ok(())
    })
}

/// Visit every tag of a document (comments, doctype and the bodies of
/// scripts and styles skipped) with its lowercased name and its
/// `(lowercased name, value as written)` attributes, tokenized the way the
/// HTML tokenizer does. The first error stops the walk.
pub(crate) fn for_each_tag(
    html: &str,
    low: &str,
    mut visit: impl FnMut(&str, &[(&str, &str)]) -> Result<(), String>,
) -> Result<(), String> {
    let bytes = low.as_bytes();
    let mut i = 0;
    while let Some(open) = low[i..].find('<') {
        let start = i + open;
        // Skip comments, and the bodies of scripts and styles (checked
        // separately as code).
        if low[start..].starts_with("<!--") {
            i = low[start..]
                .find("-->")
                .map_or(low.len(), |end| start + end + 3);
            continue;
        }
        let next = bytes.get(start + 1).copied();
        let after_slash = bytes.get(start + 2).copied();
        let is_tag = next.is_some_and(|c| c.is_ascii_alphabetic())
            || (next == Some(b'/') && after_slash.is_some_and(|c| c.is_ascii_alphabetic()));
        if !is_tag {
            // `<!doctype>`, `<?...>`, `</ ...>` end at the first `>`; a `<`
            // followed by anything else is text.
            i = if matches!(next, Some(b'!' | b'?' | b'/')) {
                low[start..]
                    .find('>')
                    .map_or(low.len(), |end| start + end + 1)
            } else {
                start + 1
            };
            continue;
        }
        let (end, attributes) = scan_tag(low, start);
        let tag = &low[start + 1..end];
        // `div`, or `/div` for an end tag.
        let name_end = tag
            .char_indices()
            .skip(1)
            .find(|&(_, c)| c.is_ascii_whitespace() || c == '/' || c == '>')
            .map_or(tag.len(), |(at, _)| at);
        let tag_name = &tag[..name_end];
        let pairs: Vec<(&str, &str)> = attributes
            .iter()
            .map(|attribute| {
                (
                    &low[attribute.name.0..attribute.name.1],
                    &html[attribute.value.0..attribute.value.1],
                )
            })
            .collect();
        visit(tag_name, &pairs)?;
        i = (end + 1).min(low.len());
        for raw in ["script", "style"] {
            if tag.starts_with(raw)
                && bytes
                    .get(start + 1 + raw.len())
                    .is_none_or(|b| !b.is_ascii_alphanumeric())
            {
                let closing = format!("</{raw}");
                i = low[i..].find(&closing).map_or(low.len(), |at| i + at);
            }
        }
    }
    Ok(())
}

/// One attribute (`name` lowercased, `value` as written).
fn check_attribute(
    name: &str,
    value: &str,
    depth: usize,
    policy: &UrlPolicy,
) -> Result<(), String> {
    let refused = policy.refused;
    if URL_ATTRIBUTES.contains(&name) && !(policy.local_value)(name, &decode_entities(value)) {
        return Err(refused(&format!(
            "the {name} attribute points outside the file ({})",
            shorten(value)
        )));
    }
    if MARKUP_ATTRIBUTES.contains(&name) {
        let inner = decode_markup(value);
        if !inner.trim().is_empty() {
            if depth >= MAX_SRCDOC_DEPTH {
                return Err(refused("srcdoc documents are nested too deeply"));
            }
            check_document(&inner, depth + 1, policy)?;
        }
    }
    if name == "http-equiv" && value.trim().eq_ignore_ascii_case("refresh") {
        return Err(refused("a meta refresh is not allowed"));
    }
    if name == "style" && css_remote(&value.to_ascii_lowercase(), policy) {
        return Err(refused("an inline style loads a remote URL"));
    }
    if name.starts_with("on")
        && REMOTE_MARKERS
            .iter()
            .any(|m| value.to_ascii_lowercase().contains(m))
    {
        return Err(refused("an event handler references a remote URL"));
    }
    Ok(())
}

/// Decode an attribute value that holds markup (`srcdoc`), in one pass:
/// numeric references and the named ones markup is written with.
fn decode_markup(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let body_end = rest[1..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
            .map_or(rest.len(), |e| e + 1);
        let body = &rest[1..body_end];
        let decoded = if let Some(num) = body.strip_prefix('#') {
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => num.parse::<u32>().ok(),
            };
            code.and_then(char::from_u32)
        } else {
            match body.to_ascii_lowercase().as_str() {
                "quot" => Some('"'),
                "apos" => Some('\''),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "colon" => Some(':'),
                "sol" => Some('/'),
                "tab" => Some('\t'),
                "newline" => Some('\n'),
                _ => None,
            }
        };
        match decoded {
            Some(c) => {
                out.push(c);
                let consumed = body_end + usize::from(rest[body_end..].starts_with(';'));
                rest = &rest[consumed..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The few entities that could hide a scheme (`&#58;` for `:`...).
fn decode_entities(value: &str) -> String {
    value
        .replace("&colon;", ":")
        .replace("&#58;", ":")
        .replace("&#x3a;", ":")
        .replace("&#x3A;", ":")
        .replace("&sol;", "/")
        .replace("&#47;", "/")
        .replace("&#x2f;", "/")
        .replace("&#x2F;", "/")
}

fn shorten(value: &str) -> String {
    let short: String = value.chars().take(60).collect();
    if short.len() < value.len() {
        format!("{short}…")
    } else {
        short
    }
}

/// The bodies between `open` and `close` (lowercased document) must not
/// mention a remote URL (or a protocol-relative one).
fn check_blocks(
    low: &str,
    open: &str,
    close: &str,
    what: &str,
    policy: &UrlPolicy,
) -> Result<(), String> {
    let mut i = 0;
    while let Some(at) = low[i..].find(open) {
        let start = i + at;
        let body_start = low[start..]
            .find('>')
            .map_or(low.len(), |end| start + end + 1);
        let body_end = low[body_start..]
            .find(close)
            .map_or(low.len(), |end| body_start + end);
        let body = &low[body_start..body_end];
        if REMOTE_MARKERS.iter().any(|m| body.contains(m))
            || body.contains("\"//")
            || body.contains("'//")
            || body.contains("`//")
        {
            return Err((policy.refused)(what));
        }
        i = body_end;
    }
    Ok(())
}

/// CSS anywhere in the document: `@import` and `url()` must stay local.
fn check_css(low: &str, policy: &UrlPolicy) -> Result<(), String> {
    if low.contains("@import") {
        return Err((policy.refused)("CSS @import is not allowed"));
    }
    if css_remote(low, policy) {
        return Err((policy.refused)(
            "a CSS url() loads something that is not a data: URI",
        ));
    }
    Ok(())
}

/// Whether some CSS `url(...)` points outside what `policy` keeps local
/// (for a website: anything but `data:` or `#`).
fn css_remote(low: &str, policy: &UrlPolicy) -> bool {
    let mut i = 0;
    while let Some(at) = low[i..].find("url(") {
        let start = i + at + 4;
        // A script using URL.createObjectURL(...) for an embedded download
        // does not contain a CSS url(...) token.
        if low[..start].ends_with(".createobjecturl(")
            || low[..start].ends_with(".revokeobjecturl(")
        {
            i = start;
            continue;
        }
        let rest =
            low[start..].trim_start_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        if !(policy.css_url_local)(rest) {
            return true;
        }
        i = start;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: &str = "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\">\
        <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
        <title>Panadería</title><style>body{font-family:system-ui;background:url(data:image/png;base64,iVBORw0KGgo=)}</style>\
        </head><body><nav><a href=\"#menu\">Menú</a> <a href=\"mailto:hola@panaderia.es\">Escríbenos</a></nav>\
        <img src=\"data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=\" alt=\"logo\">\
        <section id=\"menu\"><h1>Pan del día</h1></section>\
        <script>document.querySelector('h1').addEventListener('click', () => alert('hola'));</script>\
        </body></html>";

    fn args(title: &str, html: &str) -> String {
        serde_json::json!({ "title": title, "html": html }).to_string()
    }

    #[test]
    fn a_self_contained_site_passes() {
        let Input::Inline(draft) =
            parse_draft(&args("  Panadería  de   Ana ", SITE)).expect("valid")
        else {
            panic!("expected inline site")
        };
        assert_eq!(draft.title, "Panadería de Ana");
        assert_eq!(draft.file_name(), "website-panaderia-de-ana.html");
        assert_eq!(draft.html, SITE);
    }

    #[test]
    fn data_uri_heavy_sites_up_to_the_cap_pass() {
        let image = format!(
            "<img src=\"data:image/png;base64,{}\">",
            "A".repeat(4 * 1024 * 1024)
        );
        let html = format!("<!doctype html><html><body>{image}</body></html>");
        assert!(html.len() < MAX_WEBSITE_BYTES);
        validate_html(&html).expect("data URIs are fine");
    }

    #[test]
    fn oversized_sites_are_refused() {
        let html = format!(
            "<html><body>{}</body></html>",
            "a".repeat(MAX_WEBSITE_BYTES)
        );
        let err = validate_html(&html).expect_err("too big");
        assert!(err.contains("8 MiB"), "{err}");
    }

    #[test]
    fn remote_scripts_styles_images_and_links_are_refused() {
        for html in [
            "<script src=\"https://cdn.example.com/x.js\"></script>",
            "<script src='//cdn.example.com/x.js'></script>",
            "<script SRC=https://cdn.example.com/x.js></script>",
            "<link rel=\"stylesheet\" href=\"https://fonts.googleapis.com/css\">",
            "<img src=\"http://example.com/a.png\">",
            "<img src=\"logo.png\">",
            "<img srcset=\"https://x.io/a.png 2x\">",
            "<a href=\"https://example.com\">x</a>",
            "<a href=\"otra.html\">x</a>",
            "<a href=\"javascript:alert(1)\">x</a>",
            "<a href=\"https&#58;//example.com\">x</a>",
            "<form action=\"https://example.com/submit\"></form>",
            "<iframe src=\"https://example.com\"></iframe>",
            "<video poster=\"https://x.io/p.jpg\"></video>",
            "<div style=\"background:url(https://x.io/a.png)\"></div>",
            "<style>@import url('https://x.io/a.css');</style>",
            "<style>body{background:url(https://x.io/a.png)}</style>",
            "<style>@font-face{src:url(font.woff2)}</style>",
            "<script>fetch('https://api.example.com/data')</script>",
            "<script>new WebSocket('wss://x.io')</script>",
            "<script>const s=document.createElement('script');s.src='//x.io/a.js'</script>",
            "<button onclick=\"location='https://x.io'\">go</button>",
            "<base href=\"https://x.io/\">",
            "<meta http-equiv=\"refresh\" content=\"0;url=https://x.io\">",
            "<img srcset=\"data:image/png;base64,AAAA 1x, https://x.io/b.png 2x\">",
        ] {
            let doc = format!("<!doctype html><html><body>{html}</body></html>");
            assert!(validate_html(&doc).is_err(), "should refuse: {html}");
        }
    }

    #[test]
    fn text_that_merely_mentions_a_url_outside_code_is_fine() {
        validate_html(
            "<html><head><meta http-equiv=\"X-UA-Compatible\" content=\"IE=edge\"></head>\
             <body><p>Pulsa refresh</p><img srcset=\"data:image/png;base64,AA,BB 2x\"></body></html>",
        )
        .expect("a harmless http-equiv and a data: srcset");
        let doc = "<html><body><p>Visítanos en https://panaderia.es</p>\
            <!-- <script src=\"https://x.io/a.js\"></script> --></body></html>";
        validate_html(doc).expect("plain text and comments are not loaded");
    }

    #[test]
    fn a_quoted_gt_does_not_end_the_tag_early() {
        for html in [
            "<img alt=\"a > b\" src=\"https://cdn.example.com/a.png\">",
            "<img alt='a > b' src='https://cdn.example.com/a.png'>",
            "<img title=\"x>\" alt=\"y>\" srcset=\"https://x.io/a.png 2x\">",
            "<a title=\"1 > 0\" href=\"https://example.com\">x</a>",
            "<div data-x=\"a>b\" style=\"background:url(https://x.io/a.png)\"></div>",
            "<button title=\"a>b\" onclick=\"location='https://x.io'\">go</button>",
            "<meta name=\"x\" content=\"a>b\" http-equiv=\"refresh\">",
            // A quote that is part of an attribute NAME does not open a value
            // (as in browsers): the tag ends at the first `>`.
            "<p =\"x><img src=\"https://x.io/a.png\">",
            // Quotes inside an unquoted value are plain characters.
            "<p a=b\"c><img src=\"https://x.io/a.png\">",
        ] {
            let doc = format!("<!doctype html><html><body>{html}</body></html>");
            assert!(validate_html(&doc).is_err(), "should refuse: {html}");
        }
    }

    #[test]
    fn srcdoc_markup_is_validated_like_the_document() {
        for html in [
            "<iframe srcdoc=\"<img src='https://x.io/a.png'>\"></iframe>",
            "<iframe srcdoc=\"&lt;img src=&quot;https://x.io/a.png&quot;&gt;\"></iframe>",
            "<iframe srcdoc=\"&lt;script&gt;fetch('https://x.io')&lt;/script&gt;\"></iframe>",
            "<iframe srcdoc=\"<a href='otra.html'>x</a>\"></iframe>",
            "<iframe srcdoc=\"<link rel=stylesheet href=//x.io/a.css>\"></iframe>",
            "<iframe srcdoc=\"&lt;img src=&#x27;https&#58;//x.io/a.png&#x27;&gt;\"></iframe>",
            "<iframe title=\"a>b\" srcdoc=\"<img src='https://x.io/a.png'>\"></iframe>",
            "<iframe srcdoc=\"<iframe srcdoc='&lt;iframe srcdoc=&quot;x&quot;&gt;'></iframe>\"></iframe>",
        ] {
            let doc = format!("<!doctype html><html><body>{html}</body></html>");
            assert!(validate_html(&doc).is_err(), "should refuse: {html}");
        }
        validate_html(
            "<html><body><iframe srcdoc=\"&lt;p class=&quot;x&quot;&gt;Hola &amp; adiós&lt;/p&gt;\
             &lt;a href=&quot;#top&quot;&gt;arriba&lt;/a&gt;\"></iframe>\
             <iframe srcdoc=\"\"></iframe></body></html>",
        )
        .expect("a local srcdoc is fine");
    }

    #[test]
    fn quoted_gt_without_remote_urls_still_passes() {
        validate_html(
            "<!doctype html><html><head><title>1 > 0</title>\
             <style>a > b{color:red}</style></head><body>\
             <img alt=\"a > b\" src=\"data:image/png;base64,AAAA\">\
             <p title='x > y' data-rule=\"a>b>c\">3 > 2 &gt; 1 and \"quoted > text\"</p>\
             <a title=\"next >\" href=\"#next\">next</a>\
             <input value=\"a=>b\" placeholder='>'>\
             <script>if (1 > 0 && \"a>b\") { console.log('<p>') }</script>\
             <p>5 < 6 = \"no tag here\" and x<y</p>\
             </body></html>",
        )
        .expect("quoted > with no remote URL");
    }

    #[test]
    fn empty_nul_and_bad_arguments_are_refused() {
        assert!(validate_html("   ").is_err());
        assert!(validate_html("<p>a\0b</p>").is_err());
        assert!(parse_draft(&args("", SITE)).is_err());
        assert!(parse_draft(&args("   ", SITE)).is_err());
        assert!(parse_draft("{\"title\":\"x\"}").is_err());
        assert!(parse_draft("not json").is_err());
    }

    #[test]
    fn slugs_are_ascii_short_and_never_empty() {
        assert_eq!(slug("Mi Landing — Café & Té!"), "mi-landing-cafe-te");
        assert_eq!(slug("¡¡¡"), "site");
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert!(slug(&"palabra ".repeat(40)).len() <= MAX_SLUG);
        assert!(!slug(&"palabra ".repeat(40)).ends_with('-'));
    }

    #[test]
    fn object_urls_for_downloads_are_not_css_urls() {
        validate_html("<script>link.href = URL.createObjectURL(new Blob(['text'])); URL.revokeObjectURL(link.href)</script>")
            .unwrap();
        assert!(validate_html("<style>p{background:url(//example.com)}</style>").is_err());
    }

    #[test]
    fn compiled_websites_need_a_path_instead_of_inline_html() {
        assert!(matches!(
            parse_draft(r#"{"title":"Site","path":"/tmp/site.html"}"#),
            Ok(Input::Compiled(path)) if path == "/tmp/site.html"
        ));
        assert!(parse_draft(r#"{"title":"Site","path":"/tmp/site.html","html":"Hi"}"#).is_err());
        assert!(parse_draft(r#"{"title":"Site","path":"bad.txt"}"#).is_err());
        assert!(GUIDANCE.contains("8 MiB"));
        assert!(GUIDANCE.contains("download"));
    }

    #[test]
    fn the_definition_and_guidance_describe_a_self_contained_site() {
        let def = tool_definition();
        assert_eq!(def["function"]["name"], TOOL_NAME);
        assert_eq!(
            def["function"]["parameters"]["required"],
            serde_json::json!(["title"])
        );
        assert!(GUIDANCE.contains("write_website"));
        assert!(GUIDANCE.contains("self-contained"));
        assert!(GUIDANCE.contains("data: URI"));
        assert!(GUIDANCE.contains("sandboxed"));
    }

    #[test]
    fn an_artifact_request_always_means_a_complete_web_app() {
        for needle in [
            "artifact",
            "artefacto",
            "web app",
            "dashboard",
            "calculator",
            "game",
            "ALWAYS build it with write_website",
            "COMPLETE, polished, interactive single-file web app",
            "really work",
            "in-memory state",
            "no localStorage",
            "responsive",
            "accessible",
        ] {
            assert!(GUIDANCE.contains(needle), "{needle}");
        }
        // The plain website case keeps its own rules.
        assert!(GUIDANCE.starts_with("Building a website:"));
        assert!(
            tool_definition()["function"]["description"]
                .as_str()
                .unwrap_or_default()
                .contains("artifact")
        );
    }
}
