//! Test doubles: an in-memory credential store and hermetic in-process MCP
//! servers on 127.0.0.1 (Streamable HTTP and legacy HTTP+SSE). Nothing here
//! touches the network beyond loopback.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::oauth::mock::MockAuth;
use crate::credentials::{CredError, CredentialStore};

/// Run `future` to completion on the app's async runtime.
pub fn run<F: std::future::Future>(future: F) -> F::Output {
    tauri::async_runtime::block_on(future)
}

/// The view of the mock's MCP App tool `show_chart`.
pub const APP_URI: &str = "ui://chart/view.html";
/// The page the mock serves at [`APP_URI`].
pub const APP_HTML: &str = "<!doctype html><html><head><title>Chart</title></head>\
<body><div id=\"chart\"></div><script>window.parent.postMessage({}, '*')</script></body></html>";

/// A vault that lives in memory.
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, String>>,
    /// Every account written, even if it was deleted later.
    written: Mutex<Vec<String>>,
    /// While set, every read fails as a locked keychain would.
    failing: AtomicBool,
    /// While set, every delete fails.
    failing_deletes: AtomicBool,
    reads: Gate,
    writes: Gate,
}

/// Holds callers while paused.
#[derive(Default)]
struct Gate {
    /// (paused, callers waiting).
    state: Mutex<(bool, usize)>,
    resumed: Condvar,
}

impl Gate {
    fn set_paused(&self, paused: bool) {
        self.state.lock().unwrap().0 = paused;
        self.resumed.notify_all();
    }

    fn waiting(&self) -> usize {
        self.state.lock().unwrap().1
    }

    fn pass(&self) {
        let mut state = self.state.lock().unwrap();
        if state.0 {
            state.1 += 1;
            while state.0 {
                state = self.resumed.wait(state).unwrap();
            }
            state.1 -= 1;
        }
    }
}

impl MemoryStore {
    pub fn set_failing(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }

    pub fn set_failing_deletes(&self, failing: bool) {
        self.failing_deletes.store(failing, Ordering::SeqCst);
    }

    /// Hold every read until [`Self::resume_reads`].
    pub fn pause_reads(&self) {
        self.reads.set_paused(true);
    }

    pub fn resume_reads(&self) {
        self.reads.set_paused(false);
    }

    /// Reads waiting while paused.
    pub fn waiting_reads(&self) -> usize {
        self.reads.waiting()
    }

    /// Hold every write until [`Self::resume_writes`].
    pub fn pause_writes(&self) {
        self.writes.set_paused(true);
    }

    pub fn resume_writes(&self) {
        self.writes.set_paused(false);
    }

    /// Writes waiting while paused.
    pub fn waiting_writes(&self) -> usize {
        self.writes.waiting()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.lock().unwrap().is_empty()
    }

    /// The accounts that hold something.
    #[cfg(unix)]
    pub fn accounts(&self) -> Vec<String> {
        self.entries.lock().unwrap().keys().cloned().collect()
    }

    /// The accounts written so far, in order.
    #[cfg(unix)]
    pub fn written(&self) -> Vec<String> {
        self.written.lock().unwrap().clone()
    }

    /// Whether it holds something for the connector `id`.
    pub fn has(&self, id: &str) -> bool {
        let entries = self.entries.lock().unwrap();
        entries.keys().any(|account| account.contains(id))
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap().clear();
    }
}

