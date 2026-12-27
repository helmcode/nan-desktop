use super::{
    estimate, overflow,
    request::Session,
    trim,
    usage::{self, Meter},
};
use crate::{
    chat::{self, ErrorKind},
    chat_store::{self, ChatMessageRow},
    models,
    telemetry::EventSpec,
    turn,
};
use serde_json::{Value, json};
use std::path::Path;

fn msg(role: &str, content: &str) -> Value {
    json!({"role":role,"content":content})
}

fn tools() -> Vec<Value> {
    vec![json!({"type":"function","function":{"name":"read_file","description":"read"}})]
}

fn history() -> Vec<Value> {
    vec![
        msg("system", "rules"),
        msg("system", "skill"),
        msg("system", "attachment guard"),
        msg("user", &"x".repeat(6000)),
        msg("assistant", "a"),
        msg("user", "b"),
        msg("assistant", "c"),
        msg("user", "d"),
        msg("assistant", "e"),
        msg("system", "video"),
        msg("user", "now"),
    ]
}

fn exchange(id: &str) -> Vec<Value> {
    vec![
        json!({"role":"assistant","tool_calls":[{"id":id},{"id":format!("{id}2")}]}),
        json!({"role":"tool","tool_call_id":id,"content":"first result"}),
        json!({"role":"tool","tool_call_id":format!("{id}2"),"content":"second result"}),
    ]
}

#[test]
fn counts_unicode_tools_and_images_without_base64() {
    assert_eq!(estimate::tokens("界".repeat(40).chars().count()), 13);
    assert_eq!(estimate::tokens(1), 1);
    let part = |n| json!({"type":"image_url","image_url":{"url":"x".repeat(n)}});
    let image = |parts: Vec<Value>| json!({"role":"user","content":parts});
    let one = usage::message(&image(vec![part(4)]));
    assert_eq!(one, usage::message(&image(vec![part(40000)])));
    assert_eq!(
        usage::message(&image(vec![part(4), part(4)])),
        one + usage::IMAGE_TOKENS
    );
    assert!(
        usage::message(&image(vec![
            part(4),
            json!({"type":"text","text":"x".repeat(1000)})
        ])) > one
    );
    assert!(usage::request(&history(), &tools()) > usage::request(&history(), &[]));
}

#[test]
fn catalog_reserves_output_only_with_valid_limits() {
    let mut catalog = models::embedded().clone();
    let model = &mut catalog.models[0];
    let id = model.id.clone();
    model.context_window = Some(100);
    assert_eq!(usage::useful_window(&catalog, &id), None);
    for (out, want) in [(0, None), (10, Some(90)), (100, None), (101, None)] {
        catalog.models[0].max_output_tokens = Some(out);
        assert_eq!(usage::useful_window(&catalog, &id), want);
    }
    assert_eq!(usage::useful_window(&catalog, "missing"), None);
}

#[test]
fn actual_plus_suffix_is_scoped_and_invalidated_by_projection_changes() {
    let make =
        |dir: &str, profile: &str, id, model: &str| Meter::new(Path::new(dir), profile, id, model);
    let current = || make("one", "p", 17, "m");
    let mut meter = current();
    let mut messages = history();
    let body = chat::request_body("m", &messages, &tools());
    let full = usage::request(&messages, &tools());
    assert_eq!(meter.measure(&body), full);
    meter.finish(Some(123));
    messages.push(msg("assistant", "answer"));
    messages.push(msg("user", "next"));
    let next = chat::request_body("m", &messages, &tools());
    let expected = 123 + usage::request(&messages[history().len()..], &[]);
    assert_eq!(meter.measure(&next), expected);
    meter.finish(None);
    assert_eq!(current().measure(&next), expected);
    for mut other in [
        make("two", "p", 17, "m"),
        make("one", "q", 17, "m"),
        make("one", "p", 18, "m"),
        make("one", "p", 17, "other"),
    ] {
        assert_eq!(other.measure(&body), full);
    }
    assert_eq!(
        meter.measure(&chat::request_body("m", &messages, &[])),
        usage::request(&messages, &[])
    );
    messages[3] = msg("user", "edited");
    assert_eq!(
        meter.measure(&chat::request_body("m", &messages, &tools())),
        usage::request(&messages, &tools())
    );
}

const OVER: &str = r#"{"error":{"code":"context_length_exceeded"}}"#;

