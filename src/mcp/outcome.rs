//! Single classification for MCP tool outcomes, shared by tool replies and local diagnostics.
//! Every `code` and `action` is a static string so user paths, prompts, and arguments never leak.

use crate::diagnostics::ToolStatus;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutcomeKind {
    /// Tool succeeded and mutated project state (or wrote export files).
    Committed,
    /// Tool succeeded without mutating persistent files (inspect, lint, dryRun, list, diff, in-memory render).
    ReadOnly,
    /// Expected design rule, taste pin, duplicate guard, or CAS conflict prevented mutation.
    Blocked,
    /// Invalid arguments, missing target/project/checkpoint, unknown tool, or unsupported option.
    InvalidInput,
    /// Transient contention (e.g. concurrent save lock) safe to retry shortly.
    TransientError,
    /// Unexpected I/O, parse, or internal runtime failure.
    InternalError,
}

impl OutcomeKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Committed => "committed",
            Self::ReadOnly => "read_only",
            Self::Blocked => "blocked",
            Self::InvalidInput => "invalid_input",
            Self::TransientError => "transient_error",
            Self::InternalError => "internal_error",
        }
    }

    pub(crate) const fn diagnostic_status(self) -> ToolStatus {
        match self {
            Self::Committed | Self::ReadOnly => ToolStatus::Ok,
            Self::Blocked => ToolStatus::Blocked,
            Self::InvalidInput | Self::TransientError | Self::InternalError => ToolStatus::Error,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ToolOutcome {
    pub(crate) outcome: OutcomeKind,
    pub(crate) code: &'static str,
    pub(crate) changed: bool,
    pub(crate) retryable: bool,
    pub(crate) action: &'static str,
}

impl ToolOutcome {
    pub(crate) const fn diagnostic_status(self) -> ToolStatus {
        self.outcome.diagnostic_status()
    }

    // Legacy retryable includes conflicts recoverable after a new inspection.
    // Only contention before a write can be retried without changing the call.
    fn safe_to_retry(self) -> bool {
        self.retryable && self.outcome == OutcomeKind::TransientError
    }

    pub(crate) fn to_structured_json(self, error: &str) -> Value {
        json!({
            "error": error,
            "outcome": self.outcome.as_str(),
            "code": self.code,
            "changed": self.changed,
            "retryable": self.retryable,
            "safeToRetry": self.safe_to_retry(),
            "action": self.action,
            "suggestedAction": self.action,
        })
    }
}

/// Classify a successful (`isError: false`) tool payload once.
pub(crate) fn classify_ok(tool_name: &str, payload: &Value) -> ToolOutcome {
    if let Some(error_code) = payload.get("errorCode").and_then(Value::as_str) {
        return classify_policy_code(error_code);
    }

    if payload.get("blockedBy").and_then(Value::as_str) == Some("duplicate_project_guard") {
        return ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "DUPLICATE_PROJECT",
            changed: false,
            retryable: false,
            action: "reuse_or_allow_new_project",
        };
    }

    if payload.get("dryRun").and_then(Value::as_bool) == Some(true)
        && payload.get("committed").and_then(Value::as_bool) == Some(false)
    {
        return ToolOutcome {
            outcome: OutcomeKind::ReadOnly,
            code: "DRY_RUN",
            changed: false,
            retryable: false,
            action: "none",
        };
    }

    if payload.get("committed").and_then(Value::as_bool) == Some(true) {
        return ToolOutcome {
            outcome: OutcomeKind::Committed,
            code: "OK",
            changed: true,
            retryable: false,
            action: "none",
        };
    }

    match tool_name {
        "atomic_rollback" => {
            if payload.get("restored").is_some() {
                ToolOutcome {
                    outcome: OutcomeKind::Committed,
                    code: "OK",
                    changed: true,
                    retryable: false,
                    action: "none",
                }
            } else {
                ToolOutcome {
                    outcome: OutcomeKind::ReadOnly,
                    code: "OK",
                    changed: false,
                    retryable: false,
                    action: "none",
                }
            }
        }
        "atomic_branch" => {
            let mutated = payload.get("accepted").and_then(Value::as_bool) == Some(true)
                || payload.get("dismissed").and_then(Value::as_bool) == Some(true);
            ToolOutcome {
                outcome: if mutated {
                    OutcomeKind::Committed
                } else {
                    OutcomeKind::ReadOnly
                },
                code: "OK",
                changed: mutated,
                retryable: false,
                action: "none",
            }
        }
        "atomic_render" => {
            let exported = payload.get("exported").and_then(Value::as_bool) == Some(true)
                || payload.get("outPath").is_some_and(|v| !v.is_null())
                || payload.get("pngPath").is_some_and(|v| !v.is_null())
                || payload.get("manifestPath").is_some_and(|v| !v.is_null())
                || payload.get("handoffDir").is_some_and(|v| !v.is_null());
            ToolOutcome {
                outcome: if exported {
                    OutcomeKind::Committed
                } else {
                    OutcomeKind::ReadOnly
                },
                code: if exported { "EXPORTED" } else { "OK" },
                changed: exported,
                retryable: false,
                action: "none",
            }
        }
        "atomic_page" => {
            let act = payload.get("action").and_then(Value::as_str).unwrap_or("");
            let read_only = matches!(act, "list" | "export_storyboard");
            ToolOutcome {
                outcome: if read_only {
                    OutcomeKind::ReadOnly
                } else {
                    OutcomeKind::Committed
                },
                code: "OK",
                changed: !read_only,
                retryable: false,
                action: "none",
            }
        }
        _ => ToolOutcome {
            outcome: OutcomeKind::ReadOnly,
            code: "OK",
            changed: false,
            retryable: false,
            action: "none",
        },
    }
}

fn classify_policy_code(error_code: &str) -> ToolOutcome {
    match error_code {
        "CONFLICT" => ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "CONFLICT",
            changed: false,
            retryable: true,
            action: "inspect_and_retry",
        },
        "TASTE_PINNED" => ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "TASTE_PINNED",
            changed: false,
            retryable: false,
            action: "use_branch",
        },
        "LINT_BLOCKED" => ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "LINT_BLOCKED",
            changed: false,
            retryable: false,
            action: "fix_lint",
        },
        "VOICE_POLICY_BLOCKED" => ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "VOICE_POLICY_BLOCKED",
            changed: false,
            retryable: false,
            action: "fix_voice",
        },
        _ => ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "POLICY_BLOCKED",
            changed: false,
            retryable: false,
            action: "inspect_and_fix_input",
        },
    }
}

