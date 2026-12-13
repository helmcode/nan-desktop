//! The loop's contract, against a fake host and a local HTTP server that
//! answers each request with a scripted status and SSE body.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;

// ---- fake host ---------------------------------------------------------

/// Records every call the loop makes.
#[derive(Debug, Default)]
pub(crate) struct Fake {
    stored_reply: Option<(rusqlite::Connection, i64)>,
    rounds: usize,
    begun: usize,
    deltas: Vec<String>,
    flushes: Vec<String>,
    /// `start <id>` / `end <id>` per dispatched call, in order.
    events: Vec<String>,
    calls: Vec<ToolCall>,
    traces: Vec<Vec<Value>>,
    prefixes: Vec<bool>,
    tools_dropped: usize,
    /// How many times `drop_images` ran.
    dropped: usize,
    /// Every `images_rejected` call.
    pub(crate) rejected: Vec<Vec<(i64, String)>>,
    retry_history: Option<(Vec<crate::chat_store::ChatMessageRow>, Vec<Value>)>,
    /// The screenshot every browser call returns.
    screenshot: Option<String>,
}

const REPLY_ID: i64 = 7;

impl Fake {
    pub(crate) fn storing(dir: &std::path::Path, row: i64) -> Result<Self, String> {
        let conn = crate::chat_store::open_db(dir)?;
        Ok(Self {
            stored_reply: Some((conn, row)),
            ..Self::default()
        })
    }

    pub(crate) fn with_history(
        rows: Vec<crate::chat_store::ChatMessageRow>,
        plain: Vec<Value>,
    ) -> Self {
        Self {
            retry_history: Some((rows, plain)),
            ..Self::default()
        }
    }
}

impl Host for Fake {
    type Output = (Fake, Outcome);

    fn before_round(&mut self, _messages: &mut Vec<Value>) {
        self.rounds += 1;
    }

    fn begin_reply(&mut self) -> Result<i64, ErrorKind> {
        self.begun += 1;
        Ok(REPLY_ID)
    }

    fn on_text(&mut self, delta: String) {
        self.deltas.push(delta);
    }

    fn flush(&mut self, text: &str) -> Result<(), ErrorKind> {
        if let Some((conn, row)) = &self.stored_reply {
            chat::flush_reply(conn, Some(*row), text)?;
        }
        self.flushes.push(text.to_string());
        Ok(())
    }

    async fn dispatch(
        &mut self,
        call: &ToolCall,
        _budget: &crate::context::TurnBudget,
    ) -> ToolResult {
        self.events.push(format!("start {}", call.id));
        tokio::task::yield_now().await;
        self.events.push(format!("end {}", call.id));
        self.calls.push(call.clone());
        let screenshot = if call.name.starts_with("browser_") {
            self.screenshot.clone()
        } else {
            None
        };
        ToolResult {
            content: format!("{} done", call.name),
            screenshot,
        }
    }

    fn after_round(&mut self, trace: &[Value]) {
        self.traces.push(trace.to_vec());
    }

    fn history_rows(&self) -> &[crate::chat_store::ChatMessageRow] {
        self.retry_history
            .as_ref()
            .map_or(&[], |(rows, _)| rows.as_slice())
    }

    fn prefix(&mut self, traces: bool, skipped: usize) -> Vec<Value> {
        self.prefixes.push(traces);
        if let Some((rows, plain)) = &self.retry_history {
            if self.dropped == 0 {
                return plain.clone();
            }
            return turn::history_messages(rows.get(skipped..).unwrap_or_default(), traces, None);
        }
        history(traces)
    }

    fn drop_images(&mut self, skipped: usize) -> Vec<(i64, String)> {
        self.dropped += 1;
        if let Some((rows, _)) = &self.retry_history {
            return turn::real_image_ids(rows.get(skipped..).unwrap_or_default());
        }
        image_ids()
    }

    fn drop_tools(&mut self) {
        self.tools_dropped += 1;
    }

    fn images_rejected(&mut self, images: &[(i64, String)]) {
        self.rejected.push(images.to_vec());
    }

    fn finish(self, outcome: Outcome) -> (Fake, Outcome) {
        (self, outcome)
    }
}