#[test]
fn classifies_only_explicit_context_errors() {
    for body in [
        OVER,
        r#"{"error":{"type":"context_length_exceeded"}}"#,
        r#"{"error":{"message":"This model's maximum context length is 8192 tokens. However, you requested 9000 tokens."}}"#,
        r#"{"message":"The input (9000 tokens) is longer than the model's context length (8192 tokens)."}"#,
        r#"{"detail":"This model's maximum context length is 4096 tokens. However, your request has 5000 input tokens."}"#,
        "This model's maximum context length is 100 tokens. However, you passed 140 tokens.",
        "CONTEXT LENGTH EXCEEDED",
        "Prompt is too long: 9000 tokens > 8000 maximum",
        r#"{"object":"error","type":"BadRequestError","code":400,"message":"This model's maximum context length is 8192 tokens. However, your request has 9000 input tokens."}"#,
        r#"{"error":{"type":"exceed_context_size_error","message":"the request exceeds the available context size"}}"#,
        r#"{"error":{"message":"Requested token count exceeds the model's maximum context length of 8192 tokens."}}"#,
        r#"{"error":{"code":"context_length_exceeded","param":"messages","message":"tool output too long"}}"#,
    ] {
        assert!(overflow::matches(body), "{body}");
    }
    for body in [
        "This is a text-only model. Remove image input.",
        r#"{"error":{"message":"tools are not supported"}}"#,
        r#"{"message":"max_tokens must be positive"}"#,
        r#"{"message":"This model's maximum context length is unknown"}"#,
        r#"{"prompt":"context length exceeded","error":"invalid tools"}"#,
        r#"{"error":"context length exceeded""#,
        r#"{"error":{"code":"invalid_tools","message":"prompt too long"}}"#,
        r#"{"error":{"code":"unsupported_parameter","message":"context length exceeded"}}"#,
        r#"{"error":{"param":"tools","message":"This model's maximum context length is 8192 tokens."}}"#,
        r#"{"error":{"type":"function_schema_error","message":"Prompt is too long"}}"#,
        r#"{"error":{"message":"Invalid tool schema: says 'this model's maximum context length is 8192 tokens'"}}"#,
        r#"{"error":{"message":"Bad JSON near: context length exceeded"}}"#,
        "Unknown parameter stream_options. Prompt is too long for this tool.",
        "not json",
        "",
    ] {
        assert!(!overflow::matches(body), "{body}");
    }
}

#[test]
fn subagent_results_do_not_displace_user_turns_on_overflow()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::subagents::{child, store::Status};
    let report =
        |id| child::result_message(id, "explore", "check", Status::Completed, None, "done");
    let mut rows = image_rows()?;
    for id in 1..=3 {
        let mut row = rows[3].clone();
        row.role = crate::subagents::RESULT_ROLE.into();
        row.content = report(id);
        rows.push(row);
    }
    let prefix = turn::history_messages(&rows, false, None);
    let mut expected = prefix.clone();
    expected.drain(0..2);
    let mut meter = Meter::standalone(chat::DEFAULT_MODEL.to_owned());
    meter.window = None;
    let mut session = Session::new(meter, prefix.clone(), prefix, tools(), false);
    session.rows = rows;
    // A report drained between rounds is live and must also survive the retry.
    session.messages.push(msg("user", &report(4)));
    expected.push(msg("user", &report(4)));
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 1, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_eq!(script.bodies[1]["messages"], json!(expected));
    Ok(())
}

#[test]
fn trim_keeps_system_tail_pairs_and_last_round() {
    let prefix = history();
    let mut live = exchange("old");
    crate::browser::attach_screenshots(&mut live, &["data:image/jpeg;base64,AA".into()], true);
    live.extend(exchange("new"));
    let original = live.clone();
    assert!(crate::attachments::has_media_parts(&original));
    assert!(trim::mask(&mut live, &mut super::TurnBudget::default()));
    assert!(!trim::mask(&mut live, &mut super::TurnBudget::default()));
    for i in [1, 2] {
        assert_ne!(live[i]["content"], original[i]["content"]);
        assert_eq!(live[i]["tool_call_id"], original[i]["tool_call_id"]);
    }
    assert_eq!(live[0], original[0]);
    assert_eq!(live[3]["role"], "user");
    assert_eq!(
        live[3]["content"],
        "(Browser screenshot omitted to save context. Use browser_read to check the page again if needed.)"
    );
    assert!(!crate::attachments::has_media_parts(&live));
    assert_eq!(live[4..], original[4..]);
    for to_free in [Some(1), None] {
        let mut trimmed = prefix.clone();
        assert_eq!(trim::history(&mut trimmed, prefix.len(), to_free, &[]), 2);
        let mut expected = prefix.clone();
        expected.drain(3..5);
        assert_eq!(trimmed, expected);
    }
}

