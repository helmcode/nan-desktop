//! The agent loop: model ↔ tool rounds against an OpenAI-compatible
//! `/chat/completions` endpoint, shared by every caller that runs the model
//! with tools.
//!
//! The loop owns what is the same for every caller: the request, the SSE
//! stream and its parsing, the round cap with a tool-free final round, the
//! step-budget note, the 400 retry ladder (context, images, replayed
//! traces, then tools), call-id uniquifying, the tool trace and how the run ended.
//! What differs between callers lives behind [`Host`]: where text goes,
//! how a tool call runs, what is stored after each round and how the end
//! is reported. The user's chat turn (`chat.rs`) is one host.
//!
//! Tool calls of one round run one after another, in the order the model
//! asked for them.

use std::future::Future;
use std::time::Duration;

use serde_json::Value;

use crate::chat::{self, ErrorKind, RoundParser, ToolCall};
use crate::sse::{flush_sse_buffer, parse_sse_buffer};
use crate::turn::{self, RoundEnd, TurnEndReason};

#[cfg(test)]
pub(crate) mod tests;

/// What one run of the loop sends: endpoint, model, tools and the first
/// request's messages.
pub struct Config {
    pub client: reqwest::Client,
    /// The inference base (`{base}/chat/completions`).
    pub base: String,
    /// The bearer key for that base.
    pub key: String,
    pub model: String,
    /// The tools offered on every round but the last.
    pub tools: Vec<Value>,
    /// Rounds `0..max_rounds` offer tools; round `max_rounds` offers none,
    /// so the model has to answer in text.
    pub max_rounds: usize,
    /// The first request's messages (system prompt and history), the prefix
    /// [`Host::prefix`] rebuilds on a retry.
    pub messages: Vec<Value>,
    /// Whether `messages` replays earlier tool traces: a 400 on round 0 is
    /// first retried without them.
    pub replayed_traces: bool,
    /// Chat measures each request. Child runs have their own isolated prompt.
    pub meter: Option<crate::context::usage::Meter>,
    /// The waits before each retry of a request that failed with a
    /// transient error (a 429, a 5xx or a transport failure), per round.
    /// Empty: a transient error fails the run at once.
    pub retry_delays: Vec<Duration>,
}

/// The longest a `Retry-After` header can make a retry wait.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

/// Whether a status is worth retrying unchanged: rate limited or a server
/// error.
pub(crate) fn is_transient(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

/// The wait before the next retry, or `None` when no retry is left. A
/// `Retry-After` longer than the planned wait is honoured up to
/// [`MAX_RETRY_AFTER`].
pub(crate) fn retry_wait(
    delays: &[Duration],
    used: &mut usize,
    retry_after: Option<Duration>,
) -> Option<Duration> {
    let delay = *delays.get(*used)?;
    *used += 1;
    Some(retry_after.map_or(delay, |after| after.min(MAX_RETRY_AFTER).max(delay)))
}

/// A `Retry-After` header given in seconds.
pub(crate) fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let value = response.headers().get(reqwest::header::RETRY_AFTER)?;
    let seconds = value.to_str().ok()?.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(seconds))
}

/// What a tool call returned to the model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolResult {
    /// The tool message content.
    pub content: String,
    /// A browser screenshot (image data URL), sent after the round's tool
    /// messages as a user image part.
    pub screenshot: Option<String>,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The reply is kept: why it ended, and for
    /// [`TurnEndReason::Interrupted`] the failure that interrupted it.
    Kept {
        reply: i64,
        reason: TurnEndReason,
        error: Option<ErrorKind>,
    },
    /// A classified failure: nothing is kept. `reply` is set when
    /// [`Host::begin_reply`] already ran.
    Failed { reply: Option<i64>, kind: ErrorKind },
}