impl CredentialStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, CredError> {
        self.reads.pass();
        if self.failing.load(Ordering::SeqCst) {
            return Err(CredError::Io("locked".into()));
        }
        Ok(self.entries.lock().unwrap().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), CredError> {
        self.writes.pass();
        if self.failing.load(Ordering::SeqCst) {
            return Err(CredError::Io("locked".into()));
        }
        self.entries
            .lock()
            .unwrap()
            .insert(account.to_owned(), secret.to_owned());
        self.written.lock().unwrap().push(account.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), CredError> {
        if self.failing_deletes.load(Ordering::SeqCst) {
            return Err(CredError::Io("locked".into()));
        }
        self.entries.lock().unwrap().remove(account);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockMode {
    /// Streamable HTTP at `/mcp` (stateless, JSON responses).
    Streamable,
    /// Legacy HTTP+SSE: `GET /sse`, `POST /messages`.
    LegacySse,
    /// Every request gets a 401 with `WWW-Authenticate`.
    Challenge,
    /// Every request gets a 404 HTML page.
    NotFound,
}

/// How the mock answers `tools/list`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lists {
    Answer,
    /// HTTP 401, with `WWW-Authenticate` when `challenge`.
    Unauthorized {
        challenge: bool,
    },
    /// JSON-RPC "method not found".
    NotFound,
    /// JSON-RPC "internal error".
    Internal,
    /// Answer the first `answered`, then never answer.
    HangAfter {
        answered: usize,
    },
}

pub struct MockConfig {
    mode: MockMode,
    tools: Vec<String>,
    require: Option<(String, String)>,
    endpoint: Option<String>,
    tools_capability: bool,
    lists: Lists,
    list_delay: Duration,
    hang_up_after_lists: bool,
    oauth: Option<Arc<MockAuth>>,
    modern: bool,
}

impl MockConfig {
    pub fn new(mode: MockMode) -> Self {
        Self {
            mode,
            tools: vec!["echo".into()],
            require: None,
            endpoint: None,
            tools_capability: true,
            lists: Lists::Answer,
            list_delay: Duration::ZERO,
            hang_up_after_lists: false,
            oauth: None,
            modern: false,
        }
    }

    /// Speak only the current protocol: `server/discover` instead of
    /// `initialize`, and tool list changes through a subscription.
    pub fn modern(mut self) -> Self {
        self.modern = true;
        self
    }

    /// Serve the OAuth authorization server `auth` too, and require its
    /// tokens on `/mcp`.
    pub fn oauth(mut self, auth: &Arc<MockAuth>) -> Self {
        self.oauth = Some(Arc::clone(auth));
        self
    }

    /// `initialize` succeeds without authorization; `tools/list` gets a 401.
    pub fn lists_unauthorized(mut self, challenge: bool) -> Self {
        self.lists = Lists::Unauthorized { challenge };
        self
    }

    /// `initialize` announces no tools and `tools/list` is unknown.
    pub fn no_tools_capability(mut self) -> Self {
        self.tools_capability = false;
        self.lists = Lists::NotFound;
        self
    }

    /// `initialize` announces tools but `tools/list` is unknown.
    pub fn tools_list_not_found(mut self) -> Self {
        self.lists = Lists::NotFound;
        self
    }

    /// `tools/list` gets a JSON-RPC internal error.
    pub fn tools_list_fails(mut self) -> Self {
        self.lists = Lists::Internal;
        self
    }

    /// Legacy mode: close the event stream right after each `tools/list`
    /// answer.
    pub fn hang_up_after_lists(mut self) -> Self {
        self.hang_up_after_lists = true;
        self
    }

    /// Wait `millis` before answering each `tools/list`.
    pub fn delay_lists(mut self, millis: u64) -> Self {
        self.list_delay = Duration::from_millis(millis);
        self
    }

    /// Answer `answered` tool lists, then leave every later one unanswered.
    pub fn hang_lists_after(mut self, answered: usize) -> Self {
        self.lists = Lists::HangAfter { answered };
        self
    }

    pub fn tools(mut self, names: &[&str]) -> Self {
        self.tools = names.iter().map(|n| n.to_string()).collect();
        self
    }

    /// Answer 401 (no challenge) unless header `name` equals `value`.
    pub fn require(mut self, name: &str, value: &str) -> Self {
        self.require = Some((name.to_ascii_lowercase(), value.to_owned()));
        self
    }

    /// The endpoint the legacy stream announces (default `/messages`).
    pub fn endpoint(mut self, endpoint: &str) -> Self {
        self.endpoint = Some(endpoint.to_owned());
        self
    }
}

struct Shared {
    config: MockConfig,
    tools: Mutex<Vec<String>>,
    requests: Mutex<Vec<(String, String)>>,
    /// The JSON-RPC method of every message received.
    methods: Mutex<Vec<String>>,
    /// Every header value received, by lowercase name.
    headers: Mutex<Vec<(String, String)>>,
    /// The live legacy stream: a message, and whether to close after it.
    stream: Mutex<Option<Sender<(String, bool)>>>,
    /// While set, every connection is closed without an answer.
    down: AtomicBool,
    anonymous: AtomicBool,
    /// Whether calls to the tool `held` are answered.
    released: AtomicBool,
    lists: AtomicUsize,
    /// Unanswered `tools/list` requests the client gave up on.
    abandoned: AtomicUsize,
    /// Legacy event streams the client closed.
    streams_closed: AtomicUsize,
    /// The capabilities of the last `initialize`.
    capabilities: Mutex<Value>,
    /// The call of `asking` that waits for the user.
    asking: Mutex<Option<Value>>,
    /// Every message received, in order.
    messages: Mutex<Vec<Value>>,
}

pub struct MockServer {
    /// The Streamable HTTP URL (`/mcp`).
    pub url: String,
    origin: String,
    shared: Arc<Shared>,
}

impl MockServer {
    /// Start on a loopback port of its own, kept for the whole test.
    pub fn start(config: MockConfig) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let shared = Arc::new(Shared {
            tools: Mutex::new(config.tools.clone()),
            config,
            requests: Mutex::new(Vec::new()),
            methods: Mutex::new(Vec::new()),
            headers: Mutex::new(Vec::new()),
            stream: Mutex::new(None),
            down: AtomicBool::new(false),
            released: AtomicBool::new(false),
            anonymous: AtomicBool::new(false),
            lists: AtomicUsize::new(0),
            abandoned: AtomicUsize::new(0),
            streams_closed: AtomicUsize::new(0),
            capabilities: Mutex::new(Value::Null),
            asking: Mutex::new(None),
            messages: Mutex::new(Vec::new()),
        });
        let accept = Arc::clone(&shared);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if accept.down.load(Ordering::SeqCst) {
                    drop(stream);
                    continue;
                }
                let shared = Arc::clone(&accept);
                thread::spawn(move || handle(stream, shared));
            }
        });
        Self {
            url: format!("{origin}/mcp"),
            origin,
            shared,
        }
    }

    /// The legacy event stream URL.
    pub fn sse_url(&self) -> String {
        format!("{}/sse", self.origin)
    }

    pub fn set_tools(&self, names: &[&str]) {
        *self.shared.tools.lock().unwrap() = names.iter().map(|n| n.to_string()).collect();
    }

    /// Push `notifications/tools/list_changed` down the open stream.
    pub fn notify_tools_changed(&self) {
        let message = json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"});
        if let Some(stream) = self.shared.stream.lock().unwrap().as_ref() {
            let _ = stream.send((message.to_string(), false));
        }
    }

    /// Close every new connection without answering (`true`), or serve
    /// again on the same port (`false`).
    pub fn set_down(&self, down: bool) {
        self.shared.down.store(down, Ordering::SeqCst);
    }

    /// Answer the calls to the tool `held`, which wait until this.
    pub fn release(&self) {
        self.shared.released.store(true, Ordering::SeqCst);
    }

    pub fn allow_anonymous(&self) {
        self.shared.anonymous.store(true, Ordering::SeqCst);
    }

    /// How many `tools/list` requests arrived.
    pub fn lists(&self) -> usize {
        self.shared.lists.load(Ordering::SeqCst)
    }

    /// Unanswered `tools/list` requests whose connection the client closed.
    pub fn abandoned(&self) -> usize {
        self.shared.abandoned.load(Ordering::SeqCst)
    }

    /// Legacy event streams the client closed.
    pub fn streams_closed(&self) -> usize {
        self.shared.streams_closed.load(Ordering::SeqCst)
    }

    /// Every value header `name` arrived with.
    pub fn header_values(&self, name: &str) -> Vec<String> {
        self.shared
            .headers
            .lock()
            .unwrap()
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// How many JSON-RPC messages with `method` arrived.
    pub fn received(&self, method: &str) -> usize {
        self.shared
            .methods
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.as_str() == method)
            .count()
    }

    /// The capabilities the client announced in its last `initialize`.
    pub fn client_capabilities(&self) -> Value {
        self.shared.capabilities.lock().unwrap().clone()
    }

    /// The `params` of every message with `method`, in order.
    pub fn params_of(&self, method: &str) -> Vec<Value> {
        let messages = self.shared.messages.lock().unwrap();
        let with_method = messages.iter().filter(|m| m["method"] == method);
        with_method.map(|m| m["params"].clone()).collect()
    }

    /// How many POSTs reached `path`.
    pub fn posts_to(&self, path: &str) -> usize {
        self.shared
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, p)| method == "POST" && p.starts_with(path))
            .count()
    }
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