#[test]
fn mask_preserves_file_and_browser_declines_without_tool_text() {
    let mut live = exchange("old");
    live[1]["content"] = chat::outcome_for_model(Err(crate::tools::Rejection::new(
        "declined",
        "file details",
    )))
    .into();
    live[2]["content"] = crate::browser::navigated_unapproved("private.example").into();
    let mut ordinary = exchange("other");
    ordinary[1]["content"] = crate::browser::tools::ok_page(
        "declined",
        Some(r#"{"ok":false,"error":"declined"}"#.into()),
    )
    .into();
    live.extend(ordinary);
    live.extend(exchange("latest"));
    let original = live.clone();
    assert!(trim::mask(&mut live, &mut super::TurnBudget::default()));
    for i in [1, 2] {
        assert_eq!(live[i]["tool_call_id"], original[i]["tool_call_id"]);
        assert_eq!(
            live[i]["content"],
            "[The user declined this action. Do not retry it. Ask the user how to proceed.]"
        );
    }
    assert_eq!(
        live[4]["content"],
        "[Earlier tool result hidden to save context.]"
    );
    assert_eq!(live[6..], original[6..]);
    assert!(!trim::mask(&mut live, &mut super::TurnBudget::default()));
}

#[test]
fn mask_preserves_declines_with_only_the_app_budget_note() {
    let declined = chat::outcome_for_model(Err(crate::tools::Rejection::new("declined", "no")));
    let max = chat::MAX_TOOL_ROUNDS;
    for next in max - turn::BUDGET_WARNING_ROUNDS..=max {
        let mut live = exchange("old");
        live[1]["content"] = format!("{declined}\n\n[Note from the app: unrelated text]").into();
        live[2]["content"] = declined.clone().into();
        assert!(turn::append_note(&mut live, turn::budget_note(next, max)));
        let latest = exchange("latest");
        live.extend_from_slice(&latest);

        assert!(trim::mask(&mut live, &mut super::TurnBudget::default()));
        assert_eq!(
            live[1]["content"],
            "[Earlier tool result hidden to save context.]"
        );
        assert_eq!(
            live[2]["content"],
            "[The user declined this action. Do not retry it. Ask the user how to proceed.]"
        );
        assert_eq!(live[3..], latest);
        assert!(!trim::mask(&mut live, &mut super::TurnBudget::default()));
    }
}

#[test]
fn mask_distinguishes_declined_image_saves_from_generation_and_other_save_errors() {
    use crate::{images, tools};

    let result = |kind, outside| {
        let save = tools::image_save_for_model(&tools::ImageSave::Failed {
            requested: "requested.png".into(),
            outside,
            rejection: tools::Rejection::new(kind, "private details"),
        });
        images::tool_result_with_save(&Ok("generated.png".into()), Some(save))
    };
    for (outside, with_note) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut live = exchange("images");
        for call in [0, 1] {
            live[0]["tool_calls"][call]["function"] = json!({"name":images::TOOL_NAME});
        }
        live[1]["content"] = result("io", outside).into();
        live[2]["content"] = result("declined", outside).into();
        if with_note {
            let max = chat::MAX_TOOL_ROUNDS;
            assert!(turn::append_note(
                &mut live,
                turn::budget_note(max - 1, max)
            ));
        }
        live.extend(exchange("latest"));

        assert!(trim::mask(&mut live, &mut super::TurnBudget::default()));
        assert_eq!(
            live[1]["content"],
            "[Earlier tool result hidden to save context.]"
        );
        assert_eq!(
            live[2]["content"],
            "[The image was generated. The user declined the proposed copy. The image was not saved to the requested path. Do not retry the save.]",
            "outside={outside}, with_note={with_note}"
        );
        assert!(!trim::mask(&mut live, &mut super::TurnBudget::default()));
    }
}

