//! The built-in agents and the `task` call's arguments: which agent, what
//! it may use, on which model it runs and how a bad call is answered.

use crate::compaction::read_attachment;
use crate::skills::{load_tool, session::ReplySkills};
use serde::Deserialize;
use serde_json::Value;

/// Model requests a child may spend on tool rounds; round `MAX_ROUNDS` is
/// the tool-free final round.
pub const MAX_ROUNDS: usize = 20;

/// Children that may run at once in one conversation.
pub const MAX_RUNNING: usize = 3;

/// A built-in agent definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Explore,
    General,
    Verifier,
}

impl Agent {
    /// Every agent, in the order the catalog lists them.
    pub const ALL: [Agent; 3] = [Agent::Explore, Agent::General, Agent::Verifier];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Explore => "explore",
            Agent::General => "general",
            Agent::Verifier => "verifier",
        }
    }

    pub fn from_name(name: &str) -> Option<Agent> {
        Agent::ALL.into_iter().find(|agent| agent.name() == name)
    }

    /// The tools this agent may use, before the workspace gating.
    pub fn allowlist(self) -> &'static [&'static str] {
        match self {
            Agent::Explore => &[
                "list_files",
                "read_file",
                crate::web_search::TOOL_NAME,
                load_tool::TOOL_NAME,
                read_attachment::TOOL_NAME,
                crate::context::read_output::TOOL_NAME,
            ],
            Agent::General => &[
                "list_files",
                "read_file",
                "write_file",
                "replace_file",
                "move_path",
                "delete_path",
                "run_command",
                crate::web_search::TOOL_NAME,
                load_tool::TOOL_NAME,
            ],
            Agent::Verifier => &[
                "list_files",
                "read_file",
                "run_command",
                crate::web_search::TOOL_NAME,
                load_tool::TOOL_NAME,
            ],
        }
    }
}

/// The name an OpenAI function definition declares.
pub fn definition_name(definition: &Value) -> &str {
    definition["function"]["name"].as_str().unwrap_or_default()
}

/// The child's toolset: the parent's catalog filtered by the agent's
/// allowlist. The catalog only holds file tools when the conversation has a
/// workspace, and `run_command` only when the workspace allows it, so the
/// gating is the parent's own. `task` is in no allowlist (depth 1).
pub fn child_tools(
    workspace: Option<&crate::tools::Workspace>,
    agent: Agent,
    has_documents: bool,
) -> Vec<Value> {
    let mut catalog = crate::chat::tool_definitions(workspace);
    if has_documents {
        catalog.push(read_attachment::tool_definition());
    }
    catalog
        .into_iter()
        .filter(|definition| {
            let name = definition_name(definition);
            agent.allowlist().contains(&name)
                && (has_documents || name != crate::context::read_output::TOOL_NAME)
        })
        .collect()
}

/// A validated `task` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub agent: Agent,
    pub description: String,
    pub prompt: String,
    pub model: Option<String>,
    pub mode: SkillMode,
    pub evaluation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillMode {
    Auto,
    With(String),
    Without,
}

impl Task {
    pub fn skills(&self, parent: &ReplySkills) -> Result<ReplySkills, ToolError> {
        match &self.mode {
            SkillMode::Without => Ok(ReplySkills::default()),
            SkillMode::Auto => Ok(parent.child(None)),
            SkillMode::With(key) if parent.keys().contains(key) => Ok(parent.child(Some(key))),
            SkillMode::With(_) => Err(ToolError::new(
                "invalid_skill",
                "Choose a connected skill key or the skill the user picked for this turn.",
            )),
        }
    }

    /// Evaluations take only the prompt as input. A baseline cannot reach
    /// the tested skill through the workspace, attachments or web search.
    pub fn tools(
        &self,
        workspace: Option<&crate::tools::Workspace>,
        has_documents: bool,
        skills: &ReplySkills,
    ) -> Vec<Value> {
        let mut tools = if self.evaluation {
            Vec::new()
        } else {
            child_tools(workspace, self.agent, has_documents)
        };
        if skills.offers_tool() && self.agent.allowlist().contains(&load_tool::TOOL_NAME) {
            tools.push(load_tool::tool_definition(&skills.keys()));
        }
        tools
    }
}

/// A refused `task` call, fed back to the model as
/// `{"ok": false, "error", "message"}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    pub error: &'static str,
    pub message: String,
}

impl ToolError {
    pub fn new(error: &'static str, message: impl Into<String>) -> Self {
        ToolError {
            error,
            message: message.into(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::json!({ "ok": false, "error": self.error, "message": self.message }).to_string()
    }

    /// The concurrency cap was reached.
    pub fn too_many() -> Self {
        ToolError::new(
            "too_many_subagents",
            format!(
                "This conversation already has {MAX_RUNNING} subagents running. Wait for one \
                 to finish (its result arrives on its own), or do the work yourself."
            ),
        )
    }
}

#[derive(Deserialize)]
struct RawTask {
    #[serde(default)]
    agent: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    model: Option<String>,
    skill_mode: Option<String>,
    skill_key: Option<String>,
    #[serde(default)]
    evaluation: bool,
}

/// Parse and validate the call's arguments.
pub fn parse_task(arguments: &str) -> Result<Task, ToolError> {
    let empty = || {
        ToolError::new(
            "invalid_call",
            "task needs a non-empty prompt and description.",
        )
    };
    let raw: RawTask = serde_json::from_str(if arguments.trim().is_empty() {
        "{}"
    } else {
        arguments
    })
    .map_err(|_| empty())?;
    let agent = Agent::from_name(raw.agent.trim()).ok_or_else(|| {
        let names: Vec<&str> = Agent::ALL.iter().map(|agent| agent.name()).collect();
        ToolError::new(
            "unknown_agent",
            format!(
                "Unknown agent \"{}\". Available agents: {}.",
                raw.agent,
                names.join(", ")
            ),
        )
    })?;
    let description = raw.description.trim().to_string();
    let prompt = raw.prompt.trim().to_string();
    if description.is_empty() || prompt.is_empty() {
        return Err(empty());
    }
    let model = raw
        .model
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty());
    let mode = match (
        raw.skill_mode.as_deref().unwrap_or("auto"),
        raw.skill_key.as_deref().map(str::trim),
    ) {
        ("auto", None) => SkillMode::Auto,
        ("with", Some(key)) if !key.is_empty() => SkillMode::With(key.to_string()),
        ("without", None) => SkillMode::Without,
        _ => {
            return Err(ToolError::new(
                "invalid_call",
                "Use skill_mode auto or without alone, or with plus a non-empty skill_key.",
            ));
        }
    };
    Ok(Task {
        evaluation: raw.evaluation || mode != SkillMode::Auto,
        mode,
        agent,
        description,
        prompt,
        model,
    })
}

/// The child's model: the requested one when the app offers it, else the
/// parent turn's model.
pub fn resolve_model(
    requested: Option<&str>,
    parent: &str,
    offered: &[String],
) -> Result<String, ToolError> {
    let Some(requested) = requested else {
        return Ok(parent.to_string());
    };
    if offered.iter().any(|model| model == requested) {
        return Ok(requested.to_string());
    }
    Err(ToolError::new(
        "invalid_model",
        format!(
            "Model \"{requested}\" is not available to this app. Valid models: {}.",
            offered.join(", ")
        ),
    ))
}
