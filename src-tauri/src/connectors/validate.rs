//! The Add/Edit dialog's input and its validation. A blank secret on an
//! existing connector means "keep the stored value", as long as the URL
//! keeps the same origin; a new origin needs every secret typed again. The
//! OAuth client secret is also kept only with the same client ID.

use std::collections::BTreeSet;

use reqwest::header::{HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};

use super::model::{AuthKind, ConnectorDef, MAX_NAME_LEN, MAX_URL_LEN, OAuthSettings, Origin};

/// Longest OAuth client ID, client secret or scope list (in bytes).
const MAX_OAUTH_LEN: usize = 1024;

/// Headers the transport sets itself (or that would break the request).
const RESERVED_HEADERS: [&str; 6] = [
    "accept",
    "content-type",
    "content-length",
    "host",
    "mcp-session-id",
    "last-event-id",
];

/// One custom header row of the dialog.
#[derive(Clone, Default, Deserialize)]
pub struct HeaderInput {
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
}

/// What the dialog sends. `id` is set when editing. No `Debug`: it carries
/// secrets.
#[derive(Clone, Default, Deserialize)]
pub struct Draft {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub auth: AuthKind,
    #[serde(default)]
    pub bearer: Option<String>,
    #[serde(default)]
    pub headers: Vec<HeaderInput>,
    /// Advanced → OAuth client ID (automatic authentication only).
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// Advanced → OAuth client secret (personal connectors only).
    #[serde(default)]
    pub oauth_client_secret: Option<String>,
    /// Advanced → Scopes, space-separated.
    #[serde(default)]
    pub scopes: Option<String>,
}

/// One field error. `field` is `name`, `url`, `bearer`, `headers`,
/// `headers.<i>.name`, `headers.<i>.value`, `oauth_client_id`,
/// `oauth_client_secret` or `scopes`; `code` is one of `required`,
/// `too_long`, `taken`, `not_https`, `invalid`, `reserved`, `duplicate`,
/// `personal_only`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Invalid {
    pub field: String,
    pub code: &'static str,
}

fn invalid(field: impl Into<String>, code: &'static str) -> Invalid {
    Invalid {
        field: field.into(),
        code,
    }
}

/// The trimmed value, or `None` when it is missing or blank.
pub fn filled(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// Whether two URLs share scheme, host and port. Unparseable URLs never do.
pub fn same_origin(a: &str, b: &str) -> bool {
    match (reqwest::Url::parse(a.trim()), reqwest::Url::parse(b.trim())) {
        (Ok(a), Ok(b)) => a.origin().is_tuple() && a.origin() == b.origin(),
        _ => false,
    }
}

/// The stored connector whose secrets a blank field may keep: `current`
/// when the draft's URL has the same origin, otherwise none.
pub fn secrets_kept<'a>(
    draft: &Draft,
    current: Option<&'a ConnectorDef>,
) -> Option<&'a ConnectorDef> {
    current.filter(|c| same_origin(&c.url, &draft.url))
}

/// Whether a blank client secret keeps the stored one: same origin, a
/// stored secret, and the same client ID.
fn client_secret_kept(draft: &Draft, current: Option<&ConnectorDef>) -> bool {
    secrets_kept(draft, current).is_some_and(|c| {
        c.auth == AuthKind::Automatic
            && c.oauth.has_secret
            && c.oauth.client_id.as_deref() == filled(&draft.oauth_client_id)
    })
}

/// The scopes typed in Advanced, in order and without repeats.
fn scopes_of(draft: &Draft) -> Vec<String> {
    let mut scopes: Vec<String> = Vec::new();
    for scope in draft.scopes.as_deref().unwrap_or("").split_whitespace() {
        if !scopes.iter().any(|s| s == scope) {
            scopes.push(scope.to_owned());
        }
    }
    scopes
}