/// The images `drop_images` reports as sent.
fn image_ids() -> Vec<(i64, String)> {
    vec![(3, "att-1".to_string())]
}

/// The request prefix: system prompt and a history that names whether it
/// replays traces.
fn history(traces: bool) -> Vec<Value> {
    let label = if traces {
        "traced history"
    } else {
        "plain history"
    };
    vec![
        json!({ "role": "system", "content": "sys" }),
        json!({ "role": "user", "content": label }),
    ]
}

// ---- scripted SSE bodies -------------------------------------------------

pub(crate) fn data(payload: &Value) -> String {
    format!("data: {payload}\n\n")
}

pub(crate) const DONE: &str = "data: [DONE]\n\n";

/// A chunk payload with a visible text delta.
pub(crate) fn content_chunk(text: &str) -> Value {
    json!({ "choices": [{ "delta": { "content": text } }] })
}

/// A text-only reply that ends cleanly.
pub(crate) fn text_reply(text: &str) -> String {
    format!("{}{DONE}", data(&content_chunk(text)))
}

/// A reply that asks for tools: `(provider id, name)`, an empty id means
/// the provider sent none.
pub(crate) fn tools_reply(calls: &[(&str, &str)]) -> String {
    let fragments: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(index, (id, name))| {
            let mut fragment = json!({
                "index": index,
                "function": { "name": name, "arguments": "{}" },
            });
            if !id.is_empty() {
                fragment["id"] = json!(id);
            }
            fragment
        })
        .collect();
    format!(
        "{}{}{DONE}",
        data(&json!({ "choices": [{ "delta": { "tool_calls": fragments } }] })),
        data(&json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] })),
    )
}

// ---- scripted server -----------------------------------------------------

/// Serve one scripted `(status, body)` per connection; every request body
/// arrives on the returned channel.
pub(crate) fn serve(
    replies: Vec<(u16, String)>,
) -> Result<(String, mpsc::Receiver<Value>), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let base = format!(
        "http://{}",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for (status, body) in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let Some(request) = read_request(&mut stream) else {
                return;
            };
            if sender.send(request).is_err() {
                return;
            }
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            if stream.write_all(reply.as_bytes()).is_err() {
                return;
            }
        }
    });
    Ok((base, receiver))
}

/// The JSON body of one HTTP request.
fn read_request(stream: &mut std::net::TcpStream) -> Option<Value> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = stream.read(&mut chunk).ok()?;
        buffer.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&buffer).to_string();
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buffer.len() >= end + 4 + length {
                return serde_json::from_slice(&buffer[end + 4..end + 4 + length]).ok();
            }
        }
        if read == 0 {
            return None;
        }
    }
}

fn tool_definition(name: &str) -> Value {
    json!({ "type": "function", "function": { "name": name, "parameters": { "type": "object" } } })
}

fn config(base: String, max_rounds: usize, replayed_traces: bool) -> Result<Config, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(Config {
        client,
        base,
        key: "test-key".into(),
        model: "test-model".into(),
        tools: vec![
            tool_definition("read_file"),
            tool_definition("browser_click"),
            tool_definition("browser_screenshot"),
        ],
        max_rounds,
        messages: history(true),
        replayed_traces,
        meter: None,
        retry_delays: Vec::new(),
    })
}

/// Run the loop against the scripted replies: the host, the outcome and
/// every request body the server received.
fn run_scripted(
    replies: Vec<(u16, String)>,
    max_rounds: usize,
    replayed_traces: bool,
    host: Fake,
) -> Result<(Fake, Outcome, Vec<Value>), String> {
    run_with(replies, max_rounds, replayed_traces, None, host)
}

/// [`run_scripted`] with other first-request messages.
fn run_with(
    replies: Vec<(u16, String)>,
    max_rounds: usize,
    replayed_traces: bool,
    messages: Option<Vec<Value>>,
    host: Fake,
) -> Result<(Fake, Outcome, Vec<Value>), String> {
    let (base, requests) = serve(replies)?;
    let mut config = config(base, max_rounds, replayed_traces)?;
    if let Some(messages) = messages {
        config.messages = messages;
    }
    let (host, outcome) = tauri::async_runtime::block_on(run(config, host));
    Ok((host, outcome, requests.try_iter().collect()))
}