#[test]
fn trim_stops_at_eighty_and_includes_tools_and_live_results() {
    let mut prefix = history();
    prefix.splice(5..5, [msg("user", "more"), msg("assistant", "answer")]);
    let live = exchange("live");
    let mut expected = prefix.clone();
    expected.drain(3..5);
    let total = usage::request(&expected, &tools()) + usage::request(&live, &[]);
    let window = (total * 5).div_ceil(4);
    for (limit, extra_cut) in [(window, false), (window - 1, true)] {
        let mut meter = Meter::new(Path::new("boundary"), "p", 1, chat::DEFAULT_MODEL);
        meter.window = Some(limit);
        let mut session = Session::new(meter, prefix.clone(), prefix.clone(), tools(), false);
        session.messages.extend(live.clone());
        let mut script = Script::default();
        assert_eq!(
            script.run(&mut session, 1, &[(400, OVER), (200, "")]),
            Ok(true)
        );
        let mut kept = expected.clone();
        if extra_cut {
            kept.drain(3..5);
        }
        kept.extend(live.clone());
        assert_eq!(script.bodies[1]["messages"], json!(kept));
    }
}

fn session(usage: bool) -> Session {
    let mut traced = history();
    traced.splice(8..8, exchange("replay"));
    let mut meter = Meter::new(Path::new("test"), "p", 1, chat::DEFAULT_MODEL);
    meter.window = Some(1800);
    Session::new(meter, traced, history(), tools(), usage)
}

#[derive(Default)]
struct Script {
    bodies: Vec<Value>,
    events: Vec<EventSpec>,
}

impl Script {
    fn run(
        &mut self,
        session: &mut Session,
        round: usize,
        responses: &[(u16, &str)],
    ) -> Result<bool, ErrorKind> {
        self.send(session, round, responses)
            .map(|(_, offered)| offered)
    }

    fn send(
        &mut self,
        session: &mut Session,
        round: usize,
        responses: &[(u16, &str)],
    ) -> Result<(reqwest::Response, bool), ErrorKind> {
        let mut replies = responses.iter();
        let reply = tauri::async_runtime::block_on(session.send(
            round,
            chat::MAX_TOOL_ROUNDS,
            |rows, replay| turn::history_messages(rows, replay, None),
            |body| {
                self.bodies.push(body);
                std::future::ready(replies.next().ok_or(ErrorKind::Protocol).and_then(
                    |&(status, text)| {
                        tauri::http::Response::builder()
                            .status(status)
                            .body(text.to_owned())
                            .map(reqwest::Response::from)
                            .map_err(protocol)
                    },
                ))
            },
            |_| None,
            |event| self.events.push(event),
        ));
        assert_eq!(replies.len(), 0);
        reply
    }

    fn stages(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|e| e.props.get("stage")?.as_str())
            .collect()
    }
}

#[test]
fn overflow_recovers_before_images_or_tools_and_counts_each_attempt() {
    let mut session = session(true);
    let mut script = Script::default();
    session.messages.extend(exchange("live"));
    crate::browser::attach_screenshots(
        &mut session.messages,
        &["data:image/jpeg;base64,AA".into()],
        true,
    );
    assert_eq!(
        script.run(&mut session, 1, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_eq!(script.bodies.len(), 2);
    for body in &script.bodies {
        assert_eq!(body["stream_options"], json!({"include_usage":true}));
        assert_eq!(body["tools"], json!(tools()));
        assert_eq!(body["tool_choice"], "auto");
    }
    assert!(crate::attachments::has_media_parts(&session.messages));
    assert!(!session.images_dropped);
    assert!(session.rejected.is_none());
    assert!(!script.bodies[1].to_string().contains("replay"));
    assert!(script.bodies[1].to_string().contains("live2"));
    assert_eq!(script.events.len(), 4);
    assert_eq!(script.events[0].props["bucket"], "gt100");
    assert_ne!(script.events[2].props["bucket"], "gt100");
    assert_eq!(script.stages(), ["received", "recovered"]);
}

#[test]
fn overflow_keeps_output_handles_and_declines_after_rebasing() -> Result<(), &'static str> {
    let mut session = session(false);
    let calls = ["read_file", "write_file"].map(|name| chat::ToolCall {
        id: name.into(),
        name: name.into(),
        arguments: "{}".into(),
    });
    session.begin_round();
    session.messages.push(chat::live_tool_calls("", &calls));
    let output = "x".repeat(20_000);
    session.push_result(&calls[0], output.clone());
    let preview = session
        .messages
        .last()
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default();
    assert!(preview.contains("[Output truncated:"), "{preview}");
    let declined = chat::outcome_for_model(Err(crate::tools::Rejection::new("declined", "no")));
    session.push_result(&calls[1], declined);
    super::note_skipped_calls(&mut session.messages);
    session.begin_round();
    let latest = exchange("latest");
    session.messages.extend_from_slice(&latest);
    session.begin_round();

    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 2, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    let live = &session.messages[session.messages.len() - 6..];
    assert_eq!(&live[3..], latest);
    assert!(
        live[2]["content"]
            .as_str()
            .is_some_and(|s| s.contains("Do not retry"))
    );
    let id = live[1]["content"]
        .as_str()
        .and_then(|s| s.strip_prefix("[Hidden: "))
        .and_then(|s| s.strip_suffix(']'))
        .ok_or("missing output handle")?;
    assert_eq!(session.budget.store.get(id), Some(output.as_str()));
    Ok(())
}

#[test]
fn tool_parameter_overrides_overflow_code_and_preserves_history() {
    let error = r#"{"error":{"code":"context_length_exceeded","param":"tools[0].function.description","message":"Tool description too long"}}"#;
    let mut session = session(true);
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, error), (200, "")]),
        Ok(true)
    );
    assert_eq!(script.bodies[1]["messages"], script.bodies[0]["messages"]);
    assert!(script.bodies[1].get("stream_options").is_none());
    assert!(script.stages().is_empty());
}