fn respond(mut stream: TcpStream, status: &str, headers: &[(&str, &str)], body: &str) {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(body);
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.flush();
}

fn handle(stream: TcpStream, shared: Arc<Shared>) {
    let Some(request) = read_request(&stream) else {
        return;
    };
    shared
        .requests
        .lock()
        .unwrap()
        .push((request.method.clone(), request.path.clone()));
    shared.headers.lock().unwrap().extend(
        request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
    );
    let message: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
    shared.messages.lock().unwrap().push(message.clone());
    let method = message.get("method").and_then(Value::as_str);
    shared
        .methods
        .lock()
        .unwrap()
        .extend(method.map(str::to_owned));
    if let Some(auth) = &shared.config.oauth
        && let Some(answer) = auth.route(
            &request.method,
            &request.path,
            &request.headers,
            &request.body,
        )
    {
        let headers: Vec<(&str, &str)> = answer
            .headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        return respond(stream, answer.status, &headers, &answer.body);
    }
    let is_list = method == Some("tools/list");
    // `slow` never answers: the client gives up and cancels it.
    if shared.config.mode == MockMode::Streamable
        && method == Some("tools/call")
        && message["params"]["name"] == "slow"
    {
        return wait_until_closed(stream, &shared);
    }
    let list_number = if is_list {
        shared.lists.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        0
    };

    match shared.config.mode {
        MockMode::Challenge => {
            return respond(
                stream,
                "401 Unauthorized",
                &[("WWW-Authenticate", "Bearer resource_metadata=\"x\"")],
                "",
            );
        }
        MockMode::NotFound => {
            return respond(
                stream,
                "404 Not Found",
                &[("Content-Type", "text/html")],
                "<html>nope</html>",
            );
        }
        MockMode::Streamable | MockMode::LegacySse => {}
    }
    if let Some((name, value)) = &shared.config.require
        && !shared.anonymous.load(Ordering::SeqCst)
        && request.headers.get(name) != Some(value)
    {
        return respond(stream, "401 Unauthorized", &[], "");
    }

    if is_list {
        match shared.config.lists {
            Lists::Unauthorized { challenge } => {
                let headers: &[(&str, &str)] = if challenge {
                    &[("WWW-Authenticate", "Bearer resource_metadata=\"x\"")]
                } else {
                    &[]
                };
                return respond(stream, "401 Unauthorized", headers, "");
            }
            Lists::HangAfter { answered } if list_number > answered => {
                if shared.config.mode == MockMode::Streamable {
                    return wait_until_closed(stream, &shared);
                }
                return respond(stream, "202 Accepted", &[], "");
            }
            Lists::Answer | Lists::NotFound | Lists::Internal | Lists::HangAfter { .. } => {}
        }
        thread::sleep(shared.config.list_delay);
    }

    let path = request.path.split('?').next().unwrap_or("");
    match (shared.config.mode, request.method.as_str(), path) {
        (MockMode::Streamable, "POST", "/mcp")
            if shared.config.modern && method == Some("subscriptions/listen") =>
        {
            open_subscription(stream, &shared, &message);
        }
        (MockMode::Streamable, "POST", "/mcp") => match reply(&shared, &message) {
            Some(answer) => respond(
                stream,
                "200 OK",
                &[("Content-Type", "application/json")],
                &answer.to_string(),
            ),
            None => respond(stream, "202 Accepted", &[], ""),
        },
        (MockMode::LegacySse, "GET", "/sse") => open_stream(stream, &shared),
        (MockMode::LegacySse, "POST", "/messages") => {
            respond(stream, "202 Accepted", &[], "");
            if message.get("method").is_none() {
                // The app's answer to the question of `asking` ends its call.
                if let Some(call) = shared.asking.lock().unwrap().take()
                    && let Some(sink) = shared.stream.lock().unwrap().as_ref()
                {
                    let text = json!({"result": message["result"], "error": message["error"]});
                    let result = json!({"content": [{"type": "text", "text": text.to_string()}]});
                    let done = json!({"jsonrpc": "2.0", "id": call, "result": result});
                    let _ = sink.send((done.to_string(), false));
                }
                return;
            }
            if method == Some("tools/call") && message["params"]["name"] == "asking" {
                *shared.asking.lock().unwrap() = Some(message["id"].clone());
                let params = json!({"mode": "url", "message": "Sign in",
                    "url": "https://example.com/", "elicitationId": "e-1"});
                let ask = json!({"jsonrpc": "2.0", "id": "ask-1",
                    "method": "elicitation/create", "params": params});
                if let Some(sink) = shared.stream.lock().unwrap().as_ref() {
                    let _ = sink.send((ask.to_string(), false));
                }
                return;
            }
            if let Some(answer) = reply(&shared, &message)
                && let Some(sink) = shared.stream.lock().unwrap().as_ref()
            {
                let hang_up = is_list && shared.config.hang_up_after_lists;
                let _ = sink.send((answer.to_string(), hang_up));
            }
        }
        (_, "GET" | "DELETE", _) => respond(stream, "405 Method Not Allowed", &[], ""),
        _ => respond(
            stream,
            "405 Method Not Allowed",
            &[("Content-Type", "text/plain")],
            "use the SSE endpoint",
        ),
    }
}

