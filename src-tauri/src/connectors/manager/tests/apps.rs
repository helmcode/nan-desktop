//! MCP Apps: the extension announcement, the views and the app-only tools.

use std::sync::Mutex as StdMutex;

use super::*;
use crate::connectors::apps::{self, Recorder};
use crate::connectors::chat::Connection;
use crate::connectors::test_support::{APP_HTML, APP_URI};

fn app_server() -> MockServer {
    MockServer::start(MockConfig::new(MockMode::Streamable).tools(&[
        "echo",
        "show_chart",
        "refresh_chart",
    ]))
}

#[test]
fn the_client_announces_the_mcp_apps_extension() {
    let server = app_server();
    let h = Harness::new();
    run(async {
        h.save(draft("Charts", &server.url), false).await;
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
    });
    let capabilities = server.client_capabilities();
    assert_eq!(
        capabilities["extensions"]["io.modelcontextprotocol/ui"]["mimeTypes"],
        serde_json::json!(["text/html;profile=mcp-app"])
    );
}

#[test]
fn app_only_tools_are_hidden_from_the_model_but_listed_for_the_view() {
    let server = app_server();
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Charts", &server.url), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let offer = h.manager.reply_tools(None).await;
        let names: Vec<&str> = offer.tools.iter().map(|t| t.tool.name.as_ref()).collect();
        assert_eq!(names, ["echo", "show_chart"]);

        let refresh = h.manager.listed_tool(&id, "refresh_chart").await.unwrap();
        assert_eq!(refresh.connector, "Charts");
        assert!(apps::callable_by_app(&refresh.tool));
        assert_eq!(refresh.audit_dir.as_deref(), Some(h.realm_a.path()));
        let host = tauri::Url::parse(&server.url).unwrap();
        assert_eq!(refresh.host.as_deref(), host.host_str());
        let show = h.manager.listed_tool(&id, "show_chart").await.unwrap();
        assert_eq!(apps::resource_uri(&show.tool).as_deref(), Some(APP_URI));
        assert!(h.manager.listed_tool(&id, "nope").await.is_none());
        assert_eq!(
            h.manager.connector_name(&id).await.as_deref(),
            Some("Charts")
        );

        h.change(Change::SetTool {
            id: id.clone(),
            tool: "refresh_chart".into(),
            enabled: false,
        })
        .await;
        assert!(h.manager.listed_tool(&id, "refresh_chart").await.is_none());
    });
}

#[test]
fn the_view_is_read_over_the_session_with_the_declared_policy() {
    let server = app_server();
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Charts", &server.url), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let timeout = Duration::from_secs(5);
        let result = h
            .manager
            .read_resource(&id, APP_URI, timeout)
            .await
            .unwrap();
        let page = apps::page(&result, APP_URI, None).unwrap();
        assert_eq!(page.html, APP_HTML.as_bytes());
        assert!(page.csp.contains("connect-src https://api.example.com;"));
        assert!(page.csp.contains("img-src data: https://cdn.example.com;"));
        assert!(!page.csp.contains("javascript"));
        assert_eq!(server.received("resources/read"), 1);

        let missing = h.manager.read_resource(&id, "ui://other", timeout).await;
        assert!(matches!(missing, Err(CallError::Server(_))));

        h.change(Change::SetEnabled {
            id: id.clone(),
            enabled: false,
        })
        .await;
        let off = h.manager.read_resource(&id, APP_URI, timeout).await;
        assert_eq!(off.err(), Some(CallError::Unavailable));
    });
}

#[test]
fn the_recorder_keeps_the_raw_result_of_an_app_only_tool() {
    let server = app_server();
    let h = Harness::new();
    run(async {
        let id = saved_id(&h.save(draft("Charts", &server.url), false).await);
        h.wait_for(|s| status_of(s, 0) == Some(Status::Connected))
            .await;
        let slot = StdMutex::new(None);
        let recorder = Recorder::new(&h.manager, &slot);
        let mut arguments = rmcp::model::JsonObject::new();
        arguments.insert("range".into(), "week".into());
        let answer = recorder.call(&id, "refresh_chart", arguments).await;
        assert!(answer.is_ok());
        let kept = slot.lock().unwrap().clone().unwrap();
        let text = kept
            .content
            .first()
            .and_then(|c| c.as_text())
            .map(|t| t.text.clone());
        assert_eq!(text.as_deref(), Some("refresh_chart: {\"range\":\"week\"}"));

        let failed = recorder.call(&id, "nope", Default::default()).await;
        assert_eq!(failed.err(), Some(CallError::Unavailable));
    });
}
