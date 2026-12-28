//! Apply a portable transcript while preserving local row identities.

use crate::attachments::{decode_records, sync_content};
use crate::chat_store::{MessageRecord, STATUS_COMPLETE, normalize_timestamp};
use rusqlite::{Row, Transaction, params};
use std::collections::HashMap;

/// A remote edit can retain the UUID and filename but replace the file.
fn same_revision(row: &Row<'_>, message: &MessageRecord) -> rusqlite::Result<bool> {
    Ok(row.get::<_, String>("role")? == message.role
        && normalize_timestamp(&row.get::<_, String>("created_at")?)
            == normalize_timestamp(&message.created_at)
        && sync_content(
            &row.get::<_, String>("content")?,
            &decode_records(row.get("attachments")?),
        ) == message.content)
}

/// `uploaded_at` is the conversation's upload watermark before this copy
/// replaces it (`synced_at`): a local row created after it never left this
/// device.
pub(crate) fn reconcile(
    tx: &Transaction<'_>,
    conversation: i64,
    messages: &[MessageRecord],
    uploaded_at: Option<&str>,
) -> rusqlite::Result<()> {
    let incoming: HashMap<_, _> = messages
        .iter()
        .enumerate()
        .map(|(index, msg)| (msg.uuid.to_string(), index))
        .collect();
    let mut matched = vec![None; messages.len()];
    let mut removed = Vec::new();
    let mut revised = Vec::new();
    // Each gap follows the closest preceding portable row that survives.
    // Gap zero holds local rows preceding the first such message.
    let mut gaps: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut gap = 0;
    // A device-local row belongs to the message in front of it: when that
    // message is gone from the remote copy (an edit dropped the tail), or its
    // text was revised (the image belonged to the old one), so is the row.
    // Unless that message never left this device: the file exists nowhere
    // else, so the row is a conflict and stays.
    let never_uploaded = |created_at: &str| {
        uploaded_at.is_none_or(|stamp| normalize_timestamp(created_at) > normalize_timestamp(stamp))
    };
    let mut cut = false;
    let mut cut_never_uploaded = false;
    // A report can arrive several turns after the reply that launched it.
    let parents = crate::subagents::store::run_parents(tx, conversation)?;
    let mut intact_replies = HashMap::new();
    let mut intact_turn = false;
    let mut keep_untracked_report = false;
    let mut discarded_runs = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT id, uuid, role, content, created_at, attachments, media_path,
                    media_path IS NOT NULL OR role NOT IN ('user', 'assistant') AS local_only
             FROM messages WHERE conversation_id = ?1 ORDER BY COALESCE(sync_position, id)",
        )?;
        let mut rows = stmt.query([conversation])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get("id")?;
            if row.get::<_, bool>("local_only")? {
                let role = row.get::<_, String>("role")?;
                if cut && role != crate::subagents::RESULT_ROLE {
                    let image = row.get::<_, Option<String>>("media_path")?.is_some();
                    if image && cut_never_uploaded {
                        // The message in front was never uploaded, so its
                        // image exists only here: keep it where it was.
                        gaps.entry(gap).or_default().push(id);
                    } else {
                        // Its preceding message was removed on another
                        // device: an image of a discarded reply goes with it.
                        removed.push(id);
                    }
                    continue;
                }
                let mut local_gap = gap;
                if row.get::<_, String>("role")? == crate::subagents::RESULT_ROLE {
                    let run =
                        crate::subagents::child::result_run_id(&row.get::<_, String>("content")?);
                    let anchor = match run.and_then(|run| parents.get(&run)) {
                        Some(parent) => intact_replies.get(parent).copied(),
                        None => keep_untracked_report.then_some(gap),
                    };
                    let Some(parent_gap) = anchor else {
                        discarded_runs.extend(run);
                        removed.push(id);
                        continue;
                    };
                    local_gap = gap.max(parent_gap);
                }
                gaps.entry(local_gap).or_default().push(id);
            } else if let Some(&index) = incoming.get(&row.get::<_, String>("uuid")?) {
                let unchanged = same_revision(row, &messages[index])?;
                if !unchanged {
                    revised.push(id);
                }
                let prompt = messages[index].role == "user";
                // A revised prompt is a new turn: the local rows after it
                // belonged to the old text. A revised reply keeps its image.
                cut = prompt && !unchanged;
                cut_never_uploaded = false;
                intact_turn = unchanged && (prompt || (intact_turn && gap == index));
                matched[index] = Some((id, unchanged));
                gap = index + 1;
                // Without a recorded parent, require an intact turn with a reply.
                // A pull can supply the first reply after a local report.
                keep_untracked_report = intact_turn
                    && (!prompt
                        || messages
                            .get(gap)
                            .is_some_and(|next| next.role == "assistant"));
                if intact_turn && !prompt && !parents.is_empty() {
                    intact_replies.insert(id, gap);
                }
            } else {
                intact_turn = false;
                keep_untracked_report = false;
                cut = true;
                cut_never_uploaded = never_uploaded(&row.get::<_, String>("created_at")?);
                removed.push(id);
            }
        }
    }

    // Unchanged messages keep their IDs. A revised boundary also keeps its
    // ID, but must wait for the trim threshold again, like a removed one.
    if let Some(id) = crate::compaction::boundary::load(tx, conversation)
        && (revised.contains(&id) || removed.contains(&id))
    {
        tx.execute(
            "DELETE FROM attachment_trim WHERE conversation_id = ?1 AND mask_before_message_id = ?2",
            params![conversation, id],
        )?;
    }

    // Neither the inbox nor the recovery sweep may replay a discarded report.
    if !revised.is_empty() {
        crate::subagents::store::cancel_for_revised_parents(tx, conversation, &revised)?;
    }
    if !discarded_runs.is_empty() {
        crate::subagents::store::mark_delivered(tx, &discarded_runs)?;
    }
    // The removed rows' images and files exist nowhere else (images never
    // travel): keep their references, in this same transaction, so the
    // orphan sweep cannot delete them. Same rule as a local edit.
    crate::message_edit::keep_media(tx, &removed)?;
    let mut delete = tx.prepare("DELETE FROM messages WHERE id = ?1")?;
    for id in removed {
        delete.execute([id])?;
    }
    let mut place = tx.prepare("UPDATE messages SET sync_position = ?1 WHERE id = ?2")?;
    let mut update = tx.prepare(
        "UPDATE messages SET sync_position = ?1, role = ?2, model = ?3, created_at = ?4,
             status = ?5, sources = ?6, uuid_snapshot = NULL,
             sync_revision = CASE WHEN ?7 THEN sync_revision ELSE sync_revision + 1 END,
             content = CASE WHEN ?7 THEN content ELSE ?8 END,
             artifacts = CASE WHEN ?7 THEN artifacts END,
             end_reason = CASE WHEN ?7 THEN end_reason END,
             tool_trace = CASE WHEN ?7 THEN tool_trace END,
             attachments = CASE WHEN ?7 THEN attachments END,
             shares = CASE WHEN ?7 THEN shares END,
             connector_calls = CASE WHEN ?7 THEN connector_calls END,
             synced_document = CASE WHEN ?7 THEN synced_document ELSE ?9 END
         WHERE id = ?10",
    )?;
    let mut insert = tx.prepare(
        "INSERT INTO messages (conversation_id, uuid, sync_position, role, content, model,
                               created_at, status, sources, synced_document)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    let mut place_local = |gap: usize, position: &mut i64| -> rusqlite::Result<()> {
        if let Some(local) = gaps.get(&gap) {
            for id in local {
                *position += 1;
                place.execute(params![*position, id])?;
            }
        }
        Ok(())
    };
    let mut position = 0;
    place_local(0, &mut position)?;
    for (index, (message, existing)) in messages.iter().zip(matched).enumerate() {
        position += 1;
        let sources = if message.sources.is_empty() {
            None
        } else {
            serde_json::to_string(&message.sources).ok()
        };
        // An unchanged local message may contain a literal pasted marker.
        let synced_document = message.role == "user"
            && crate::compaction::attachments::has_file_marker(&message.content);
        if let Some((id, keep_local)) = existing {
            update.execute(params![
                position,
                message.role,
                message.model,
                message.created_at,
                STATUS_COMPLETE,
                sources,
                keep_local,
                message.content,
                synced_document,
                id
            ])?;
        } else {
            insert.execute(params![
                conversation,
                message.uuid.to_string(),
                position,
                message.role,
                message.content,
                message.model,
                message.created_at,
                STATUS_COMPLETE,
                sources,
                synced_document
            ])?;
        }
        place_local(index + 1, &mut position)?;
    }
    Ok(())
}
