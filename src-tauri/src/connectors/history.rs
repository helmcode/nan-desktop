//! Connector call cards kept with the assistant reply they belong to, so an
//! opened conversation shows them again. Stored on the reply's message row
//! (`messages.connector_calls`, a JSON array) like its artifacts and
//! links: the newest state of each call, at most [`MAX_RECORDS`] per reply,
//! each with the bounded arguments and result its card showed.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use super::chat::CallEvent;

/// Most calls kept per reply.
pub const MAX_RECORDS: usize = 40;

/// The calls of one reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub message_id: i64,
    pub calls: Vec<CallEvent>,
}

/// `connectors_call_history` input.
#[derive(Debug, Deserialize)]
pub struct HistoryRequest {
    pub conversation_id: i64,
}

/// Put `event` in `records`: it replaces the older state of its call, or
/// is added while there is room. Returns whether `records` changed.
pub fn upsert(records: &mut Vec<CallEvent>, event: &CallEvent) -> bool {
    if let Some(record) = records.iter_mut().find(|r| r.call_id == event.call_id) {
        *record = event.clone();
        return true;
    }
    if records.len() >= MAX_RECORDS {
        return false;
    }
    records.push(event.clone());
    true
}

/// Store the call records of reply `message_id` (none clears them).
pub fn save(conn: &Connection, message_id: i64, records: &[CallEvent]) -> Result<(), String> {
    let json = if records.is_empty() {
        None
    } else {
        Some(serde_json::to_string(records).map_err(|err| err.to_string())?)
    };
    conn.execute(
        "UPDATE messages SET connector_calls = ?1 WHERE id = ?2",
        rusqlite::params![json, message_id],
    )
    .map_err(|err| err.to_string())?;
    Ok(())
}