/// Check a draft. `others` are the visible connectors except the one being
/// edited; `current` is the stored version of the one being edited.
pub fn validate(
    draft: &Draft,
    others: &[ConnectorDef],
    current: Option<&ConnectorDef>,
) -> Result<(), Vec<Invalid>> {
    let mut errors = Vec::new();

    if let Err(code) = check_name(&draft.name, others) {
        errors.push(invalid("name", code));
    }

    if let Err(code) = check_url(&draft.url) {
        errors.push(invalid("url", code));
    }

    let kept = secrets_kept(draft, current);
    match draft.auth {
        AuthKind::Bearer => {
            let stored = kept.is_some_and(|c| c.auth == AuthKind::Bearer);
            if filled(&draft.bearer).is_none() && !stored {
                errors.push(invalid("bearer", "required"));
            } else if let Some(token) = filled(&draft.bearer)
                && HeaderValue::from_str(&format!("Bearer {token}")).is_err()
            {
                errors.push(invalid("bearer", "invalid"));
            }
        }
        AuthKind::Headers => check_headers(draft, kept, &mut errors),
        AuthKind::Automatic => check_oauth(draft, current, &mut errors),
        AuthKind::None => {}
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Check a definition on its own, without the credentials [`validate`] asks
/// for. Fields are `name`, `url`, `header_names`, `oauth.client_id` and
/// `oauth.scopes`.
pub fn check_def(def: &ConnectorDef, others: &[ConnectorDef]) -> Result<(), Vec<Invalid>> {
    let mut errors = Vec::new();
    if let Err(code) = check_name(&def.name, others) {
        errors.push(invalid("name", code));
    }
    if let Err(code) = check_url(&def.url) {
        errors.push(invalid("url", code));
    }
    if def.auth == AuthKind::Headers && def.header_names.is_empty() {
        errors.push(invalid("header_names", "required"));
    }
    let mut seen = BTreeSet::new();
    for name in &def.header_names {
        if let Err(code) = check_header_name(name, &mut seen) {
            errors.push(invalid("header_names", code));
        }
    }
    if let Some(id) = &def.oauth.client_id
        && let Err(code) = check_client_id(id)
    {
        errors.push(invalid("oauth.client_id", code));
    }
    let blank = |scope: &String| scope.is_empty() || scope.contains(char::is_whitespace);
    if def.oauth.scopes.iter().any(blank) {
        errors.push(invalid("oauth.scopes", "invalid"));
    } else if let Err(code) = check_scopes(&def.oauth.scopes.join(" ")) {
        errors.push(invalid("oauth.scopes", code));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn check_name(name: &str, others: &[ConnectorDef]) -> Result<(), &'static str> {
    let name = name.trim();
    if name.is_empty() {
        return Err("required");
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err("too_long");
    }
    let lower = name.to_lowercase();
    if others
        .iter()
        .any(|other| other.name.trim().to_lowercase() == lower)
    {
        return Err("taken");
    }
    Ok(())
}

/// Check a lowercase header name and add it to the ones already `seen`.
fn check_header_name(name: &str, seen: &mut BTreeSet<String>) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("required");
    }
    if HeaderName::from_bytes(name.as_bytes()).is_err() {
        return Err("invalid");
    }
    if RESERVED_HEADERS.contains(&name) {
        return Err("reserved");
    }
    if !seen.insert(name.to_owned()) {
        return Err("duplicate");
    }
    Ok(())
}

fn check_client_id(id: &str) -> Result<(), &'static str> {
    if id.len() > MAX_OAUTH_LEN {
        return Err("too_long");
    }
    if id.is_empty() || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("invalid");
    }
    Ok(())
}

/// Check space-separated scopes.
fn check_scopes(scopes: &str) -> Result<(), &'static str> {
    if scopes.len() > MAX_OAUTH_LEN {
        return Err("too_long");
    }
    if !scopes
        .split_whitespace()
        .all(|scope| scope.bytes().all(is_scope_char))
    {
        return Err("invalid");
    }
    Ok(())
}

/// `https`, or `http` only for `localhost` / `127.0.0.1`; no user info.
pub fn check_url(raw: &str) -> Result<(), &'static str> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("required");
    }
    if raw.len() > MAX_URL_LEN {
        return Err("too_long");
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "invalid")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("invalid");
    }
    let host = url.host_str().ok_or("invalid")?;
    match url.scheme() {
        "https" => Ok(()),
        "http" if host == "localhost" || host == "127.0.0.1" => Ok(()),
        "http" => Err("not_https"),
        _ => Err("invalid"),
    }
}

