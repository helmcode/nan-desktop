//! The agent loop: model ↔ tool rounds against an OpenAI-compatible
//! `/chat/completions` endpoint, shared by every caller that runs the model
//! with tools.
//!
//! The loop owns what is the same for every caller: the request, the SSE
//! stream and its parsing, the round cap with a tool-free final round, the
//! step-budget note, the 400 retry ladder (images, then replayed traces,
//! then tools), call-id uniquifying, the tool trace and how the run ended.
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
use crate::chat_store::ChatMessageRow;
use crate::context::{TurnBudget, request::Session};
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
    /// The request, tools and context state for this run alone.
    pub session: Session,
    /// Rounds `0..max_rounds` offer tools; round `max_rounds` offers none,
    /// so the model has to answer in text.
    pub max_rounds: usize,
    /// The waits before each retry of a request that failed with a
    /// transient error (a 429, a 5xx or a transport failure), per round.
    /// Empty: a transient error fails the run at once.
    pub retry_delays: Vec<Duration>,
}

/// The longest a `Retry-After` header can make a retry wait.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

/// Whether a status is worth retrying unchanged: rate limited or a server
/// error.
fn is_transient(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

/// The wait before the next retry, or `None` when no retry is left. A
/// `Retry-After` longer than the planned wait is honoured up to
/// [`MAX_RETRY_AFTER`].
fn retry_wait(
    delays: &[Duration],
    used: &mut usize,
    retry_after: Option<Duration>,
) -> Option<Duration> {
    let delay = *delays.get(*used)?;
    *used += 1;
    Some(retry_after.map_or(delay, |after| after.min(MAX_RETRY_AFTER).max(delay)))
}

/// A `Retry-After` header given in seconds.
fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let value = response.headers().get(reqwest::header::RETRY_AFTER)?;
    let seconds = value.to_str().ok()?.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(seconds))
}

/// What a tool call returned to the model.
pub struct ToolResult {
    /// The tool message content.
    pub content: String,
    /// A browser or connector image, sent only in the live request.
    pub image: Option<crate::browser::ToolImage>,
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
/// `text_prefix` rebuilds the retained history for an image retry.
pub trait Host: Send {
    /// What [`run`] returns.
    type Output;

    /// A round is about to be sent. The host can append live messages.
    fn before_round(&mut self, session: &mut Session);

    /// The first request was accepted (2xx): start the reply. Returns its
    /// id, which also namespaces the call ids the app synthesizes.
    fn begin_reply(&mut self) -> Result<i64, ErrorKind>;

    /// A visible text delta (a later round's first delta starts with a
    /// blank line).
    fn on_text(&mut self, delta: String);

    /// The reply's text so far, after each network chunk that carried
    /// text and at the end of every round.
    fn flush(&mut self, text: &str) -> Result<(), ErrorKind>;

    /// Chat replies and children with attachment access budget their own
    /// tool results. Other children use only the per-field character cap.
    fn tracker(&mut self) -> Option<&mut turn::TurnTracker> {
        None
    }

    /// Notify the host when a retry omits tools, before the request is sent.
    fn on_tools_skipped(&self) -> impl Fn() + Send + Sync + 'static {
        || {}
    }

    /// Run one tool call.
    fn dispatch(
        &mut self,
        call: &ToolCall,
        budget: &TurnBudget,
        reply_id: i64,
        images_allowed: bool,
    ) -> impl Future<Output = ToolResult> + Send;

    /// A tool round completed: `trace` is the reply's stored tool exchange
    /// so far (see [`turn::trace_after_round`]).
    fn after_round(&mut self, trace: &[Value]);

    /// Rebuild the text-only prefix after skipping trimmed rows.
    fn text_prefix(&mut self, kept: &[ChatMessageRow], traces: bool) -> Vec<Value>;

