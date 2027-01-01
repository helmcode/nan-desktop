//! What the chat needs from the manager: the tools on offer, the URL and
//! risk class a call needs, and the tool calls themselves over the
//! connector's running session.

use std::collections::BTreeSet;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ElicitRequestParams, ElicitationAction, JsonObject,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Tool,
};
use rmcp::service::ServiceError;
use tokio::sync::mpsc;

use super::super::apps;
use super::super::confirm::{Asked, Asker, CallAnswer, Incoming, Pending, Reply};
use super::super::tools::{ChatTool, risk_of};
use super::{Manager, Status, is_enabled};
use crate::permissions::Risk;

/// Longest server error message passed on, in characters.
const MAX_ERROR_CHARS: usize = 1000;
/// How long a call waits for a page the user opened for it.
const PAGE_TIMEOUT: Duration = Duration::from_secs(900);

/// The connector tools of one reply.
#[derive(Debug, Default)]
pub struct ReplyTools {
    /// Enabled tools of the connectors that are on and connected.
    pub tools: Vec<ChatTool>,
    pub(in crate::connectors) hints: super::super::defer::Hints,
    /// Names of the connectors that are on but cannot be used now (they
    /// need authorization or cannot connect).
    pub unavailable: Vec<String>,
    /// Names of the connectors that are on and still connecting.
    pub connecting: Vec<String>,
    /// The realm folder whose audit log records the calls.
    pub audit_dir: Option<PathBuf>,
}

/// What a call needs from the connector at call time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallTarget {
    /// The connector URL, for the audit host.
    pub url: String,
    /// The tool's risk class in the connector's current listing; `None`
    /// when the tool is not listed now.
    pub risk: Option<Risk>,
}

/// Why a tool call produced no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// The connector is off, not connected, or the tool is not enabled.
    Unavailable,
    /// No answer within the timeout.
    Timeout,
    /// The session dropped; the connector reconnects.
    Lost,
    /// The server answered with a JSON-RPC error.
    Server(String),
    /// The server asked for something the app cannot answer.
    Unanswerable,
}

/// An enabled tool in a connected connector's current listing.
#[derive(Debug, Clone)]
pub struct Listed {
    /// The connector's name.
    pub connector: String,
    pub tool: Tool,
    /// The realm folder whose audit log records the calls.
    pub audit_dir: Option<PathBuf>,
    /// The host of the connector's URL, lowercase.
    pub host: Option<String>,
}

impl Manager {
    /// The enabled tools of every connector that is on and connected, and
    /// the names of those that are on but unusable, of the connectors `ids`.
    pub async fn reply_tools(&self, ids: &BTreeSet<String>) -> ReplyTools {
        self.sync().await;
        let state = self.inner.state.lock().await;
        let mut offer = ReplyTools {
            audit_dir: state.realm.as_ref().map(|realm| realm.dir.clone()),
            ..ReplyTools::default()
        };
        for def in &state.file.connectors {
            if !ids.contains(&def.id) || !is_enabled(&state.file, &def.id) {
                continue;
            }
            let Some(live) = state.live.get(&def.id) else {
                continue;
            };
            match live.status {
                Status::Connected => {
                    if state.file.prefs.get(&def.id).is_some_and(|p| p.always_load) {
                        offer.hints.always.insert(def.id.clone());
                    }
                    if let Some(text) = live
                        .peer
                        .as_ref()
                        .and_then(|peer| peer.peer_info())
                        .and_then(|info| {
                            info.instructions
                                .as_ref()
                                .map(|text| text.chars().take(300).collect())
                        })
                    {
                        offer.hints.instructions.insert(def.id.clone(), text);
                    }
                    let disabled = state
                        .file
                        .prefs
                        .get(&def.id)
                        .map(|prefs| prefs.disabled_tools.clone())
                        .unwrap_or_default();
                    offer.tools.extend(
                        live.tools
                            .iter()
                            .filter(|tool| !disabled.contains(tool.name.as_ref()))
                            .filter(|tool| apps::visible_to_model(tool))
                            .map(|tool| ChatTool {
                                connector_id: def.id.clone(),
                                connector: def.name.clone(),
                                tool: tool.clone(),
                            }),
                    );
                }
                Status::NeedsAuthorization | Status::Error { .. } => {
                    offer.unavailable.push(def.name.clone());
                }
                Status::Connecting => offer.connecting.push(def.name.clone()),
                Status::Off | Status::Idle => {}
            }
        }
        offer
    }