impl End {
    /// Completed tool work survives a later failure even when its round
    /// was too large to keep in the replay trace.
    pub(crate) fn resolve(
        reply: Option<i64>,
        accumulated: &str,
        completed_calls: usize,
        outcome: Result<TurnEndReason, ErrorKind>,
    ) -> Self {
        let Some(row) = reply else {
            return Self::Failed {
                reply,
                kind: outcome.err().unwrap_or(ErrorKind::Protocol),
            };
        };
        let (reason, error) = match outcome {
            Err(kind) if turn::keeps_reply_on_error(kind, completed_calls > 0) => {
                (TurnEndReason::Interrupted, Some(kind))
            }
            Err(kind) => return Self::Failed { reply, kind },
            Ok(TurnEndReason::Interrupted) => {
                (TurnEndReason::Interrupted, Some(ErrorKind::Protocol))
            }
            Ok(reason) => {
                if let Some(kind) =
                    turn::cut_outcome(Some(reason), accumulated, completed_calls == 0)
                {
                    return Self::Failed { reply, kind };
                }
                (reason, None)
            }
        };
        Self::Kept {
            reply: row,
            reason,
            error,
        }
    }
}

/// The end of a run, handed to [`Host::finish`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub end: End,
    /// The visible text of every round, rounds separated by a blank line.
    pub text: String,
}

/// What differs between callers of the loop. Called from one task, in this
/// order: per round `before_round`, then after the first accepted response
/// `begin_reply` once, `on_text`/`flush` while the round streams,
/// `dispatch` per tool call and `after_round`; `finish` once at the end.
/// `prefix`, `drop_tools`, `drop_images` and `images_rejected` only run on
/// a 400.
pub trait Host: Send {
    /// What [`run`] returns.
    type Output;

    /// Only hosts offering read_tool_output can recover hidden results.
    fn tracker(&mut self) -> Option<&mut turn::TurnTracker> {
        None
    }

    /// A round is about to be sent; `messages` is the live request.
    fn before_round(&mut self, messages: &mut Vec<Value>);

    /// The first request was accepted (2xx): start the reply. Returns its
    /// id, which also namespaces the call ids the app synthesizes.
    fn begin_reply(&mut self) -> Result<i64, ErrorKind>;

    /// A visible text delta (a later round's first delta starts with a
    /// blank line).
    fn on_text(&mut self, delta: String);

    /// The reply's text so far, after each network chunk that carried
    /// text and at the end of every round.
    fn flush(&mut self, text: &str) -> Result<(), ErrorKind>;

    /// Run one tool call.
    fn dispatch(
        &mut self,
        call: &ToolCall,
        budget: &crate::context::TurnBudget,
    ) -> impl Future<Output = ToolResult> + Send;

    /// A tool round completed: `trace` is the reply's stored tool exchange
    /// so far (see [`turn::trace_after_round`]).
    fn after_round(&mut self, trace: &[Value]);

    /// Stored roles distinguish user turns from subagent results on the wire.
    fn history_rows(&self) -> &[crate::chat_store::ChatMessageRow] {
        &[]
    }

    /// The request prefix for a retry (the counterpart of
    /// [`Config::messages`]), with or without the replayed tool traces.
    fn prefix(&mut self, traces: bool, skipped: usize) -> Vec<Value>;

    /// A request with image parts got a 400: from now on [`Host::prefix`]
    /// sends text stand-ins. Returns the `(message id, attachment id)` of
    /// the images that request sent.
    fn drop_images(&mut self, skipped: usize) -> Vec<(i64, String)>;

    /// The retry without images got past the 400: those images were the
    /// cause.
    fn images_rejected(&mut self, images: &[(i64, String)]);

    /// The server rejected the tools: the rest of the run offers none.
    fn drop_tools(&mut self) {}

    /// The step-budget note before round `next_round`: the turn's
    /// [`turn::budget_note`] by default.
    fn budget_note(&self, next_round: usize, max_rounds: usize) -> Option<String> {
        turn::budget_note(next_round, max_rounds)
    }

    /// The run ended.
    fn finish(self, outcome: Outcome) -> Self::Output;
}

/// What one streamed round produced.
pub(crate) struct RoundOutput {
    pub(crate) prompt_tokens: Option<u64>,
    /// This round's text only (sent back with its tool calls).
    text: String,
    tool_calls: Vec<ToolCall>,
    skipped_calls: bool,
    /// How the stream ended (clean, truncated by length, or cut).
    end: RoundEnd,
}

impl RoundOutput {
    pub(crate) fn turn_end(&self, offer_tools: bool, final_round: bool) -> Option<TurnEndReason> {
        if self.end == RoundEnd::Clean && self.skipped_calls && self.tool_calls.is_empty() {
            return Some(TurnEndReason::Interrupted);
        }
        turn::turn_end_after_round(
            self.end,
            !self.tool_calls.is_empty(),
            offer_tools,
            final_round,
        )
    }
}

