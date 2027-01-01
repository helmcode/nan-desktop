//! MCP Apps (the `io.modelcontextprotocol/ui` extension): a connector tool
//! can name an interactive view, a `ui://` HTML resource on its server.
//!
//! The client announces the extension when it connects. When a call of
//! such a tool ends, its card can open the view: [`connectors_app_open`]
//! reads the resource over the connector's session, registers the page in
//! the sandboxed site preview under a policy built from the domains the
//! server declared ([`policy`]), and returns its URL with the call's
//! arguments and raw result. The view talks to the app only through the
//! renderer's bridge; the privileged requests it may make end here: a call
//! of a tool of the same connector ([`connectors_app_call`], through the
//! same decision table, approval card and audit as a model call, with the
//! outside-content guard always on for calls a view makes) and
//! opening an https link after the user confirms it
//! ([`connectors_app_open_link`]). Tools marked as visible only to the app
//! are never offered to the model.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use rmcp::model::{
    CallToolResult, ExtensionCapabilities, JsonObject, ReadResourceResult, ResourceContents, Tool,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager as _};

use super::chat::{CallInput, Connection, run_app_call};
use super::confirm::{Asker, CallAnswer, Reply};
use super::manager::{CallError, CallTarget, Listed, Manager};
use super::tools::{Offered, risk_of};
use crate::site_preview::{SiteRegistry, site_url};

/// The extension's identifier in the client capabilities.
const EXTENSION: &str = "io.modelcontextprotocol/ui";
/// The MIME type of an MCP App page.
const MIME_TYPE: &str = "text/html;profile=mcp-app";
/// Largest page served, in bytes.
const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
/// Most domains taken from each list of a page's policy.
const MAX_DOMAINS: usize = 16;
/// Longest resource URI accepted.
const MAX_URI_CHARS: usize = 2048;
/// How many call results the views can still read.
const MAX_RESULTS: usize = 32;
/// Largest call (arguments and result) kept for a view, in bytes.
const MAX_RESULT_BYTES: usize = 1024 * 1024;
/// Longest a page read may take.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The extension as the client announces it.
pub fn capabilities() -> ExtensionCapabilities {
    let mut settings = JsonObject::new();
    settings.insert("mimeTypes".into(), json!([MIME_TYPE]));
    ExtensionCapabilities::from([(EXTENSION.to_owned(), settings)])
}

/// The `ui://` view of `tool`, from `_meta.ui.resourceUri` or the older
/// `_meta["ui/resourceUri"]`.
pub fn resource_uri(tool: &Tool) -> Option<String> {
    let meta = tool.meta.as_ref()?;
    let uri = meta
        .get("ui")
        .and_then(|ui| ui.get("resourceUri"))
        .or_else(|| meta.get("ui/resourceUri"))?
        .as_str()?;
    (uri.starts_with("ui://") && uri.chars().count() <= MAX_URI_CHARS).then(|| uri.to_owned())
}

/// Who may see `tool` (`_meta.ui.visibility`); `None` when it says nothing,
/// which means both the model and the app.
fn visibility(tool: &Tool) -> Option<Vec<String>> {
    let list = tool
        .meta
        .as_ref()?
        .get("ui")?
        .get("visibility")?
        .as_array()?;
    Some(
        list.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    )
}

/// Whether `tool` is offered to the model.
pub fn visible_to_model(tool: &Tool) -> bool {
    visibility(tool).is_none_or(|list| list.iter().any(|who| who == "model"))
}

/// Whether a view may call `tool`.
pub fn callable_by_app(tool: &Tool) -> bool {
    visibility(tool).is_none_or(|list| list.iter().any(|who| who == "app"))
}

/// Whether `name` is `localhost`, under it, or an IP address literal.
fn local_or_ip(name: &str) -> bool {
    name == "localhost"
        || name.ends_with(".localhost")
        || name.parse::<std::net::Ipv4Addr>().is_ok()
        || name.starts_with('[')
}