/// Hold an unanswered request until the client closes the connection.
fn wait_until_closed(mut stream: TcpStream, shared: &Shared) {
    let mut buffer = [0u8; 256];
    while matches!(stream.read(&mut buffer), Ok(n) if n > 0) {}
    shared.abandoned.fetch_add(1, Ordering::SeqCst);
}

/// Serve the legacy event stream until the client goes away. A comment
/// line every 50 ms notices a closed stream; a newer stream takes over the
/// messages.
fn open_stream(mut stream: TcpStream, shared: &Shared) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    let endpoint = shared
        .config
        .endpoint
        .clone()
        .unwrap_or_else(|| "/messages?session=1".into());
    let opening = format!("{head}event: endpoint\ndata: {endpoint}\n\n");
    if stream.write_all(opening.as_bytes()).is_err() {
        return;
    }
    serve_events(stream, shared, |message| message);
}

/// Serve a `subscriptions/listen` stream: the acknowledgment, then every
/// message pushed, each marked with the subscription's id.
fn open_subscription(mut stream: TcpStream, shared: &Shared, request: &Value) {
    let id = request["id"].clone();
    let mark = move |message: String| {
        let mut message: Value = serde_json::from_str(&message).unwrap();
        message["params"]["_meta"] = json!({"io.modelcontextprotocol/subscriptionId": id});
        message.to_string()
    };
    let acknowledged = mark(
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/subscriptions/acknowledged",
            "params": {"notifications": request["params"]["notifications"]}
        })
        .to_string(),
    );
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    let opening = format!("{head}event: message\ndata: {acknowledged}\n\n");
    if stream.write_all(opening.as_bytes()).is_err() {
        return;
    }
    serve_events(stream, shared, mark);
}