/// Run the model ↔ tool rounds until the model answers in text, the round
/// cap is reached or a request fails, then hand the outcome to the host.
pub async fn run<H: Host>(config: Config, mut host: H) -> H::Output {
    let Config {
        client,
        base,
        key,
        model,
        tools,
        max_rounds,
        messages,
        replayed_traces,
        meter,
        retry_delays,
    } = config;
    let mut session =
        crate::context::request::Session::for_route(model, messages, replayed_traces, tools, meter);
    let mut reply: Option<i64> = None;
    let mut accumulated = String::new();
    let mut outcome = Ok(TurnEndReason::Completed);
    let mut completed_calls = 0;
    // This reply's tool exchange (device-local, replayed by later turns).
    let mut trace: Vec<Value> = Vec::new();

    for round in 0..=max_rounds {
        let final_round = round == max_rounds;
        host.before_round(&mut session.messages);
        if let Some(tracker) = host.tracker() {
            session
                .budget
                .begin_round(&mut session.messages[session.prefix_len..], tracker);
        }
        let result = session
            .send(
                round,
                max_rounds,
                &retry_delays,
                &mut host,
                |body| {
                    let (client, base, key) = (&client, &base, &key);
                    async move { post_completion(client, base, key, &body).await }
                },
                |profile, event| {
                    if !profile.is_empty() {
                        crate::telemetry::record(Some(profile), event);
                    }
                },
            )
            .await;
        let (response, offer_tools) = match result {
            Ok(reply) => reply,
            Err(kind) => {
                outcome = Err(kind);
                break;
            }
        };
        let reply_id = match reply {
            Some(id) => id,
            None => match host.begin_reply() {
                Ok(id) => {
                    reply = Some(id);
                    id
                }
                Err(kind) => {
                    outcome = Err(kind);
                    break;
                }
            },
        };

        let mut round_out = match consume_measured(
            session.meter.as_mut(),
            response.bytes_stream(),
            &mut accumulated,
            &mut host,
        )
        .await
        {
            Ok(round_out) => round_out,
            Err(kind) => {
                outcome = Err(kind);
                break;
            }
        };
        if let Some(reason) = round_out.turn_end(offer_tools, final_round) {
            outcome = Ok(reason);
            break;
        }
        // Ids the app synthesized must not repeat across rounds or turns
        // (the trace replays them).
        turn::uniquify_call_ids(&mut round_out.tool_calls, reply_id, round);

        // ---- run the requested tools, feed results back -------------------
        let messages = &mut session.messages;
        messages.push(chat::live_tool_calls(
            &round_out.text,
            &round_out.tool_calls,
        ));
        let mut results: Vec<String> = Vec::with_capacity(round_out.tool_calls.len());
        // In-app browser screenshots, sent after the round's tool messages
        // as user image parts (a tool message cannot carry an image).
        let mut screenshots: Vec<String> = Vec::new();
        for call in &round_out.tool_calls {
            let result = host.dispatch(call, &session.budget).await;
            screenshots.extend(result.screenshot);
            completed_calls += 1;
            if let Some(tracker) = host.tracker() {
                results.push(session.budget.push(
                    messages,
                    session.prefix_len,
                    call,
                    result.content,
                    tracker,
                ));
            } else {
                messages.push(serde_json::json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": result.content,
                }));
                results.push(result.content);
            }
        }
        if round_out.skipped_calls {
            crate::context::note_skipped_calls(messages);
        }
        // Live request only (not in the stored trace: images stay out of
        // the device-local replay).
        crate::browser::attach_screenshots(messages, &screenshots, !session.images_dropped);
        // The round is complete (every call has its result): the host keeps
        // it per round, so a stopped run keeps the rounds that finished;
        // only the newest rounds within the replay budget are kept, and an
        // oversized round never erases them.
        trace = turn::trace_after_round(&trace, turn::trace_round(&round_out.tool_calls, &results));
        host.after_round(&trace);
        // Near the cap, tell the model how many steps are left so it wraps
        // up cleanly instead of stopping mid-action (live request only, not
        // stored in the trace).
        turn::append_note(messages, host.budget_note(round + 1, max_rounds));
    }

    let end = End::resolve(reply, &accumulated, completed_calls, outcome);
    host.finish(Outcome {
        end,
        text: accumulated,
    })
}