pub(crate) fn ok(body: String) -> (u16, String) {
    (200, body)
}

pub(crate) fn offers_tools(request: &Value) -> bool {
    request.get("tools").is_some()
}

pub(crate) fn messages(request: &Value) -> Vec<Value> {
    request["messages"].as_array().cloned().unwrap_or_default()
}

fn last_content(request: &Value) -> String {
    messages(request)
        .last()
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_string()
}

fn kept(reason: TurnEndReason) -> End {
    End::Kept {
        reply: REPLY_ID,
        reason,
        error: None,
    }
}

// ---- round cap -------------------------------------------------------------

/// Rounds `0..max_rounds` offer tools; once the model asked for tools on
/// every one of them, round `max_rounds` is sent without tools and the run
/// ends as `ToolCap` with that round's text.
#[test]
fn the_round_cap_ends_with_a_tool_free_final_round() -> Result<(), String> {
    let replies = vec![
        ok(tools_reply(&[("", "read_file")])),
        ok(tools_reply(&[("", "read_file")])),
        ok(text_reply("Paso a paso.")),
    ];
    let (host, outcome, requests) = run_scripted(replies, 2, false, Fake::default())?;
    assert_eq!(requests.len(), 3);
    assert!(offers_tools(&requests[0]) && offers_tools(&requests[1]));
    assert!(
        !offers_tools(&requests[2]),
        "the final round offers no tools"
    );
    assert_eq!(host.rounds, 3, "max_rounds tool rounds plus the final one");
    assert_eq!(host.calls.len(), 2);
    assert_eq!(host.begun, 1, "one reply for the whole run");
    assert_eq!(outcome.end, kept(TurnEndReason::ToolCap));
    assert_eq!(outcome.text, "Paso a paso.");
    Ok(())
}

/// A model that answers in text before the cap completes normally, and a
/// tool call the final round could not offer is never run.
#[test]
fn a_text_answer_completes_and_the_final_round_runs_no_tools() -> Result<(), String> {
    let replies = vec![
        ok(tools_reply(&[("", "read_file")])),
        ok(tools_reply(&[("", "read_file")])),
    ];
    let (host, outcome, _) = run_scripted(replies, 1, false, Fake::default())?;
    assert_eq!(host.calls.len(), 1, "the final round's call is not run");
    assert_eq!(outcome.end, kept(TurnEndReason::ToolCap));

    let (host, outcome, _) =
        run_scripted(vec![ok(text_reply("Hecho."))], 5, false, Fake::default())?;
    assert_eq!(host.rounds, 1);
    assert!(host.traces.is_empty(), "no tool round, no trace");
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    assert_eq!(outcome.text, "Hecho.");
    Ok(())
}

// ---- budget note -----------------------------------------------------------

/// The "steps left" note is appended to the last tool result of the live
/// request only from `BUDGET_WARNING_ROUNDS` rounds before the cap, the
/// final request says no steps are left, and the stored trace never
/// carries a note.
#[test]
fn the_budget_note_rides_on_the_last_tool_result_near_the_cap() -> Result<(), String> {
    let mut replies: Vec<(u16, String)> = (0..5)
        .map(|_| ok(tools_reply(&[("", "read_file")])))
        .collect();
    replies.push(ok(text_reply("Fin.")));
    let (host, outcome, requests) = run_scripted(replies, 5, false, Fake::default())?;
    assert_eq!(requests.len(), 6);
    assert_eq!(
        last_content(&requests[1]),
        "read_file done",
        "4 left: no note"
    );
    assert!(last_content(&requests[2]).ends_with(
        "[Note from the app: 3 tool steps left in this reply. Finish the current action and \
         leave the work in a consistent state (save files, note what is pending) instead of \
         starting something new; the user can continue afterwards.]"
    ));
    assert!(last_content(&requests[3]).contains("2 tool steps left"));
    assert!(last_content(&requests[4]).contains("1 tool step left"));
    assert!(last_content(&requests[5]).contains("no tool steps are left"));
    let stored = serde_json::to_string(&host.traces).map_err(|e| e.to_string())?;
    assert!(
        !stored.contains("Note from the app"),
        "the trace keeps raw results"
    );
    assert_eq!(outcome.end, kept(TurnEndReason::ToolCap));
    Ok(())
}

