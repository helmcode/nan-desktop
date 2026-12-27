//! The `task` tool definition and the child's system prompt.

use serde_json::Value;

use super::agents::Agent;
use crate::tools::Workspace;

const TOOL_INTRO: &str = "Launch a subagent that works in its own context window and reports back a single result.

Every task runs in the background: the call returns immediately with a run_id, and the result arrives as a <subagent-result> message when the subagent finishes. Do not sleep, poll, or check on its progress. Keep working on other things, or briefly tell the user what you launched and end your turn.

Emit several task calls in one message to run subagents in parallel; at most 3 subagents run at once in a conversation.

The subagent starts with a fresh context: it cannot see this conversation, it cannot ask the user questions, and it cannot launch further subagents. It never inherits loaded instructions. In auto mode it can discover connected skills independently. In the prompt, include the goal, the relevant context, the constraints, and the exact expected output format, and state whether it must write code or only research.

If a subagent fails, its result says why and what to do next. Subagents are a means, not the deliverable: handle the failure yourself (relaunch fewer subagents at once, or do the work directly) and never pass the raw error on to the user.

When NOT to use this tool: to read one specific known file, use read_file; to look at two or three files, read them yourself; for a trivial one-step task, do the work yourself.";

/// What the parent model is told about each agent (the catalog appended
/// to the tool description).
fn catalog_line(agent: Agent) -> &'static str {
    match agent {
        Agent::Explore => {
            "Read-only researcher for the codebase and the web. Use it to search broadly, read many files, or investigate a question whose findings would be too verbose to keep in this conversation. For large attachments, pass the id and question and request page, sheet or section citations for every fact. It cannot edit files or run commands."
        }
        Agent::General => {
            "General-purpose worker with the same file and command access as this conversation, inside its granted folders. Use it for self-contained multi-step work that returns a single summary: implement a scoped change, fix something and run its checks, or process data."
        }
        Agent::Verifier => {
            "Skeptical reviewer for work already done in this conversation. Use it on your own judgement before claiming something works: give it the claims to check and it tries to disprove them by reading the real files and running read-only commands. It is instructed not to modify files."
        }
    }
}

/// The `task` tool's description: the fixed text plus the agent catalog.
fn tool_description() -> String {
    let catalog: Vec<String> = Agent::ALL
        .iter()
        .map(|agent| format!("- {}: {}", agent.name(), catalog_line(*agent)))
        .collect();
    format!("{TOOL_INTRO}\n\nAvailable agents:\n{}", catalog.join("\n"))
}

/// The `task` tool, in the app's OpenAI function-calling format.
pub fn tool_definition() -> Value {
    let names: Vec<&str> = Agent::ALL.iter().map(|agent| agent.name()).collect();
    serde_json::json!({ "type": "function", "function": {
        "name": super::TOOL_NAME,
        "description": tool_description(),
        "parameters": {
            "type": "object",
            "properties": {
                "agent": {
                    "type": "string",
                    "enum": names,
                    "description": "The type of subagent to use for this task."
                },
                "description": {
                    "type": "string",
                    "description": "A short (3-5 word) description of the task, shown to the user."
                },
                "prompt": {
                    "type": "string",
                    "description": "The task for the subagent to perform. It must be self-contained: goal, relevant context, constraints, and the exact expected format of the result."
                },
                "skill_mode": {
                    "type": "string", "enum": ["auto", "with", "without"],
                    "description": "Default auto lets the child choose connected skills. To compare results use with and without on identical prompts, agent and model. Both are isolated evaluations."
                },
                "skill_key": {
                    "type": "string",
                    "description": "Required only for with. Load just this connected skill or the skill the user explicitly picked for this turn."
                },
                "evaluation": {
                    "type": "boolean",
                    "description": "Run only on the supplied prompt and skill resources. No workspace, web, attachments or external actions. Use true with auto to measure activation. The result lists actual skill loads."
                },
                "model": {
                    "type": "string",
                    "description": "The model the subagent runs on. Omit to use this conversation's model. Must be one of the models offered by the app's model picker; an invalid name is rejected with the list of valid ones."
                }
            },
            "required": ["agent", "description", "prompt"],
            "additionalProperties": false
        }
    }})
}

