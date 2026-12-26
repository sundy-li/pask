//! Local transcripts and the channel resume state that belongs to each chat.

use std::collections::HashMap;

use nsh_core::storage::Storage;
use pask_cli::Channel;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::{ChannelColumn, ColumnStatus, TurnEntry};

const STORAGE_KEY: &str = "pask.conversations.v1";

pub fn channel_resume(state: &Value, ch: Channel) -> Option<&Value> {
    let saved = state.get(ch.id())?.as_object()?;
    if ch == Channel::Kagi {
        // Kagi puts these IDs in URL path segments. A web caller owns this input.
        let valid_id = |id: &Value| {
            id.as_str().is_some_and(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        };
        if !saved.get("thread_id").is_some_and(valid_id)
            || saved
                .get("branch")
                .is_some_and(|id| !id.is_null() && !valid_id(id))
        {
            return None;
        }
    }
    state.get(ch.id())
}

pub(crate) fn merge_resume(state: &mut Value, updates: &Value) {
    if let (Some(state), Some(updates)) = (state.as_object_mut(), updates.as_object()) {
        state.extend(updates.clone());
    }
}

pub fn mock_turns(state: &Value) -> HashMap<Channel, usize> {
    Channel::ALL
        .iter()
        .filter_map(|&ch| {
            let n = state.get("mock")?.get(ch.id())?.as_u64()?;
            Some((ch, usize::try_from(n).ok()?))
        })
        .collect()
}

pub fn mock_state(turns: &HashMap<Channel, usize>) -> Value {
    json!({ "mock": turns })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Conversation {
    pub id: usize,
    pub title: String,
    pub questions: Vec<String>,
    pub channels: Vec<Channel>,
    pub resume: Value,
    columns: HashMap<Channel, Transcript>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Transcript {
    status: ColumnStatus,
    first_ms: Option<u64>,
    total_ms: u64,
    turns: Vec<TurnEntry>,
}

impl Conversation {
    pub fn capture(
        id: usize,
        questions: Vec<String>,
        channels: Vec<Channel>,
        resume: Value,
        columns: &HashMap<Channel, ChannelColumn>,
    ) -> Self {
        Self {
            id,
            title: questions[0]
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(100)
                .collect(),
            questions,
            channels,
            resume,
            columns: columns
                .iter()
                .filter(|(_, col)| !col.turns.is_empty())
                .map(|(&ch, col)| {
                    (
                        ch,
                        Transcript {
                            status: col.status,
                            first_ms: col.first_ms,
                            total_ms: col.total_ms,
                            turns: col.turns.clone(),
                        },
                    )
                })
                .collect(),
        }
    }

    pub fn restore(&self, columns: &mut HashMap<Channel, ChannelColumn>) {
        clear(columns);
        for (&ch, saved) in &self.columns {
            if let Some(col) = columns.get_mut(&ch) {
                col.status = saved.status;
                col.first_ms = saved.first_ms;
                col.total_ms = saved.total_ms;
                col.turns.clone_from(&saved.turns);
            }
        }
    }

    pub fn last_turn_id(&self) -> usize {
        self.columns
            .values()
            .flat_map(|col| &col.turns)
            .map(|turn| turn.id)
            .max()
            .unwrap_or(0)
    }

    pub fn label(&self) -> String {
        format!("{} · {} 轮", self.title, self.questions.len())
    }
}

pub(crate) fn clear(columns: &mut HashMap<Channel, ChannelColumn>) {
    for col in columns.values_mut() {
        col.status = ColumnStatus::Idle;
        col.first_ms = None;
        col.total_ms = 0;
        col.turns.clear();
    }
}

/// Newest first. A follow-up moves its conversation to the top, not a new row.
pub(crate) fn record(history: &mut Vec<Conversation>, entry: Conversation) {
    history.retain(|chat| chat.id != entry.id);
    history.insert(0, entry);
}

pub(crate) fn load() -> Vec<Conversation> {
    Storage::get_item(STORAGE_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Save as many of the newest conversations as fit. Never replace disk history
/// with an empty list merely because a single conversation exceeds the quota.
pub(crate) fn save(history: &[Conversation]) -> bool {
    for end in (1..=history.len()).rev() {
        if serde_json::to_string(&history[..end])
            .is_ok_and(|raw| Storage::set_item(STORAGE_KEY, raw).is_ok())
        {
            return end == history.len();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_only_the_selected_channel_and_retains_other_mappings() {
        let mut state = json!({ "kimi": { "chat_id": "c1", "parent_id": "a1" }, "metaso": null });
        assert_eq!(
            channel_resume(&state, Channel::Kimi).unwrap()["parent_id"],
            "a1"
        );
        assert!(channel_resume(&state, Channel::Metaso).is_none());
        assert!(channel_resume(&state, Channel::Qq).is_none());

        merge_resume(&mut state, &json!({ "qq": { "session_id": "s2" } }));
        assert_eq!(
            channel_resume(&state, Channel::Qq).unwrap()["session_id"],
            "s2"
        );
        assert_eq!(
            channel_resume(&state, Channel::Kimi).unwrap()["parent_id"],
            "a1"
        );
    }

    #[test]
    fn kagi_resume_ids_must_be_plain_path_segments() {
        let valid = json!({ "kagi": { "thread_id": "t-1", "branch": "b_1" } });
        assert!(channel_resume(&valid, Channel::Kagi).is_some());
        let invalid = json!({ "kagi": { "thread_id": "t-1", "branch": "../other" } });
        assert!(channel_resume(&invalid, Channel::Kagi).is_none());
    }
}