    /// The URL of connector `id` and the current risk of `tool`, if the
    /// connector still exists.
    pub async fn target(&self, id: &str, tool: &str) -> Option<CallTarget> {
        let state = self.inner.state.lock().await;
        let def = state.file.connectors.iter().find(|c| c.id == id)?;
        let risk = state
            .live
            .get(id)
            .and_then(|live| live.tools.iter().find(|t| t.name == tool))
            .map(risk_of);
        Some(CallTarget {
            url: def.url.clone(),
            risk,
        })
    }

    /// Call `tool` of connector `id` with `arguments`. The tool must still
    /// be enabled and listed by a connected session. A transport failure
    /// asks the supervisor to list the tools again, which ends a dead
    /// session and reconnects. The session lasts until the answer even if the
    /// connector is turned off meanwhile. The server may answer with a
    /// question for the user; `reply` repeats the call with the answer. What
    /// it asks while the call runs goes to `asker`, and the time the user
    /// takes does not count towards `timeout`.
    pub async fn call_once(
        &self,
        id: &str,
        tool: &str,
        arguments: JsonObject,
        reply: Option<Reply>,
        asker: &impl Asker,
        timeout: Duration,
    ) -> Result<CallAnswer, CallError> {
        let (peer, refresh, calls, _running) = {
            let state = self.inner.state.lock().await;
            let disabled = state
                .file
                .prefs
                .get(id)
                .is_none_or(|prefs| !prefs.enabled || prefs.disabled_tools.contains(tool));
            let live = state
                .live
                .get(id)
                .filter(|live| live.status == Status::Connected)
                .filter(|live| live.tools.iter().any(|t| t.name == tool));
            let peer = live.and_then(|live| live.peer.clone());
            match (disabled, live, peer) {
                (false, Some(live), Some(peer)) => {
                    let calls = live.calls.clone();
                    (peer, live.refresh.clone(), calls, Arc::clone(&live.stop))
                }
                _ => return Err(CallError::Unavailable),
            }
        };
        let mut params = CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments);
        if let Some(reply) = reply {
            if let Some(responses) = reply.responses {
                params = params.with_input_responses(responses);
            }
            if let Some(state) = reply.state {
                params = params.with_request_state(state);
            }
        }
        let mut listening = calls.listen();
        let answered = attended(
            peer.call_tool_once(params),
            &mut listening.questions,
            asker,
            timeout,
        )
        .await;
        if let Ok(Err(ServiceError::McpError(error))) = &answered
            && let Some(pending) = Pending::refused(error)
        {
            return Ok(CallAnswer::Asks(pending));
        }
        let answered = outcome(answered);
        if matches!(answered, Err(CallError::Lost)) {
            let _ = refresh.send(());
        }
        match answered? {
            CallToolResponse::Complete(result) => Ok(CallAnswer::Done(Box::new(result))),
            CallToolResponse::InputRequired(asked) => Pending::read(asked)
                .map(CallAnswer::Asks)
                .ok_or(CallError::Unanswerable),
            _ => Err(CallError::Unanswerable),
        }
    }

    /// [`Manager::call_once`] for a tool that asks nothing.
    #[cfg(test)]
    pub async fn call_tool(
        &self,
        id: &str,
        tool: &str,
        arguments: JsonObject,
        timeout: Duration,
    ) -> Result<rmcp::model::CallToolResult, CallError> {
        let call = self.call_once(id, tool, arguments, None, &Nobody, timeout);
        match call.await? {
            CallAnswer::Done(result) => Ok(*result),
            CallAnswer::Asks(_) => Err(CallError::Unanswerable),
        }
    }

    /// Tool `tool` of connector `id`, when the connector is on and
    /// connected and the tool is listed and enabled.
    pub async fn listed_tool(&self, id: &str, tool: &str) -> Option<Listed> {
        let state = self.inner.state.lock().await;
        let def = state.file.connectors.iter().find(|c| c.id == id)?;
        let prefs = state.file.prefs.get(id)?;
        if !prefs.enabled || prefs.disabled_tools.contains(tool) {
            return None;
        }
        let live = state
            .live
            .get(id)
            .filter(|live| live.status == Status::Connected)?;
        let found = live.tools.iter().find(|t| t.name == tool)?;
        Some(Listed {
            connector: def.name.clone(),
            tool: found.clone(),
            audit_dir: state.realm.as_ref().map(|realm| realm.dir.clone()),
            host: tauri::Url::parse(&def.url)
                .ok()
                .and_then(|url| url.host_str().map(str::to_ascii_lowercase)),
        })
    }

    /// The name of connector `id`, if it still exists.
    pub async fn connector_name(&self, id: &str) -> Option<String> {
        let state = self.inner.state.lock().await;
        let def = state.file.connectors.iter().find(|c| c.id == id)?;
        Some(def.name.clone())
    }

    /// Read resource `uri` from connector `id` over its running session. A
    /// server that asks the user something first is not answered: no card
    /// belongs to a read.
    pub async fn read_resource(
        &self,
        id: &str,
        uri: &str,
        timeout: Duration,
    ) -> Result<ReadResourceResult, CallError> {
        let peer = {
            let state = self.inner.state.lock().await;
            state
                .live
                .get(id)
                .filter(|live| live.status == Status::Connected)
                .and_then(|live| live.peer.clone())
        };
        let Some(peer) = peer else {
            return Err(CallError::Unavailable);
        };
        let params = ReadResourceRequestParams::new(uri.to_owned());
        match outcome(tokio::time::timeout(timeout, peer.read_resource_once(params)).await)? {
            ReadResourceResponse::Complete(result) => Ok(result),
            _ => Err(CallError::Unanswerable),
        }
    }
}