fn check_headers(draft: &Draft, kept: Option<&ConnectorDef>, errors: &mut Vec<Invalid>) {
    if draft.headers.is_empty() {
        errors.push(invalid("headers", "required"));
        return;
    }
    let mut seen = BTreeSet::new();
    for (index, header) in draft.headers.iter().enumerate() {
        let name = header.name.trim().to_ascii_lowercase();
        if let Err(code) = check_header_name(&name, &mut seen) {
            errors.push(invalid(format!("headers.{index}.name"), code));
            continue;
        }
        let stored =
            kept.is_some_and(|c| c.auth == AuthKind::Headers && c.header_names.contains(&name));
        let value_field = format!("headers.{index}.value");
        match filled(&header.value) {
            Some(value) if HeaderValue::from_str(value).is_err() => {
                errors.push(invalid(value_field, "invalid"));
            }
            Some(_) => {}
            None if stored => {}
            None => errors.push(invalid(value_field, "required")),
        }
    }
}

/// Advanced → OAuth: a client ID without spaces, a secret only with a
/// client ID and only on a personal connector, and RFC 6749 scope tokens.
fn check_oauth(draft: &Draft, current: Option<&ConnectorDef>, errors: &mut Vec<Invalid>) {
    let client_id = filled(&draft.oauth_client_id);
    if let Some(id) = client_id
        && let Err(code) = check_client_id(id)
    {
        errors.push(invalid("oauth_client_id", code));
    }
    let typed_secret = filled(&draft.oauth_client_secret);
    if let Some(secret) = typed_secret {
        let origin = current.map(|c| c.origin).unwrap_or(Origin::Mine);
        if origin != Origin::Mine {
            errors.push(invalid("oauth_client_secret", "personal_only"));
        } else if secret.len() > MAX_OAUTH_LEN {
            errors.push(invalid("oauth_client_secret", "too_long"));
        } else if client_id.is_none() {
            errors.push(invalid("oauth_client_id", "required"));
        }
    }
    if let Err(code) = check_scopes(draft.scopes.as_deref().unwrap_or("")) {
        errors.push(invalid("scopes", code));
    }
}

/// RFC 6749 `scope-token` characters: printable ASCII except `"` and `\`.
fn is_scope_char(byte: u8) -> bool {
    matches!(byte, 0x21 | 0x23..=0x5B | 0x5D..=0x7E)
}

