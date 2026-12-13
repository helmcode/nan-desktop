use serde_json::{Value, json};

use super::{
    TurnBudget, overflow, trim,
    usage::{self, Meter},
};
use crate::{
    attachments, browser,
    chat::{self, ErrorKind},
    telemetry, turn,
};

type Prefix = (Vec<Value>, Vec<(i64, String)>);

/// One reply. Only the outgoing projection can change during retries.
pub struct Session {
    pub meter: Meter,
    pub messages: Vec<Value>,
    pub images_dropped: bool,
    pub rejected: Option<Vec<(i64, String)>>,
    tools: Vec<Value>,
    replayed_traces: bool,
    prefix_len: usize,
    pub budget: TurnBudget,
    skipped: usize,
    include_usage: bool,
    usage_accepted: bool,
}

impl Session {
    pub fn new(
        meter: Meter,
        messages: Vec<Value>,
        replayed_traces: bool,
        tools: Vec<Value>,
        include_usage: bool,
    ) -> Self {
        Self {
            meter,
            budget: TurnBudget::default(),
            prefix_len: messages.len(),
            replayed_traces,
            messages,
            tools,
            images_dropped: false,
            rejected: None,
            skipped: 0,
            include_usage,
            usage_accepted: false,
        }
    }

    /// The route decides whether the request asks for usage.
    pub fn for_route(
        meter: Meter,
        messages: Vec<Value>,
        replayed_traces: bool,
        tools: Vec<Value>,
    ) -> Self {
        let include_usage = usage::supported(&meter.profile, &meter.model);
        Self::new(meter, messages, replayed_traces, tools, include_usage)
    }

    pub fn begin_round(&mut self, tracker: &mut turn::TurnTracker) {
        self.budget
            .begin_round(&mut self.messages[self.prefix_len..], tracker);
    }

    pub fn push_result(
        &mut self,
        call: &chat::ToolCall,
        content: String,
        tracker: &mut turn::TurnTracker,
    ) -> String {
        self.budget
            .push(&mut self.messages, self.prefix_len, call, content, tracker)
    }

    fn replace_prefix(&mut self, prefix: Vec<Value>) {
        let new_len = prefix.len();
        self.messages = chat::rebase_messages(&self.messages, self.prefix_len, prefix);
        self.prefix_len = new_len;
    }

    fn drop_traces(&mut self, rebuild: &mut impl FnMut(usize, bool, bool) -> Prefix) {
        if self.replayed_traces {
            self.replayed_traces = false;
            self.replace_prefix(rebuild(self.skipped, false, false).0);
        }
    }

    /// Keep the rejected request's calibration, subtracting only estimated
    /// savings. An overflow inside the estimated window gives no reliable
    /// target, so remove all eligible turns just as for an unknown window.
    fn trim(
        &mut self,
        measured: u64,
        rebuild: &mut impl FnMut(usize, bool, bool) -> Prefix,
    ) -> bool {
        // Without replay, only the live suffix can change before the cuts.
        let start = if self.replayed_traces {
            0
        } else {
            self.prefix_len
        };
        let budget = self.meter.window.filter(|&w| measured > w).map(|w| {
            let target = (u128::from(w) * 4 / 5) as u64;
            (
                measured - target,
                usage::request(&self.messages[start..], &[]),
            )
        });
        let masked =
            trim::mask_with_budget(&mut self.messages[self.prefix_len..], &mut self.budget);
        let changed = masked || self.replayed_traces;
        self.drop_traces(rebuild);
        let to_free = budget.map(|(needed, before)| {
            if !changed {
                return needed;
            }
            let after = usage::request(&self.messages[start..], &[]);
            needed.saturating_add(after).saturating_sub(before)
        });
        let cut = trim::history(&mut self.messages, self.prefix_len, to_free);
        self.skipped += cut;
        self.prefix_len -= cut;
        changed || cut > 0
    }

    /// Rebuild only the retained prefix, keeping live tool rounds and inbox results.
    pub async fn send<F>(
        &mut self,
        round: usize,
        final_round: bool,
        retry_delays: &[std::time::Duration],
        mut rebuild: impl FnMut(usize, bool, bool) -> Prefix,
        mut post: impl FnMut(&Value) -> F,
        mut record: impl FnMut(telemetry::EventSpec),
    ) -> Result<(reqwest::Response, bool), ErrorKind>
    where
        F: Future<Output = Result<reqwest::Response, ErrorKind>>,
    {
        let mut used = 0;
        let mut trimmed = false;
        let mut recovering = false;
        let mut pending = None;
        let mut screenshots = false;
        let mut usage_suspect = false;
        loop {
            let offer = !final_round && !self.tools.is_empty();
            let tools = if offer { self.tools.as_slice() } else { &[] };
            let mut body = chat::request_body(&self.meter.model, &self.messages, tools);
            if self.include_usage {
                body["stream_options"] = json!({"include_usage":true});
            }
            let measured = self.meter.measure(&body);
            record(telemetry::context_request(measured, self.meter.window));
            let response =
                crate::agent_loop::post_completion(|| post(&body), retry_delays, &mut used).await?;
            let status = response.status().as_u16();
            self.rejected = chat::rejection_to_persist(&mut pending, status, screenshots);
            if response.status().is_success() {
                if usage_suspect {
                    usage::reject(&self.meter.profile, &self.meter.model);
                }
                self.usage_accepted |= self.include_usage;
                if recovering {
                    record(telemetry::context_overflow(true));
                }
                return Ok((response, offer));
            }
            recovering = false;
            usage_suspect = false;
            let overflow = status == 400 && overflow::read(response).await;
            if overflow {
                record(telemetry::context_overflow(false));
                if !trimmed {
                    trimmed = true;
                    if self.trim(measured, &mut rebuild) {
                        recovering = true;
                        continue;
                    }
                }
            } else if matches!(status, 400 | 422) && self.include_usage && !self.usage_accepted {
                // The option may be the cause: retry once without it.
                self.include_usage = false;
                usage_suspect = true;
                continue;
            } else if status != 400 {
                return Err(chat::classify_chat_status(status));
            }
            if !self.images_dropped && attachments::has_media_parts(&self.messages) {
                self.images_dropped = true;
                browser::tools::drop_screenshot_tool(&mut self.tools);
                let (prefix, images) = rebuild(self.skipped, self.replayed_traces, true);
                // A context limit says nothing about image compatibility.
                pending = (!overflow).then_some(images);
                self.replace_prefix(prefix);
                screenshots = browser::stub_screenshots(&mut self.messages) > 0;
                continue;
            }
            match turn::retry_after_400(round, offer, !self.replayed_traces, self.replayed_traces) {
                turn::Retry400::WithoutTraces => self.drop_traces(&mut rebuild),
                turn::Retry400::WithoutTools => self.tools.clear(),
                turn::Retry400::GiveUp => return Err(chat::classify_chat_status(status)),
            }
        }
    }
}
