//! The per-call check of a harness's native tools, such as a shell command or a file write.
//!
//! A harness adapter asks before each native tool call (`HarnessMcp.CheckTool`). Most calls are
//! decided here, from the Task's authorization snapshot and whether a halt, a revocation, or a
//! lost lease has ended the Attempt since, and which actions a Permission Set change has
//! removed. Only an action whose Permission Set requires approval asks the Control Plane, on
//! the approval path MCP tool calls use, and fails closed when it can't be reached. Every
//! decision is recorded as the Task's `TOOL_DECISION` event, with its subject redacted.

use std::{collections::BTreeSet, time::Duration};

use supertag_protocol::{
    authenticated_request,
    v2::{
        AppendEventRequest, ApprovalState, CheckHarnessToolRequest, CheckHarnessToolResponse,
        GateAttemptToolRequest, HarnessToolDecision, RequestApprovalResponse, Task, TaskEventKind,
    },
};
use tonic::{Request, Response, Status};
use uuid::Uuid;

use super::{Bridge, MAX_EVENT_TEXT_BYTES};

const GATE_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest subject an audit record keeps, in characters.
const SUBJECT_CHARACTERS: usize = 2_000;

/// What this Worker learned mid-Task that narrows its native tool calls: why the Attempt's
/// authority ended, once it has, and the actions a Permission Set change removed since the Task
/// was accepted. Both only grow: a later grant never restores a revoked action.
#[derive(Default)]
pub(super) struct ToolAuthority {
    ended: Option<String>,
    revoked: BTreeSet<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Allow,
    Deny(String),
    Pending(String),
}

/// What the Worker decides without asking the Control Plane.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Local {
    Decided(Decision),
    /// The action requires approval: ask the Control Plane.
    Gate,
}

/// Decides a call from the Task's snapshot and mid-Task state, with no network round trip.
pub(super) fn decide(task: &Task, authority: &ToolAuthority, action: &str) -> Local {
    if let Some(reason) = &authority.ended {
        return Local::Decided(Decision::Deny(format!(
            "the Attempt's authority ended ({reason})"
        )));
    }
    if action == supertag_protocol::native_tools::MEMORY {
        return Local::Decided(Decision::Allow);
    }
    if !supertag_protocol::native_tools::is_action(action) {
        return Local::Decided(Decision::Deny(format!(
            "{action} is not a native tool action"
        )));
    }
    if !task.allowed_actions.iter().any(|a| a == action) {
        return Local::Decided(Decision::Deny(format!(
            "the Task's permissions do not allow {action}"
        )));
    }
    if authority.revoked.contains(action) {
        return Local::Decided(Decision::Deny(format!(
            "Permission Set changed; {action} is no longer granted"
        )));
    }
    if task.approval_rules.iter().any(|rule| rule.action == action) {
        Local::Gate
    } else {
        Local::Decided(Decision::Allow)
    }
}

/// The decision a Control Plane answer means. Any failure to reach it denies the call.
pub(super) fn gated(
    answer: Result<RequestApprovalResponse, Status>,
    task_id: &str,
    attempt_id: &str,
) -> Decision {
    let answer = match answer {
        Ok(answer) => answer,
        Err(status) => {
            return Decision::Deny(format!(
                "approval could not be checked because the Control Plane was unreachable ({})",
                status.message()
            ));
        }
    };
    if answer.granted {
        return Decision::Allow;
    }
    let Some(approval) = answer.approval else {
        return Decision::Deny("the approval receipt is missing".into());
    };
    match approval.state() {
        ApprovalState::Pending
            if approval.task_id == task_id && approval.attempt_id == attempt_id =>
        {
            Decision::Pending(approval.approval_id)
        }
        ApprovalState::Pending => {
            Decision::Deny("the approval receipt belongs to another Attempt".into())
        }
        ApprovalState::Denied => Decision::Deny("the approval was denied".into()),
        ApprovalState::Expired => Decision::Deny("the approval expired".into()),
        _ => Decision::Deny("the approval was not granted".into()),
    }
}