/// `raw` as a CSP source: an `https` or `wss` origin, a wildcard
/// subdomain of a name with at least two labels allowed
/// (`https://*.example.com`), a port allowed, nothing else. `localhost`
/// and IP literals are kept only when they are the connector's own host
/// (`connector_host`). Anything that is not exactly that is dropped.
fn origin(raw: &str, connector_host: Option<&str>) -> Option<String> {
    let lower = raw.trim().trim_end_matches('/').to_ascii_lowercase();
    let (scheme, rest) = lower.split_once("://")?;
    if !matches!(scheme, "https" | "wss") {
        return None;
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (rest, None),
    };
    let bad_port =
        port.is_some_and(|p| p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()));
    let wildcard = host.starts_with("*.");
    let name = host.strip_prefix("*.").unwrap_or(host);
    if wildcard && name.split('.').count() < 2 {
        return None;
    }
    if local_or_ip(name) && (wildcard || connector_host != Some(name)) {
        return None;
    }
    let good_name = !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    (!bad_port && good_name).then_some(lower)
}

/// The valid origins of list `key` of a page's declared policy.
fn domains(csp: Option<&Value>, key: &str, connector_host: Option<&str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let list = csp
        .and_then(|csp| csp.get(key))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for source in list
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|raw| origin(raw, connector_host))
    {
        if found.len() < MAX_DOMAINS && !found.contains(&source) {
            found.push(source);
        }
    }
    found
}

/// The policy a view runs under: the site preview's closed policy, opened
/// only to the origins its server declared in `_meta.ui.csp`
/// (`connectDomains`, `resourceDomains`, `baseUriDomains`). Nested frames
/// stay closed (`frame-src 'none'`): `frameDomains` is not honoured.
fn policy(csp: Option<&Value>, connector_host: Option<&str>) -> String {
    let with = |base: &str, extra: &[String]| {
        let mut sources = vec![base.to_owned()];
        sources.extend(extra.iter().cloned());
        sources.join(" ")
    };
    let or_none = |list: Vec<String>| {
        if list.is_empty() {
            "'none'".to_owned()
        } else {
            list.join(" ")
        }
    };
    let resource = domains(csp, "resourceDomains", connector_host);
    format!(
        "default-src 'none'; script-src {}; style-src {}; img-src {}; font-src {}; \
media-src {}; connect-src {}; frame-src 'none'; form-action 'none'; base-uri {}",
        with("'unsafe-inline' data:", &resource),
        with("'unsafe-inline' data:", &resource),
        with("data:", &resource),
        with("data:", &resource),
        with("data:", &resource),
        or_none(domains(csp, "connectDomains", connector_host)),
        or_none(domains(csp, "baseUriDomains", connector_host)),
    )
}

/// A view's page and the policy it is served under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPage {
    pub html: Vec<u8>,
    pub csp: String,
}

/// The page of `uri` in a `resources/read` result: HTML text or base64,
/// at most [`MAX_HTML_BYTES`], with the policy its `_meta.ui.csp` asks for.
pub fn page(
    result: &ReadResourceResult,
    uri: &str,
    connector_host: Option<&str>,
) -> Result<AppPage, String> {
    let (mime, html, meta) = result
        .contents
        .iter()
        .find_map(|content| match content {
            ResourceContents::TextResourceContents {
                uri: found,
                mime_type,
                text,
                meta,
            } if found == uri => Some((mime_type, Ok(text.clone().into_bytes()), meta)),
            ResourceContents::BlobResourceContents {
                uri: found,
                mime_type,
                blob,
                meta,
            } if found == uri => Some((
                mime_type,
                base64::engine::general_purpose::STANDARD
                    .decode(blob)
                    .map_err(|_| ()),
                meta,
            )),
            _ => None,
        })
        .ok_or_else(|| "not_found".to_owned())?;
    let is_html = mime
        .as_deref()
        .is_some_and(|mime| mime.trim().to_ascii_lowercase().starts_with("text/html"));
    if !is_html {
        return Err("not_html".into());
    }
    let html = html.map_err(|()| "not_html".to_owned())?;
    if html.len() > MAX_HTML_BYTES {
        return Err("too_large".into());
    }
    let csp = meta
        .as_ref()
        .and_then(|meta| meta.get("ui"))
        .and_then(|ui| ui.get("csp"));
    Ok(AppPage {
        html,
        csp: policy(csp, connector_host),
    })
}