// ---- 400 retry ladder ------------------------------------------------------

/// Round 0 with replayed traces: a 400 is retried with the plain history
/// (same tools), then without tools, then the run fails with the 400's
/// classification and no reply was started.
#[test]
fn a_400_is_retried_without_traces_then_without_tools_then_given_up() -> Result<(), String> {
    let replies = vec![
        (400, String::new()),
        (400, String::new()),
        (400, String::new()),
    ];
    let (host, outcome, requests) = run_scripted(replies, 5, true, Fake::default())?;
    assert_eq!(requests.len(), 3);
    assert_eq!(messages(&requests[0]), history(true));
    assert!(offers_tools(&requests[0]));
    assert_eq!(messages(&requests[1]), history(false), "traces dropped");
    assert!(offers_tools(&requests[1]), "tools kept on the first retry");
    assert_eq!(messages(&requests[2]), history(false));
    assert!(!offers_tools(&requests[2]), "then tools dropped");
    assert_eq!(host.prefixes, vec![false]);
    assert_eq!(host.tools_dropped, 1);
    assert_eq!(host.begun, 0);
    assert_eq!(
        outcome.end,
        End::Failed {
            reply: None,
            kind: ErrorKind::Server
        }
    );
    Ok(())
}

/// Without replayed traces the first retry drops the tools, and they are
/// never offered again in that run: a call the model still makes is not
/// run.
#[test]
fn a_400_without_traces_drops_the_tools_for_the_rest_of_the_run() -> Result<(), String> {
    let replies = vec![(400, String::new()), ok(tools_reply(&[("", "read_file")]))];
    let (host, outcome, requests) = run_scripted(replies, 5, false, Fake::default())?;
    assert_eq!(requests.len(), 2);
    assert!(offers_tools(&requests[0]));
    assert!(!offers_tools(&requests[1]));
    assert_eq!(messages(&requests[1]), history(true), "the history is kept");
    assert!(host.prefixes.is_empty());
    assert!(host.calls.is_empty());
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    Ok(())
}

/// A 400 on a later round keeps this run's own tool exchange and retries
/// without tools.
#[test]
fn a_400_on_a_later_round_keeps_the_live_messages() -> Result<(), String> {
    let replies = vec![
        ok(tools_reply(&[("", "read_file")])),
        (400, String::new()),
        ok(text_reply("Listo.")),
    ];
    let (host, outcome, requests) = run_scripted(replies, 5, true, Fake::default())?;
    assert_eq!(requests.len(), 3);
    assert_eq!(messages(&requests[1]), messages(&requests[2]));
    assert!(offers_tools(&requests[1]) && !offers_tools(&requests[2]));
    assert!(host.prefixes.is_empty());
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    assert_eq!(outcome.text, "Listo.");
    Ok(())
}

/// A first request that carries an image part.
fn history_with_image() -> Vec<Value> {
    vec![
        json!({ "role": "system", "content": "sys" }),
        json!({ "role": "user", "content": [
            { "type": "text", "text": "mira" },
            { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } },
        ] }),
    ]
}