/// The `TOOL_DECISION` event's JSON. `redact` masks known secrets in the subject and reason.
pub(super) fn audit_record(
    input: &CheckHarnessToolRequest,
    decision: &Decision,
    redact: impl Fn(&str) -> String,
) -> String {
    let (kind, reason, approval) = match decision {
        Decision::Allow => ("allow", String::new(), None),
        Decision::Deny(reason) => ("deny", reason.clone(), None),
        Decision::Pending(id) => ("pending", "approval pending".to_owned(), Some(id)),
    };
    let subject: String = redact(&input.subject)
        .chars()
        .take(SUBJECT_CHARACTERS)
        .collect();
    let mut record = serde_json::json!({
        "decision": kind,
        "tool": input.tool,
        "action": input.action,
        "reason": redact(&reason),
        "subject": subject,
    });
    if let Some(id) = approval {
        record["approval_id"] = id.as_str().into();
    }
    record.to_string()
}

impl Bridge {
    pub(super) fn end_tools(&self, reason: &str) {
        let mut authority = self.tool_authority.lock().unwrap();
        authority.ended.get_or_insert_with(|| reason.to_owned());
    }

    /// Refuses `actions` for the rest of the Attempt, as a renewal reported them removed.
    pub(super) fn revoke_tools(&self, actions: &[String]) {
        let mut authority = self.tool_authority.lock().unwrap();
        authority.revoked.extend(actions.iter().cloned());
    }

    pub(super) async fn check_tool(
        &self,
        request: Request<CheckHarnessToolRequest>,
    ) -> Result<Response<CheckHarnessToolResponse>, Status> {
        self.authenticate(&request)?;
        self.require_attached()?;
        let input = request.into_inner();
        if input.event_sequence == 0
            || input.tool.is_empty()
            || input.tool.len() > 256
            || !supertag_protocol::valid_sha256(&input.arguments_sha256)
        {
            return Err(Status::invalid_argument(
                "a tool check needs a tool, an arguments digest, and an event sequence",
            ));
        }
        let task = self.assignment.task.as_ref().expect("validated assignment");
        let decision = if !input.refusal.is_empty() {
            Decision::Deny(input.refusal.clone())
        } else if self.state.lock().await.outcome.is_some() {
            Decision::Deny("the Attempt has its final result".into())
        } else if let Err(status) = self.inputs.active_deadline() {
            Decision::Deny(format!(
                "the Attempt's authority ended ({})",
                status.message()
            ))
        } else {
            let local = decide(task, &self.tool_authority.lock().unwrap(), &input.action);
            match local {
                Local::Decided(decision) => decision,
                Local::Gate => self.gate_tool(&input).await,
            }
        };
        if let Decision::Pending(id) = &decision {
            self.state
                .lock()
                .await
                .observed_approvals
                .insert(id.clone());
        }
        self.record_decision(&input, &decision).await?;
        let (decision, reason, approval_id) = match decision {
            Decision::Allow => (HarnessToolDecision::Allow, String::new(), None),
            Decision::Deny(reason) => (HarnessToolDecision::Deny, reason, None),
            Decision::Pending(id) => (
                HarnessToolDecision::Pending,
                format!("approval pending, request {id}"),
                Some(id),
            ),
        };
        Ok(Response::new(CheckHarnessToolResponse {
            decision: decision as i32,
            reason: self.redact(&reason),
            approval_id,
        }))
    }

    async fn gate_tool(&self, input: &CheckHarnessToolRequest) -> Decision {
        let request = GateAttemptToolRequest {
            operation_id: Uuid::new_v4().to_string(),
            action: input.action.clone(),
            tool: input.tool.clone(),
            arguments_sha256: input.arguments_sha256.clone(),
            subject: self.redact(&input.subject),
        };
        let answer = async {
            if self.protocol_minor < supertag_protocol::native_tools::MINOR {
                return Err(Status::unimplemented(
                    "the Control Plane predates per-call approval of native tools",
                ));
            }
            let mut request = authenticated_request(request, &self.attempt_token, None)?;
            request.set_timeout(GATE_TIMEOUT);
            let mut effects = self.coordination.mcp_effects.clone();
            effects.gate_tool(request).await.map(Response::into_inner)
        }
        .await;
        gated(answer, self.task_id(), &self.assignment.attempt_id)
    }