#[test]
fn second_overflow_falls_through_once_and_non_context_keeps_the_cascade() {
    for (error, stages) in [
        (OVER, vec!["received", "received"]),
        ("invalid tools", vec![]),
    ] {
        let mut session = session(false);
        let mut script = Script::default();
        assert_eq!(
            script.run(&mut session, 0, &[(400, error), (400, error), (200, "")]),
            Ok(false)
        );
        assert_eq!(script.bodies.len(), 3);
        assert!(script.bodies[0].get("stream_options").is_none());
        assert_eq!(script.bodies[1]["tools"], json!(tools()));
        assert!(!script.bodies[1].to_string().contains("replay"));
        assert_eq!(
            script.bodies[1].to_string().contains(&"x".repeat(6000)),
            error != OVER
        );
        assert!(script.bodies[2].get("tools").is_none());
        assert_eq!(script.bodies[2]["messages"], script.bodies[1]["messages"]);
        assert_eq!(script.stages(), stages);
    }
}

#[test]
fn unknown_window_waits_for_overflow_and_final_round_never_offers_tools() {
    let mut session = session(false);
    session.meter.window = None;
    let mut script = Script::default();
    assert_eq!(
        script.run(
            &mut session,
            chat::MAX_TOOL_ROUNDS,
            &[(400, OVER), (400, OVER)]
        ),
        Err(ErrorKind::Server)
    );
    assert_eq!(script.bodies.len(), 2);
    assert!(script.bodies[0].to_string().contains("replay"));
    assert!(!script.bodies[1].to_string().contains(&"x".repeat(6000)));
    assert!(script.bodies.iter().all(|body| body.get("tools").is_none()));
    assert_eq!(script.events[0].props["bucket"], "unknown");
    assert_eq!(script.stages(), ["received", "received"]);
}

#[test]
fn unrelated_image_rejection_and_non_400_still_use_existing_paths() {
    let mut session = session(false);
    crate::browser::attach_screenshots(
        &mut session.messages,
        &["data:image/jpeg;base64,AA".into()],
        true,
    );
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 1, &[(400, "text-only model"), (200, "")]),
        Ok(true)
    );
    assert!(session.images_dropped);
    assert!(!crate::attachments::has_media_parts(&session.messages));
    assert_eq!(
        script.run(&mut session, 2, &[(429, OVER)]),
        Err(ErrorKind::RateLimited)
    );
    assert!(script.stages().is_empty());
}

fn image_rows() -> Result<Vec<ChatMessageRow>, Box<dyn std::error::Error>> {
    let dir = tempfile::TempDir::new()?;
    let conn = chat_store::open_db(dir.path())?;
    let conv = chat_store::insert_conversation(&conn, "p", "images")?;
    for name in ["old", "kept", "recent"] {
        let images = if name == "recent" {
            vec![]
        } else {
            vec![serde_json::from_value(json!({
                "id":name, "kind":"image", "name":format!("{name}.jpg"), "size":1,
                "description":format!("description of {name}")
            }))?]
        };
        chat_store::insert_user_message(&conn, conv, name, &images)?;
        chat_store::insert_message(&conn, conv, "assistant", "ok", None)?;
    }
    chat_store::insert_user_message(&conn, conv, "now", &[])?;
    Ok(chat_store::list_messages(&conn, conv)?)
}

