//! JSON-RPC response payloads for Codex app-server native requests.
//!
//! This module deliberately contains no approval state or channel logic.  It
//! only builds the exact `result` objects described by the app-server schema.
//! Callers must validate the request scope and construct any permissions from
//! the Workbench policy before passing them here.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// The basic decision shared by command and file-change approval requests.
///
/// `acceptForSession` is the CLI's session-scoped cache.  Workbench callers
/// should only use it when the surrounding policy intentionally limits the
/// session to the current isolated Codex thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeApprovalDecision {
    Accept,
    AcceptForSession,
    Decline,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NativeInteraction {
    Approval(NativeApprovalDecision),
    UserInput(BTreeMap<String, Vec<String>>),
    Elicitation {
        action: NativeElicitationAction,
        content: Option<Value>,
    },
}

impl NativeApprovalDecision {
    fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::AcceptForSession => "acceptForSession",
            Self::Decline => "decline",
            Self::Cancel => "cancel",
        }
    }
}

/// Build the `item/commandExecution/requestApproval` result.
pub(crate) fn command_approval_response(decision: NativeApprovalDecision) -> Value {
    json!({ "decision": decision.as_str() })
}

/// Build the command approval form that installs an execpolicy amendment.
/// The amendment is supplied by the host after it has validated the proposed
/// rule against its own policy.
pub(crate) fn command_execpolicy_amendment_response(amendment: Vec<String>) -> Value {
    json!({
        "decision": {
            "acceptWithExecpolicyAmendment": {
                "execpolicy_amendment": amendment
            }
        }
    })
}

/// Build the command approval form that installs a network host rule.
/// `host` and `action` must have been checked by the host policy first.
pub(crate) fn command_network_policy_response(action: &str, host: &str) -> Value {
    json!({
        "decision": {
            "applyNetworkPolicyAmendment": {
                "network_policy_amendment": {
                    "action": action,
                    "host": host
                }
            }
        }
    })
}

/// Wrap a native result in the JSON-RPC response envelope using the request's
/// already validated ID.  Keeping this separate prevents callers from
/// accidentally emitting a notification (missing `id`) or a request (with a
/// `method`) when answering an app-server request.
pub(crate) fn native_response(id: &Value, result: Value) -> Value {
    json!({ "id": id, "result": result })
}

/// Build the `item/fileChange/requestApproval` result.
pub(crate) fn file_change_approval_response(decision: NativeApprovalDecision) -> Value {
    json!({ "decision": decision.as_str() })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativePermissionScope {
    Turn,
    Session,
}

impl NativePermissionScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::Session => "session",
        }
    }
}

/// Build the `item/permissions/requestApproval` result.
///
/// `permissions` must already be a host-generated, policy-checked
/// `GrantedPermissionProfile` object.  This helper intentionally accepts a
/// JSON value because app-server adds fields to that profile over time and the
/// policy layer owns validation of paths, network hosts and scope.
pub(crate) fn permissions_approval_response(
    permissions: Value,
    scope: NativePermissionScope,
    strict_auto_review: Option<bool>,
) -> Value {
    let mut result = Map::new();
    result.insert("permissions".into(), permissions);
    result.insert("scope".into(), Value::String(scope.as_str().into()));
    if let Some(value) = strict_auto_review {
        result.insert("strictAutoReview".into(), Value::Bool(value));
    }
    Value::Object(result)
}

/// Build the `item/tool/requestUserInput` result.
///
/// Each question ID maps to the protocol's `{"answers": [...]}` object.
/// A `BTreeMap` keeps serialized output deterministic for logs and tests.
pub(crate) fn user_input_response(answers: &BTreeMap<String, Vec<String>>) -> Value {
    let answers = answers
        .iter()
        .map(|(id, values)| (id.clone(), json!({ "answers": values })))
        .collect::<Map<String, Value>>();
    json!({ "answers": answers })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeElicitationAction {
    Accept,
    Decline,
    Cancel,
}

impl NativeElicitationAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Decline => "decline",
            Self::Cancel => "cancel",
        }
    }
}