    /// Appends the decision as the Task's event at the sequence the harness reserved. A Control
    /// Plane older than the `TOOL_DECISION` kind records it as an activity line.
    async fn record_decision(
        &self,
        input: &CheckHarnessToolRequest,
        decision: &Decision,
    ) -> Result<(), Status> {
        let record = audit_record(input, decision, |text| self.redact(text));
        let (text, kind) = if self.protocol_minor >= supertag_protocol::native_tools::MINOR {
            (record, TaskEventKind::ToolDecision)
        } else {
            (format!("Tool decision {record}"), TaskEventKind::Activity)
        };
        let append = AppendEventRequest {
            sequence: input.event_sequence,
            text: self.redact_within(&text, MAX_EVENT_TEXT_BYTES),
            kind: kind as i32,
        };
        self.retry_upstream(append, |mut host, request| async move {
            host.append_event(request).await
        })
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use supertag_protocol::{
        redaction::{SensitiveValue, redact_text},
        v2::{Approval, ApprovalRule, ApprovalScope},
    };

    fn task(actions: &[&str], gated: &[&str]) -> Task {
        Task {
            task_id: "task".into(),
            allowed_actions: actions.iter().map(|a| (*a).to_owned()).collect(),
            approval_rules: gated
                .iter()
                .map(|action| ApprovalRule {
                    action: (*action).to_owned(),
                    operator_ids: vec![],
                })
                .collect(),
            ..Default::default()
        }
    }

    fn approval(state: ApprovalState, scope: ApprovalScope) -> Approval {
        Approval {
            approval_id: "approval-1".into(),
            task_id: "task".into(),
            attempt_id: "attempt".into(),
            state: state as i32,
            scope: scope as i32,
            ..Default::default()
        }
    }

    #[test]
    fn an_allowed_action_is_allowed_without_asking() {
        let task = task(&["commands:execute", "files:read"], &[]);
        assert_eq!(
            decide(&task, &ToolAuthority::default(), "commands:execute"),
            Local::Decided(Decision::Allow)
        );
    }

    #[test]
    fn an_action_the_snapshot_lacks_is_denied() {
        let task = task(&["files:read"], &[]);
        assert_eq!(
            decide(&task, &ToolAuthority::default(), "files:write"),
            Local::Decided(Decision::Deny(
                "the Task's permissions do not allow files:write".into()
            ))
        );
        assert!(matches!(
            decide(&task, &ToolAuthority::default(), "mcp:slack/post"),
            Local::Decided(Decision::Deny(_))
        ));
    }

    /// The Tag's own memory is readable and writable whatever the Task's permissions, as the
    /// harness's hook already allows; the call is still decided, so it is recorded.
    #[test]
    fn a_call_in_the_tags_memory_is_allowed_whatever_the_permissions() {
        let task = task(&[], &[]);
        assert_eq!(
            decide(
                &task,
                &ToolAuthority::default(),
                supertag_protocol::native_tools::MEMORY
            ),
            Local::Decided(Decision::Allow)
        );
        let ended = ToolAuthority {
            ended: Some("Control Plane ended the Task Attempt".into()),
            ..Default::default()
        };
        assert!(matches!(
            decide(&task, &ended, supertag_protocol::native_tools::MEMORY),
            Local::Decided(Decision::Deny(_))
        ));
    }

    #[test]
    fn a_halt_or_revocation_denies_every_later_call() {
        let task = task(&["commands:execute"], &[]);
        let authority = ToolAuthority {
            ended: Some("Control Plane ended the Task Attempt".into()),
            ..Default::default()
        };
        assert_eq!(
            decide(&task, &authority, "commands:execute"),
            Local::Decided(Decision::Deny(
                "the Attempt's authority ended (Control Plane ended the Task Attempt)".into()
            ))
        );
    }

    #[test]
    fn a_permission_set_change_denies_the_actions_it_removed() {
        let task = task(&["commands:execute", "files:read"], &["commands:execute"]);
        let authority = ToolAuthority {
            revoked: ["commands:execute".to_owned(), "web:fetch".to_owned()].into(),
            ..Default::default()
        };
        assert_eq!(
            decide(&task, &authority, "commands:execute"),
            Local::Decided(Decision::Deny(
                "Permission Set changed; commands:execute is no longer granted".into()
            ))
        );
        assert_eq!(
            decide(&task, &authority, "files:read"),
            Local::Decided(Decision::Allow)
        );
        // A revoked set lists what was removed; it never grants what the snapshot lacks.
        assert!(matches!(
            decide(&task, &authority, "web:fetch"),
            Local::Decided(Decision::Deny(reason)) if reason.contains("do not allow")
        ));
    }

    #[test]
    fn an_action_that_requires_approval_asks_the_control_plane() {
        let task = task(&["commands:execute"], &["commands:execute"]);
        assert_eq!(
            decide(&task, &ToolAuthority::default(), "commands:execute"),
            Local::Gate
        );
    }

    #[test]
    fn a_pending_request_ends_in_pending_with_its_id() {
        for scope in [ApprovalScope::Once, ApprovalScope::Objective] {
            let answer = RequestApprovalResponse {
                approval: Some(approval(ApprovalState::Pending, scope)),
                granted: false,
            };
            assert_eq!(
                gated(Ok(answer), "task", "attempt"),
                Decision::Pending("approval-1".into())
            );
        }
        let other = RequestApprovalResponse {
            approval: Some(approval(ApprovalState::Pending, ApprovalScope::Once)),
            granted: false,
        };
        assert!(matches!(
            gated(Ok(other), "task", "other-attempt"),
            Decision::Deny(_)
        ));
    }

    #[test]
    fn a_granted_once_or_objective_approval_allows_the_call() {
        for scope in [ApprovalScope::Once, ApprovalScope::Objective] {
            let answer = RequestApprovalResponse {
                approval: Some(approval(ApprovalState::Approved, scope)),
                granted: true,
            };
            assert_eq!(gated(Ok(answer), "task", "attempt"), Decision::Allow);
        }
        // A once approval already used is not granted again.
        let used = RequestApprovalResponse {
            approval: Some(approval(ApprovalState::Approved, ApprovalScope::Once)),
            granted: false,
        };
        assert!(matches!(
            gated(Ok(used), "task", "attempt"),
            Decision::Deny(_)
        ));
        let denied = RequestApprovalResponse {
            approval: Some(approval(ApprovalState::Denied, ApprovalScope::Once)),
            granted: false,
        };
        assert_eq!(
            gated(Ok(denied), "task", "attempt"),
            Decision::Deny("the approval was denied".into())
        );
    }

    #[test]
    fn an_unreachable_control_plane_denies_the_call() {
        for status in [
            Status::unavailable("connection refused"),
            Status::deadline_exceeded("timed out"),
            Status::unimplemented("old Control Plane"),
        ] {
            assert!(matches!(
                gated(Err(status), "task", "attempt"),
                Decision::Deny(reason) if reason.contains("Control Plane was unreachable")
            ));
        }
    }

    #[test]
    fn the_audit_record_masks_known_secrets() {
        let secrets = vec![SensitiveValue::High("sk-live-1234567890".into())];
        let input = CheckHarnessToolRequest {
            tool: "Bash".into(),
            action: "commands:execute".into(),
            subject: "curl -H 'Authorization: Bearer sk-live-1234567890' https://example.com"
                .into(),
            ..Default::default()
        };
        let record = audit_record(&input, &Decision::Allow, |text| {
            redact_text(text, &secrets, false)
        });
        let value: serde_json::Value = serde_json::from_str(&record).unwrap();
        assert_eq!(value["decision"], "allow");
        assert_eq!(value["tool"], "Bash");
        assert_eq!(value["action"], "commands:execute");
        assert!(!record.contains("sk-live-1234567890"), "{record}");
        assert!(value["subject"].as_str().unwrap().contains("curl"));
        let pending = audit_record(&input, &Decision::Pending("approval-1".into()), |text| {
            redact_text(text, &secrets, false)
        });
        let value: serde_json::Value = serde_json::from_str(&pending).unwrap();
        assert_eq!(value["decision"], "pending");
        assert_eq!(value["approval_id"], "approval-1");
    }
}