#[test]
fn overflow_keeps_three_user_turns_even_with_child_reports()
-> Result<(), Box<dyn std::error::Error>> {
    let mut rows = image_rows()?;
    let mut report = rows[3].clone();
    report.role = crate::subagents::RESULT_ROLE.into();
    report.content = "child report".into();
    rows.insert(4, report);
    let prefix = turn::history_messages(&rows, false, None);
    let meter = Meter::new(Path::new("reports"), "p", 1, chat::DEFAULT_MODEL);
    let mut session = Session::new(meter, prefix.clone(), prefix, tools(), false);
    session.rows = rows;
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_eq!(
        session.messages,
        turn::history_messages(&session.rows[2..], false, None)
    );
    Ok(())
}

#[test]
fn untrimmable_overflow_uses_image_descriptions_without_tools()
-> Result<(), Box<dyn std::error::Error>> {
    let mut rows = image_rows()?;
    rows.truncate(1);
    let load = |_: &crate::attachments::AttachmentRecord| Some("data:image/jpeg;base64,AA".into());
    let prefix = turn::history_messages(&rows, false, Some(&load));
    let meter = Meter::new(Path::new("short"), "p", 1, chat::DEFAULT_MODEL);
    let mut session = Session::new(meter, prefix.clone(), prefix, vec![], true);
    session.rows = rows;
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, OVER), (200, "")]),
        Ok(false)
    );
    assert_eq!(script.bodies.len(), 2);
    assert!(
        script.bodies[0]["messages"]
            .to_string()
            .contains("image_url")
    );
    assert_eq!(
        script.bodies[1]["messages"],
        json!(turn::history_messages(&session.rows, false, None))
    );
    assert_eq!(
        script.bodies[1]["stream_options"],
        json!({"include_usage":true})
    );
    assert!(session.images_dropped);
    assert!(session.rejected.is_none());
    assert_eq!(script.stages(), ["received"]);
    Ok(())
}

#[test]
fn second_overflow_uses_image_descriptions_before_dropping_tools()
-> Result<(), Box<dyn std::error::Error>> {
    check_image_retry_after_trim(OVER, false)
}

#[test]
fn image_retry_after_trim_only_flags_retained_rows() -> Result<(), Box<dyn std::error::Error>> {
    check_image_retry_after_trim("bad image", true)
}

fn check_image_retry_after_trim(
    second_error: &str,
    rejected: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let rows = image_rows()?;
    let load = |_: &crate::attachments::AttachmentRecord| Some("data:image/jpeg;base64,AA".into());
    let prefix = turn::history_messages(&rows, false, Some(&load));
    let meter = Meter::new(Path::new("images"), "p", 1, chat::DEFAULT_MODEL);
    let mut session = Session::new(meter, prefix.clone(), prefix, tools(), false);
    session.meter.window = None;
    session.rows = rows;
    let mut script = Script::default();
    assert_eq!(
        script.run(
            &mut session,
            0,
            &[(400, OVER), (400, second_error), (200, "")]
        ),
        Ok(true)
    );
    let kept = &session.rows[2..];
    assert_eq!(
        script.bodies[1]["messages"],
        json!(turn::history_messages(kept, false, Some(&load)))
    );
    assert_eq!(
        script.bodies[2]["messages"],
        json!(turn::history_messages(kept, false, None))
    );
    assert_eq!(script.bodies[2]["tools"], json!(tools()));
    assert!(session.images_dropped);
    if rejected {
        assert_eq!(session.rejected, Some(vec![(kept[0].id, "kept".into())]));
        assert_eq!(script.stages(), ["received"]);
    } else {
        assert!(session.rejected.is_none());
        assert_eq!(script.stages(), ["received", "received"]);
    }
    Ok(())
}

#[test]
fn missing_rows_after_trim_still_allow_a_screenshot_retry() {
    let mut session = session(false);
    session.messages.extend(exchange("live"));
    crate::browser::attach_screenshots(
        &mut session.messages,
        &["data:image/jpeg;base64,AA".into()],
        true,
    );
    let mut script = Script::default();
    assert_eq!(
        script.run(
            &mut session,
            1,
            &[(400, OVER), (400, "bad image"), (200, "")]
        ),
        Ok(true)
    );
    assert!(!crate::attachments::has_media_parts(&session.messages));
    assert_eq!(session.messages[0], exchange("live")[0]);
    assert!(session.rejected.is_none());
}