/// Build the `mcpServer/elicitation/request` result.
///
/// Elicitation content is meaningful only for an accepted form.  We omit it
/// for decline/cancel even if a caller accidentally supplies a value, avoiding
/// the chance of reflecting a secret or temporary URL in a rejection.
pub(crate) fn mcp_elicitation_response(
    action: NativeElicitationAction,
    content: Option<Value>,
) -> Value {
    let mut result = Map::new();
    result.insert("action".into(), Value::String(action.as_str().into()));
    if matches!(action, NativeElicitationAction::Accept) {
        if let Some(content) = content {
            result.insert("content".into(), content);
        }
    }
    Value::Object(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_approval_uses_exact_schema_decisions() {
        assert_eq!(
            command_approval_response(NativeApprovalDecision::Accept),
            json!({"decision": "accept"})
        );
        assert_eq!(
            command_approval_response(NativeApprovalDecision::AcceptForSession),
            json!({"decision": "acceptForSession"})
        );
        assert_eq!(
            command_approval_response(NativeApprovalDecision::Decline),
            json!({"decision": "decline"})
        );
        assert_eq!(
            command_approval_response(NativeApprovalDecision::Cancel),
            json!({"decision": "cancel"})
        );
        assert_eq!(
            command_execpolicy_amendment_response(vec!["git status".to_owned()]),
            json!({
                "decision": {
                    "acceptWithExecpolicyAmendment": {
                        "execpolicy_amendment": ["git status"]
                    }
                }
            })
        );
        assert_eq!(
            command_network_policy_response("allow", "api.example.test"),
            json!({
                "decision": {
                    "applyNetworkPolicyAmendment": {
                        "network_policy_amendment": {
                            "action": "allow",
                            "host": "api.example.test"
                        }
                    }
                }
            })
        );
    }

    #[test]
    fn file_change_approval_has_same_basic_decision_shape() {
        assert_eq!(
            file_change_approval_response(NativeApprovalDecision::AcceptForSession),
            json!({"decision": "acceptForSession"})
        );
    }

    #[test]
    fn native_response_preserves_validated_json_rpc_id() {
        assert_eq!(
            native_response(&json!(42), json!({"decision": "accept"})),
            json!({"id": 42, "result": {"decision": "accept"}})
        );
        assert_eq!(
            native_response(&json!("req-1"), json!({"action": "cancel"})),
            json!({"id": "req-1", "result": {"action": "cancel"}})
        );
    }

    #[test]
    fn permissions_response_preserves_checked_profile_and_optional_fields() {
        let permissions = json!({
            "fileSystem": {
                "entries": [{"access": "write", "path": {"type": "path", "path": "workspace/src"}}]
            },
            "network": {"enabled": false}
        });
        assert_eq!(
            permissions_approval_response(
                permissions.clone(),
                NativePermissionScope::Turn,
                Some(false)
            ),
            json!({
                "permissions": permissions,
                "scope": "turn",
                "strictAutoReview": false
            })
        );
        assert_eq!(
            permissions_approval_response(permissions, NativePermissionScope::Session, None),
            json!({
                "permissions": {"fileSystem": {"entries": [{"access": "write", "path": {"type": "path", "path": "workspace/src"}}]}, "network": {"enabled": false}},
                "scope": "session"
            })
        );
    }

    #[test]
    fn user_input_response_maps_question_ids_to_answer_objects() {
        let answers = BTreeMap::from([
            ("mode".to_owned(), vec!["review".to_owned()]),
            (
                "paths".to_owned(),
                vec!["src".to_owned(), "docs".to_owned()],
            ),
        ]);
        assert_eq!(
            user_input_response(&answers),
            json!({
                "answers": {
                    "mode": {"answers": ["review"]},
                    "paths": {"answers": ["src", "docs"]}
                }
            })
        );
    }

    #[test]
    fn elicitation_omits_content_when_declined_or_cancelled() {
        let content = json!({"token": "secret"});
        assert_eq!(
            mcp_elicitation_response(NativeElicitationAction::Accept, Some(content.clone())),
            json!({"action": "accept", "content": content})
        );
        assert_eq!(
            mcp_elicitation_response(NativeElicitationAction::Decline, Some(content.clone())),
            json!({"action": "decline"})
        );
        assert_eq!(
            mcp_elicitation_response(NativeElicitationAction::Cancel, Some(content)),
            json!({"action": "cancel"})
        );
    }
}
