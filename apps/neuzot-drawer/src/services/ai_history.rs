//! Persistent AI chat session history (`ai_sessions.json`).

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::services::ai_backend::ChatMessage;

pub const MAX_AI_SESSIONS: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiSessionRecord {
    pub id: String,
    pub title: String,
    pub model: String,
    pub updated_at: u64,
    pub messages: Vec<ChatMessage>,
}

pub fn ai_sessions_path() -> std::path::PathBuf {
    paths::rice_data_file("ai_sessions.json")
}

pub fn load_ai_sessions() -> Vec<AiSessionRecord> {
    let path = ai_sessions_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<AiSessionRecord>>(&raw) {
        Ok(mut list) => {
            list.truncate(MAX_AI_SESSIONS);
            list
        }
        Err(e) => {
            eprintln!("[ai_history] invalid {}: {e}", path.display());
            Vec::new()
        }
    }
}

pub fn save_ai_sessions(sessions: &[AiSessionRecord]) {
    paths::atomic_write_json(&ai_sessions_path(), sessions);
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn derive_session_title(messages: &[ChatMessage]) -> String {
    let first = messages
        .iter()
        .find(|m| m.is_user && !m.content.trim().is_empty())
        .or_else(|| messages.first())
        .map(|m| m.content.trim())
        .unwrap_or("New Chat");
    let one_line: String = first
        .lines()
        .next()
        .unwrap_or("New Chat")
        .trim()
        .chars()
        .take(42)
        .collect();
    if one_line.is_empty() {
        "New Chat".to_string()
    } else {
        one_line
    }
}

/// Inserts or updates a chat session at the front of `sessions` (most recent first).
pub fn upsert_session(
    sessions: &mut Vec<AiSessionRecord>,
    active_id: &mut Option<String>,
    model: &str,
    messages: &[ChatMessage],
) -> bool {
    if messages.is_empty() {
        return false;
    }
    let ts = now_epoch_secs();
    let id = active_id
        .clone()
        .unwrap_or_else(|| {
            let base = format!("sess-{ts}-{}", messages.len());
            let mut id = base.clone();
            let mut seq = 0;
            while sessions.iter().any(|rec| rec.id == id) {
                seq += 1;
                id = format!("{base}-{seq}");
            }
            id
        });
    *active_id = Some(id.clone());

    let rec = AiSessionRecord {
        id: id.clone(),
        title: derive_session_title(messages),
        model: model.to_string(),
        updated_at: ts,
        messages: messages.to_vec(),
    };

    if let Some(pos) = sessions.iter().position(|s| s.id == id) {
        sessions.remove(pos);
    }
    sessions.insert(0, rec);
    sessions.truncate(MAX_AI_SESSIONS);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_chats_with_same_message_count_have_distinct_ids() {
        let mut sessions = Vec::new();
        let msgs = [ChatMessage {
            meta: None,
            model: None,
            is_user: true,
            content: "draft".into(),
        }];
        for _ in 0..3 {
            assert!(upsert_session(&mut sessions, &mut None, "test", &msgs));
        }
        assert_eq!(sessions.len(), 3);
    }

    #[test]
    fn upsert_session_creates_and_updates_in_recency_order() {
        let mut sessions = Vec::new();
        let mut active_id = None;
        let msgs = vec![
            ChatMessage {
                meta: None,
                model: None,
                is_user: true,
                content: "How does Wayland layer-shell work?".to_string(),
            },
            ChatMessage {
                meta: None,
                model: None,
                is_user: false,
                content: "It anchors surfaces to compositor layers.".to_string(),
            },
        ];
        assert!(upsert_session(&mut sessions, &mut active_id, "Neon 4.0", &msgs));
        assert_eq!(sessions.len(), 1);
        assert!(active_id.is_some());
        assert_eq!(sessions[0].title, "How does Wayland layer-shell work?");

        // Updating same session does not duplicate
        let mut msgs2 = msgs.clone();
        msgs2.push(ChatMessage {
            meta: None,
            model: None,
            is_user: true,
            content: "Follow up".to_string(),
        });
        assert!(upsert_session(&mut sessions, &mut active_id, "Neon 4.0", &msgs2));
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].messages.len(), 3);
    }
}