/// Run `call` and answer what the server asks meanwhile, one question at a
/// time. Each answer starts `timeout` again, and a page opened in the
/// browser gives the user [`PAGE_TIMEOUT`] to finish there. A question the
/// server withdraws, or that outlives the call, is taken off the screen.
async fn attended<T>(
    call: impl Future<Output = T>,
    questions: &mut mpsc::UnboundedReceiver<Incoming>,
    asker: &impl Asker,
    timeout: Duration,
) -> Result<T, tokio::time::error::Elapsed> {
    let mut call = std::pin::pin!(call);
    let mut wait = timeout;
    loop {
        let next = async {
            match questions.recv().await {
                Some(question) => question,
                None => std::future::pending().await,
            }
        };
        let step = async {
            tokio::select! {
                answer = &mut call => Err(answer),
                question = next => Ok(question),
            }
        };
        let Incoming { asked, mut answer } = match tokio::time::timeout(wait, step).await? {
            Ok(question) => question,
            Err(answer) => return Ok(answer),
        };
        let page = matches!(asked, ElicitRequestParams::UrlElicitationParams { .. });
        let given = tokio::select! {
            result = &mut call => return Ok(result),
            () = answer.closed() => None,
            given = asker.ask(asked) => Some(given),
        };
        let accepted = matches!(
            &given,
            Some(Asked::Answered(result)) if result.action == ElicitationAction::Accept
        );
        wait = if page && accepted {
            timeout.max(PAGE_TIMEOUT)
        } else {
            timeout
        };
        if let Some(given) = given {
            let _ = answer.send(given);
        }
    }
}

/// A request's answer as a [`CallError`] when it timed out, the server
/// refused it, or the session dropped.
fn outcome<T>(
    answered: Result<Result<T, ServiceError>, tokio::time::error::Elapsed>,
) -> Result<T, CallError> {
    match answered {
        Err(_) => Err(CallError::Timeout),
        Ok(Ok(value)) => Ok(value),
        Ok(Err(ServiceError::McpError(error))) => Err(CallError::Server(
            error.message.chars().take(MAX_ERROR_CHARS).collect(),
        )),
        Ok(Err(_)) => Err(CallError::Lost),
    }
}

/// Answers nothing.
#[cfg(test)]
pub struct Nobody;

#[cfg(test)]
impl Asker for Nobody {
    async fn ask(&self, _asked: ElicitRequestParams) -> Asked {
        Asked::Unanswered
    }
}