    /// The retry without images got past the 400: those images were the
    /// cause.
    fn images_rejected(&mut self, images: &[(i64, String)]);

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
    skipped_calls: bool,
    /// This round's text only (sent back with its tool calls).
    text: String,
    tool_calls: Vec<ToolCall>,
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
        mut session,
        max_rounds,
        retry_delays,
    } = config;
    let profile = session.meter.profile.clone();
    let on_tools_skipped = host.on_tools_skipped();
    let mut completed_calls = 0;
    let mut reply: Option<i64> = None;
    let mut accumulated = String::new();
    let mut failed: Option<ErrorKind> = None;
    let mut ended: Option<TurnEndReason> = None;
    // This reply's tool exchange (device-local, replayed by later turns).
    let mut trace: Vec<Value> = Vec::new();

    for round in 0..=max_rounds {
        let final_round = round == max_rounds;
        if let Some(tracker) = host.tracker() {
            session.begin_round(tracker);
        }
        host.before_round(&mut session);
        let mut retries_used = 0;
        let result = session
            .send(
                round,
                max_rounds,
                |kept, traces| host.text_prefix(kept, traces),
                |body| {
                    if !final_round && body.get("tools").is_none() {
                        on_tools_skipped();
                    }
                    let (client, base, key) = (&client, &base, &key);
                    async move { post_completion(client, base, key, &body).await }
                },
                |response| {
                    let after = match response {
                        Ok(reply) if is_transient(reply.status().as_u16()) => retry_after(reply),
                        Err(_) => None,
                        _ => return None,
                    };
                    retry_wait(&retry_delays, &mut retries_used, after)
                },
                |event| {
                    if !profile.is_empty() {
                        crate::telemetry::record(Some(&profile), event);
                    }
                },
            )
            .await;
        if let Some(images) = session.rejected.take() {
            host.images_rejected(&images);
        }
        let (response, offer_tools) = match result {
            Ok(reply) => reply,
            Err(kind) => {
                failed = Some(kind);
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
                    failed = Some(kind);
                    break;
                }
            },
        };

        let mut round_out =
            match consume_round(response.bytes_stream(), &mut accumulated, &mut host).await {
                Ok(round_out) => round_out,
                Err(kind) => {
                    failed = Some(kind);
                    break;
                }
            };
        session.meter.finish(round_out.prompt_tokens);
        if let Some(reason) = round_out.turn_end(offer_tools, final_round) {
            ended = Some(reason);
            break;
        }
        // Ids the app synthesized must not repeat across rounds or turns
        // (the trace replays them).
        turn::uniquify_call_ids(&mut round_out.tool_calls, reply_id, round);

        // ---- run the requested tools, feed results back -------------------
        session.messages.push(chat::live_tool_calls(
            &round_out.text,
            &round_out.tool_calls,
        ));
        let mut results: Vec<String> = Vec::with_capacity(round_out.tool_calls.len());
        // Tool messages cannot carry images. Send them after the round.
        let mut images = Vec::new();
        for call in &round_out.tool_calls {
            let result = host
                .dispatch(call, &session.budget, reply_id, !session.images_dropped)
                .await;
            completed_calls += 1;
            images.extend(result.image);
            if let Some(tracker) = host.tracker() {
                results.push(session.push_result(call, result.content, tracker));
            } else {
                session.messages.push(serde_json::json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": result.content,
                }));
                results.push(result.content);
            }
        }
        if round_out.skipped_calls {
            crate::context::note_skipped_calls(&mut session.messages);
        }
        // Live request only (not in the stored trace: images stay out of
        // the device-local replay).
        crate::browser::attach_screenshots(&mut session.messages, &images, !session.images_dropped);
        // The round is complete (every call has its result): the host keeps
        // it per round, so a stopped run keeps the rounds that finished;
        // only the newest rounds within the replay budget are kept, and an
        // oversized round never erases them.
        trace = turn::trace_after_round(&trace, turn::trace_round(&round_out.tool_calls, &results));
        host.after_round(&trace);
        // Near the cap, tell the model how many steps are left so it wraps
        // up cleanly instead of stopping mid-action (live request only, not
        // stored in the trace).
        turn::append_note(
            &mut session.messages,
            host.budget_note(round + 1, max_rounds),
        );
    }

    let outcome = match failed {
        Some(kind) => Err(kind),
        None => Ok(ended.unwrap_or(TurnEndReason::Completed)),
    };
    host.finish(Outcome {
        end: End::classify(reply, &accumulated, completed_calls, outcome),
        text: accumulated,
    })
}

impl End {
    /// Completed work can outlive an oversized round that left no replay trace.
    pub(crate) fn classify(
        reply: Option<i64>,
        text: &str,
        completed_calls: usize,
        outcome: Result<TurnEndReason, ErrorKind>,
    ) -> Self {
        let Some(id) = reply else {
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
                if let Some(kind) = turn::cut_outcome(Some(reason), text, completed_calls == 0) {
                    return Self::Failed { reply, kind };
                }
                (reason, None)
            }
        };
        Self::Kept {
            reply: id,
            reason,
            error,
        }
    }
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

/// Consume one SSE byte stream: hand text deltas to the host and flush the
/// reply text after every network chunk that carried text, collect tool
/// calls and how the stream ended. A transport failure mid-body is a cut,
/// not an error: the text received so far stays (the caller decides what a
/// cut with nothing received means). Generic over the byte stream so it is
/// testable without a network.
async fn consume_round<S, B, E, H: Host>(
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
    let finish_reason = parser.finish_reason().map(str::to_string);
    let prompt_tokens = parser.prompt_tokens;
    let (tail, tool_calls, skipped_calls) = parser.finish();
    if !tail.is_empty() {
        push_delta(host, tail, &mut text, accumulated);
    }
    // The final round text (the tail, and anything the in-loop flush did
    // not cover).
    host.flush(accumulated)?;
    let end = turn::round_end(finished, finish_reason.as_deref());
    if end == RoundEnd::Clean
        && skipped_calls
        && tool_calls.is_empty()
        && accumulated.trim().is_empty()
    {
        return Err(ErrorKind::Protocol);
    }
    Ok(RoundOutput {
        prompt_tokens,
        skipped_calls,
        text,
        tool_calls,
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
