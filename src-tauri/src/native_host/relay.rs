//! Relay mode (SPEC §4.1, D01): Chrome launches this same executable as
//! its native messaging host, with the caller's origin
//! (`chrome-extension://<id>/`) as the first argument. The relay checks the
//! origin, connects to the running app's IPC server, injects the token into
//! the extension's `hello` (D02: the extension never sees it) and then
//! forwards frames both ways, splitting app → Chrome messages above 1 MiB
//! into `chunk`s. It never starts Tauri, never opens a window and holds no
//! state: when either side closes, it exits.
//!
//! No app running: it answers `welcome{error: "app_not_running"}` and
//! exits (the extension retries with backoff; F1 never launches the app).

use std::ffi::OsStr;
use std::future::Future;

use futures_util::future::select;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::framing::{self, MAX_FRAME, MAX_TO_CHROME};
use super::ipc::ConnectionInfo;
use super::protocol::{self, Message, WelcomeError};
use super::{Paths, allowed_origins};

/// Chrome's prefix for an extension origin argument.
const ORIGIN_PREFIX: &str = "chrome-extension://";

/// Relay entry point, before anything else in `main`: `None` when this is
/// not a native host launch (start the app), else the exit code.
pub fn main(first_arg: Option<&OsStr>) -> Option<i32> {
    let origin = first_arg?.to_str().unwrap_or_default();
    if !origin.starts_with(ORIGIN_PREFIX) {
        return None;
    }
    if !origin_allowed(origin, &allowed_origins()) {
        return Some(1);
    }
    Some(run(Paths::resolve()))
}

/// Only an exact allowed origin (Chrome passes `chrome-extension://<id>/`).
pub fn origin_allowed(origin: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|allowed| allowed == origin)
}

fn run(paths: Option<Paths>) -> i32 {
    // Tokio's stdin/stdout run the blocking std reads on their own threads:
    // a synchronous read on Chrome's stdin pipe can never block a write to
    // its stdout (Windows serializes sync I/O on one pipe handle pair).
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return 1;
    };
    let code = runtime.block_on(relay(
        tokio::io::stdin(),
        tokio::io::stdout(),
        connect_app(paths),
    ));
    // The stdin reader thread may still be blocked in read(): do not wait.
    runtime.shutdown_background();
    code
}

