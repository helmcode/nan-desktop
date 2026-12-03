//! Helpers shared by the native host tests (`mod`, `ipc`, `relay`).

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};

use super::framing;

/// A native host token (64 hex characters) for tests.
pub(crate) const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A `hello` from the extension at protocol version `v`, with `token` when given.
pub(crate) fn hello(v: u32, token: Option<&str>) -> Value {
    let mut value = json!({"v": v, "type": "hello", "ext_version": "0.1.0", "browser": "chrome"});
    if let Some(token) = token {
        value["token"] = json!(token);
    }
    value
}

/// Say `hello` with `token` on `stream` and return the answer (`None`:
/// closed without one).
pub(crate) async fn handshake_over<S>(stream: &mut S, token: &str) -> Option<Value>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let hello = hello(1, Some(token));
    framing::write_payload(
        stream,
        &serde_json::to_vec(&hello).unwrap(),
        framing::MAX_FRAME,
    )
    .await
    .unwrap();
    framing::read_payload(stream, framing::MAX_FRAME)
        .await
        .ok()
        .flatten()
        .map(|payload| serde_json::from_slice(&payload).unwrap())
}

/// Connect to the Unix socket `endpoint` and run [`handshake_over`].
#[cfg(unix)]
pub(crate) async fn handshake(endpoint: &str, token: &str) -> Option<Value> {
    let mut stream = tokio::net::UnixStream::connect(endpoint).await.unwrap();
    handshake_over(&mut stream, token).await
}

/// The `connection.json` at `file` once it holds a token other than
/// `previous`.
pub(crate) async fn published(
    file: &std::path::Path,
    previous: Option<&str>,
) -> super::ipc::ConnectionInfo {
    for _ in 0..400 {
        if let Ok(bytes) = std::fs::read(file)
            && let Ok(info) = serde_json::from_slice::<super::ipc::ConnectionInfo>(&bytes)
            && Some(info.token.as_str()) != previous
        {
            return info;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("connection.json was not (re)published");
}