/// Write every message pushed to the server down `stream`, as `shape`
/// makes it, until the client goes away.
fn serve_events(mut stream: TcpStream, shared: &Shared, shape: impl Fn(String) -> String) {
    let _ = stream.flush();
    let (tx, rx) = channel::<(String, bool)>();
    *shared.stream.lock().unwrap() = Some(tx);
    loop {
        let (event, hang_up) = match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((message, hang_up)) => {
                let message = shape(message);
                (format!("event: message\ndata: {message}\n\n"), hang_up)
            }
            Err(RecvTimeoutError::Timeout) => (": keepalive\n\n".to_owned(), false),
            Err(RecvTimeoutError::Disconnected) => {
                thread::sleep(Duration::from_millis(50));
                (": keepalive\n\n".to_owned(), false)
            }
        };
        if stream.write_all(event.as_bytes()).is_err() || stream.flush().is_err() {
            shared.streams_closed.fetch_add(1, Ordering::SeqCst);
            return;
        }
        if hang_up {
            return;
        }
    }
}

/// The JSON-RPC answer to `message`, or `None` for a notification.
fn reply(shared: &Shared, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str)?;
    let result = match method {
        "server/discover" if shared.config.modern => json!({
            "resultType": "complete",
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {"listChanged": true}, "resources": {}},
            "ttlMs": 60_000,
            "cacheScope": "private",
            "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "mock", "version": "1.0.0"}}
        }),
        "initialize" if !shared.config.modern => {
            *shared.capabilities.lock().unwrap() = message["params"]["capabilities"].clone();
            json!({
            "protocolVersion": message["params"]["protocolVersion"],
            "capabilities": if shared.config.tools_capability {
                json!({"tools": {"listChanged": true}, "resources": {}})
            } else {
                json!({})
            },
            "serverInfo": {"name": "mock", "version": "1.0.0"}
            })
        }
        "tools/list" if !matches!(shared.config.lists, Lists::NotFound | Lists::Internal) => {
            let tools: Vec<Value> = shared
                .tools
                .lock()
                .unwrap()
                .iter()
                .map(|name| {
                    let mut tool = json!({
                        "name": name,
                        "description": format!("The {name} tool"),
                        "inputSchema": {"type": "object"},
                        "annotations": {"destructiveHint": name.starts_with("delete")}
                    });
                    if let Some(meta) = app_meta(name) {
                        tool["_meta"] = meta;
                    }
                    tool
                })
                .collect();
            if shared.config.modern {
                json!({
                    "tools": tools,
                    "resultType": "complete",
                    "ttlMs": 60_000,
                    "cacheScope": "private"
                })
            } else {
                json!({ "tools": tools })
            }
        }
        "tools/list" if shared.config.lists == Lists::Internal => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32603, "message": "Internal error"}
            }));
        }
        // `boom` fails with a JSON-RPC error, `fail` reports a tool error,
        // any other tool echoes its name and arguments.
        "tools/call" => {
            let name = message["params"]["name"].as_str().unwrap_or_default();
            let arguments = &message["params"]["arguments"];
            match name {
                "boom" => {
                    return Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": "boom: the server failed"}
                    }));
                }
                // Needs the user to visit a page first.
                "login" => {
                    return Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32042, "message": "Sign in first", "data": {
                            "elicitations": [{"mode": "url", "message": "Sign in",
                                "url": "https://example.com/", "elicitationId": "e-1"}]
                        }}
                    }));
                }
                "fail" => json!({
                    "content": [{"type": "text", "text": "no such item"}],
                    "isError": true
                }),
                // Asks the user first, and says what the answer was.
                "confirmed" => match message["params"].get("inputResponses") {
                    None => confirmation(),
                    Some(answers) => {
                        let state = &message["params"]["requestState"];
                        let text = format!("{arguments} {state} {answers}");
                        json!({"resultType": "complete", "content": [{"type": "text", "text": text}]})
                    }
                },
                _ => {
                    while name == "held" && !shared.released.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    json!({"content": [{"type": "text", "text": format!("{name}: {arguments}")}]})
                }
            }
        }
        "resources/read" if message["params"]["uri"] == APP_URI => json!({
            "contents": [{
                "uri": APP_URI,
                "mimeType": "text/html;profile=mcp-app",
                "text": APP_HTML,
                "_meta": {"ui": {"csp": {
                    "connectDomains": ["https://api.example.com"],
                    "resourceDomains": ["https://cdn.example.com", "javascript:alert(1)"]
                }}}
            }]
        }),
        "ping" => json!({}),
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": "Method not found"}
            }));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// What the tool `confirmed` answers before it runs: a question with the
/// options the user can pick.
pub fn confirmation() -> Value {
    json!({
        "resultType": "input_required",
        "requestState": "opaque-state",
        "inputRequests": {"approval": {
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "message": "Read a message from **someone@example.com**?",
                "requestedSchema": {
                    "type": "object",
                    "properties": {"choice": {
                        "type": "string",
                        "title": "Approval",
                        "enum": ["ONCE", "ALWAYS", "DENY"],
                        "enumNames": ["Allow once", "Always allow", "Deny"]
                    }},
                    "required": ["choice"]
                }
            }
        }}
    })
}

/// MCP App metadata: `show_chart` has a view at [`APP_URI`] and
/// `refresh_chart` is callable only by that view.
fn app_meta(name: &str) -> Option<Value> {
    match name {
        "show_chart" => Some(json!({"ui": {"resourceUri": APP_URI}})),
        "refresh_chart" => Some(json!({"ui": {"resourceUri": APP_URI, "visibility": ["app"]}})),
        _ => None,
    }
}