/// Relay one session between Chrome (`chrome_in`/`chrome_out`) and the
/// app (`connect` yields the IPC stream and its token, `None` when the app
/// is not running). Returns the exit code.
pub async fn relay<CI, CO, A, C>(mut chrome_in: CI, mut chrome_out: CO, connect: C) -> i32
where
    CI: AsyncRead + Unpin,
    CO: AsyncWrite + Unpin,
    A: AsyncRead + AsyncWrite + Unpin,
    C: Future<Output = Option<(A, String)>>,
{
    let Ok(Some(first)) = framing::read_payload(&mut chrome_in, MAX_FRAME).await else {
        return 0;
    };
    let Some(mut hello) = serde_json::from_slice::<Value>(&first)
        .ok()
        .filter(|v| v.get("type").and_then(Value::as_str) == Some("hello"))
    else {
        return 1;
    };
    let Some((app, token)) = connect.await else {
        let answer = protocol::encode(&Message::welcome_error(WelcomeError::AppNotRunning));
        let _ = framing::write_payload(&mut chrome_out, &answer, MAX_TO_CHROME).await;
        return 0;
    };
    // D02: whatever token the extension sent is replaced.
    hello["token"] = Value::String(token);
    let (mut app_in, mut app_out) = tokio::io::split(app);
    let Ok(hello) = serde_json::to_vec(&hello) else {
        return 1;
    };
    if framing::write_payload(&mut app_out, &hello, MAX_FRAME)
        .await
        .is_err()
    {
        return 0;
    }
    // Chrome → app: already framed, copied as is (the app enforces the
    // limits). App → Chrome: re-framed, chunked above 1 MiB.
    let upstream = Box::pin(tokio::io::copy(&mut chrome_in, &mut app_out));
    let downstream = Box::pin(async {
        let mut next_chunk = 0u64;
        while let Ok(Some(payload)) = framing::read_payload(&mut app_in, MAX_FRAME).await {
            next_chunk += 1;
            for part in framing::payloads_for_chrome(payload, &format!("relay-{next_chunk}")) {
                if framing::write_payload(&mut chrome_out, &part, MAX_TO_CHROME)
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    });
    select(upstream, downstream).await;
    0
}

/// `connection.json`, when the app published one.
fn read_connection(paths: &Paths) -> Option<ConnectionInfo> {
    let raw = std::fs::read(paths.connection_file()).ok()?;
    serde_json::from_slice(&raw).ok()
}

#[cfg(unix)]
async fn connect_app(paths: Option<Paths>) -> Option<(tokio::net::UnixStream, String)> {
    let info = read_connection(&paths?)?;
    let stream = tokio::net::UnixStream::connect(&info.endpoint).await.ok()?;
    // Only an app running as this same user.
    if stream.peer_cred().ok()?.uid() != super::ipc::platform::euid() {
        return None;
    }
    Some((stream, info.token))
}

#[cfg(windows)]
async fn connect_app(
    paths: Option<Paths>,
) -> Option<(tokio::net::windows::named_pipe::NamedPipeClient, String)> {
    use tokio::net::windows::named_pipe::ClientOptions;
    /// `ERROR_PIPE_BUSY`: every server instance is taken for a moment.
    const PIPE_BUSY: i32 = 231;
    let info = read_connection(&paths?)?;
    for _ in 0..20 {
        match ClientOptions::new().open(&info.endpoint) {
            Ok(client) => return Some((client, info.token)),
            Err(err) if err.raw_os_error() == Some(PIPE_BUSY) => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Err(_) => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::DuplexStream;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tauri::async_runtime::block_on(future)
    }

    fn frame(value: Value) -> Vec<u8> {
        framing::encode(&serde_json::to_vec(&value).unwrap(), MAX_FRAME).unwrap()
    }

    fn hello() -> Value {
        json!({"v": 1, "type": "hello", "ext_version": "0.1.0", "browser": "chrome"})
    }

    async fn recv(stream: &mut DuplexStream) -> Option<Value> {
        framing::read_payload(stream, MAX_FRAME)
            .await
            .unwrap()
            .map(|p| serde_json::from_slice(&p).unwrap())
    }

    #[test]
    fn only_extension_origins_start_the_relay_and_only_allowed_ones_pass() {
        assert_eq!(main(None), None);
        assert_eq!(main(Some(OsStr::new("--some-flag"))), None);
        assert_eq!(
            main(Some(OsStr::new(
                "chrome-extension://notallowedxxxxxxxxxxxxxxxxxxxxxx/"
            ))),
            Some(1)
        );
        let allowed = vec![format!("{ORIGIN_PREFIX}{}/", "a".repeat(32))];
        assert!(origin_allowed(&allowed[0], &allowed));
        // Exact match only: no prefix, suffix or missing slash.
        assert!(!origin_allowed(
            &allowed[0][..allowed[0].len() - 1],
            &allowed
        ));
        assert!(!origin_allowed(&format!("{}x", allowed[0]), &allowed));
        assert!(!origin_allowed("", &allowed));
    }

    #[test]
    fn without_a_running_app_the_extension_is_told_so() {
        let (mut chrome, relay_side) = tokio::io::duplex(1 << 16);
        let (chrome_in, chrome_out) = tokio::io::split(relay_side);
        block_on(async {
            use tokio::io::AsyncWriteExt as _;
            chrome.write_all(&frame(hello())).await.unwrap();
            let none = async { None::<(DuplexStream, String)> };
            assert_eq!(relay(chrome_in, chrome_out, none).await, 0);
            assert_eq!(
                recv(&mut chrome).await,
                Some(json!({"v": 1, "type": "welcome", "error": "app_not_running"}))
            );
        });
    }

    #[test]
    fn a_first_message_that_is_not_hello_never_reaches_the_app() {
        let (mut chrome, relay_side) = tokio::io::duplex(1 << 16);
        let (chrome_in, chrome_out) = tokio::io::split(relay_side);
        block_on(async {
            use tokio::io::AsyncWriteExt as _;
            chrome
                .write_all(&frame(json!({"v": 1, "type": "ping"})))
                .await
                .unwrap();
            let unreachable = async { panic!("connected to the app") };
            let code = relay::<_, _, DuplexStream, _>(chrome_in, chrome_out, unreachable).await;
            assert_eq!(code, 1);
        });
    }

    #[test]
    fn the_token_is_injected_and_frames_flow_both_ways_with_chunking() {
        let (mut chrome, relay_chrome) = tokio::io::duplex(1 << 16);
        let (mut app, relay_app) = tokio::io::duplex(1 << 16);
        let (chrome_in, chrome_out) = tokio::io::split(relay_chrome);
        block_on(async {
            use tokio::io::AsyncWriteExt as _;
            let connect = async { Some((relay_app, "the-token".to_string())) };
            let running = tauri::async_runtime::spawn(relay(chrome_in, chrome_out, connect));
            // The extension's own token (if any) is replaced.
            let mut sent = hello();
            sent["token"] = json!("forged");
            chrome.write_all(&frame(sent)).await.unwrap();
            let mut expected = hello();
            expected["token"] = json!("the-token");
            assert_eq!(recv(&mut app).await, Some(expected));
            // Chrome → app, unchanged.
            chrome
                .write_all(&frame(json!({"v": 1, "type": "ping", "id": "1"})))
                .await
                .unwrap();
            assert_eq!(
                recv(&mut app).await,
                Some(json!({"v": 1, "type": "ping", "id": "1"}))
            );
            // App → Chrome above 1 MiB arrives as chunks that each fit.
            let big = json!({"v": 1, "type": "event", "event": "x", "data": "y".repeat(3 << 20)});
            let big_bytes = serde_json::to_vec(&big).unwrap();
            app.write_all(&framing::encode(&big_bytes, MAX_FRAME).unwrap())
                .await
                .unwrap();
            let mut chunks = protocol::Reassembler::default();
            let whole = loop {
                let raw = framing::read_payload(&mut chrome, MAX_TO_CHROME)
                    .await
                    .unwrap()
                    .unwrap();
                let protocol::Body::Chunk {
                    id,
                    seq,
                    last,
                    data,
                } = protocol::decode(&raw).unwrap().body
                else {
                    panic!("expected a chunk");
                };
                if let Some(whole) = chunks.push(&id, seq, last, &data).unwrap() {
                    break whole;
                }
            };
            assert_eq!(whole, big_bytes);
            // The app closing ends the relay.
            drop(app);
            assert_eq!(running.await.unwrap(), 0);
        });
    }

    #[cfg(unix)]
    #[test]
    fn the_relay_reaches_a_real_app_listener_through_connection_json() {
        use std::sync::Arc;
        let base = tempfile::Builder::new()
            .prefix("nh")
            .tempdir_in("/tmp")
            .unwrap();
        let paths = Paths::under(base.path());
        let token = super::super::ipc::new_token().unwrap();
        let hub = Arc::new(super::super::ipc::Hub::new(
            token,
            "0.2.16".into(),
            None,
            Arc::new(Default::default),
        ));
        let (mut chrome, relay_side) = tokio::io::duplex(1 << 16);
        let (chrome_in, chrome_out) = tokio::io::split(relay_side);
        block_on(async {
            use tokio::io::AsyncWriteExt as _;
            let server = tauri::async_runtime::spawn(super::super::ipc::listen(
                Arc::clone(&hub),
                paths.dir.clone(),
            ));
            for _ in 0..200 {
                if paths.connection_file().exists() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            let running =
                tauri::async_runtime::spawn(relay(chrome_in, chrome_out, connect_app(Some(paths))));
            // No token from the extension: the relay supplies it.
            chrome.write_all(&frame(hello())).await.unwrap();
            assert_eq!(
                recv(&mut chrome).await,
                Some(json!({"v": 1, "type": "welcome", "app_version": "0.2.16"}))
            );
            assert!(matches!(
                hub.status(),
                super::super::ExtensionStatus::Connected { .. }
            ));
            drop(chrome);
            assert_eq!(running.await.unwrap(), 0);
            server.abort();
        });
    }

    #[test]
    fn a_missing_connection_file_means_the_app_is_not_running() {
        let base = tempfile::tempdir().unwrap();
        assert!(block_on(connect_app(Some(Paths::under(base.path())))).is_none());
        assert!(block_on(connect_app(None)).is_none());
    }
}
