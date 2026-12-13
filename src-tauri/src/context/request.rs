use serde_json::{Value, json};

use super::{
    overflow, trim,
    usage::{self, Meter},
};
use crate::{
    agent_loop::{self, Host},
    attachments, browser,
    chat::{self, ErrorKind},
    telemetry, turn,
};

/// One reply. Only the outgoing projection can change during retries.
pub struct Session {
    model: String,
    pub meter: Option<Meter>,
    pub messages: Vec<Value>,
    pub images_dropped: bool,
    tools: Vec<Value>,
    replayed_traces: bool,
    pub prefix_len: usize,
    pub budget: super::TurnBudget,
    skipped: usize,
    include_usage: bool,
    usage_accepted: bool,
}

impl Session {
    pub fn for_route(
        model: String,
        messages: Vec<Value>,
        replayed_traces: bool,
        tools: Vec<Value>,
        meter: Option<Meter>,
    ) -> Self {
        let include_usage = meter
            .as_ref()
            .is_some_and(|m| usage::supported(&m.profile, &model));
        Self {
            model,
            meter,
            prefix_len: messages.len(),
            budget: super::TurnBudget::default(),
            replayed_traces,
            messages,
            tools,
            images_dropped: false,
            skipped: 0,
            include_usage,
            usage_accepted: false,
        }
    }

    #[cfg(test)]
    pub(super) fn new(
        meter: Meter,
        messages: Vec<Value>,
        replayed: bool,
        tools: Vec<Value>,
        include_usage: bool,
    ) -> Self {
        let mut session =
            Self::for_route(meter.model.clone(), messages, replayed, tools, Some(meter));
        session.include_usage = include_usage;
        session
    }

    fn replace_prefix(&mut self, prefix: Vec<Value>) {
        let new_len = prefix.len();
        self.messages = chat::rebase_messages(&self.messages, self.prefix_len, prefix);
        self.prefix_len = new_len;
    }

    fn drop_traces(&mut self, host: &mut impl Host) {
        if self.replayed_traces {
            self.replayed_traces = false;
            self.replace_prefix(host.prefix(false, self.skipped));
        }
    }

    /// Keep the rejected request's calibration, subtracting only estimated
    /// savings. An overflow inside the estimated window gives no reliable
    /// target, so remove all eligible turns just as for an unknown window.
    fn trim(&mut self, host: &mut impl Host, measured: u64) -> bool {
        // Without replay, only the live suffix can change before the cuts.
        let start = if self.replayed_traces {
            0
        } else {
            self.prefix_len
        };
        let budget = self
            .meter
            .as_ref()
            .and_then(|meter| meter.window)
            .filter(|&w| measured > w)
            .map(|w| {
                let target = (u128::from(w) * 4 / 5) as u64;
                (
                    measured - target,
                    usage::request(&self.messages[start..], &[]),
                )
            });
        let masked = trim::mask(
            &mut self.messages[self.prefix_len..],
            Some(&mut self.budget),
        );
        let changed = masked || self.replayed_traces;
        self.drop_traces(host);
        let to_free = budget.map(|(needed, before)| {
            if !changed {
                return needed;
            }
            let after = usage::request(&self.messages[start..], &[]);
            needed.saturating_add(after).saturating_sub(before)
        });
        let rows = host.history_rows().get(self.skipped..).unwrap_or_default();
        let cut = trim::history(&mut self.messages, self.prefix_len, to_free, rows);
        self.skipped += cut;
        self.prefix_len -= cut;
        changed || cut > 0
    }

    pub async fn send<F>(
        &mut self,
        round: usize,
        max_rounds: usize,
        retry_delays: &[std::time::Duration],
        host: &mut impl Host,
        mut post: impl FnMut(Value) -> F,
        mut record: impl FnMut(&str, telemetry::EventSpec),
    ) -> Result<(reqwest::Response, bool), ErrorKind>
    where
        F: Future<Output = Result<reqwest::Response, ErrorKind>>,
    {
        let mut retries_used = 0;
        let mut trimmed = false;
        let mut recovering = false;
        let mut pending = None;
        let mut screenshots = false;
        let mut usage_suspect = false;
        loop {
            let offer = round != max_rounds && !self.tools.is_empty();
            let tools = if offer { self.tools.as_slice() } else { &[] };
            let mut body = chat::request_body(&self.model, &self.messages, tools);
            if self.include_usage {
                body["stream_options"] = json!({"include_usage":true});
            }
            let measured = self.meter.as_mut().map(|meter| {
                let measured = meter.measure(&body);
                record(
                    &meter.profile,
                    telemetry::context_request(measured, meter.window),
                );
                measured
            });
            let response = match post(body).await {
                Ok(response) => response,
                Err(err) => {
                    let Some(wait) = agent_loop::retry_wait(retry_delays, &mut retries_used, None)
                    else {
                        return Err(err);
                    };
                    recovering = false;
                    usage_suspect = false;
                    tokio::time::sleep(wait).await;
                    continue;
                }
            };
            let status = response.status().as_u16();
            if let Some(images) = chat::rejection_to_persist(&mut pending, status, screenshots) {
                host.images_rejected(&images);
            }
            if response.status().is_success() {
                if let Some(meter) = &self.meter {
                    if usage_suspect {
                        usage::reject(&meter.profile, &meter.model);
                    }
                    if recovering {
                        record(&meter.profile, telemetry::context_overflow(true));
                    }
                }
                self.usage_accepted |= self.include_usage;
                return Ok((response, offer));
            }
            recovering = false;
            usage_suspect = false;
            if agent_loop::is_transient(status)
                && let Some(wait) = agent_loop::retry_wait(
                    retry_delays,
                    &mut retries_used,
                    agent_loop::retry_after(&response),
                )
            {
                tokio::time::sleep(wait).await;
                continue;
            }
            let overflow = status == 400 && measured.is_some() && overflow::read(response).await;
            if overflow {
                if let (Some(meter), Some(measured)) = (&self.meter, measured) {
                    record(&meter.profile, telemetry::context_overflow(false));
                    if !trimmed {
                        trimmed = true;
                        if self.trim(host, measured) {
                            recovering = true;
                            continue;
                        }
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
                let images = host.drop_images(self.skipped);
                // A context limit says nothing about image compatibility.
                pending = (!overflow).then_some(images);
                self.replace_prefix(host.prefix(self.replayed_traces, self.skipped));
                screenshots = browser::stub_screenshots(&mut self.messages) > 0;
                continue;
            }
            match turn::retry_after_400(round, offer, !self.replayed_traces, self.replayed_traces) {
                turn::Retry400::WithoutTraces => self.drop_traces(host),
                turn::Retry400::WithoutTools => {
                    host.drop_tools();
                    self.tools.clear();
                }
                turn::Retry400::GiveUp => return Err(chat::classify_chat_status(status)),
            }
        }
    }
}