/// The stored definition for a validated draft.
pub fn to_def(draft: &Draft, id: String, current: Option<&ConnectorDef>) -> ConnectorDef {
    let header_names = if draft.auth == AuthKind::Headers {
        draft
            .headers
            .iter()
            .map(|h| h.name.trim().to_ascii_lowercase())
            .collect()
    } else {
        Vec::new()
    };
    let oauth = if draft.auth == AuthKind::Automatic {
        OAuthSettings {
            client_id: filled(&draft.oauth_client_id).map(str::to_owned),
            scopes: scopes_of(draft),
            has_secret: filled(&draft.oauth_client_secret).is_some()
                || client_secret_kept(draft, current),
        }
    } else {
        OAuthSettings::default()
    };
    ConnectorDef {
        id,
        name: draft.name.trim().to_owned(),
        url: draft.url.trim().to_owned(),
        origin: current.map(|c| c.origin).unwrap_or(Origin::Mine),
        auth: draft.auth,
        header_names,
        oauth,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, url: &str) -> Draft {
        Draft {
            name: name.into(),
            url: url.into(),
            ..Draft::default()
        }
    }

    fn def(id: &str, name: &str) -> ConnectorDef {
        ConnectorDef {
            id: id.into(),
            name: name.into(),
            url: "https://x.test/mcp".into(),
            origin: Origin::Mine,
            auth: AuthKind::Automatic,
            header_names: Vec::new(),
            oauth: OAuthSettings::default(),
        }
    }

    fn codes(result: Result<(), Vec<Invalid>>) -> Vec<(String, &'static str)> {
        result
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|e| (e.field, e.code))
            .collect()
    }

    #[test]
    fn a_plain_https_connector_is_valid() {
        assert!(validate(&draft("Docs", "https://docs.example.com/mcp"), &[], None).is_ok());
    }

    #[test]
    fn the_name_is_required_short_and_unique_ignoring_case() {
        assert_eq!(
            codes(validate(&draft("  ", "https://a.test"), &[], None)),
            vec![("name".to_string(), "required")]
        );
        let long = "x".repeat(MAX_NAME_LEN + 1);
        assert_eq!(
            codes(validate(&draft(&long, "https://a.test"), &[], None)),
            vec![("name".to_string(), "too_long")]
        );
        let exactly = "ñ".repeat(MAX_NAME_LEN);
        assert!(validate(&draft(&exactly, "https://a.test"), &[], None).is_ok());
        assert_eq!(
            codes(validate(
                &draft("DOCS", "https://a.test"),
                &[def("1", "docs")],
                None
            )),
            vec![("name".to_string(), "taken")]
        );
    }

    #[test]
    fn urls_must_be_https_except_on_loopback() {
        assert_eq!(check_url("https://a.test/mcp"), Ok(()));
        assert_eq!(check_url("http://localhost:3000/mcp"), Ok(()));
        assert_eq!(check_url("http://127.0.0.1:8080"), Ok(()));
        assert_eq!(check_url("http://a.test/mcp"), Err("not_https"));
        assert_eq!(check_url("ftp://a.test"), Err("invalid"));
        assert_eq!(check_url("not a url"), Err("invalid"));
        assert_eq!(check_url("https://user:pw@a.test"), Err("invalid"));
        assert_eq!(check_url(""), Err("required"));
        let long = format!("https://a.test/{}", "x".repeat(MAX_URL_LEN));
        assert_eq!(check_url(&long), Err("too_long"));
    }

    #[test]
    fn bearer_needs_a_token_unless_one_is_stored() {
        let mut d = draft("Docs", "https://x.test/mcp");
        d.auth = AuthKind::Bearer;
        assert_eq!(
            codes(validate(&d, &[], None)),
            vec![("bearer".to_string(), "required")]
        );
        let mut stored = def("1", "Docs");
        stored.auth = AuthKind::Bearer;
        assert!(validate(&d, &[], Some(&stored)).is_ok());
        d.bearer = Some("tok\nen".into());
        assert_eq!(
            codes(validate(&d, &[], None)),
            vec![("bearer".to_string(), "invalid")]
        );
    }

    #[test]
    fn custom_headers_are_checked_row_by_row() {
        let mut d = draft("Docs", "https://a.test");
        d.auth = AuthKind::Headers;
        assert_eq!(
            codes(validate(&d, &[], None)),
            vec![("headers".to_string(), "required")]
        );
        d.headers = vec![
            HeaderInput {
                name: "X-Api-Key".into(),
                value: Some("k".into()),
            },
            HeaderInput {
                name: "x-api-key".into(),
                value: Some("k".into()),
            },
            HeaderInput {
                name: "Accept".into(),
                value: Some("x".into()),
            },
            HeaderInput {
                name: "bad header".into(),
                value: Some("x".into()),
            },
            HeaderInput {
                name: "X-Team".into(),
                value: None,
            },
        ];
        assert_eq!(
            codes(validate(&d, &[], None)),
            vec![
                ("headers.1.name".to_string(), "duplicate"),
                ("headers.2.name".to_string(), "reserved"),
                ("headers.3.name".to_string(), "invalid"),
                ("headers.4.value".to_string(), "required"),
            ]
        );
    }

    #[test]
    fn a_stored_header_value_may_stay_blank_when_editing() {
        let mut d = draft("Docs", "https://x.test/mcp");
        d.auth = AuthKind::Headers;
        d.headers = vec![HeaderInput {
            name: "X-Api-Key".into(),
            value: None,
        }];
        let mut stored = def("1", "Docs");
        stored.auth = AuthKind::Headers;
        stored.header_names = vec!["x-api-key".into()];
        assert!(validate(&d, &[], Some(&stored)).is_ok());
    }

    #[test]
    fn a_new_origin_needs_every_secret_typed_again() {
        let mut stored = def("1", "Docs");
        stored.url = "https://a.test/mcp".into();
        stored.auth = AuthKind::Bearer;
        let mut d = draft("Docs", "https://a.test/other");
        d.auth = AuthKind::Bearer;
        assert!(validate(&d, &[], Some(&stored)).is_ok());
        for url in [
            "https://b.test/mcp",
            "https://a.test:8443/mcp",
            "http://localhost/mcp",
        ] {
            d.url = url.into();
            assert_eq!(
                codes(validate(&d, &[], Some(&stored))),
                vec![("bearer".to_string(), "required")],
                "{url}"
            );
        }

        stored.auth = AuthKind::Headers;
        stored.header_names = vec!["x-api-key".into()];
        d.auth = AuthKind::Headers;
        d.url = "https://b.test/mcp".into();
        d.headers = vec![HeaderInput {
            name: "X-Api-Key".into(),
            value: None,
        }];
        assert_eq!(
            codes(validate(&d, &[], Some(&stored))),
            vec![("headers.0.value".to_string(), "required")]
        );
    }

    #[test]
    fn origins_compare_scheme_host_and_port() {
        assert!(same_origin("https://a.test/x", "https://a.test:443/y"));
        assert!(!same_origin("https://a.test", "http://a.test"));
        assert!(!same_origin("https://a.test", "https://b.a.test"));
        assert!(!same_origin("https://a.test", "not a url"));
    }

    #[test]
    fn to_def_trims_and_lowercases() {
        let mut d = draft("  Docs ", " https://a.test/mcp ");
        d.auth = AuthKind::Headers;
        d.headers = vec![HeaderInput {
            name: "X-Api-Key".into(),
            value: Some("k".into()),
        }];
        let def = to_def(&d, "id1".into(), None);
        assert_eq!(def.name, "Docs");
        assert_eq!(def.url, "https://a.test/mcp");
        assert_eq!(def.header_names, vec!["x-api-key".to_string()]);
        assert_eq!(def.origin, Origin::Mine);
    }

    fn oauth_draft(client_id: Option<&str>, secret: Option<&str>, scopes: &str) -> Draft {
        Draft {
            oauth_client_id: client_id.map(str::to_owned),
            oauth_client_secret: secret.map(str::to_owned),
            scopes: Some(scopes.to_owned()),
            ..draft("Docs", "https://x.test/mcp")
        }
    }

    #[test]
    fn a_client_secret_needs_a_client_id() {
        assert_eq!(
            codes(validate(&oauth_draft(None, Some("s"), ""), &[], None)),
            vec![("oauth_client_id".to_string(), "required")]
        );
        assert!(validate(&oauth_draft(Some("app"), Some("s"), ""), &[], None).is_ok());
        assert_eq!(
            codes(validate(&oauth_draft(Some("my app"), None, ""), &[], None)),
            vec![("oauth_client_id".to_string(), "invalid")]
        );
    }

    #[test]
    fn a_client_secret_is_only_for_personal_connectors() {
        let mut shared = def("1", "Docs");
        shared.origin = Origin::Shared;
        assert_eq!(
            codes(validate(
                &oauth_draft(Some("app"), Some("s"), ""),
                &[],
                Some(&shared)
            )),
            vec![("oauth_client_secret".to_string(), "personal_only")]
        );
    }

    #[test]
    fn scopes_are_space_separated_scope_tokens() {
        assert!(validate(&oauth_draft(None, None, " read  write:all "), &[], None).is_ok());
        assert_eq!(
            codes(validate(
                &oauth_draft(None, None, "read \"bad\""),
                &[],
                None
            )),
            vec![("scopes".to_string(), "invalid")]
        );
        let d = oauth_draft(None, None, "read write read");
        assert_eq!(scopes_of(&d), vec!["read".to_string(), "write".to_string()]);
    }

    #[test]
    fn oauth_settings_are_kept_only_for_automatic_authentication() {
        let d = oauth_draft(Some(" app "), Some("s"), "read");
        let def = to_def(&d, "id1".into(), None);
        assert_eq!(def.oauth.client_id.as_deref(), Some("app"));
        assert_eq!(def.oauth.scopes, vec!["read".to_string()]);
        assert!(def.oauth.has_secret);

        let bearer = Draft {
            auth: AuthKind::Bearer,
            bearer: Some("t".into()),
            ..d
        };
        assert!(to_def(&bearer, "id1".into(), None).oauth.is_empty());
    }

    #[test]
    fn a_blank_client_secret_is_kept_only_with_the_same_client_id_and_origin() {
        let mut stored = def("1", "Docs");
        stored.oauth = OAuthSettings {
            client_id: Some("app".into()),
            scopes: Vec::new(),
            has_secret: true,
        };
        let same = oauth_draft(Some("app"), None, "");
        assert!(to_def(&same, "1".into(), Some(&stored)).oauth.has_secret);
        let other_id = oauth_draft(Some("other"), None, "");
        assert!(
            !to_def(&other_id, "1".into(), Some(&stored))
                .oauth
                .has_secret
        );
        let other_origin = Draft {
            url: "https://y.test/mcp".into(),
            ..oauth_draft(Some("app"), None, "")
        };
        assert!(
            !to_def(&other_origin, "1".into(), Some(&stored))
                .oauth
                .has_secret
        );
    }
}
