use super::{
    estimate, overflow,
    request::Session,
    trim,
    usage::{self, Meter},
};
use crate::{
    chat::{self, ErrorKind},
    models,
    telemetry::EventSpec,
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
fn trim_keeps_system_tail_pairs_and_last_round() {
    let prefix = history();
    let mut live = exchange("old");
    crate::browser::attach_screenshots(&mut live, &["data:image/jpeg;base64,AA".into()], true);
    live.extend(exchange("new"));
    let original = live.clone();
    assert!(crate::attachments::has_media_parts(&original));
    trim::mask(&mut live);
    for i in [1, 2] {
        assert_ne!(live[i]["content"], original[i]["content"]);
        assert_eq!(live[i]["tool_call_id"], original[i]["tool_call_id"]);
    }
    assert_eq!(live[0], original[0]);
    assert_eq!(live[3]["role"], "user");
    assert!(!crate::attachments::has_media_parts(&live));
    assert_eq!(live[4..], original[4..]);
    for window in [Some(1), None] {
        let mut trimmed = prefix.clone();
        assert_eq!(
            trim::history(&mut trimmed, &live, &tools(), window, None, false),
            2
        );
        let mut expected = prefix.clone();
        expected.drain(3..5);
        assert_eq!(trimmed, expected);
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
    let mut exact = prefix.clone();
    assert_eq!(
        trim::history(&mut exact, &live, &tools(), Some(window), None, false),
        2
    );
    assert_eq!(exact, expected);
    assert_eq!(
        trim::history(&mut prefix, &live, &tools(), Some(window - 1), None, false),
        4
    );
    assert_eq!(
        trim::history(&mut prefix, &live, &tools(), Some(100000), None, false),
        0
    );
    let mut forced = history();
    assert_eq!(
        trim::history(&mut forced, &live, &tools(), Some(100000), None, true),
        2
    );
    assert_eq!(forced[3..], history()[5..]);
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
        responses: &[(u16, &'static str)],
    ) -> Result<bool, ErrorKind> {
        let mut replies = responses.iter();
        let reply = tauri::async_runtime::block_on(session.send(
            round,
            &[],
            |_, _| vec![msg("system", "rules"), msg("user", "[Image]")],
            |body| {
                self.bodies.push(body);
                std::future::ready(replies.next().ok_or(ErrorKind::Protocol).and_then(
                    |&(status, text)| {
                        tauri::http::Response::builder()
                            .status(status)
                            .body(text)
                            .map(reqwest::Response::from)
                            .map_err(|_| ErrorKind::Protocol)
                    },
                ))
            },
            |event| self.events.push(event),
        ));
        assert_eq!(replies.len(), 0);
        reply.map(|(_, offered)| offered)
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
fn actual_occupancy_can_require_a_cut_even_when_text_looks_small() {
    let mut prefix = history();
    prefix[3] = msg("user", "short");
    let mut meter = Meter::new(Path::new("actual"), "p", 2, chat::DEFAULT_MODEL);
    meter.window = Some(1000);
    let mut session = Session::new(meter, prefix.clone(), prefix, tools(), true);
    let mut script = Script::default();
    assert_eq!(script.run(&mut session, 0, &[(200, "")]), Ok(true));
    session.meter.finish(Some(990));
    session.messages.extend(exchange("live"));
    assert_eq!(
        script.run(&mut session, 1, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_eq!(script.events[1].props["bucket"], "gt100");
    assert!(!script.bodies[2].to_string().contains("short"));
    assert!(script.bodies[2].to_string().contains("live2"));
    assert_eq!(script.events[3].props["bucket"], "lt50");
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
    let mut session = Session::new(
        Meter::new(Path::new("forced"), "p", 3, chat::DEFAULT_MODEL),
        history(),
        history(),
        tools(),
        false,
    );
    session.meter.window = Some(100000);
    let mut script = Script::default();
    assert_eq!(
        script.run(&mut session, 0, &[(400, OVER), (200, "")]),
        Ok(true)
    );
    assert_ne!(script.bodies[0]["messages"], script.bodies[1]["messages"]);
    assert!(!script.bodies[1].to_string().contains(&"x".repeat(6000)));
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
        script.run(&mut session, 1, &[(400, "bad tools"), (200, "")]),
        Ok(false)
    );
    assert!(script.bodies[2]["stream_options"].is_object());
    assert!(script.bodies[1]["stream_options"].is_object());
}

fn protocol<E>(_: E) -> ErrorKind {
    ErrorKind::Protocol
}

#[test]
fn the_route_and_the_stream_feed_the_next_estimate() -> Result<(), ErrorKind> {
    let dir = tempfile::TempDir::new().map_err(protocol)?;
    let conn = crate::chat_store::open_db(dir.path()).map_err(protocol)?;
    let conv = crate::chat_store::insert_conversation(&conn, "nan", "t").map_err(protocol)?;
    let row = crate::chat_store::insert_in_progress_assistant(&conn, conv, Some("m"))
        .map_err(protocol)?;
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
        let (messages, plain) = (history.clone(), history.clone());
        let mut session = Session::for_route(
            dir.path(),
            route,
            id,
            chat::DEFAULT_MODEL,
            messages,
            plain,
            tools(),
        );
        session.meter.window = Some(1000);
        let (mut bodies, mut buckets) = (Vec::new(), Vec::new());
        for round in 0..2 {
            let (response, _) = tauri::async_runtime::block_on(session.send(
                round,
                &[],
                |_, _| Vec::new(),
                |body| {
                    bodies.push(body);
                    let reply = tauri::http::Response::builder()
                        .status(200)
                        .body(stream.clone());
                    std::future::ready(reply.map(reqwest::Response::from).map_err(protocol))
                },
                |event| buckets.push(event.props["bucket"].clone()),
            ))?;
            let (meter, chunks, mut shown) =
                (&mut session.meter, response.bytes_stream(), String::new());
            let consumed = chat::consume_measured(meter, chunks, dir.path(), row, &mut shown, drop);
            tauri::async_runtime::block_on(consumed)?;
            session.messages.push(msg("user", "next"));
        }
        assert_eq!(bodies[0]["stream_options"].is_object(), wire);
        assert_eq!(buckets, ["gt100", second]);
    }
    Ok(())
}