/// The call records of every reply of `conversation_id`, oldest first. A
/// record that cannot be read is skipped.
pub fn load(conn: &Connection, conversation_id: i64) -> Result<Vec<HistoryEntry>, String> {
    let mut statement = conn
        .prepare(
            "SELECT id, connector_calls FROM messages
             WHERE conversation_id = ?1 AND connector_calls IS NOT NULL
             ORDER BY COALESCE(sync_position, id)",
        )
        .map_err(|err| err.to_string())?;
    let rows = statement
        .query_map([conversation_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|err| err.to_string())?;
    Ok(rows
        .flatten()
        .filter_map(|(message_id, json)| {
            let calls = serde_json::from_str::<Vec<CallEvent>>(&json).ok()?;
            Some(HistoryEntry { message_id, calls })
        })
        .collect())
}

/// The connector calls of a conversation's replies, for their cards.
#[tauri::command]
pub async fn connectors_call_history(
    app: AppHandle,
    request: HistoryRequest,
) -> Result<Vec<HistoryEntry>, String> {
    let dir = crate::realm::active_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let conn = crate::chat_store::open_db(&dir)?;
        load(&conn, request.conversation_id)
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::super::chat::CallStatus;
    use super::*;
    use crate::chat_store;

    fn event(call_id: &str, status: CallStatus) -> CallEvent {
        CallEvent {
            conversation_id: 1,
            call_id: call_id.into(),
            connector_id: "aaaaaaaa11".into(),
            connector: "Tickets".into(),
            tool: "search".into(),
            status,
            arguments: "{}".into(),
            result: None,
            truncated: false,
            app: false,
        }
    }

    #[test]
    fn each_call_keeps_its_newest_state_within_the_bound() {
        let mut records = Vec::new();
        assert!(upsert(&mut records, &event("a", CallStatus::Running)));
        assert!(upsert(&mut records, &event("a", CallStatus::Done)));
        assert_eq!(records, [event("a", CallStatus::Done)]);
        for n in 1..MAX_RECORDS {
            upsert(&mut records, &event(&n.to_string(), CallStatus::Done));
        }
        assert_eq!(records.len(), MAX_RECORDS);
        assert!(!upsert(&mut records, &event("late", CallStatus::Done)));
        assert!(upsert(&mut records, &event("a", CallStatus::Error)));
        assert_eq!(records.len(), MAX_RECORDS);
    }

    #[test]
    fn records_are_stored_on_the_reply_and_loaded_by_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let conn = chat_store::open_db(dir.path()).unwrap();
        let conversation = chat_store::insert_conversation(&conn, "p1", "t").unwrap();
        let other = chat_store::insert_conversation(&conn, "p1", "u").unwrap();
        let first = chat_store::insert_in_progress_assistant(&conn, conversation, None).unwrap();
        let second = chat_store::insert_in_progress_assistant(&conn, conversation, None).unwrap();
        let elsewhere = chat_store::insert_in_progress_assistant(&conn, other, None).unwrap();
        save(&conn, second, &[event("b", CallStatus::Done)]).unwrap();
        save(&conn, first, &[event("a", CallStatus::Error)]).unwrap();
        save(&conn, elsewhere, &[event("c", CallStatus::Done)]).unwrap();
        let loaded = load(&conn, conversation).unwrap();
        assert_eq!(
            loaded,
            [
                HistoryEntry {
                    message_id: first,
                    calls: vec![event("a", CallStatus::Error)]
                },
                HistoryEntry {
                    message_id: second,
                    calls: vec![event("b", CallStatus::Done)]
                },
            ]
        );
        save(&conn, first, &[]).unwrap();
        assert_eq!(load(&conn, conversation).unwrap().len(), 1);
    }

    #[test]
    fn a_stored_call_with_removed_keys_loads_and_drops_them() {
        let dir = tempfile::tempdir().unwrap();
        let conn = chat_store::open_db(dir.path()).unwrap();
        let conversation = chat_store::insert_conversation(&conn, "p1", "t").unwrap();
        let reply = chat_store::insert_in_progress_assistant(&conn, conversation, None).unwrap();
        let stored = r#"[{"conversation_id":1,"call_id":"a","connector_id":"aaaaaaaa11",
            "connector":"Tickets","tool":"search","status":"done","destructive":true,
            "arguments":"{}","result":null,"truncated":false,"guarded":true,
            "allowed":true,"app":false}]"#;
        conn.execute(
            "UPDATE messages SET connector_calls = ?1 WHERE id = ?2",
            rusqlite::params![stored, reply],
        )
        .unwrap();
        let loaded = load(&conn, conversation).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].calls, [event("a", CallStatus::Done)]);
        let written = serde_json::to_string(&loaded[0].calls).unwrap();
        for key in ["destructive", "guarded", "allowed"] {
            assert!(!written.contains(key), "{key}");
        }
    }

    #[test]
    fn calls_follow_sync_order_and_clear_on_edit() -> Result<(), Box<dyn std::error::Error>> {
        let mut conn = Connection::open_in_memory()?;
        chat_store::ensure_schema(&conn)?;
        let conversation = chat_store::insert_conversation(&conn, "p1", "t")?;
        let tx = conn.transaction()?;
        for id in ["a", "b"] {
            let reply = chat_store::insert_message(&tx, conversation, "assistant", "Done", None)?;
            save(&tx, reply, &[event(id, CallStatus::Done)])?;
        }
        let mut expected = load(&tx, conversation)?;
        let mut remote = chat_store::export_messages(&tx, conversation)?;
        remote.reverse();
        expected.reverse();
        crate::message_uuid::reconcile(&tx, conversation, &remote)?;
        assert_eq!(load(&tx, conversation)?, expected);

        remote[0].content = "Edited".into();
        crate::message_uuid::reconcile(&tx, conversation, &remote)?;
        assert_eq!(load(&tx, conversation)?, expected[1..]);
        Ok(())
    }

    #[test]
    fn records_survive_an_overwrite_from_the_account() {
        let dir = tempfile::tempdir().unwrap();
        let conn = chat_store::open_db(dir.path()).unwrap();
        let conversation = chat_store::insert_conversation(&conn, "p1", "t").unwrap();
        chat_store::insert_message(&conn, conversation, "user", "busca", None).unwrap();
        let reply =
            chat_store::insert_message(&conn, conversation, "assistant", "Hecho.", Some("m"))
                .unwrap();
        save(&conn, reply, &[event("a", CallStatus::Done)]).unwrap();
        let remote = chat_store::export_messages(&conn, conversation).unwrap();
        assert!(!serde_json::to_string(&remote).unwrap().contains("call_id"));
        let seen: String = conn
            .query_row(
                "SELECT updated_at FROM conversations WHERE id = ?1",
                [conversation],
                |row| row.get(0),
            )
            .unwrap();
        chat_store::write_remote_conversation(
            &conn,
            Some((conversation, &seen)),
            "p1",
            "rid",
            "t",
            "2026-10-01T00:00:00.000Z",
            "2099-01-01T00:00:00.000Z",
            &remote,
            &|_| false,
        )
        .unwrap();
        let loaded = load(&conn, conversation).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].calls, [event("a", CallStatus::Done)]);
    }
}