/// What a view is told about its tool (`hostContext.toolInfo.tool`): a
/// valid MCP `Tool` with its name, description and input schema.
fn tool_info(tool: &Tool) -> Value {
    let mut info = json!({
        "name": tool.name,
        "inputSchema": Value::Object((*tool.input_schema).clone()),
    });
    if let (Some(description), Some(object)) = (&tool.description, info.as_object_mut()) {
        object.insert("description".into(), json!(description));
    }
    info
}

/// The tool a view may call: listed, enabled and visible to apps.
fn app_may_call(listed: Option<Listed>) -> Option<Listed> {
    listed.filter(|listed| callable_by_app(&listed.tool))
}

/// The native confirmation before a view opens `url` in the browser.
fn link_dialog(connector: &str, url: &str) -> (&'static str, String, &'static str) {
    (
        "¿Abrir este enlace?",
        format!("La app del conector «{connector}» quiere abrir en el navegador:\n\n{url}"),
        "Abrir",
    )
}

/// Which call a kept result belongs to. A view gets a result only when
/// every part matches, so the same call id in another connector or tool
/// never hands it another connector's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultKey {
    pub conversation_id: i64,
    pub call_id: String,
    pub connector_id: String,
    pub tool: String,
}

/// A call result a view can read.
#[derive(Debug, Clone)]
struct Remembered {
    key: ResultKey,
    input: Value,
    result: Value,
}

/// The newest call results of tools with a view, so a view opened after
/// its call ended gets the full result (structured content included).
#[derive(Debug, Default)]
pub struct Results {
    entries: Mutex<VecDeque<Remembered>>,
}

impl Results {
    /// Keep the arguments and raw result of a call, at most
    /// [`MAX_RESULTS`] calls of at most [`MAX_RESULT_BYTES`] each.
    pub fn keep(&self, key: ResultKey, input: Value, result: &CallToolResult) {
        let Ok(result) = serde_json::to_value(result) else {
            return;
        };
        if input.to_string().len() + result.to_string().len() > MAX_RESULT_BYTES {
            return;
        }
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        entries.retain(|e| {
            e.key.conversation_id != key.conversation_id || e.key.call_id != key.call_id
        });
        entries.push_back(Remembered { key, input, result });
        while entries.len() > MAX_RESULTS {
            entries.pop_front();
        }
    }

    /// The arguments and raw result of a kept call.
    pub fn get(&self, key: &ResultKey) -> Option<(Value, Value)> {
        let entries = self.entries.lock().ok()?;
        entries
            .iter()
            .find(|e| e.key == *key)
            .map(|e| (e.input.clone(), e.result.clone()))
    }

    /// Forget every kept result (a realm switch: conversation ids restart
    /// in every realm).
    pub fn clear(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }
    }
}

/// A [`Connection`] that keeps the raw result of the call it makes.
pub(crate) struct Recorder<'a, C> {
    inner: &'a C,
    slot: &'a Mutex<Option<CallToolResult>>,
}

impl<'a, C> Recorder<'a, C> {
    pub(crate) fn new(inner: &'a C, slot: &'a Mutex<Option<CallToolResult>>) -> Self {
        Self { inner, slot }
    }
}

impl<C: Connection + Sync> Connection for Recorder<'_, C> {
    fn target(&self, id: &str, tool: &str) -> impl Future<Output = Option<CallTarget>> + Send {
        self.inner.target(id, tool)
    }

    fn call(
        &self,
        id: &str,
        tool: &str,
        arguments: JsonObject,
        reply: Option<Reply>,
        asker: &impl Asker,
    ) -> impl Future<Output = Result<CallAnswer, CallError>> + Send {
        let call = self.inner.call(id, tool, arguments, reply, asker);
        let slot = self.slot;
        async move {
            let outcome = call.await;
            if let (Ok(CallAnswer::Done(result)), Ok(mut slot)) = (&outcome, slot.lock()) {
                *slot = Some(result.as_ref().clone());
            }
            outcome
        }
    }
}