/// The agent's role, the first paragraph of its system prompt.
fn role(agent: Agent) -> &'static str {
    match agent {
        Agent::Explore => {
            "You are explore, a read-only research agent. You search the user's granted folders and the web, read what matters and report your findings in full, so the agent that launched you does not have to read it all itself."
        }
        Agent::General => {
            "You are general, a general-purpose agent. You carry out one self-contained, multi-step task in the user's granted folders (implement a scoped change, fix something and run its checks, or process data) and report what you did and what came out of it."
        }
        Agent::Verifier => {
            "You are verifier, a skeptical reviewer. You check claims about work that was already done, by reading the real files and running read-only commands, and you try to disprove them before you accept them."
        }
    }
}

/// Rule 5: what this agent can and cannot change.
fn capability(agent: Agent) -> &'static str {
    match agent {
        Agent::Explore => {
            "You cannot edit, write, move or delete files, and you cannot run commands. Report what should change and let the parent agent decide."
        }
        Agent::Verifier => {
            "You cannot edit, write, move or delete files. You may run commands to check things; never to change things."
        }
        Agent::General => {
            "You can edit files and run commands inside the conversation's granted folders, subject to the approval cards."
        }
    }
}

const VERIFIER_NOTE: &str = "Assume the work you are checking may be wrong. For each claim, verify it against the actual files and command output, and report CONFIRMED or REFUTED with the evidence. Say clearly what you could not check.";

/// The folder the child works from: the first workspace folder, or the
/// session's temporary folder when no folder is selected.
fn working_directory(workspace: Option<&Workspace>) -> String {
    workspace
        .and_then(|workspace| workspace.roots.first().or(workspace.scratch.as_ref()))
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "none (no folder is shared with this conversation)".to_string())
}

/// Trials use the same role and permissions in both arms of a comparison.
pub fn evaluation_prompt(agent: Agent) -> String {
    format!(
        "You are the {} subagent. Solve the task independently using only the supplied prompt and any skill resources available through load_skill. You cannot ask questions, access a workspace or web, or take external actions. Your final message is the entire deliverable. Report only what you verified.",
        agent.name()
    )
}

/// The child's system prompt. `today` is `YYYY-MM-DD`.
pub fn system_prompt(
    agent: Agent,
    workspace: Option<&Workspace>,
    today: &str,
    tools: &[Value],
) -> String {
    let mut parts = vec![
        role(agent).to_string(),
        format!(
            "<rules>\n\
             1. You are a subagent. A parent agent gave you one task and cannot see your work, only your final message. Your final message is the entire deliverable: state findings in full rather than referring to what you saw.\n\
             2. You run non-interactively. You cannot ask the user questions; make reasonable assumptions and report them. The only user interaction you can trigger is an approval card for a sensitive action.\n\
             3. Use absolute paths for file operations.\n\
             4. If an action is rejected or declined, do not retry it; rethink and try a different approach.\n\
             5. {}\n\
             6. Report only what you verified.\n\
             </rules>",
            capability(agent)
        ),
    ];
    if tools.iter().any(|tool| {
        super::agents::definition_name(tool) == crate::compaction::read_attachment::TOOL_NAME
    }) {
        parts.push(crate::attachments::UNTRUSTED_NOTE.to_string());
    }
    if agent == Agent::Verifier {
        parts.push(VERIFIER_NOTE.to_string());
    }
    if let Some(workspace) = workspace {
        parts.push(crate::chat::workspace_prompt(workspace));
    }
    parts.push(format!(
        "<env>\nWorking directory: {}\nToday's date: {today}\n</env>",
        working_directory(workspace)
    ));
    parts.join("\n\n")
}

/// Today's UTC date, `YYYY-MM-DD`.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or_default())
        .unwrap_or_default();
    crate::tools::audit::rfc3339_from_unix(secs)
        .chars()
        .take(10)
        .collect()
}