#[test]
fn invalid_usage_and_unknown_routes_are_estimate_only() {
    for data in [
        r#"{"usage":{"prompt_tokens":"10"}}"#,
        r#"{"usage":{"prompt_tokens":-1}}"#,
        r#"{"usage":{"prompt_tokens":0}}"#,
        r#"{"usage":{"prompt_tokens":1.5}}"#,
        r#"{"usage":{"prompt_tokens""#,
    ] {
        assert_eq!(usage::prompt_tokens(data), None);
    }
    assert!(!usage::supported("other", chat::DEFAULT_MODEL));
    assert!(!usage::supported(crate::profile::NAN_ID, "other"));
}

#[test]
fn calibrated_occupancy_requires_two_cuts_even_when_text_looks_small() {
    let mut prefix = history();
    prefix[3] = msg("user", "short");
    prefix.splice(
        5..5,
        [
            msg("user", &"y".repeat(900)),
            msg("assistant", "second"),
            msg("user", "keep"),
            msg("assistant", "third"),
        ],
    );
    let mut expected = prefix.clone();
    expected.drain(3..7);
    expected.extend(exchange("live"));
    let mut meter = Meter::new(Path::new("actual"), "p", 2, chat::DEFAULT_MODEL);
    meter.window = Some(1000);
    let mut session = Session::new(meter, prefix.clone(), prefix, tools(), true);
    let mut script = Script::default();
    assert_eq!(script.run(&mut session, 0, &[(200, "")]), Ok(true));
    session.meter.finish(Some(990));
    session.messages.extend(exchange("live"));
    assert!(usage::request(&session.messages, &tools()) < 800);
    assert_eq!(
        script.run(&mut session, 1, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_eq!(script.events[1].props["bucket"], "gt100");
    assert_eq!(script.bodies[2]["messages"], json!(expected));
    assert_eq!(script.events[3].props["bucket"], "lt50");
}

#[test]
fn replay_and_mask_savings_can_spare_the_oldest_turn() {
    let mut session = session(false);
    let mut older = exchange("old");
    older[1]["content"] = "x".repeat(3000).into();
    session.messages.extend(older);
    session.messages.extend(exchange("new"));
    let mut expected = history();
    let mut masked = exchange("old");
    masked.extend(exchange("new"));
    trim::mask(&mut masked, &mut super::TurnBudget::default());
    expected.extend(masked);
    let target = usage::request(&expected, &tools());
    session.meter.window = Some((target * 5).div_ceil(4));
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 2, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_eq!(script.events[0].props["bucket"], "gt100");
    assert_eq!(script.bodies[1]["messages"], json!(expected));
}

#[test]
fn oversized_errors_and_failed_retries_never_report_success() -> Result<(), tauri::http::Error> {
    let response = tauri::http::Response::builder()
        .status(400)
        .body(format!("{OVER}{}", " ".repeat(17000)))?;
    assert!(!tauri::async_runtime::block_on(overflow::read(
        response.into()
    )));
    let mut session = session(true);
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, OVER), (500, "")]),
        Err(ErrorKind::Server)
    );
    assert_eq!(script.stages(), ["received"]);
    Ok(())
}

#[test]
fn confirmed_overflow_changes_the_retry_body_or_skips_it() {
    let mut prefix = history();
    prefix.splice(5..5, [msg("user", "more"), msg("assistant", "answer")]);
    let mut session = Session::new(
        Meter::new(Path::new("forced"), "p", 3, chat::DEFAULT_MODEL),
        prefix.clone(),
        prefix,
        tools(),
        false,
    );
    session.meter.window = Some(100000);
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    let mut expected = history();
    expected.drain(3..5);
    assert_eq!(script.bodies[1]["messages"], json!(expected));
    assert_eq!(script.bodies[1]["tools"], json!(tools()));
    assert_eq!(script.stages(), ["received", "recovered"]);

    let bare = vec![msg("system", "rules"), msg("user", "now")];
    let meter = Meter::new(Path::new("forced"), "p", 4, chat::DEFAULT_MODEL);
    let mut session = Session::new(meter, bare.clone(), bare, tools(), false);
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, OVER), (200, "")]),
        Ok(false)
    );
    assert_eq!(script.bodies[0]["messages"], script.bodies[1]["messages"]);
    assert!(script.bodies[1].get("tools").is_none());
    assert_eq!(script.stages(), ["received"]);
}

