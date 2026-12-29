//! The redirect target of an authorization: an HTTP listener on an
//! ephemeral loopback port that waits for the browser to come back.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};

const CALLBACK_PATH: &str = "/callback";
/// Longest a connection may take to send its request line and headers.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REQUEST: usize = 16 * 1024;
/// Connections read at once; further ones are closed unread.
const MAX_CONNECTIONS: usize = 8;
/// Longest OAuth error code passed on to the app.
const MAX_ERROR: usize = 64;

pub struct Loopback {
    listener: TcpListener,
    port: u16,
}

/// The browser came back to the redirect URI with the expected `state`.
pub enum Callback {
    /// The full redirect URL, with `code`.
    Code { url: String, stream: TcpStream },
    /// The authorization server sent `error` (the user refused, or it did):
    /// its code when it is a plain OAuth error code, otherwise `error`.
    Denied { error: String, stream: TcpStream },
}

/// What the browser shows once the app has the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Done,
    Failed,
}

impl Loopback {
    pub async fn bind() -> std::io::Result<Self> {
        Self::at_port(0).await
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub async fn at_port(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}{CALLBACK_PATH}", self.port)
    }

    /// Wait for the redirect that carries `state`. Other paths get a 404
    /// and a wrong or missing `state` a 400; waiting goes on. `None` when
    /// the listener fails.
    pub async fn wait(self, state: &str) -> Option<Callback> {
        let (sender, mut requests) = mpsc::unbounded_channel();
        let reading = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        loop {
            tokio::select! {
                accepted = self.listener.accept() => {
                    let (stream, _) = accepted.ok()?;
                    let Ok(permit) = Arc::clone(&reading).try_acquire_owned() else {
                        continue;
                    };
                    let sender = sender.clone();
                    tauri::async_runtime::spawn(async move {
                        let request = read_target(stream).await;
                        drop(permit);
                        if let Some(request) = request {
                            let _ = sender.send(request);
                        }
                    });
                }
                Some((target, stream)) = requests.recv() => {
                    match self.classify(&target, state) {
                        Ok(Answer::Code(url)) => return Some(Callback::Code { url, stream }),
                        Ok(Answer::Denied(error)) => return Some(Callback::Denied { error, stream }),
                        Err(status) => reply(stream, status, "").await,
                    }
                }
            }
        }
    }

    fn classify(&self, target: &str, state: &str) -> Result<Answer, &'static str> {
        let url = reqwest::Url::parse(&format!("http://127.0.0.1:{}{target}", self.port))
            .map_err(|_| "400 Bad Request")?;
        if url.path() != CALLBACK_PATH {
            return Err("404 Not Found");
        }
        let param = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        if param("state").as_deref() != Some(state) {
            return Err("400 Bad Request");
        }
        if let Some(error) = param("error") {
            return Ok(Answer::Denied(error_code(error)));
        }
        if param("code").is_some() {
            return Ok(Answer::Code(url.to_string()));
        }
        Err("400 Bad Request")
    }
}

enum Answer {
    Code(String),
    Denied(String),
}

/// `error` as an OAuth error code (lowercase letters and `_`), or
/// `"error"` when the server sent anything else.
fn error_code(error: String) -> String {
    let plain = !error.is_empty()
        && error.len() <= MAX_ERROR
        && error.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    if plain { error } else { "error".into() }
}

/// The target of a `GET` request, read within [`READ_TIMEOUT`].
async fn read_target(mut stream: TcpStream) -> Option<(String, TcpStream)> {
    let mut buffer = Vec::new();
    let read = async {
        let mut chunk = [0u8; 1024];
        while !buffer.windows(4).any(|w| w == b"\r\n\r\n") && buffer.len() < MAX_REQUEST {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buffer.extend_from_slice(&chunk[..n]);
        }
        Some(())
    };
    tokio::time::timeout(READ_TIMEOUT, read).await.ok()??;
    let head = String::from_utf8_lossy(&buffer);
    let mut parts = head.lines().next()?.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?.to_owned();
    Some((target, stream))
}

