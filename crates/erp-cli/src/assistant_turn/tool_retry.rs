// SPDX-License-Identifier: MIT OR Apache-2.0
//! Detect consecutive, identical rejected reads within one assistant turn.
use erp_sdk::ai::ToolCall;
use serde_json::Value;

/// Only single-call rounds participate. A successful read, a different call or a batch
/// breaks the sequence. Provider-issued call IDs change on every round and are irrelevant.
#[derive(Default)]
pub(super) struct RejectedRead {
    last: Option<(String, Value, String)>,
}
impl RejectedRead {
    pub(super) fn reset(&mut self) {
        self.last = None;
    }

    pub(super) fn repeated(&mut self, call: &ToolCall, reason: &str) -> bool {
        if self.last.as_ref().is_some_and(|(name, args, last_reason)| {
            name == call.name() && args == call.arguments() && last_reason == reason
        }) {
            return true;
        }
        self.last = Some((
            call.name().to_owned(),
            call.arguments().clone(),
            reason.to_owned(),
        ));
        false
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures and assertions")]
mod tests {
    use super::*;
    use erp_sdk::ai::ToolCallId;
    use serde_json::json;

    #[test]
    fn repeating_rejected_arguments_ignores_call_id_but_allows_a_corrected_query() {
        let call = |id: &str, field: &str| {
            ToolCall::new(
                ToolCallId::new(id).unwrap(),
                "search_records".to_owned(),
                json!({"fields":[field]}),
            )
            .unwrap()
        };
        let mut guard = RejectedRead::default();
        assert!(!guard.repeated(&call("a", "wrong"), "missing field"));
        assert!(guard.repeated(&call("b", "wrong"), "missing field"));
        assert!(!guard.repeated(&call("c", "name"), "different issue"));
        guard.reset();
        assert!(!guard.repeated(&call("d", "name"), "different issue"));
    }
}