#[test]
fn a_rejected_usage_option_is_retried_without_it_and_remembered() {
    let profile = "usage-test";
    for (model, responses, remembered) in [
        (
            "rejects-option",
            &[(400, "unknown field"), (200, "")][..],
            true,
        ),
        ("invalid-option", &[(422, OVER), (200, "")][..], true),
        (
            "rejects-tools",
            &[(400, "bad tools"), (400, "bad tools"), (200, "")][..],
            false,
        ),
    ] {
        let meter = Meter::new(Path::new("tolerated"), profile, 5, model);
        let mut session = Session::new(meter, history(), history(), tools(), true);
        let mut script = Script::default();
        assert!(script.run(&mut session, 0, responses).is_ok());
        assert_eq!(
            script.bodies[0]["stream_options"],
            json!({"include_usage":true})
        );
        assert!(script.bodies[1].get("stream_options").is_none());
        assert_eq!(script.bodies[1]["tools"], json!(tools()));
        assert_eq!(script.bodies[1]["messages"], script.bodies[0]["messages"]);
        assert_eq!(usage::rejected(profile, model), remembered);
        assert!(script.stages().is_empty());
    }
    let meter = Meter::new(Path::new("tolerated"), "p", 6, chat::DEFAULT_MODEL);
    let mut session = Session::new(meter, history(), history(), tools(), true);
    let mut script = Script::default();
    assert_eq!(script.run(&mut session, 0, &[(200, "")]), Ok(true));
    assert_eq!(
        script.run(&mut session, 1, &[(422, OVER)]),
        Err(ErrorKind::Server)
    );
    assert!(script.stages().is_empty());
    assert_eq!(
        script.run(&mut session, 1, &[(400, "bad tools"), (200, "")]),
        Ok(false)
    );
    assert!(
        script
            .bodies
            .iter()
            .all(|body| body["stream_options"].is_object())
    );
}

#[test]
fn repeated_422_does_not_trim_or_remove_tools_or_disable_the_route() {
    let meter = Meter::new(Path::new("tolerated"), "usage-test", 9, "invalid-request");
    let mut session = Session::new(meter, history(), history(), tools(), true);
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(422, OVER), (422, OVER)]),
        Err(ErrorKind::Server)
    );
    assert_eq!(script.bodies.len(), 2);
    assert_eq!(script.bodies[0]["messages"], script.bodies[1]["messages"]);
    assert_eq!(script.bodies[1]["tools"], json!(tools()));
    assert!(script.stages().is_empty());
    assert!(!usage::rejected("usage-test", "invalid-request"));
}

fn protocol<E>(_: E) -> ErrorKind {
    ErrorKind::Protocol
}

#[test]
fn the_route_and_the_stream_feed_the_next_estimate() -> Result<(), ErrorKind> {
    let dir = tempfile::TempDir::new().map_err(protocol)?;
    let conn = chat_store::open_db(dir.path()).map_err(protocol)?;
    let conv = chat_store::insert_conversation(&conn, "nan", "t").map_err(protocol)?;
    let row = chat_store::insert_in_progress_assistant(&conn, conv, Some("m")).map_err(protocol)?;
    let history = vec![msg("system", "rules"), msg("user", &"x".repeat(6000))];
    let text = r#"data: {"choices":[{"delta":{"content":"ok"}}]}"#;
    let usage = r#"data: {"choices":[],"usage":{"prompt_tokens":72}}"#;
    for (id, route, wire, stream, second) in [
        (
            7,
            crate::profile::NAN_ID,
            true,
            format!("{text}\n\n{usage}\n\n"),
            "lt50",
        ),
        (7, "other", false, format!("{text}\n\n{usage}\n\n"), "lt50"),
        (
            8,
            crate::profile::NAN_ID,
            true,
            format!("{text}\n\n"),
            "gt100",
        ),
    ] {
        let mut session = Session::for_route(
            Meter::new(dir.path(), route, id, chat::DEFAULT_MODEL),
            history.clone(),
            history.clone(),
            tools(),
        );
        session.meter.window = Some(1000);
        let mut script = Script::default();
        for round in 0..2 {
            let (response, _) = script.send(&mut session, round, &[(200, &stream)])?;
            let output = tauri::async_runtime::block_on(crate::agent_loop::tests::consume_stored(
                response.bytes_stream(),
                dir.path(),
                row,
                &mut String::new(),
            ))?;
            session.meter.finish(output.prompt_tokens);
            session.messages.push(msg("user", "next"));
        }
        assert_eq!(script.bodies[0]["stream_options"].is_object(), wire);
        assert_eq!(script.events[0].props["bucket"], "gt100");
        assert_eq!(script.events[1].props["bucket"], second);
    }
    Ok(())
}
