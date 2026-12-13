use serde_json::{Value, json};
use std::path::Path;

use super::{
    overflow, trim,
    usage::{self, Meter},
};
use crate::{
    attachments, browser,
    chat::{self, ErrorKind},
    chat_store::ChatMessageRow,
    telemetry, turn,
};

/// One reply. Only the outgoing projection can change during retries.
pub struct Session {
    pub meter: Meter,
    pub messages: Vec<Value>,
    pub images_dropped: bool,
    pub rejected: Option<Vec<(i64, String)>>,
    tools: Vec<Value>,
    plain: Option<Vec<Value>>,
    prefix_len: usize,
    skipped: usize,
    include_usage: bool,
    usage_accepted: bool,
}

impl Session {
    pub fn new(
        meter: Meter,
        messages: Vec<Value>,
        plain: Vec<Value>,
        tools: Vec<Value>,
        include_usage: bool,
    ) -> Self {
        Self {
            meter,
            prefix_len: messages.len(),
            plain: (plain.len() != messages.len()).then_some(plain),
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
        dir: &Path,
        profile: &str,
        conversation: i64,
        model: &str,
        messages: Vec<Value>,
        plain: Vec<Value>,
        tools: Vec<Value>,
    ) -> Self {
        let meter = Meter::new(dir, profile, conversation, model);
        let include_usage = usage::supported(profile, model);
        Self::new(meter, messages, plain, tools, include_usage)
    }

    fn drop_traces(&mut self) {
        if let Some(prefix) = self.plain.take() {
            let new_len = prefix.len();
            self.messages = chat::rebase_messages(&self.messages, self.prefix_len, prefix);
            self.prefix_len = new_len;
        }
    }

    /// Return whether the outgoing projection changed.
    fn trim(&mut self, offer: bool, measured: u64) -> bool {
        let before = self.messages.clone();
        trim::mask(&mut self.messages[self.prefix_len..]);
        self.drop_traces();
        let changed = self.messages != before;
        // The server counted more than the window, so an estimate inside it is low.
        let force = !changed || self.meter.window.is_some_and(|w| measured <= w);
        let tools = if offer { self.tools.as_slice() } else { &[] };
        let calibrated = self.meter.calibrated(&self.messages, tools);
        let live = self.messages.split_off(self.prefix_len);
        let cut = trim::history(
            &mut self.messages,
            &live,
            tools,
            self.meter.window,
            calibrated,
            force,
        );
        self.skipped += cut;
        self.prefix_len = self.messages.len();
        self.messages.extend(live);
        changed || cut > 0
    }

    pub async fn send<F>(
        &mut self,
        round: usize,
        rows: &[ChatMessageRow],
        text_prefix: impl Fn(&[ChatMessageRow], bool) -> Vec<Value>,
        mut post: impl FnMut(Value) -> F,
        mut record: impl FnMut(telemetry::EventSpec),
    ) -> Result<(reqwest::Response, bool), ErrorKind>
    where
        F: Future<Output = Result<reqwest::Response, ErrorKind>>,
    {
        let mut trimmed = false;
        let mut recovering = false;
        let mut pending = None;
        let mut screenshots = false;
        let mut usage_suspect = false;
        loop {
            let offer = round != chat::MAX_TOOL_ROUNDS && !self.tools.is_empty();
            let tools = if offer { self.tools.as_slice() } else { &[] };
            let mut body = chat::request_body(&self.meter.model, &self.messages, tools);
            if self.include_usage {
                body["stream_options"] = json!({"include_usage":true});
            }
            let measured = self.meter.measure(&body);
            record(telemetry::context_request(measured, self.meter.window));
            let response = post(body).await?;
            let status = response.status().as_u16();
            self.rejected = chat::rejection_to_persist(&mut pending, status, screenshots);
            if status != 400 {
                if !response.status().is_success() {
                    return Err(chat::classify_chat_status(status));
                }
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
            if overflow::read(response).await {
                record(telemetry::context_overflow(false));
                if !trimmed {
                    trimmed = true;
                    if self.trim(offer, measured) {
                        recovering = true;
                        continue;
                    }
                }
            } else if self.include_usage && !self.usage_accepted {
                // The option may be the cause: retry once without it.
                self.include_usage = false;
                usage_suspect = true;
                continue;
            } else if !self.images_dropped && attachments::has_media_parts(&self.messages) {
                self.images_dropped = true;
                browser::tools::drop_screenshot_tool(&mut self.tools);
                let kept = &rows[self.skipped..];
                pending = Some(turn::real_image_ids(kept));
                if self.plain.is_some() {
                    self.plain = Some(text_prefix(kept, false));
                }
                let prefix = text_prefix(kept, self.plain.is_some());
                let new_len = prefix.len();
                self.messages = chat::rebase_messages(&self.messages, self.prefix_len, prefix);
                self.prefix_len = new_len;
                screenshots = browser::stub_screenshots(&mut self.messages) > 0;
                continue;
            }
            match turn::retry_after_400(round, offer, self.plain.is_none(), self.plain.is_some()) {
                turn::Retry400::WithoutTraces => self.drop_traces(),
                turn::Retry400::WithoutTools => {
                    self.tools.clear();
                    if round == 0 {
                        self.drop_traces();
                    }
                }
                turn::Retry400::GiveUp => return Err(chat::classify_chat_status(status)),
            }
        }
    }
}