/// POST one chat-completions request; transport failures are classified,
/// the status is left to the caller (it may retry a 400 without tools).
async fn post_completion(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    body: &Value,
) -> Result<reqwest::Response, ErrorKind> {
    client
        .post(format!("{base}/chat/completions"))
        .bearer_auth(key)
        .json(body)
        .send()
        .await
        .map_err(|err| chat::classify_transport(err.is_timeout()))
}

/// Calibrate only the accepted request, using the stream's final usage.
pub(crate) async fn consume_measured<S, B, E, H: Host>(
    meter: Option<&mut crate::context::usage::Meter>,
    stream: S,
    accumulated: &mut String,
    host: &mut H,
) -> Result<RoundOutput, ErrorKind>
where
    S: futures_util::Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
{
    let out = consume_round(stream, accumulated, host).await?;
    if let Some(meter) = meter {
        meter.finish(out.prompt_tokens);
    }
    Ok(out)
}

/// Consume one SSE byte stream: hand text deltas to the host and flush the
/// reply text after every network chunk that carried text, collect tool
/// calls and how the stream ended. A transport failure mid-body is a cut,
/// not an error: the text received so far stays (the caller decides what a
/// cut with nothing received means). Generic over the byte stream so it is
/// testable without a network.
pub(crate) async fn consume_round<S, B, E, H: Host>(
    stream: S,
    accumulated: &mut String,
    host: &mut H,
) -> Result<RoundOutput, ErrorKind>
where
    S: futures_util::Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
{
    use futures_util::StreamExt;

    let mut stream = std::pin::pin!(stream);
    let mut byte_buffer: Vec<u8> = Vec::new();
    let mut sse_buffer = String::new();
    let mut parser = RoundParser::default();
    let mut text = String::new();
    let mut finished = false;

    while let Some(item) = stream.next().await {
        let Ok(bytes) = item else {
            // Connection reset / read error mid-body: the stream was cut.
            break;
        };
        byte_buffer.extend_from_slice(bytes.as_ref());
        sse_buffer.push_str(&chat::decode_incremental(&mut byte_buffer));
        let mut pending_flush = false;
        for data in parse_sse_buffer(&mut sse_buffer) {
            if chat::is_done_sentinel(&data) {
                finished = true;
                break;
            }
            let visible = parser.absorb(&data);
            if !visible.is_empty() {
                push_delta(host, visible, &mut text, accumulated);
                pending_flush = true;
            }
        }
        if pending_flush {
            // Flush everything received so far BEFORE waiting for the next
            // chunk: a kill from here on keeps every byte that reached the
            // app.
            host.flush(accumulated)?;
        }
        if finished {
            break;
        }
    }
    if !finished {
        // Flush a stream that ended without a trailing blank line / [DONE].
        for data in flush_sse_buffer(&mut sse_buffer) {
            let visible = parser.absorb(&data);
            if !visible.is_empty() {
                push_delta(host, visible, &mut text, accumulated);
            }
        }
    }
    let prompt_tokens = parser.prompt_tokens;
    let finish_reason = parser.finish_reason().map(str::to_string);
    let (tail, tool_calls, skipped_calls) = parser.finish();
    if !tail.is_empty() {
        push_delta(host, tail, &mut text, accumulated);
    }
    // The final round text (the tail, and anything the in-loop flush did
    // not cover).
    host.flush(accumulated)?;
    let end = turn::round_end(finished, finish_reason.as_deref());
    // Text from any round makes a skipped-only reply continuable.
    if end == RoundEnd::Clean
        && skipped_calls
        && tool_calls.is_empty()
        && accumulated.trim().is_empty()
    {
        return Err(ErrorKind::Protocol);
    }
    Ok(RoundOutput {
        prompt_tokens,
        text,
        tool_calls,
        skipped_calls,
        end,
    })
}

/// Append a visible delta to the round's and the reply's text and hand it
/// to the host. Text of a later round is separated from the earlier
/// rounds' text.
fn push_delta<H: Host>(host: &mut H, delta: String, text: &mut String, accumulated: &mut String) {
    let delta = if text.is_empty() && !accumulated.is_empty() && !accumulated.ends_with('\n') {
        format!("\n\n{delta}")
    } else {
        delta
    };
    text.push_str(&delta);
    accumulated.push_str(&delta);
    host.on_text(delta);
}