/// Classify a failing (`isError: true`) tool error string once.
/// Never copies the raw error string into `code` or `action`.
pub(crate) fn classify_err(err: &str) -> ToolOutcome {
    if err.starts_with("Another Atomic process is saving this project (CONCURRENT_EDIT_CONFLICT).") {
        return ToolOutcome {
            outcome: OutcomeKind::TransientError,
            code: "CONCURRENT_EDIT_CONFLICT",
            changed: false,
            retryable: true,
            action: "retry_shortly",
        };
    }
    if err.starts_with("CONFLICT:") || err.contains("changed on disk before commit") {
        return ToolOutcome {
            outcome: OutcomeKind::Blocked,
            code: "CONFLICT",
            changed: false,
            retryable: true,
            action: "inspect_and_retry",
        };
    }
    if err.starts_with("Unknown tool:") {
        return ToolOutcome {
            outcome: OutcomeKind::InvalidInput,
            code: "UNKNOWN_TOOL",
            changed: false,
            retryable: false,
            action: "fix_input",
        };
    }
    let lower = err.to_ascii_lowercase();
    if lower.contains("not found")
        || lower.contains("no such file")
        || lower.contains("cannot find")
        || lower.contains("does not exist")
        || lower.contains("unknown target")
        || lower.contains("no node")
    {
        return ToolOutcome {
            outcome: OutcomeKind::InvalidInput,
            code: "TARGET_NOT_FOUND",
            changed: false,
            retryable: false,
            action: "inspect_and_fix_input",
        };
    }
    if lower.contains("already exists") {
        return ToolOutcome {
            outcome: OutcomeKind::InvalidInput,
            code: "ALREADY_EXISTS",
            changed: false,
            retryable: false,
            action: "use_edit_or_overwrite",
        };
    }
    if err.starts_with("Missing ")
        || err.starts_with("Invalid ")
        || err.starts_with("Unsupported ")
        || err.starts_with("Refusing ")
        || err.starts_with("Cannot ")
        || lower.contains("rejected")
        || lower.contains("cannot be empty")
        || lower.contains("requires ")
        || lower.contains("does not support")
        || lower.contains("must be ")
        || lower.contains("outside ")
        || lower.contains("escapes ")
        || lower.contains("unknown action")
    {
        return ToolOutcome {
            outcome: OutcomeKind::InvalidInput,
            code: "INVALID_INPUT",
            changed: false,
            retryable: false,
            action: "fix_input",
        };
    }
    ToolOutcome {
        outcome: OutcomeKind::InternalError,
        code: "INTERNAL_ERROR",
        changed: false,
        retryable: false,
        action: "report_error",
    }
}

/// Attach consistent outcome fields onto an `Ok` tool payload without clobbering
/// existing legacy keys (such as `action` on subcommand tools or `changed` arrays on board updates).
pub(crate) fn attach_to_payload(payload: &mut Value, classified: ToolOutcome) {
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    obj.insert("outcome".into(), json!(classified.outcome.as_str()));
    obj.insert("code".into(), json!(classified.code));
    obj.entry("changed".to_owned())
        .or_insert_with(|| json!(classified.changed));
    obj.entry("retryable".to_owned()).or_insert_with(|| json!(classified.retryable));
    obj.insert("safeToRetry".into(), json!(classified.safe_to_retry()));
    obj.insert("suggestedAction".into(), json!(classified.action));
    obj.entry("action".to_owned())
        .or_insert_with(|| json!(classified.action));
}

/// What to say first when a rule stopped the save, or `None` when nothing was refused.
pub(crate) fn refusal(payload: &Value, classified: ToolOutcome) -> Option<String> {
    if classified.outcome != OutcomeKind::Blocked {
        return None;
    }
    let mut said = "NOT SAVED, nothing was changed.".to_owned();
    if let Some(reason) = payload.get("reason").and_then(Value::as_str) {
        said = format!("{said} {reason}");
    }
    let first = payload["lint"]["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| classified.code == "LINT_BLOCKED" && f["severity"] == "error");
    if let Some(first) = first.and_then(|f| f["message"].as_str()) {
        let count = payload["lint"]["errorCount"].as_u64().unwrap_or(1);
        said = format!("{said} {count} error{}, first: {first}", if count == 1 { "" } else { "s" });
    }
    Some(said)
}

/// Build an `isError: true` MCP tool reply that preserves the exact legacy text in
/// `content[0].text` while exposing the normalized classification in `structuredContent`.
/// That object repeats the text, since some clients show the model nothing else.
pub(crate) fn error_reply(err: String) -> (Value, ToolOutcome) {
    let classified = classify_err(&err);
    let structured = classified.to_structured_json(&err);
    let reply = json!({
        "content": [{ "type": "text", "text": err }],
        "isError": true,
        "structuredContent": structured,
    });
    (reply, classified)
}