/// Answer the browser and close the connection.
pub async fn finish(stream: TcpStream, page: Page) {
    let message = match page {
        Page::Done => "Done, you can go back to the app.",
        Page::Failed => "Authorization did not finish. You can go back to the app.",
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Helmcode</title></head>\
         <body style=\"font-family:system-ui,sans-serif;margin:4rem;text-align:center\">\
         <p>{message}</p></body></html>"
    );
    reply(stream, "200 OK", &body).await;
}

async fn reply(mut stream: TcpStream, status: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::test_support::run;

    async fn get(port: u16, target: &str) -> String {
        try_get(port, target).await.unwrap()
    }

    /// `get` that gives up on a connection closed without an answer.
    async fn try_get(port: u16, target: &str) -> Option<String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.ok()?;
        Some(answer)
    }

    #[test]
    fn only_the_callback_with_the_right_state_ends_the_wait() {
        run(async {
            let loopback = Loopback::bind().await.unwrap();
            let port = loopback.port;
            assert_eq!(
                loopback.redirect_uri(),
                format!("http://127.0.0.1:{port}/callback")
            );
            let waiting = tauri::async_runtime::spawn(async move {
                match loopback.wait("s1").await {
                    Some(Callback::Code { url, stream }) => {
                        finish(stream, Page::Done).await;
                        url
                    }
                    _ => String::new(),
                }
            });
            assert!(get(port, "/favicon.ico").await.starts_with("HTTP/1.1 404"));
            assert!(
                get(port, "/callback?code=c&state=bad")
                    .await
                    .starts_with("HTTP/1.1 400")
            );
            let page = get(port, "/callback?code=c&state=s1").await;
            assert!(page.contains("Done, you can go back to the app."));
            let url = waiting.await.unwrap();
            assert!(url.contains("code=c"));
        });
    }

    #[test]
    fn an_error_from_the_server_is_a_denial_with_its_code() {
        let cases = [
            ("access_denied", "access_denied"),
            ("invalid_request", "invalid_request"),
            ("%3Cb%3Ebad%3C%2Fb%3E", "error"),
        ];
        for (sent, code) in cases {
            run(async {
                let loopback = Loopback::bind().await.unwrap();
                let port = loopback.port;
                let waiting = tauri::async_runtime::spawn(async move {
                    match loopback.wait("s1").await {
                        Some(Callback::Denied { error, stream }) => {
                            finish(stream, Page::Failed).await;
                            Some(error)
                        }
                        _ => None,
                    }
                });
                let page = get(port, &format!("/callback?error={sent}&state=s1")).await;
                assert!(page.contains("did not finish"));
                assert_eq!(waiting.await.unwrap().as_deref(), Some(code));
            });
        }
    }

    #[test]
    fn connections_beyond_the_limit_are_closed_unread() {
        run(async {
            let loopback = Loopback::bind().await.unwrap();
            let port = loopback.port;
            let waiting = tauri::async_runtime::spawn(async move {
                match loopback.wait("s1").await {
                    Some(Callback::Code { stream, .. }) => {
                        finish(stream, Page::Done).await;
                        true
                    }
                    _ => false,
                }
            });
            let mut idle = Vec::new();
            for _ in 0..MAX_CONNECTIONS {
                idle.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
            }
            let mut extra = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let mut answer = Vec::new();
            let closed =
                tokio::time::timeout(Duration::from_secs(5), extra.read_to_end(&mut answer)).await;
            assert!(matches!(closed, Ok(Ok(0)) | Ok(Err(_))), "{closed:?}");
            drop(idle);
            let mut ended = false;
            for _ in 0..50 {
                let answer = try_get(port, "/callback?code=c&state=s1").await;
                if answer.is_some_and(|page| page.contains("Done")) {
                    ended = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(ended);
            assert!(waiting.await.unwrap());
        });
    }
}