fn tool_names(request: &Value) -> Vec<String> {
    request["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A 400 on a request with image parts is first retried with the images
/// dropped: the prefix is rebuilt (keeping replayed traces, none dropped
/// yet), `browser_screenshot` is no longer offered, and once the retry
/// gets past the 400 the dropped images are reported as rejected.
#[test]
fn a_400_with_images_is_retried_without_them_first() -> Result<(), String> {
    let replies = vec![(400, String::new()), ok(text_reply("Sin imagen."))];
    let first = Some(history_with_image());
    let (host, outcome, requests) = run_with(replies, 5, true, first, Fake::default())?;
    assert_eq!(requests.len(), 2);
    assert!(tool_names(&requests[0]).contains(&"browser_screenshot".to_string()));
    assert_eq!(host.dropped, 1);
    assert_eq!(host.prefixes, vec![true], "traces kept on the image retry");
    assert_eq!(messages(&requests[1]), history(true));
    assert_eq!(
        tool_names(&requests[1]),
        vec!["read_file".to_string(), "browser_click".into()],
        "no screenshots once images were rejected"
    );
    assert_eq!(host.rejected, vec![image_ids()]);
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    Ok(())
}

/// When the retry without images also gets a 400 the images were not the
/// cause: none is reported, and the ladder goes on without traces, then
/// without tools.
#[test]
fn a_400_after_dropping_images_goes_on_down_the_ladder() -> Result<(), String> {
    let replies = vec![
        (400, String::new()),
        (400, String::new()),
        (400, String::new()),
        ok(text_reply("Por fin.")),
    ];
    let first = Some(history_with_image());
    let (host, outcome, requests) = run_with(replies, 5, true, first, Fake::default())?;
    assert_eq!(requests.len(), 4);
    assert_eq!(host.dropped, 1);
    assert_eq!(host.prefixes, vec![true, false]);
    assert_eq!(
        messages(&requests[2]),
        history(false),
        "then traces dropped"
    );
    assert!(offers_tools(&requests[2]));
    assert!(!offers_tools(&requests[3]), "then tools dropped");
    assert!(host.rejected.is_empty());
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    Ok(())
}

// ---- tool execution and call ids -------------------------------------------

/// The calls of one round run one after another in the model's order; ids
/// the app synthesized get the reply and round, provider ids are kept, and
/// the next request carries the assistant message and one tool message per
/// call in that order.
#[test]
fn tool_calls_run_in_order_with_unique_ids() -> Result<(), String> {
    let replies = vec![
        ok(tools_reply(&[
            ("", "read_file"),
            ("prov-1", "list_dir"),
            ("", "write_file"),
        ])),
        ok(text_reply("Hecho.")),
    ];
    let (host, _, requests) = run_scripted(replies, 5, false, Fake::default())?;
    let ids = ["call_0_m7_r0", "prov-1", "call_2_m7_r0"];
    assert_eq!(
        host.events,
        vec![
            format!("start {}", ids[0]),
            format!("end {}", ids[0]),
            format!("start {}", ids[1]),
            format!("end {}", ids[1]),
            format!("start {}", ids[2]),
            format!("end {}", ids[2]),
        ]
    );
    let sent = messages(&requests[1]);
    let assistant = &sent[2];
    assert_eq!(assistant["role"], "assistant");
    assert_eq!(assistant["content"], Value::Null, "no text this round");
    let requested: Vec<&str> = assistant["tool_calls"]
        .as_array()
        .map(|calls| calls.iter().filter_map(|c| c["id"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(requested, ids);
    let results: Vec<(&str, &str)> = sent[3..]
        .iter()
        .map(|m| {
            (
                m["tool_call_id"].as_str().unwrap_or_default(),
                m["content"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        results,
        vec![
            (ids[0], "read_file done"),
            (ids[1], "list_dir done"),
            (ids[2], "write_file done"),
        ]
    );
    Ok(())
}

// ---- trace assembly --------------------------------------------------------

/// After each tool round the host gets the reply's whole trace so far
/// (assistant message plus tool results, ids unique per round); a browser
/// screenshot goes to the live request after the tool messages but never
/// into the trace.
#[test]
fn each_round_hands_the_host_the_trace_so_far() -> Result<(), String> {
    let replies = vec![
        ok(tools_reply(&[("", "read_file")])),
        ok(tools_reply(&[("", "browser_click")])),
        ok(text_reply("Hecho.")),
    ];
    let host = Fake {
        screenshot: Some("data:image/png;base64,AAAA".into()),
        ..Fake::default()
    };
    let (host, outcome, requests) = run_scripted(replies, 5, false, host)?;
    assert_eq!(host.traces.len(), 2);
    assert_eq!(host.traces[0].len(), 2);
    assert_eq!(host.traces[1].len(), 4);
    assert_eq!(
        host.traces[1][..2],
        host.traces[0][..],
        "earlier rounds kept"
    );
    let ids: Vec<&str> = host.traces[1]
        .iter()
        .filter_map(|m| m["tool_call_id"].as_str())
        .collect();
    assert_eq!(ids, vec!["call_0_m7_r0", "call_0_m7_r1"]);
    assert_eq!(host.traces[1][3]["role"], "tool");
    let stored = serde_json::to_string(&host.traces).map_err(|e| e.to_string())?;
    assert!(
        !stored.contains("data:image"),
        "images stay out of the trace"
    );
    let last = messages(&requests[2]);
    assert_eq!(last[last.len() - 2]["role"], "tool");
    let screenshot = &last[last.len() - 1];
    assert_eq!(
        screenshot["role"], "user",
        "the screenshot follows the tools"
    );
    assert!(
        serde_json::to_string(screenshot)
            .map_err(|e| e.to_string())?
            .contains("Image from the last tool result"),
        "the test model is text-only, so the request carries the image as text"
    );
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    Ok(())
}

// ---- cut and length --------------------------------------------------------

/// A stream that ends without `[DONE]` or a finish reason is a cut that
/// keeps its text; one that carried nothing (and no tool round) is a
/// network failure of a started reply.
#[test]
fn a_cut_keeps_its_text_unless_nothing_arrived() -> Result<(), String> {
    let cut = data(&content_chunk("Medio"));
    let (host, outcome, _) = run_scripted(vec![ok(cut)], 5, false, Fake::default())?;
    assert_eq!(outcome.end, kept(TurnEndReason::StreamCut));
    assert_eq!(outcome.text, "Medio");
    assert_eq!(host.flushes.last().map(String::as_str), Some("Medio"));

    let (_, outcome, _) = run_scripted(vec![ok(String::new())], 5, false, Fake::default())?;
    assert_eq!(
        outcome.end,
        End::Failed {
            reply: Some(REPLY_ID),
            kind: ErrorKind::Network
        }
    );
    Ok(())
}

/// `finish_reason: "length"` ends the run as `Length` with its text, and
/// its tool calls (possibly incomplete) are never run.
#[test]
fn a_truncated_round_ends_as_length_without_running_its_tools() -> Result<(), String> {
    let body = format!(
        "{}{}{DONE}",
        data(&content_chunk("Largo")),
        data(
            &json!({ "choices": [{ "delta": { "tool_calls": [{ "index": 0, "function": { "name": "read_file", "arguments": "{" } }] }, "finish_reason": "length" }] })
        ),
    );
    let (host, outcome, _) = run_scripted(vec![ok(body)], 5, false, Fake::default())?;
    assert!(host.calls.is_empty());
    assert_eq!(outcome.end, kept(TurnEndReason::Length));
    assert_eq!(outcome.text, "Largo");
    Ok(())
}

/// A failure after a tool round keeps the reply as `Interrupted` with the
/// failure, except an expired session, which fails the run.
#[test]
fn a_failure_after_tool_work_keeps_the_reply_unless_unauthorized() -> Result<(), String> {
    let replies = vec![ok(tools_reply(&[("", "read_file")])), (500, String::new())];
    let (_, outcome, _) = run_scripted(replies, 5, false, Fake::default())?;
    assert_eq!(
        outcome.end,
        End::Kept {
            reply: REPLY_ID,
            reason: TurnEndReason::Interrupted,
            error: Some(ErrorKind::Server),
        }
    );

    let replies = vec![ok(tools_reply(&[("", "read_file")])), (401, String::new())];
    let (_, outcome, _) = run_scripted(replies, 5, false, Fake::default())?;
    assert_eq!(
        outcome.end,
        End::Failed {
            reply: Some(REPLY_ID),
            kind: ErrorKind::Unauthorized
        }
    );

    let (_, outcome, _) = run_scripted(vec![(429, String::new())], 5, false, Fake::default())?;
    assert_eq!(
        outcome.end,
        End::Failed {
            reply: None,
            kind: ErrorKind::RateLimited
        }
    );
    Ok(())
}

/// [`run_scripted`] with waits between retries of a transient failure.
fn run_retrying(
    replies: Vec<(u16, String)>,
    retries: usize,
) -> Result<(Outcome, Vec<Value>), String> {
    let (base, requests) = serve(replies)?;
    let mut config = config(base, 5, false)?;
    config.retry_delays = vec![Duration::from_millis(1); retries];
    let (_, outcome) = tauri::async_runtime::block_on(run(config, Fake::default()));
    Ok((outcome, requests.try_iter().collect()))
}

#[test]
fn a_429_or_a_5xx_is_retried_while_waits_are_left() -> Result<(), String> {
    let replies = vec![
        (429, String::new()),
        (503, String::new()),
        ok(text_reply("done")),
    ];
    let (outcome, requests) = run_retrying(replies, 2)?;
    assert_eq!(requests.len(), 3);
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    assert_eq!(outcome.text, "done");
    Ok(())
}

#[test]
fn a_transient_failure_past_the_last_wait_fails_with_its_kind() -> Result<(), String> {
    let replies = vec![(429, String::new()), (429, String::new())];
    let (outcome, requests) = run_retrying(replies, 1)?;
    assert_eq!(requests.len(), 2);
    assert_eq!(
        outcome.end,
        End::Failed {
            reply: None,
            kind: ErrorKind::RateLimited
        }
    );
    Ok(())
}

#[test]
fn a_401_is_never_retried() -> Result<(), String> {
    let replies = vec![(401, String::new()), ok(text_reply("never"))];
    let (outcome, requests) = run_retrying(replies, 2)?;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        outcome.end,
        End::Failed {
            reply: None,
            kind: ErrorKind::Unauthorized
        }
    );
    Ok(())
}

#[test]
fn each_round_gets_its_own_retries() -> Result<(), String> {
    let replies = vec![
        (429, String::new()),
        ok(tools_reply(&[("", "read_file")])),
        (502, String::new()),
        ok(text_reply("done")),
    ];
    let (outcome, requests) = run_retrying(replies, 1)?;
    assert_eq!(requests.len(), 4);
    assert_eq!(outcome.end, kept(TurnEndReason::Completed));
    Ok(())
}

#[test]
fn unmetered_requests_keep_their_own_retry_policy_and_round_cap() -> Result<(), ErrorKind> {
    let mut session = crate::context::request::Session::for_route(
        chat::DEFAULT_MODEL.to_owned(),
        history(true),
        true,
        vec![tool_definition("read_file")],
        None,
    );
    let mut host = Fake::default();
    let mut requests = Vec::new();
    for (round, statuses) in [(0, vec![429, 400, 200]), (1, vec![503, 200])] {
        let mut replies = statuses.into_iter();
        let (_, offered) = tauri::async_runtime::block_on(session.send(
            round,
            1,
            &[Duration::ZERO],
            &mut host,
            |body| {
                requests.push(body);
                std::future::ready(
                    tauri::http::Response::builder()
                        .status(replies.next().expect("unexpected retry"))
                        .body(String::new())
                        .map(reqwest::Response::from)
                        .map_err(|_| ErrorKind::Protocol),
                )
            },
            |_, _| panic!("unmetered request emitted context telemetry"),
        ))?;
        assert_eq!(offered, round == 0);
        assert_eq!(replies.len(), 0);
    }
    assert_eq!(requests[0], requests[1]);
    assert_eq!(messages(&requests[2]), history(false));
    assert!(requests[..3].iter().all(offers_tools));
    assert!(requests[3..].iter().all(|body| !offers_tools(body)));
    assert!(
        requests
            .iter()
            .all(|body| body.get("stream_options").is_none())
    );
    assert_eq!(host.prefixes, [false]);
    assert_eq!(host.tools_dropped, 0);
    Ok(())
}

#[test]
fn the_wait_honours_retry_after_within_a_cap() {
    let delays = [Duration::from_secs(2), Duration::from_secs(5)];
    let mut used = 0;
    assert_eq!(
        retry_wait(&delays, &mut used, None),
        Some(Duration::from_secs(2))
    );
    assert_eq!(
        retry_wait(&delays, &mut used, Some(Duration::from_secs(600))),
        Some(MAX_RETRY_AFTER)
    );
    assert_eq!(retry_wait(&delays, &mut used, None), None);
    let mut used = 0;
    assert_eq!(
        retry_wait(&delays, &mut used, Some(Duration::from_secs(1))),
        Some(Duration::from_secs(2))
    );
    assert!(is_transient(429) && is_transient(500) && is_transient(504));
    assert!(!is_transient(401) && !is_transient(404) && !is_transient(400));
}

// ---- one round's stream (consume_round) ------------------------------------

/// One network chunk carrying `frame`.
fn chunk(frame: &str) -> Result<Vec<u8>, &'static str> {
    Ok(frame.as_bytes().to_vec())
}

#[test]
fn final_usage_is_metadata_with_or_without_done() -> Result<(), ErrorKind> {
    let usage = r#"data: {"choices":[],"usage":{"prompt_tokens":72}}"#;
    for (tail, expected) in [
        (vec![chunk(&format!("{usage}\n\n")), chunk(DONE)], Some(72)),
        (vec![chunk(usage)], Some(72)),
        (vec![chunk(DONE)], None),
    ] {
        let mut chunks = vec![
            chunk(&data(&content_chunk("ok"))),
            chunk(&data(
                &json!({"choices":[{"finish_reason":"stop"}],"usage":null}),
            )),
        ];
        chunks.extend(tail);
        let mut host = Fake::default();
        let out = tauri::async_runtime::block_on(consume_round(
            futures_util::stream::iter(chunks),
            &mut String::new(),
            &mut host,
        ))?;
        assert_eq!(out.prompt_tokens, expected);
        assert_eq!(out.end, RoundEnd::Clean);
        assert_eq!(host.deltas.concat(), "ok");
        assert_eq!(out.text, "ok");
    }
    Ok(())
}

/// A read error mid-body is a cut, not an error: the text that arrived was
/// handed to the host and flushed before the cut.
#[test]
fn a_read_error_mid_body_is_a_cut_that_keeps_the_text() -> Result<(), String> {
    let chunks = vec![
        chunk(&data(&content_chunk("Hola, "))),
        chunk(&data(&content_chunk("mundo"))),
        Err("reset"),
    ];
    let mut accumulated = String::new();
    let mut host = Fake::default();
    let out = tauri::async_runtime::block_on(consume_round(
        futures_util::stream::iter(chunks),
        &mut accumulated,
        &mut host,
    ))
    .map_err(|kind| format!("a cut is not an error: {kind:?}"))?;
    assert_eq!(out.end, RoundEnd::Cut);
    assert_eq!(out.text, "Hola, mundo");
    assert_eq!(host.deltas.concat(), "Hola, mundo");
    assert_eq!(
        host.flushes,
        vec![
            "Hola, ".to_string(),
            "Hola, mundo".into(),
            "Hola, mundo".into()
        ],
        "flushed per chunk, before the cut"
    );
    assert_eq!(
        turn::turn_end_after_round(out.end, false, true, false),
        Some(TurnEndReason::StreamCut)
    );
    assert_eq!(
        turn::cut_outcome(Some(TurnEndReason::StreamCut), &accumulated, true),
        None
    );
    Ok(())
}

/// `[DONE]` is a clean end, `finish_reason: "length"` a truncated one, and
/// neither is a cut; a later round's text is separated by a blank line.
#[test]
fn a_clean_or_truncated_stream_is_classified_by_its_end() -> Result<(), String> {
    let mut accumulated = String::new();
    let mut host = Fake::default();
    let clean = vec![chunk(&data(&content_chunk("ok"))), chunk(DONE)];
    let out = tauri::async_runtime::block_on(consume_round(
        futures_util::stream::iter(clean),
        &mut accumulated,
        &mut host,
    ))
    .map_err(|kind| format!("{kind:?}"))?;
    assert_eq!(out.end, RoundEnd::Clean);

    let truncated = vec![
        chunk(&data(&content_chunk("long"))),
        chunk(&data(
            &json!({ "choices": [{ "delta": {}, "finish_reason": "length" }] }),
        )),
        chunk(DONE),
    ];
    let out = tauri::async_runtime::block_on(consume_round(
        futures_util::stream::iter(truncated),
        &mut accumulated,
        &mut host,
    ))
    .map_err(|kind| format!("{kind:?}"))?;
    assert_eq!(out.end, RoundEnd::Length);
    assert_eq!(accumulated, "ok\n\nlong", "later rounds are separated");
    assert_eq!(host.deltas, vec!["ok".to_string(), "\n\nlong".into()]);
    Ok(())
}