/// Keep the raw result a model call of a tool with a view recorded.
pub(crate) fn remember(
    app: &AppHandle,
    input: &CallInput<'_>,
    offered: &Offered,
    slot: Mutex<Option<CallToolResult>>,
) {
    let (Ok(Some(result)), Some(results)) = (slot.into_inner(), app.try_state::<Results>()) else {
        return;
    };
    let arguments = serde_json::from_str::<Value>(input.arguments)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let key = ResultKey {
        conversation_id: input.conversation_id,
        call_id: input.call_id.to_owned(),
        connector_id: offered.connector_id.clone(),
        tool: offered.tool.clone(),
    };
    results.keep(key, arguments, &result);
}

/// `connectors_app_open` input: the call card whose view to open.
#[derive(Debug, Deserialize)]
pub struct OpenRequest {
    pub conversation_id: i64,
    pub call_id: String,
    pub connector_id: String,
    pub tool: String,
}

/// A view ready to show.
#[derive(Debug, Serialize)]
pub struct Opened {
    /// The sandboxed page, released with `preview_release_site`.
    pub url: String,
    /// The call's arguments and raw result, when still kept.
    pub input: Option<Value>,
    pub result: Option<Value>,
    /// The tool, as the view's host context describes it.
    pub tool: Value,
}

/// Read the view of a call's tool and serve it in the sandboxed preview.
#[tauri::command]
pub async fn connectors_app_open(app: AppHandle, request: OpenRequest) -> Result<Opened, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or_else(|| "unavailable".to_owned())?;
    let listed = manager
        .listed_tool(&request.connector_id, &request.tool)
        .await
        .ok_or_else(|| "unavailable".to_owned())?;
    let uri = resource_uri(&listed.tool).ok_or_else(|| "not_an_app".to_owned())?;
    let result = manager
        .read_resource(&request.connector_id, &uri, READ_TIMEOUT)
        .await
        .map_err(|error| match error {
            CallError::Timeout => "timeout".to_owned(),
            CallError::Server(_) => "server".to_owned(),
            CallError::Unavailable | CallError::Lost | CallError::Unanswerable => {
                "unavailable".to_owned()
            }
        })?;
    let page = page(&result, &uri, listed.host.as_deref())?;
    let token = app
        .state::<SiteRegistry>()
        .register_app(page.html, page.csp);
    let key = ResultKey {
        conversation_id: request.conversation_id,
        call_id: request.call_id,
        connector_id: request.connector_id,
        tool: request.tool,
    };
    let kept = app
        .try_state::<Results>()
        .and_then(|results| results.get(&key));
    let (input, result) = kept.map_or((None, None), |(input, result)| (Some(input), Some(result)));
    Ok(Opened {
        url: site_url(&token),
        input,
        result,
        tool: tool_info(&listed.tool),
    })
}

/// `connectors_app_call` input: a tool call a view asked for.
#[derive(Debug, Deserialize)]
pub struct CallRequest {
    pub conversation_id: i64,
    pub connector_id: String,
    pub tool: String,
    pub arguments: JsonObject,
}

/// What a view gets back for a call that produced no result.
fn failed(content: &str) -> Value {
    json!({"content": [{"type": "text", "text": content}], "isError": true})
}

/// Call a tool of the view's own connector for the view. The tool must be
/// listed, enabled and callable by apps; the call goes through the same
/// decision table, approval card and audit as a model call, with the
/// outside-content guard always on. Returns the raw `CallToolResult`.
#[tauri::command]
pub async fn connectors_app_call(app: AppHandle, request: CallRequest) -> Result<Value, String> {
    let manager = app
        .try_state::<Manager>()
        .ok_or_else(|| "unavailable".to_owned())?;
    let listed = app_may_call(
        manager
            .listed_tool(&request.connector_id, &request.tool)
            .await,
    );
    let Some(listed) = listed else {
        return Ok(failed("This tool is not available to the app."));
    };
    let dir = crate::realm::active_dir(&app)?;
    let conversation_id = request.conversation_id;
    let profile_id = tauri::async_runtime::spawn_blocking(move || {
        let conn = crate::chat_store::open_db(&dir)?;
        crate::chat_store::conversation_get(&conn, conversation_id)
            .map_err(|err| err.to_string())?
            .map(|conversation| conversation.profile_id)
            .ok_or_else(|| "unknown_conversation".to_owned())
    })
    .await
    .map_err(|err| err.to_string())??;
    let offered = Offered {
        connector_id: request.connector_id.clone(),
        connector: listed.connector.clone(),
        tool: request.tool.clone(),
        risk: risk_of(&listed.tool),
        app: resource_uri(&listed.tool).is_some(),
    };
    let call_id = format!("app-{}", uuid::Uuid::new_v4().simple());
    let arguments = Value::Object(request.arguments).to_string();
    let input = CallInput {
        conversation_id,
        message_id: 0,
        profile_id: &profile_id,
        call_id: &call_id,
        name: &request.tool,
        arguments: &arguments,
        images: false,
        view: true,
    };
    let slot = Mutex::new(None);
    let recorder = Recorder::new(manager.inner(), &slot);
    let run = run_app_call(
        &app,
        &recorder,
        listed.audit_dir.as_deref(),
        &offered,
        &input,
    )
    .await;
    match slot.into_inner() {
        Ok(Some(result)) => serde_json::to_value(result).map_err(|err| err.to_string()),
        _ => Ok(failed(&run.content)),
    }
}

/// `connectors_app_open_link` input.
#[derive(Debug, Deserialize)]
pub struct LinkRequest {
    pub connector_id: String,
    pub url: String,
}

/// Open an https link a view asked for, once the user confirms it in a
/// native dialog that shows the full URL. Returns whether it was opened.
#[tauri::command]
pub async fn connectors_app_open_link(
    app: AppHandle,
    request: LinkRequest,
) -> Result<bool, String> {
    let url = crate::links::validate_external_url(&request.url)?;
    let connector = match app.try_state::<Manager>() {
        Some(manager) => manager.connector_name(&request.connector_id).await,
        None => None,
    }
    .ok_or_else(|| "unavailable".to_owned())?;
    if !crate::tools::confirm_dialog(&app, link_dialog(&connector, &url)).await {
        return Ok(false);
    }
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url(url, None::<String>)
        .map_err(|err| err.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(meta: Value) -> Tool {
        serde_json::from_value(json!({
            "name": "show",
            "inputSchema": {"type": "object"},
            "_meta": meta
        }))
        .unwrap()
    }

    fn read(content: Value) -> ReadResourceResult {
        serde_json::from_value(json!({ "contents": [content] })).unwrap()
    }

    #[test]
    fn announces_the_extension_with_its_mime_type() {
        let value = serde_json::to_value(capabilities()).unwrap();
        assert_eq!(
            value,
            json!({"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}})
        );
    }

    #[test]
    fn finds_the_view_in_the_current_and_the_older_key_only_for_ui_uris() {
        let current = tool(json!({"ui": {"resourceUri": "ui://chart/view.html"}}));
        assert_eq!(
            resource_uri(&current).as_deref(),
            Some("ui://chart/view.html")
        );
        let older = tool(json!({"ui/resourceUri": "ui://older"}));
        assert_eq!(resource_uri(&older).as_deref(), Some("ui://older"));
        let web = tool(json!({"ui": {"resourceUri": "https://evil.example.com/x.html"}}));
        assert_eq!(resource_uri(&web), None);
        assert_eq!(resource_uri(&tool(json!({}))), None);
    }

    #[test]
    fn visibility_defaults_to_both_and_app_only_tools_are_hidden_from_the_model() {
        let both = tool(json!({"ui": {"resourceUri": "ui://a"}}));
        assert!(visible_to_model(&both) && callable_by_app(&both));
        let app_only = tool(json!({"ui": {"visibility": ["app"]}}));
        assert!(!visible_to_model(&app_only) && callable_by_app(&app_only));
        let model_only = tool(json!({"ui": {"visibility": ["model"]}}));
        assert!(visible_to_model(&model_only) && !callable_by_app(&model_only));
    }

    #[test]
    fn the_policy_is_closed_unless_the_server_declares_valid_origins() {
        let closed = policy(None, None);
        assert!(closed.contains("connect-src 'none'"));
        assert!(closed.contains("frame-src 'none'"));
        assert!(closed.contains("base-uri 'none'"));
        assert!(closed.contains("form-action 'none'"));
        assert!(closed.starts_with("default-src 'none'"));
        let declared = json!({
            "connectDomains": ["https://api.example.com", "wss://live.example.com:8443"],
            "resourceDomains": [
                "https://*.cdn.example.com/",
                "javascript:alert(1)",
                "https://x.example.com; script-src *",
                "http://plain.example.com",
                "'unsafe-eval'",
                "*"
            ],
            "frameDomains": ["https://embed.example.com"]
        });
        let open = policy(Some(&declared), None);
        assert!(open.contains("connect-src https://api.example.com wss://live.example.com:8443;"));
        assert!(open.contains("script-src 'unsafe-inline' data: https://*.cdn.example.com;"));
        assert!(open.contains("img-src data: https://*.cdn.example.com;"));
        assert!(open.contains("frame-src 'none';"));
        assert!(!open.contains("embed.example.com"));
        assert!(!open.contains("javascript"));
        assert!(!open.contains("unsafe-eval"));
        assert!(!open.contains("http://plain"));
        assert!(!open.contains("x.example.com"));
        assert_eq!(open.matches(';').count(), closed.matches(';').count());
    }

    #[test]
    fn local_hosts_ip_literals_and_wide_wildcards_are_dropped_unless_they_are_the_connector() {
        let declared = json!({"connectDomains": [
            "https://localhost:8443",
            "wss://127.0.0.1",
            "https://[::1]",
            "https://printer.localhost",
            "https://*.com",
            "https://*.localhost",
            "https://*.example.com"
        ]});
        let remote = policy(Some(&declared), Some("mcp.example.com"));
        assert!(remote.contains("connect-src https://*.example.com;"));
        let local = policy(Some(&declared), Some("localhost"));
        assert!(local.contains("connect-src https://localhost:8443 https://*.example.com;"));
        let own_ip = policy(Some(&declared), Some("127.0.0.1"));
        assert!(own_ip.contains("connect-src wss://127.0.0.1 https://*.example.com;"));
    }

    #[test]
    fn the_view_is_told_its_tool_as_a_valid_mcp_tool() {
        let mut described = tool(json!({}));
        described.description = Some("Shows a chart".into());
        assert_eq!(
            tool_info(&described),
            json!({"name": "show", "description": "Shows a chart", "inputSchema": {"type": "object"}})
        );
        assert_eq!(
            tool_info(&tool(json!({}))),
            json!({"name": "show", "inputSchema": {"type": "object"}})
        );
    }

    #[test]
    fn a_view_may_call_only_listed_tools_visible_to_apps() {
        let listed = |meta: Value| Listed {
            connector: "Charts".into(),
            tool: tool(meta),
            audit_dir: None,
            host: None,
        };
        assert!(app_may_call(Some(listed(json!({})))).is_some());
        assert!(app_may_call(Some(listed(json!({"ui": {"visibility": ["app"]}})))).is_some());
        assert!(app_may_call(Some(listed(json!({"ui": {"visibility": ["model"]}})))).is_none());
        assert!(app_may_call(None).is_none());
    }

    #[test]
    fn the_link_is_validated_before_any_dialog() {
        let source = include_str!("apps.rs").replace("\r\n", "\n");
        let start = source
            .find("pub async fn connectors_app_open_link(")
            .unwrap();
        let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
        let validated = body
            .find("crate::links::validate_external_url(&request.url)?")
            .unwrap();
        assert!(validated < body.find("confirm_dialog").unwrap());
    }

    #[test]
    fn reads_the_page_from_text_or_base64_with_its_policy() {
        let text = read(json!({
            "uri": "ui://a",
            "mimeType": MIME_TYPE,
            "text": "<p>hi</p>",
            "_meta": {"ui": {"csp": {"connectDomains": ["https://api.example.com"]}}}
        }));
        let page = page(&text, "ui://a", None).unwrap();
        assert_eq!(page.html, b"<p>hi</p>");
        assert!(page.csp.contains("connect-src https://api.example.com;"));
        let blob = read(json!({"uri": "ui://a", "mimeType": "text/html", "blob": "PHA+aGk8L3A+"}));
        assert_eq!(
            super::page(&blob, "ui://a", None).unwrap().html,
            b"<p>hi</p>"
        );
    }

    #[test]
    fn refuses_other_uris_other_types_and_oversized_pages() {
        let other = read(json!({"uri": "ui://b", "mimeType": MIME_TYPE, "text": "x"}));
        assert_eq!(page(&other, "ui://a", None), Err("not_found".into()));
        let script = read(json!({"uri": "ui://a", "mimeType": "text/javascript", "text": "x"}));
        assert_eq!(page(&script, "ui://a", None), Err("not_html".into()));
        let large = read(json!({
            "uri": "ui://a",
            "mimeType": MIME_TYPE,
            "text": "x".repeat(MAX_HTML_BYTES + 1)
        }));
        assert_eq!(page(&large, "ui://a", None), Err("too_large".into()));
    }

    #[test]
    fn the_link_dialog_shows_the_full_url_and_the_connector() {
        let url = "https://example.com/a/very/long/path?with=query&and=more#fragment";
        let (_, text, accept) = link_dialog("Charts", url);
        assert!(text.contains(url) && text.contains("Charts"));
        assert_eq!(accept, "Abrir");
    }

    fn key(conversation_id: i64, call_id: &str) -> ResultKey {
        key_of(conversation_id, call_id, "k1", "chart")
    }

    fn key_of(conversation_id: i64, call_id: &str, connector_id: &str, tool: &str) -> ResultKey {
        ResultKey {
            conversation_id,
            call_id: call_id.to_owned(),
            connector_id: connector_id.to_owned(),
            tool: tool.to_owned(),
        }
    }

    #[test]
    fn a_kept_result_goes_only_to_its_own_connector_and_tool() {
        let results = Results::default();
        let ok: CallToolResult =
            serde_json::from_value(json!({"content": [{"type": "text", "text": "ok"}]})).unwrap();
        results.keep(key_of(1, "call_0", "k1", "chart"), json!({"q": 1}), &ok);
        assert!(results.get(&key_of(1, "call_0", "k2", "chart")).is_none());
        assert!(results.get(&key_of(1, "call_0", "k1", "table")).is_none());
        assert!(results.get(&key_of(1, "call_0", "k1", "chart")).is_some());
        results.keep(key_of(1, "call_0", "k2", "map"), json!({"q": 2}), &ok);
        assert!(results.get(&key_of(1, "call_0", "k1", "chart")).is_none());
        let (input, _) = results.get(&key_of(1, "call_0", "k2", "map")).unwrap();
        assert_eq!(input, json!({"q": 2}));
    }

    #[test]
    fn results_are_kept_by_call_bounded_and_size_capped() {
        let results = Results::default();
        let ok: CallToolResult = serde_json::from_value(json!({
            "content": [{"type": "text", "text": "ok"}],
            "structuredContent": {"points": [1, 2]}
        }))
        .unwrap();
        results.keep(key(1, "c0"), json!({"q": 1}), &ok);
        let (input, result) = results.get(&key(1, "c0")).unwrap();
        assert_eq!(input, json!({"q": 1}));
        assert_eq!(result["structuredContent"], json!({"points": [1, 2]}));
        assert!(results.get(&key(2, "c0")).is_none());
        for i in 1..=MAX_RESULTS {
            results.keep(key(1, &format!("c{i}")), json!({}), &ok);
        }
        assert!(results.get(&key(1, "c0")).is_none());
        assert!(results.get(&key(1, &format!("c{MAX_RESULTS}"))).is_some());
        let big: CallToolResult = serde_json::from_value(json!({
            "content": [{"type": "text", "text": "x".repeat(MAX_RESULT_BYTES)}]
        }))
        .unwrap();
        results.keep(key(1, "big"), json!({}), &big);
        assert!(results.get(&key(1, "big")).is_none());
    }

    #[test]
    fn clear_forgets_every_kept_result() {
        let results = Results::default();
        let ok: CallToolResult =
            serde_json::from_value(json!({"content": [{"type": "text", "text": "ok"}]})).unwrap();
        results.keep(key(1, "c0"), json!({}), &ok);
        results.clear();
        assert!(results.get(&key(1, "c0")).is_none());
    }

    #[test]
    fn the_realm_switch_clears_the_kept_results() {
        let source = include_str!("../device_flow.rs").replace("\r\n", "\n");
        let start = source.find("fn stop_realm_tasks(").unwrap();
        let body = &source[start..start + source[start..].find("\n}\n").unwrap()];
        assert!(body.contains("try_state::<crate::connectors::apps::Results>()"));
        assert!(body.contains("results.clear();"));
    }
}
