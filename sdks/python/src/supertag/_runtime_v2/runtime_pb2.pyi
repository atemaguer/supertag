from . import policy_pb2 as _policy_pb2
from . import workspaces_pb2 as _workspaces_pb2
from . import mcp_pb2 as _mcp_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ApplySetPruneAction(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    APPLY_SET_PRUNE_ACTION_UNSPECIFIED: _ClassVar[ApplySetPruneAction]
    APPLY_SET_PRUNE_ACTION_DELETE: _ClassVar[ApplySetPruneAction]
    APPLY_SET_PRUNE_ACTION_KEEP: _ClassVar[ApplySetPruneAction]
    APPLY_SET_PRUNE_ACTION_RELEASE: _ClassVar[ApplySetPruneAction]
    APPLY_SET_PRUNE_ACTION_FORGET: _ClassVar[ApplySetPruneAction]

class WatchKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WATCH_KIND_UNSPECIFIED: _ClassVar[WatchKind]
    WATCH_KIND_TAG: _ClassVar[WatchKind]
    WATCH_KIND_RUN: _ClassVar[WatchKind]
    WATCH_KIND_CONVERSATION_MESSAGE: _ClassVar[WatchKind]
    WATCH_KIND_PROJECT: _ClassVar[WatchKind]
    WATCH_KIND_TEAM: _ClassVar[WatchKind]
    WATCH_KIND_WORKSTREAM_POST: _ClassVar[WatchKind]
    WATCH_KIND_SCHEDULE: _ClassVar[WatchKind]
    WATCH_KIND_MAILBOX_MESSAGE: _ClassVar[WatchKind]

class WatchReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WATCH_REASON_UNSPECIFIED: _ClassVar[WatchReason]
    WATCH_REASON_CREATED: _ClassVar[WatchReason]
    WATCH_REASON_CHANGED: _ClassVar[WatchReason]
    WATCH_REASON_DELETED: _ClassVar[WatchReason]

class InboxItemKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    INBOX_ITEM_KIND_UNSPECIFIED: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_QUESTION: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_PROJECT_BUDGET: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_PROJECT_LIMIT: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_RUN_ATTENTION: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_APPROVAL: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_WAKE_LIMIT: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_TEAM_HALT: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_CREDENTIAL_EXPIRY: _ClassVar[InboxItemKind]
    INBOX_ITEM_KIND_MCP_LOGIN: _ClassVar[InboxItemKind]

class InboxNotificationStatus(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    INBOX_NOTIFICATION_STATUS_UNSPECIFIED: _ClassVar[InboxNotificationStatus]
    INBOX_NOTIFICATION_STATUS_NOT_CONFIGURED: _ClassVar[InboxNotificationStatus]
    INBOX_NOTIFICATION_STATUS_PENDING: _ClassVar[InboxNotificationStatus]
    INBOX_NOTIFICATION_STATUS_DELIVERED: _ClassVar[InboxNotificationStatus]
    INBOX_NOTIFICATION_STATUS_FAILED: _ClassVar[InboxNotificationStatus]

class ApprovalState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    APPROVAL_STATE_UNSPECIFIED: _ClassVar[ApprovalState]
    APPROVAL_STATE_PENDING: _ClassVar[ApprovalState]
    APPROVAL_STATE_APPROVED: _ClassVar[ApprovalState]
    APPROVAL_STATE_DENIED: _ClassVar[ApprovalState]
    APPROVAL_STATE_EXPIRED: _ClassVar[ApprovalState]

class ApprovalScope(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    APPROVAL_SCOPE_UNSPECIFIED: _ClassVar[ApprovalScope]
    APPROVAL_SCOPE_ONCE: _ClassVar[ApprovalScope]
    APPROVAL_SCOPE_PROJECT: _ClassVar[ApprovalScope]

class ProjectTaskAccess(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_TASK_ACCESS_UNSPECIFIED: _ClassVar[ProjectTaskAccess]
    PROJECT_TASK_ACCESS_WORK: _ClassVar[ProjectTaskAccess]
    PROJECT_TASK_ACCESS_COORDINATE: _ClassVar[ProjectTaskAccess]

class WorkSessionCloseReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORK_SESSION_CLOSE_REASON_UNSPECIFIED: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_TAG: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_OPERATOR: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_DELIVERY_PULLED: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_PROJECT_CLOSED: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_UPGRADE: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_IDLE: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_MERGED: _ClassVar[WorkSessionCloseReason]
    WORK_SESSION_CLOSE_REASON_DISCARDED: _ClassVar[WorkSessionCloseReason]

class SessionConflictWake(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SESSION_CONFLICT_WAKE_UNSPECIFIED: _ClassVar[SessionConflictWake]
    SESSION_CONFLICT_WAKE_STARTED: _ClassVar[SessionConflictWake]
    SESSION_CONFLICT_WAKE_ALREADY: _ClassVar[SessionConflictWake]
    SESSION_CONFLICT_WAKE_BUSY: _ClassVar[SessionConflictWake]
    SESSION_CONFLICT_WAKE_LIMITED: _ClassVar[SessionConflictWake]
    SESSION_CONFLICT_WAKE_SKIPPED: _ClassVar[SessionConflictWake]

class MessageKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    MESSAGE_KIND_UNSPECIFIED: _ClassVar[MessageKind]
    MESSAGE_KIND_NOTE: _ClassVar[MessageKind]
    MESSAGE_KIND_QUESTION: _ClassVar[MessageKind]
    MESSAGE_KIND_BLOCKER: _ClassVar[MessageKind]
    MESSAGE_KIND_EVIDENCE: _ClassVar[MessageKind]
    MESSAGE_KIND_DECISION: _ClassVar[MessageKind]
    MESSAGE_KIND_REVIEW: _ClassVar[MessageKind]

class TagMessageOrigin(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TAG_MESSAGE_ORIGIN_UNSPECIFIED: _ClassVar[TagMessageOrigin]
    TAG_MESSAGE_ORIGIN_DIRECT: _ClassVar[TagMessageOrigin]
    TAG_MESSAGE_ORIGIN_WORKSTREAM: _ClassVar[TagMessageOrigin]

class TagMessageState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TAG_MESSAGE_STATE_UNSPECIFIED: _ClassVar[TagMessageState]
    TAG_MESSAGE_STATE_PENDING: _ClassVar[TagMessageState]
    TAG_MESSAGE_STATE_HANDLED: _ClassVar[TagMessageState]
    TAG_MESSAGE_STATE_FAILED: _ClassVar[TagMessageState]

class CommitReviewDecision(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    COMMIT_REVIEW_DECISION_UNSPECIFIED: _ClassVar[CommitReviewDecision]
    COMMIT_REVIEW_DECISION_APPROVED: _ClassVar[CommitReviewDecision]
    COMMIT_REVIEW_DECISION_CHANGES_REQUESTED: _ClassVar[CommitReviewDecision]

class AttemptMilestone(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ATTEMPT_MILESTONE_UNSPECIFIED: _ClassVar[AttemptMilestone]
    ATTEMPT_MILESTONE_WORKSPACE_READY: _ClassVar[AttemptMilestone]
    ATTEMPT_MILESTONE_ADAPTER_ATTACHED: _ClassVar[AttemptMilestone]
    ATTEMPT_MILESTONE_HARNESS_FINISHED: _ClassVar[AttemptMilestone]

class HostPhase(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    HOST_PHASE_UNSPECIFIED: _ClassVar[HostPhase]
    HOST_PHASE_PENDING: _ClassVar[HostPhase]
    HOST_PHASE_READY: _ClassVar[HostPhase]
    HOST_PHASE_BUSY: _ClassVar[HostPhase]
    HOST_PHASE_SUPPRESSED: _ClassVar[HostPhase]
    HOST_PHASE_OFFLINE: _ClassVar[HostPhase]
    HOST_PHASE_DRAINING: _ClassVar[HostPhase]
    HOST_PHASE_REVOKED: _ClassVar[HostPhase]

class HostReadiness(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    HOST_READINESS_UNSPECIFIED: _ClassVar[HostReadiness]
    HOST_READINESS_PENDING: _ClassVar[HostReadiness]
    HOST_READINESS_READY: _ClassVar[HostReadiness]
    HOST_READINESS_SUPPRESSED: _ClassVar[HostReadiness]

class HostReadinessReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    HOST_READINESS_REASON_UNSPECIFIED: _ClassVar[HostReadinessReason]
    HOST_READINESS_REASON_STARTING: _ClassVar[HostReadinessReason]
    HOST_READINESS_REASON_RECOVERY_REQUIRED: _ClassVar[HostReadinessReason]
    HOST_READINESS_REASON_STOPPING: _ClassVar[HostReadinessReason]

class WorkspaceGrepMode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORKSPACE_GREP_MODE_UNSPECIFIED: _ClassVar[WorkspaceGrepMode]
    WORKSPACE_GREP_MODE_CONTENT: _ClassVar[WorkspaceGrepMode]
    WORKSPACE_GREP_MODE_FILES_WITH_MATCHES: _ClassVar[WorkspaceGrepMode]
    WORKSPACE_GREP_MODE_COUNT: _ClassVar[WorkspaceGrepMode]

class LiveInputState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    LIVE_INPUT_STATE_UNSPECIFIED: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_PENDING: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_DISPATCHING: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_ACCEPTED: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_REJECTED: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_UNKNOWN: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_WITHDRAWN: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_FAILED: _ClassVar[LiveInputState]
    LIVE_INPUT_STATE_RETRIED: _ClassVar[LiveInputState]

class LiveInputDecision(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    LIVE_INPUT_DECISION_UNSPECIFIED: _ClassVar[LiveInputDecision]
    LIVE_INPUT_DECISION_FAIL: _ClassVar[LiveInputDecision]
    LIVE_INPUT_DECISION_RETRY: _ClassVar[LiveInputDecision]

class LiveInputReceipt(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    LIVE_INPUT_RECEIPT_UNSPECIFIED: _ClassVar[LiveInputReceipt]
    LIVE_INPUT_RECEIPT_ACCEPTED: _ClassVar[LiveInputReceipt]
    LIVE_INPUT_RECEIPT_REJECTED: _ClassVar[LiveInputReceipt]
    LIVE_INPUT_RECEIPT_UNKNOWN: _ClassVar[LiveInputReceipt]
    LIVE_INPUT_RECEIPT_WITHDRAWN: _ClassVar[LiveInputReceipt]

class PrincipalRole(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PRINCIPAL_ROLE_UNSPECIFIED: _ClassVar[PrincipalRole]
    PRINCIPAL_ROLE_OPERATOR: _ClassVar[PrincipalRole]
    PRINCIPAL_ROLE_HOST: _ClassVar[PrincipalRole]
    PRINCIPAL_ROLE_GATEWAY: _ClassVar[PrincipalRole]
    PRINCIPAL_ROLE_CLIENT: _ClassVar[PrincipalRole]

class RunState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    RUN_STATE_UNSPECIFIED: _ClassVar[RunState]
    RUN_STATE_QUEUED: _ClassVar[RunState]
    RUN_STATE_RUNNING: _ClassVar[RunState]
    RUN_STATE_SUCCEEDED: _ClassVar[RunState]
    RUN_STATE_FAILED: _ClassVar[RunState]
    RUN_STATE_CANCELLED: _ClassVar[RunState]
    RUN_STATE_CLAIMED: _ClassVar[RunState]
    RUN_STATE_UNCERTAIN: _ClassVar[RunState]

class HarnessKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    HARNESS_KIND_UNSPECIFIED: _ClassVar[HarnessKind]
    HARNESS_KIND_CODEX: _ClassVar[HarnessKind]
    HARNESS_KIND_CLAUDE_CODE: _ClassVar[HarnessKind]
    HARNESS_KIND_OPENAI_AGENTS: _ClassVar[HarnessKind]
    HARNESS_KIND_OPENCODE: _ClassVar[HarnessKind]
    HARNESS_KIND_CURSOR: _ClassVar[HarnessKind]

class SponsorSource(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SPONSOR_SOURCE_UNSPECIFIED: _ClassVar[SponsorSource]
    SPONSOR_SOURCE_OWNER: _ClassVar[SponsorSource]
    SPONSOR_SOURCE_NAMED: _ClassVar[SponsorSource]
    SPONSOR_SOURCE_TEAM_LEAD: _ClassVar[SponsorSource]

class ExecutionLimitOutcome(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    EXECUTION_LIMIT_OUTCOME_UNSPECIFIED: _ClassVar[ExecutionLimitOutcome]
    EXECUTION_LIMIT_OUTCOME_NOT_REQUESTED: _ClassVar[ExecutionLimitOutcome]
    EXECUTION_LIMIT_OUTCOME_PENDING: _ClassVar[ExecutionLimitOutcome]
    EXECUTION_LIMIT_OUTCOME_WITHIN_LIMITS: _ClassVar[ExecutionLimitOutcome]
    EXECUTION_LIMIT_OUTCOME_THRESHOLD_REACHED: _ClassVar[ExecutionLimitOutcome]
    EXECUTION_LIMIT_OUTCOME_UNKNOWN: _ClassVar[ExecutionLimitOutcome]

class ExecutionThreshold(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    EXECUTION_THRESHOLD_UNSPECIFIED: _ClassVar[ExecutionThreshold]
    EXECUTION_THRESHOLD_NOT_REACHED: _ClassVar[ExecutionThreshold]
    EXECUTION_THRESHOLD_REACHED: _ClassVar[ExecutionThreshold]
    EXECUTION_THRESHOLD_UNDETERMINED: _ClassVar[ExecutionThreshold]

class AttemptCleanup(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ATTEMPT_CLEANUP_UNSPECIFIED: _ClassVar[AttemptCleanup]
    ATTEMPT_CLEANUP_NOT_STARTED: _ClassVar[AttemptCleanup]
    ATTEMPT_CLEANUP_PENDING: _ClassVar[AttemptCleanup]
    ATTEMPT_CLEANUP_CONFIRMED: _ClassVar[AttemptCleanup]
    ATTEMPT_CLEANUP_UNKNOWN: _ClassVar[AttemptCleanup]

class OutputGitMode(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    OUTPUT_GIT_MODE_UNSPECIFIED: _ClassVar[OutputGitMode]
    OUTPUT_GIT_MODE_REFERENCE: _ClassVar[OutputGitMode]
    OUTPUT_GIT_MODE_CAPTURE: _ClassVar[OutputGitMode]
    OUTPUT_GIT_MODE_IGNORE: _ClassVar[OutputGitMode]

class ModelSource(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    MODEL_SOURCE_UNSPECIFIED: _ClassVar[ModelSource]
    MODEL_SOURCE_RUN: _ClassVar[ModelSource]
    MODEL_SOURCE_HOST_DEFAULT: _ClassVar[ModelSource]
    MODEL_SOURCE_HARNESS_DEFAULT: _ClassVar[ModelSource]

class AttemptDecision(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ATTEMPT_DECISION_UNSPECIFIED: _ClassVar[AttemptDecision]
    ATTEMPT_DECISION_FAILED: _ClassVar[AttemptDecision]
    ATTEMPT_DECISION_RETRY: _ClassVar[AttemptDecision]

class RunEventKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    RUN_EVENT_KIND_UNSPECIFIED: _ClassVar[RunEventKind]
    RUN_EVENT_KIND_MESSAGE: _ClassVar[RunEventKind]
    RUN_EVENT_KIND_ACTIVITY: _ClassVar[RunEventKind]
    RUN_EVENT_KIND_PROGRESS: _ClassVar[RunEventKind]
    RUN_EVENT_KIND_TOOL_DECISION: _ClassVar[RunEventKind]

class ExecutionLimitEnforcement(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    EXECUTION_LIMIT_ENFORCEMENT_UNSPECIFIED: _ClassVar[ExecutionLimitEnforcement]
    EXECUTION_LIMIT_ENFORCEMENT_HARNESS_GUARD: _ClassVar[ExecutionLimitEnforcement]
    EXECUTION_LIMIT_ENFORCEMENT_INTERRUPT_ON_REPORT: _ClassVar[ExecutionLimitEnforcement]
    EXECUTION_LIMIT_ENFORCEMENT_PROVIDER_BUDGET: _ClassVar[ExecutionLimitEnforcement]

class SessionSummaryReason(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SESSION_SUMMARY_REASON_UNSPECIFIED: _ClassVar[SessionSummaryReason]
    SESSION_SUMMARY_REASON_REPORT: _ClassVar[SessionSummaryReason]
    SESSION_SUMMARY_REASON_PROJECT: _ClassVar[SessionSummaryReason]
    SESSION_SUMMARY_REASON_TOOL: _ClassVar[SessionSummaryReason]

class WorkspaceMountWriteStatus(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORKSPACE_MOUNT_WRITE_STATUS_UNSPECIFIED: _ClassVar[WorkspaceMountWriteStatus]
    WORKSPACE_MOUNT_WRITE_STATUS_COMPLETE: _ClassVar[WorkspaceMountWriteStatus]
    WORKSPACE_MOUNT_WRITE_STATUS_PARTIAL: _ClassVar[WorkspaceMountWriteStatus]
    WORKSPACE_MOUNT_WRITE_STATUS_REFUSED: _ClassVar[WorkspaceMountWriteStatus]

class WorkspaceGitPermission(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORKSPACE_GIT_PERMISSION_UNSPECIFIED: _ClassVar[WorkspaceGitPermission]
    WORKSPACE_GIT_PERMISSION_READ: _ClassVar[WorkspaceGitPermission]
    WORKSPACE_GIT_PERMISSION_PUSH: _ClassVar[WorkspaceGitPermission]
    WORKSPACE_GIT_PERMISSION_COORDINATION: _ClassVar[WorkspaceGitPermission]
    WORKSPACE_GIT_PERMISSION_COORDINATION_READ: _ClassVar[WorkspaceGitPermission]

class WorkspaceArtifactKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    WORKSPACE_ARTIFACT_KIND_UNSPECIFIED: _ClassVar[WorkspaceArtifactKind]
    WORKSPACE_ARTIFACT_KIND_PATCH: _ClassVar[WorkspaceArtifactKind]
    WORKSPACE_ARTIFACT_KIND_BUNDLE: _ClassVar[WorkspaceArtifactKind]
    WORKSPACE_ARTIFACT_KIND_COMPLETE_BUNDLE: _ClassVar[WorkspaceArtifactKind]

class TraceBackend(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TRACE_BACKEND_UNSPECIFIED: _ClassVar[TraceBackend]
    TRACE_BACKEND_DATABASE: _ClassVar[TraceBackend]
    TRACE_BACKEND_VOLUME: _ClassVar[TraceBackend]
    TRACE_BACKEND_HOST: _ClassVar[TraceBackend]

class ProjectStatus(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_STATUS_UNSPECIFIED: _ClassVar[ProjectStatus]
    PROJECT_STATUS_WORKING: _ClassVar[ProjectStatus]
    PROJECT_STATUS_BLOCKED: _ClassVar[ProjectStatus]
    PROJECT_STATUS_LIMITED: _ClassVar[ProjectStatus]
    PROJECT_STATUS_READY_FOR_REVIEW: _ClassVar[ProjectStatus]
    PROJECT_STATUS_COMPLETED: _ClassVar[ProjectStatus]
    PROJECT_STATUS_CANCELLED: _ClassVar[ProjectStatus]

class ProjectSignal(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_SIGNAL_PROGRESS: _ClassVar[ProjectSignal]
    PROJECT_SIGNAL_READY_FOR_REVIEW: _ClassVar[ProjectSignal]
    PROJECT_SIGNAL_COMPLETED: _ClassVar[ProjectSignal]
    PROJECT_SIGNAL_BLOCKED: _ClassVar[ProjectSignal]

class ProjectTaskState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_TASK_STATE_UNSPECIFIED: _ClassVar[ProjectTaskState]
    PROJECT_TASK_STATE_OPEN: _ClassVar[ProjectTaskState]
    PROJECT_TASK_STATE_IN_PROGRESS: _ClassVar[ProjectTaskState]
    PROJECT_TASK_STATE_BLOCKED: _ClassVar[ProjectTaskState]
    PROJECT_TASK_STATE_DONE: _ClassVar[ProjectTaskState]
    PROJECT_TASK_STATE_CANCELLED: _ClassVar[ProjectTaskState]

class GithubEventKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    GITHUB_EVENT_KIND_UNSPECIFIED: _ClassVar[GithubEventKind]
    GITHUB_EVENT_KIND_ISSUE_COMMENT: _ClassVar[GithubEventKind]
    GITHUB_EVENT_KIND_ISSUE: _ClassVar[GithubEventKind]
    GITHUB_EVENT_KIND_PULL_REQUEST: _ClassVar[GithubEventKind]

class GithubEventAction(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    GITHUB_EVENT_ACTION_UNSPECIFIED: _ClassVar[GithubEventAction]
    GITHUB_EVENT_ACTION_CREATED: _ClassVar[GithubEventAction]
    GITHUB_EVENT_ACTION_EDITED: _ClassVar[GithubEventAction]
    GITHUB_EVENT_ACTION_OPENED: _ClassVar[GithubEventAction]
    GITHUB_EVENT_ACTION_MERGED: _ClassVar[GithubEventAction]

class LinearEventKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    LINEAR_EVENT_KIND_UNSPECIFIED: _ClassVar[LinearEventKind]
    LINEAR_EVENT_KIND_ISSUE: _ClassVar[LinearEventKind]
    LINEAR_EVENT_KIND_ISSUE_COMMENT: _ClassVar[LinearEventKind]

class LinearEventAction(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    LINEAR_EVENT_ACTION_UNSPECIFIED: _ClassVar[LinearEventAction]
    LINEAR_EVENT_ACTION_CREATE: _ClassVar[LinearEventAction]
    LINEAR_EVENT_ACTION_UPDATE: _ClassVar[LinearEventAction]

class LarkDomain(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    LARK_DOMAIN_UNSPECIFIED: _ClassVar[LarkDomain]
    LARK_DOMAIN_LARK: _ClassVar[LarkDomain]
    LARK_DOMAIN_FEISHU: _ClassVar[LarkDomain]

class ReplyState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    REPLY_STATE_UNSPECIFIED: _ClassVar[ReplyState]
    REPLY_STATE_PENDING: _ClassVar[ReplyState]
    REPLY_STATE_CLAIMED: _ClassVar[ReplyState]
    REPLY_STATE_DELIVERED: _ClassVar[ReplyState]
    REPLY_STATE_FAILED: _ClassVar[ReplyState]
    REPLY_STATE_UNCERTAIN: _ClassVar[ReplyState]
APPLY_SET_PRUNE_ACTION_UNSPECIFIED: ApplySetPruneAction
APPLY_SET_PRUNE_ACTION_DELETE: ApplySetPruneAction
APPLY_SET_PRUNE_ACTION_KEEP: ApplySetPruneAction
APPLY_SET_PRUNE_ACTION_RELEASE: ApplySetPruneAction
APPLY_SET_PRUNE_ACTION_FORGET: ApplySetPruneAction
WATCH_KIND_UNSPECIFIED: WatchKind
WATCH_KIND_TAG: WatchKind
WATCH_KIND_RUN: WatchKind
WATCH_KIND_CONVERSATION_MESSAGE: WatchKind
WATCH_KIND_PROJECT: WatchKind
WATCH_KIND_TEAM: WatchKind
WATCH_KIND_WORKSTREAM_POST: WatchKind
WATCH_KIND_SCHEDULE: WatchKind
WATCH_KIND_MAILBOX_MESSAGE: WatchKind
WATCH_REASON_UNSPECIFIED: WatchReason
WATCH_REASON_CREATED: WatchReason
WATCH_REASON_CHANGED: WatchReason
WATCH_REASON_DELETED: WatchReason
INBOX_ITEM_KIND_UNSPECIFIED: InboxItemKind
INBOX_ITEM_KIND_QUESTION: InboxItemKind
INBOX_ITEM_KIND_PROJECT_BUDGET: InboxItemKind
INBOX_ITEM_KIND_PROJECT_LIMIT: InboxItemKind
INBOX_ITEM_KIND_RUN_ATTENTION: InboxItemKind
INBOX_ITEM_KIND_APPROVAL: InboxItemKind
INBOX_ITEM_KIND_WAKE_LIMIT: InboxItemKind
INBOX_ITEM_KIND_TEAM_HALT: InboxItemKind
INBOX_ITEM_KIND_CREDENTIAL_EXPIRY: InboxItemKind
INBOX_ITEM_KIND_MCP_LOGIN: InboxItemKind
INBOX_NOTIFICATION_STATUS_UNSPECIFIED: InboxNotificationStatus
INBOX_NOTIFICATION_STATUS_NOT_CONFIGURED: InboxNotificationStatus
INBOX_NOTIFICATION_STATUS_PENDING: InboxNotificationStatus
INBOX_NOTIFICATION_STATUS_DELIVERED: InboxNotificationStatus
INBOX_NOTIFICATION_STATUS_FAILED: InboxNotificationStatus
APPROVAL_STATE_UNSPECIFIED: ApprovalState
APPROVAL_STATE_PENDING: ApprovalState
APPROVAL_STATE_APPROVED: ApprovalState
APPROVAL_STATE_DENIED: ApprovalState
APPROVAL_STATE_EXPIRED: ApprovalState
APPROVAL_SCOPE_UNSPECIFIED: ApprovalScope
APPROVAL_SCOPE_ONCE: ApprovalScope
APPROVAL_SCOPE_PROJECT: ApprovalScope
PROJECT_TASK_ACCESS_UNSPECIFIED: ProjectTaskAccess
PROJECT_TASK_ACCESS_WORK: ProjectTaskAccess
PROJECT_TASK_ACCESS_COORDINATE: ProjectTaskAccess
WORK_SESSION_CLOSE_REASON_UNSPECIFIED: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_TAG: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_OPERATOR: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_DELIVERY_PULLED: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_PROJECT_CLOSED: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_UPGRADE: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_IDLE: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_MERGED: WorkSessionCloseReason
WORK_SESSION_CLOSE_REASON_DISCARDED: WorkSessionCloseReason
SESSION_CONFLICT_WAKE_UNSPECIFIED: SessionConflictWake
SESSION_CONFLICT_WAKE_STARTED: SessionConflictWake
SESSION_CONFLICT_WAKE_ALREADY: SessionConflictWake
SESSION_CONFLICT_WAKE_BUSY: SessionConflictWake
SESSION_CONFLICT_WAKE_LIMITED: SessionConflictWake
SESSION_CONFLICT_WAKE_SKIPPED: SessionConflictWake
MESSAGE_KIND_UNSPECIFIED: MessageKind
MESSAGE_KIND_NOTE: MessageKind
MESSAGE_KIND_QUESTION: MessageKind
MESSAGE_KIND_BLOCKER: MessageKind
MESSAGE_KIND_EVIDENCE: MessageKind
MESSAGE_KIND_DECISION: MessageKind
MESSAGE_KIND_REVIEW: MessageKind
TAG_MESSAGE_ORIGIN_UNSPECIFIED: TagMessageOrigin
TAG_MESSAGE_ORIGIN_DIRECT: TagMessageOrigin
TAG_MESSAGE_ORIGIN_WORKSTREAM: TagMessageOrigin
TAG_MESSAGE_STATE_UNSPECIFIED: TagMessageState
TAG_MESSAGE_STATE_PENDING: TagMessageState
TAG_MESSAGE_STATE_HANDLED: TagMessageState
TAG_MESSAGE_STATE_FAILED: TagMessageState
COMMIT_REVIEW_DECISION_UNSPECIFIED: CommitReviewDecision
COMMIT_REVIEW_DECISION_APPROVED: CommitReviewDecision
COMMIT_REVIEW_DECISION_CHANGES_REQUESTED: CommitReviewDecision
ATTEMPT_MILESTONE_UNSPECIFIED: AttemptMilestone
ATTEMPT_MILESTONE_WORKSPACE_READY: AttemptMilestone
ATTEMPT_MILESTONE_ADAPTER_ATTACHED: AttemptMilestone
ATTEMPT_MILESTONE_HARNESS_FINISHED: AttemptMilestone
HOST_PHASE_UNSPECIFIED: HostPhase
HOST_PHASE_PENDING: HostPhase
HOST_PHASE_READY: HostPhase
HOST_PHASE_BUSY: HostPhase
HOST_PHASE_SUPPRESSED: HostPhase
HOST_PHASE_OFFLINE: HostPhase
HOST_PHASE_DRAINING: HostPhase
HOST_PHASE_REVOKED: HostPhase
HOST_READINESS_UNSPECIFIED: HostReadiness
HOST_READINESS_PENDING: HostReadiness
HOST_READINESS_READY: HostReadiness
HOST_READINESS_SUPPRESSED: HostReadiness
HOST_READINESS_REASON_UNSPECIFIED: HostReadinessReason
HOST_READINESS_REASON_STARTING: HostReadinessReason
HOST_READINESS_REASON_RECOVERY_REQUIRED: HostReadinessReason
HOST_READINESS_REASON_STOPPING: HostReadinessReason
WORKSPACE_GREP_MODE_UNSPECIFIED: WorkspaceGrepMode
WORKSPACE_GREP_MODE_CONTENT: WorkspaceGrepMode
WORKSPACE_GREP_MODE_FILES_WITH_MATCHES: WorkspaceGrepMode
WORKSPACE_GREP_MODE_COUNT: WorkspaceGrepMode
LIVE_INPUT_STATE_UNSPECIFIED: LiveInputState
LIVE_INPUT_STATE_PENDING: LiveInputState
LIVE_INPUT_STATE_DISPATCHING: LiveInputState
LIVE_INPUT_STATE_ACCEPTED: LiveInputState
LIVE_INPUT_STATE_REJECTED: LiveInputState
LIVE_INPUT_STATE_UNKNOWN: LiveInputState
LIVE_INPUT_STATE_WITHDRAWN: LiveInputState
LIVE_INPUT_STATE_FAILED: LiveInputState
LIVE_INPUT_STATE_RETRIED: LiveInputState
LIVE_INPUT_DECISION_UNSPECIFIED: LiveInputDecision
LIVE_INPUT_DECISION_FAIL: LiveInputDecision
LIVE_INPUT_DECISION_RETRY: LiveInputDecision
LIVE_INPUT_RECEIPT_UNSPECIFIED: LiveInputReceipt
LIVE_INPUT_RECEIPT_ACCEPTED: LiveInputReceipt
LIVE_INPUT_RECEIPT_REJECTED: LiveInputReceipt
LIVE_INPUT_RECEIPT_UNKNOWN: LiveInputReceipt
LIVE_INPUT_RECEIPT_WITHDRAWN: LiveInputReceipt
PRINCIPAL_ROLE_UNSPECIFIED: PrincipalRole
PRINCIPAL_ROLE_OPERATOR: PrincipalRole
PRINCIPAL_ROLE_HOST: PrincipalRole
PRINCIPAL_ROLE_GATEWAY: PrincipalRole
PRINCIPAL_ROLE_CLIENT: PrincipalRole
RUN_STATE_UNSPECIFIED: RunState
RUN_STATE_QUEUED: RunState
RUN_STATE_RUNNING: RunState
RUN_STATE_SUCCEEDED: RunState
RUN_STATE_FAILED: RunState
RUN_STATE_CANCELLED: RunState
RUN_STATE_CLAIMED: RunState
RUN_STATE_UNCERTAIN: RunState
HARNESS_KIND_UNSPECIFIED: HarnessKind
HARNESS_KIND_CODEX: HarnessKind
HARNESS_KIND_CLAUDE_CODE: HarnessKind
HARNESS_KIND_OPENAI_AGENTS: HarnessKind
HARNESS_KIND_OPENCODE: HarnessKind
HARNESS_KIND_CURSOR: HarnessKind
SPONSOR_SOURCE_UNSPECIFIED: SponsorSource
SPONSOR_SOURCE_OWNER: SponsorSource
SPONSOR_SOURCE_NAMED: SponsorSource
SPONSOR_SOURCE_TEAM_LEAD: SponsorSource
EXECUTION_LIMIT_OUTCOME_UNSPECIFIED: ExecutionLimitOutcome
EXECUTION_LIMIT_OUTCOME_NOT_REQUESTED: ExecutionLimitOutcome
EXECUTION_LIMIT_OUTCOME_PENDING: ExecutionLimitOutcome
EXECUTION_LIMIT_OUTCOME_WITHIN_LIMITS: ExecutionLimitOutcome
EXECUTION_LIMIT_OUTCOME_THRESHOLD_REACHED: ExecutionLimitOutcome
EXECUTION_LIMIT_OUTCOME_UNKNOWN: ExecutionLimitOutcome
EXECUTION_THRESHOLD_UNSPECIFIED: ExecutionThreshold
EXECUTION_THRESHOLD_NOT_REACHED: ExecutionThreshold
EXECUTION_THRESHOLD_REACHED: ExecutionThreshold
EXECUTION_THRESHOLD_UNDETERMINED: ExecutionThreshold
ATTEMPT_CLEANUP_UNSPECIFIED: AttemptCleanup
ATTEMPT_CLEANUP_NOT_STARTED: AttemptCleanup
ATTEMPT_CLEANUP_PENDING: AttemptCleanup
ATTEMPT_CLEANUP_CONFIRMED: AttemptCleanup
ATTEMPT_CLEANUP_UNKNOWN: AttemptCleanup
OUTPUT_GIT_MODE_UNSPECIFIED: OutputGitMode
OUTPUT_GIT_MODE_REFERENCE: OutputGitMode
OUTPUT_GIT_MODE_CAPTURE: OutputGitMode
OUTPUT_GIT_MODE_IGNORE: OutputGitMode
MODEL_SOURCE_UNSPECIFIED: ModelSource
MODEL_SOURCE_RUN: ModelSource
MODEL_SOURCE_HOST_DEFAULT: ModelSource
MODEL_SOURCE_HARNESS_DEFAULT: ModelSource
ATTEMPT_DECISION_UNSPECIFIED: AttemptDecision
ATTEMPT_DECISION_FAILED: AttemptDecision
ATTEMPT_DECISION_RETRY: AttemptDecision
RUN_EVENT_KIND_UNSPECIFIED: RunEventKind
RUN_EVENT_KIND_MESSAGE: RunEventKind
RUN_EVENT_KIND_ACTIVITY: RunEventKind
RUN_EVENT_KIND_PROGRESS: RunEventKind
RUN_EVENT_KIND_TOOL_DECISION: RunEventKind
EXECUTION_LIMIT_ENFORCEMENT_UNSPECIFIED: ExecutionLimitEnforcement
EXECUTION_LIMIT_ENFORCEMENT_HARNESS_GUARD: ExecutionLimitEnforcement
EXECUTION_LIMIT_ENFORCEMENT_INTERRUPT_ON_REPORT: ExecutionLimitEnforcement
EXECUTION_LIMIT_ENFORCEMENT_PROVIDER_BUDGET: ExecutionLimitEnforcement
SESSION_SUMMARY_REASON_UNSPECIFIED: SessionSummaryReason
SESSION_SUMMARY_REASON_REPORT: SessionSummaryReason
SESSION_SUMMARY_REASON_PROJECT: SessionSummaryReason
SESSION_SUMMARY_REASON_TOOL: SessionSummaryReason
WORKSPACE_MOUNT_WRITE_STATUS_UNSPECIFIED: WorkspaceMountWriteStatus
WORKSPACE_MOUNT_WRITE_STATUS_COMPLETE: WorkspaceMountWriteStatus
WORKSPACE_MOUNT_WRITE_STATUS_PARTIAL: WorkspaceMountWriteStatus
WORKSPACE_MOUNT_WRITE_STATUS_REFUSED: WorkspaceMountWriteStatus
WORKSPACE_GIT_PERMISSION_UNSPECIFIED: WorkspaceGitPermission
WORKSPACE_GIT_PERMISSION_READ: WorkspaceGitPermission
WORKSPACE_GIT_PERMISSION_PUSH: WorkspaceGitPermission
WORKSPACE_GIT_PERMISSION_COORDINATION: WorkspaceGitPermission
WORKSPACE_GIT_PERMISSION_COORDINATION_READ: WorkspaceGitPermission
WORKSPACE_ARTIFACT_KIND_UNSPECIFIED: WorkspaceArtifactKind
WORKSPACE_ARTIFACT_KIND_PATCH: WorkspaceArtifactKind
WORKSPACE_ARTIFACT_KIND_BUNDLE: WorkspaceArtifactKind
WORKSPACE_ARTIFACT_KIND_COMPLETE_BUNDLE: WorkspaceArtifactKind
TRACE_BACKEND_UNSPECIFIED: TraceBackend
TRACE_BACKEND_DATABASE: TraceBackend
TRACE_BACKEND_VOLUME: TraceBackend
TRACE_BACKEND_HOST: TraceBackend
PROJECT_STATUS_UNSPECIFIED: ProjectStatus
PROJECT_STATUS_WORKING: ProjectStatus
PROJECT_STATUS_BLOCKED: ProjectStatus
PROJECT_STATUS_LIMITED: ProjectStatus
PROJECT_STATUS_READY_FOR_REVIEW: ProjectStatus
PROJECT_STATUS_COMPLETED: ProjectStatus
PROJECT_STATUS_CANCELLED: ProjectStatus
PROJECT_SIGNAL_PROGRESS: ProjectSignal
PROJECT_SIGNAL_READY_FOR_REVIEW: ProjectSignal
PROJECT_SIGNAL_COMPLETED: ProjectSignal
PROJECT_SIGNAL_BLOCKED: ProjectSignal
PROJECT_TASK_STATE_UNSPECIFIED: ProjectTaskState
PROJECT_TASK_STATE_OPEN: ProjectTaskState
PROJECT_TASK_STATE_IN_PROGRESS: ProjectTaskState
PROJECT_TASK_STATE_BLOCKED: ProjectTaskState
PROJECT_TASK_STATE_DONE: ProjectTaskState
PROJECT_TASK_STATE_CANCELLED: ProjectTaskState
GITHUB_EVENT_KIND_UNSPECIFIED: GithubEventKind
GITHUB_EVENT_KIND_ISSUE_COMMENT: GithubEventKind
GITHUB_EVENT_KIND_ISSUE: GithubEventKind
GITHUB_EVENT_KIND_PULL_REQUEST: GithubEventKind
GITHUB_EVENT_ACTION_UNSPECIFIED: GithubEventAction
GITHUB_EVENT_ACTION_CREATED: GithubEventAction
GITHUB_EVENT_ACTION_EDITED: GithubEventAction
GITHUB_EVENT_ACTION_OPENED: GithubEventAction
GITHUB_EVENT_ACTION_MERGED: GithubEventAction
LINEAR_EVENT_KIND_UNSPECIFIED: LinearEventKind
LINEAR_EVENT_KIND_ISSUE: LinearEventKind
LINEAR_EVENT_KIND_ISSUE_COMMENT: LinearEventKind
LINEAR_EVENT_ACTION_UNSPECIFIED: LinearEventAction
LINEAR_EVENT_ACTION_CREATE: LinearEventAction
LINEAR_EVENT_ACTION_UPDATE: LinearEventAction
LARK_DOMAIN_UNSPECIFIED: LarkDomain
LARK_DOMAIN_LARK: LarkDomain
LARK_DOMAIN_FEISHU: LarkDomain
REPLY_STATE_UNSPECIFIED: ReplyState
REPLY_STATE_PENDING: ReplyState
REPLY_STATE_CLAIMED: ReplyState
REPLY_STATE_DELIVERED: ReplyState
REPLY_STATE_FAILED: ReplyState
REPLY_STATE_UNCERTAIN: ReplyState

class ManifestField(_message.Message):
    __slots__ = ("path", "current_digest", "desired_digest")
    PATH_FIELD_NUMBER: _ClassVar[int]
    CURRENT_DIGEST_FIELD_NUMBER: _ClassVar[int]
    DESIRED_DIGEST_FIELD_NUMBER: _ClassVar[int]
    path: str
    current_digest: str
    desired_digest: str
    def __init__(self, path: _Optional[str] = ..., current_digest: _Optional[str] = ..., desired_digest: _Optional[str] = ...) -> None: ...

class ManifestFieldResource(_message.Message):
    __slots__ = ("kind", "name", "fields")
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    FIELDS_FIELD_NUMBER: _ClassVar[int]
    kind: str
    name: str
    fields: _containers.RepeatedCompositeFieldContainer[ManifestField]
    def __init__(self, kind: _Optional[str] = ..., name: _Optional[str] = ..., fields: _Optional[_Iterable[_Union[ManifestField, _Mapping]]] = ...) -> None: ...

class ReconcileManifestFieldsRequest(_message.Message):
    __slots__ = ("manager", "resources", "force_conflicts", "preview")
    MANAGER_FIELD_NUMBER: _ClassVar[int]
    RESOURCES_FIELD_NUMBER: _ClassVar[int]
    FORCE_CONFLICTS_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    manager: str
    resources: _containers.RepeatedCompositeFieldContainer[ManifestFieldResource]
    force_conflicts: bool
    preview: bool
    def __init__(self, manager: _Optional[str] = ..., resources: _Optional[_Iterable[_Union[ManifestFieldResource, _Mapping]]] = ..., force_conflicts: _Optional[bool] = ..., preview: _Optional[bool] = ...) -> None: ...

class ManifestFieldConflict(_message.Message):
    __slots__ = ("kind", "name", "path", "manager")
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    MANAGER_FIELD_NUMBER: _ClassVar[int]
    kind: str
    name: str
    path: str
    manager: str
    def __init__(self, kind: _Optional[str] = ..., name: _Optional[str] = ..., path: _Optional[str] = ..., manager: _Optional[str] = ...) -> None: ...

class ReconcileManifestFieldsResponse(_message.Message):
    __slots__ = ("conflicts",)
    CONFLICTS_FIELD_NUMBER: _ClassVar[int]
    conflicts: _containers.RepeatedCompositeFieldContainer[ManifestFieldConflict]
    def __init__(self, conflicts: _Optional[_Iterable[_Union[ManifestFieldConflict, _Mapping]]] = ...) -> None: ...

class ApplySetDeclaration(_message.Message):
    __slots__ = ("kind", "name", "revision", "created")
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    CREATED_FIELD_NUMBER: _ClassVar[int]
    kind: str
    name: str
    revision: int
    created: bool
    def __init__(self, kind: _Optional[str] = ..., name: _Optional[str] = ..., revision: _Optional[int] = ..., created: _Optional[bool] = ...) -> None: ...

class ReconcileApplySetRequest(_message.Message):
    __slots__ = ("apply_set", "declared", "prune", "preview")
    APPLY_SET_FIELD_NUMBER: _ClassVar[int]
    DECLARED_FIELD_NUMBER: _ClassVar[int]
    PRUNE_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    apply_set: str
    declared: _containers.RepeatedCompositeFieldContainer[ApplySetDeclaration]
    prune: bool
    preview: bool
    def __init__(self, apply_set: _Optional[str] = ..., declared: _Optional[_Iterable[_Union[ApplySetDeclaration, _Mapping]]] = ..., prune: _Optional[bool] = ..., preview: _Optional[bool] = ...) -> None: ...

class ApplySetPrune(_message.Message):
    __slots__ = ("kind", "name", "action", "reason")
    KIND_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    kind: str
    name: str
    action: ApplySetPruneAction
    reason: str
    def __init__(self, kind: _Optional[str] = ..., name: _Optional[str] = ..., action: _Optional[_Union[ApplySetPruneAction, str]] = ..., reason: _Optional[str] = ...) -> None: ...

class ReconcileApplySetResponse(_message.Message):
    __slots__ = ("pruned",)
    PRUNED_FIELD_NUMBER: _ClassVar[int]
    pruned: _containers.RepeatedCompositeFieldContainer[ApplySetPrune]
    def __init__(self, pruned: _Optional[_Iterable[_Union[ApplySetPrune, _Mapping]]] = ...) -> None: ...

class ProvisionTagsRequest(_message.Message):
    __slots__ = ("tags",)
    TAGS_FIELD_NUMBER: _ClassVar[int]
    tags: _containers.RepeatedCompositeFieldContainer[ProvisionTag]
    def __init__(self, tags: _Optional[_Iterable[_Union[ProvisionTag, _Mapping]]] = ...) -> None: ...

class ProvisionTag(_message.Message):
    __slots__ = ("tag", "role_ids", "mailbox_senders")
    TAG_FIELD_NUMBER: _ClassVar[int]
    ROLE_IDS_FIELD_NUMBER: _ClassVar[int]
    MAILBOX_SENDERS_FIELD_NUMBER: _ClassVar[int]
    tag: PutTagRequest
    role_ids: _containers.RepeatedScalarFieldContainer[str]
    mailbox_senders: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, tag: _Optional[_Union[PutTagRequest, _Mapping]] = ..., role_ids: _Optional[_Iterable[str]] = ..., mailbox_senders: _Optional[_Iterable[str]] = ...) -> None: ...

class ProvisionTagsResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ReconcileTagRelationshipsRequest(_message.Message):
    __slots__ = ("tag_id", "manager", "role_ids", "mailbox_senders", "preview", "runs_on")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    MANAGER_FIELD_NUMBER: _ClassVar[int]
    ROLE_IDS_FIELD_NUMBER: _ClassVar[int]
    MAILBOX_SENDERS_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    RUNS_ON_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    manager: str
    role_ids: _containers.RepeatedScalarFieldContainer[str]
    mailbox_senders: _containers.RepeatedScalarFieldContainer[str]
    preview: bool
    runs_on: TagRunsOnLabels
    def __init__(self, tag_id: _Optional[str] = ..., manager: _Optional[str] = ..., role_ids: _Optional[_Iterable[str]] = ..., mailbox_senders: _Optional[_Iterable[str]] = ..., preview: _Optional[bool] = ..., runs_on: _Optional[_Union[TagRunsOnLabels, _Mapping]] = ...) -> None: ...

class TagRunsOnLabels(_message.Message):
    __slots__ = ("labels",)
    LABELS_FIELD_NUMBER: _ClassVar[int]
    labels: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, labels: _Optional[_Iterable[str]] = ...) -> None: ...

class ManifestRelationshipChange(_message.Message):
    __slots__ = ("path", "present", "ownership_only")
    PATH_FIELD_NUMBER: _ClassVar[int]
    PRESENT_FIELD_NUMBER: _ClassVar[int]
    OWNERSHIP_ONLY_FIELD_NUMBER: _ClassVar[int]
    path: str
    present: bool
    ownership_only: bool
    def __init__(self, path: _Optional[str] = ..., present: _Optional[bool] = ..., ownership_only: _Optional[bool] = ...) -> None: ...

class ReconcileTagRelationshipsResponse(_message.Message):
    __slots__ = ("changes",)
    CHANGES_FIELD_NUMBER: _ClassVar[int]
    changes: _containers.RepeatedCompositeFieldContainer[ManifestRelationshipChange]
    def __init__(self, changes: _Optional[_Iterable[_Union[ManifestRelationshipChange, _Mapping]]] = ...) -> None: ...

class WatchRequest(_message.Message):
    __slots__ = ("resume_token", "kinds")
    RESUME_TOKEN_FIELD_NUMBER: _ClassVar[int]
    KINDS_FIELD_NUMBER: _ClassVar[int]
    resume_token: str
    kinds: _containers.RepeatedScalarFieldContainer[WatchKind]
    def __init__(self, resume_token: _Optional[str] = ..., kinds: _Optional[_Iterable[_Union[WatchKind, str]]] = ...) -> None: ...

class WatchEvent(_message.Message):
    __slots__ = ("resume_token", "heartbeat", "resync", "change")
    RESUME_TOKEN_FIELD_NUMBER: _ClassVar[int]
    HEARTBEAT_FIELD_NUMBER: _ClassVar[int]
    RESYNC_FIELD_NUMBER: _ClassVar[int]
    CHANGE_FIELD_NUMBER: _ClassVar[int]
    resume_token: str
    heartbeat: WatchHeartbeat
    resync: WatchResync
    change: WatchChange
    def __init__(self, resume_token: _Optional[str] = ..., heartbeat: _Optional[_Union[WatchHeartbeat, _Mapping]] = ..., resync: _Optional[_Union[WatchResync, _Mapping]] = ..., change: _Optional[_Union[WatchChange, _Mapping]] = ...) -> None: ...

class WatchHeartbeat(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class WatchResync(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class WatchChange(_message.Message):
    __slots__ = ("kind", "id", "tag_id", "session_id", "project_id", "team_id", "changed_at_ms", "reason")
    KIND_FIELD_NUMBER: _ClassVar[int]
    ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    CHANGED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    kind: WatchKind
    id: str
    tag_id: str
    session_id: str
    project_id: str
    team_id: str
    changed_at_ms: int
    reason: WatchReason
    def __init__(self, kind: _Optional[_Union[WatchKind, str]] = ..., id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., project_id: _Optional[str] = ..., team_id: _Optional[str] = ..., changed_at_ms: _Optional[int] = ..., reason: _Optional[_Union[WatchReason, str]] = ...) -> None: ...

class SuccessCriterion(_message.Message):
    __slots__ = ("subject", "source", "revision", "baseline", "target", "at_most", "max_age_ms", "consecutive", "wake_limit", "measure")
    SUBJECT_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    BASELINE_FIELD_NUMBER: _ClassVar[int]
    TARGET_FIELD_NUMBER: _ClassVar[int]
    AT_MOST_FIELD_NUMBER: _ClassVar[int]
    MAX_AGE_MS_FIELD_NUMBER: _ClassVar[int]
    CONSECUTIVE_FIELD_NUMBER: _ClassVar[int]
    WAKE_LIMIT_FIELD_NUMBER: _ClassVar[int]
    MEASURE_FIELD_NUMBER: _ClassVar[int]
    subject: str
    source: str
    revision: int
    baseline: float
    target: float
    at_most: bool
    max_age_ms: int
    consecutive: int
    wake_limit: int
    measure: str
    def __init__(self, subject: _Optional[str] = ..., source: _Optional[str] = ..., revision: _Optional[int] = ..., baseline: _Optional[float] = ..., target: _Optional[float] = ..., at_most: _Optional[bool] = ..., max_age_ms: _Optional[int] = ..., consecutive: _Optional[int] = ..., wake_limit: _Optional[int] = ..., measure: _Optional[str] = ...) -> None: ...

class CriterionObservation(_message.Message):
    __slots__ = ("subject", "source", "revision", "observed_at_ms", "value", "event_id")
    SUBJECT_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    OBSERVED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    subject: str
    source: str
    revision: int
    observed_at_ms: int
    value: float
    event_id: str
    def __init__(self, subject: _Optional[str] = ..., source: _Optional[str] = ..., revision: _Optional[int] = ..., observed_at_ms: _Optional[int] = ..., value: _Optional[float] = ..., event_id: _Optional[str] = ...) -> None: ...

class GetOutcomeRequest(_message.Message):
    __slots__ = ("subject",)
    SUBJECT_FIELD_NUMBER: _ClassVar[int]
    subject: str
    def __init__(self, subject: _Optional[str] = ...) -> None: ...

class Outcome(_message.Message):
    __slots__ = ("criterion", "observations", "status", "wakes")
    CRITERION_FIELD_NUMBER: _ClassVar[int]
    OBSERVATIONS_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    WAKES_FIELD_NUMBER: _ClassVar[int]
    criterion: SuccessCriterion
    observations: _containers.RepeatedCompositeFieldContainer[CriterionObservation]
    status: str
    wakes: int
    def __init__(self, criterion: _Optional[_Union[SuccessCriterion, _Mapping]] = ..., observations: _Optional[_Iterable[_Union[CriterionObservation, _Mapping]]] = ..., status: _Optional[str] = ..., wakes: _Optional[int] = ...) -> None: ...

class ListInboxItemsRequest(_message.Message):
    __slots__ = ("project_id", "kind", "page_size", "cursor")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PAGE_SIZE_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    kind: InboxItemKind
    page_size: int
    cursor: str
    def __init__(self, project_id: _Optional[str] = ..., kind: _Optional[_Union[InboxItemKind, str]] = ..., page_size: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListInboxItemsResponse(_message.Message):
    __slots__ = ("as_of_ms", "items", "next_cursor", "truncated_kinds")
    AS_OF_MS_FIELD_NUMBER: _ClassVar[int]
    ITEMS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    TRUNCATED_KINDS_FIELD_NUMBER: _ClassVar[int]
    as_of_ms: int
    items: _containers.RepeatedCompositeFieldContainer[InboxItem]
    next_cursor: str
    truncated_kinds: _containers.RepeatedScalarFieldContainer[InboxItemKind]
    def __init__(self, as_of_ms: _Optional[int] = ..., items: _Optional[_Iterable[_Union[InboxItem, _Mapping]]] = ..., next_cursor: _Optional[str] = ..., truncated_kinds: _Optional[_Iterable[_Union[InboxItemKind, str]]] = ...) -> None: ...

class InboxItem(_message.Message):
    __slots__ = ("key", "occurrence", "kind", "project_id", "run_id", "attempt_id", "operator_eligible", "actionable_since_ms", "reason", "question", "approval", "notification", "uncertain_attempt", "team_halt", "credential_expiry")
    KEY_FIELD_NUMBER: _ClassVar[int]
    OCCURRENCE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATOR_ELIGIBLE_FIELD_NUMBER: _ClassVar[int]
    ACTIONABLE_SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    NOTIFICATION_FIELD_NUMBER: _ClassVar[int]
    UNCERTAIN_ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    TEAM_HALT_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_EXPIRY_FIELD_NUMBER: _ClassVar[int]
    key: str
    occurrence: str
    kind: InboxItemKind
    project_id: str
    run_id: str
    attempt_id: str
    operator_eligible: bool
    actionable_since_ms: int
    reason: str
    question: InboxQuestion
    approval: InboxApproval
    notification: InboxNotification
    uncertain_attempt: InboxUncertainAttempt
    team_halt: InboxTeamHalt
    credential_expiry: InboxCredentialExpiry
    def __init__(self, key: _Optional[str] = ..., occurrence: _Optional[str] = ..., kind: _Optional[_Union[InboxItemKind, str]] = ..., project_id: _Optional[str] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., operator_eligible: _Optional[bool] = ..., actionable_since_ms: _Optional[int] = ..., reason: _Optional[str] = ..., question: _Optional[_Union[InboxQuestion, _Mapping]] = ..., approval: _Optional[_Union[InboxApproval, _Mapping]] = ..., notification: _Optional[_Union[InboxNotification, _Mapping]] = ..., uncertain_attempt: _Optional[_Union[InboxUncertainAttempt, _Mapping]] = ..., team_halt: _Optional[_Union[InboxTeamHalt, _Mapping]] = ..., credential_expiry: _Optional[_Union[InboxCredentialExpiry, _Mapping]] = ...) -> None: ...

class InboxCredentialExpiry(_message.Message):
    __slots__ = ("credential", "name", "expires_at_ms")
    CREDENTIAL_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_MS_FIELD_NUMBER: _ClassVar[int]
    credential: str
    name: str
    expires_at_ms: int
    def __init__(self, credential: _Optional[str] = ..., name: _Optional[str] = ..., expires_at_ms: _Optional[int] = ...) -> None: ...

class InboxTeamHalt(_message.Message):
    __slots__ = ("team_id", "name", "halted_at_ms")
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    HALTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    team_id: str
    name: str
    halted_at_ms: int
    def __init__(self, team_id: _Optional[str] = ..., name: _Optional[str] = ..., halted_at_ms: _Optional[int] = ...) -> None: ...

class InboxUncertainAttempt(_message.Message):
    __slots__ = ("tag_id", "session_id", "blocked_runs", "execution_report", "auto_resolve_at_ms", "held_reason")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    BLOCKED_RUNS_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_REPORT_FIELD_NUMBER: _ClassVar[int]
    AUTO_RESOLVE_AT_MS_FIELD_NUMBER: _ClassVar[int]
    HELD_REASON_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    session_id: str
    blocked_runs: int
    execution_report: RunExecutionReport
    auto_resolve_at_ms: int
    held_reason: str
    def __init__(self, tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., blocked_runs: _Optional[int] = ..., execution_report: _Optional[_Union[RunExecutionReport, _Mapping]] = ..., auto_resolve_at_ms: _Optional[int] = ..., held_reason: _Optional[str] = ...) -> None: ...

class InboxNotification(_message.Message):
    __slots__ = ("status", "reason")
    STATUS_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    status: InboxNotificationStatus
    reason: str
    def __init__(self, status: _Optional[_Union[InboxNotificationStatus, str]] = ..., reason: _Optional[str] = ...) -> None: ...

class InboxApproval(_message.Message):
    __slots__ = ("approval_id", "tag_id", "action", "resource", "summary")
    APPROVAL_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    approval_id: str
    tag_id: str
    action: str
    resource: str
    summary: str
    def __init__(self, approval_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., action: _Optional[str] = ..., resource: _Optional[str] = ..., summary: _Optional[str] = ...) -> None: ...

class ApprovalRule(_message.Message):
    __slots__ = ("action", "operator_ids")
    ACTION_FIELD_NUMBER: _ClassVar[int]
    OPERATOR_IDS_FIELD_NUMBER: _ClassVar[int]
    action: str
    operator_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, action: _Optional[str] = ..., operator_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class Approval(_message.Message):
    __slots__ = ("approval_id", "run_id", "attempt_id", "tag_id", "session_id", "project_id", "action", "arguments_digest", "summary", "operator_ids", "state", "scope", "requested_at_ms", "decided_at_ms", "decided_by", "reason", "valid_until_ms", "consumed_at_ms", "continuation_run_id", "resource", "canonical_arguments_json", "grant_approval_id", "covered_at_ms")
    APPROVAL_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    ARGUMENTS_DIGEST_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    OPERATOR_IDS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    REQUESTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DECIDED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DECIDED_BY_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    VALID_UNTIL_MS_FIELD_NUMBER: _ClassVar[int]
    CONSUMED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CONTINUATION_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_FIELD_NUMBER: _ClassVar[int]
    CANONICAL_ARGUMENTS_JSON_FIELD_NUMBER: _ClassVar[int]
    GRANT_APPROVAL_ID_FIELD_NUMBER: _ClassVar[int]
    COVERED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    approval_id: str
    run_id: str
    attempt_id: str
    tag_id: str
    session_id: str
    project_id: str
    action: str
    arguments_digest: str
    summary: str
    operator_ids: _containers.RepeatedScalarFieldContainer[str]
    state: ApprovalState
    scope: ApprovalScope
    requested_at_ms: int
    decided_at_ms: int
    decided_by: str
    reason: str
    valid_until_ms: int
    consumed_at_ms: int
    continuation_run_id: str
    resource: str
    canonical_arguments_json: str
    grant_approval_id: str
    covered_at_ms: int
    def __init__(self, approval_id: _Optional[str] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., project_id: _Optional[str] = ..., action: _Optional[str] = ..., arguments_digest: _Optional[str] = ..., summary: _Optional[str] = ..., operator_ids: _Optional[_Iterable[str]] = ..., state: _Optional[_Union[ApprovalState, str]] = ..., scope: _Optional[_Union[ApprovalScope, str]] = ..., requested_at_ms: _Optional[int] = ..., decided_at_ms: _Optional[int] = ..., decided_by: _Optional[str] = ..., reason: _Optional[str] = ..., valid_until_ms: _Optional[int] = ..., consumed_at_ms: _Optional[int] = ..., continuation_run_id: _Optional[str] = ..., resource: _Optional[str] = ..., canonical_arguments_json: _Optional[str] = ..., grant_approval_id: _Optional[str] = ..., covered_at_ms: _Optional[int] = ...) -> None: ...

class GetApprovalRequest(_message.Message):
    __slots__ = ("approval_id",)
    APPROVAL_ID_FIELD_NUMBER: _ClassVar[int]
    approval_id: str
    def __init__(self, approval_id: _Optional[str] = ...) -> None: ...

class ListApprovalsRequest(_message.Message):
    __slots__ = ("project_id", "run_id", "state", "limit", "cursor")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    run_id: str
    state: ApprovalState
    limit: int
    cursor: str
    def __init__(self, project_id: _Optional[str] = ..., run_id: _Optional[str] = ..., state: _Optional[_Union[ApprovalState, str]] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListApprovalsResponse(_message.Message):
    __slots__ = ("approvals", "next_cursor")
    APPROVALS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    approvals: _containers.RepeatedCompositeFieldContainer[Approval]
    next_cursor: str
    def __init__(self, approvals: _Optional[_Iterable[_Union[Approval, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class DecideApprovalRequest(_message.Message):
    __slots__ = ("approval_id", "operation_id", "approve", "scope", "valid_until_ms", "reason")
    APPROVAL_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    APPROVE_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    VALID_UNTIL_MS_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    approval_id: str
    operation_id: str
    approve: bool
    scope: ApprovalScope
    valid_until_ms: int
    reason: str
    def __init__(self, approval_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., approve: _Optional[bool] = ..., scope: _Optional[_Union[ApprovalScope, str]] = ..., valid_until_ms: _Optional[int] = ..., reason: _Optional[str] = ...) -> None: ...

class RequestApprovalRequest(_message.Message):
    __slots__ = ("attempt", "operation_id", "action", "arguments_json", "summary", "resource")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    ARGUMENTS_JSON_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    operation_id: str
    action: str
    arguments_json: str
    summary: str
    resource: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., operation_id: _Optional[str] = ..., action: _Optional[str] = ..., arguments_json: _Optional[str] = ..., summary: _Optional[str] = ..., resource: _Optional[str] = ...) -> None: ...

class RequestApprovalResponse(_message.Message):
    __slots__ = ("approval", "granted")
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    GRANTED_FIELD_NUMBER: _ClassVar[int]
    approval: Approval
    granted: bool
    def __init__(self, approval: _Optional[_Union[Approval, _Mapping]] = ..., granted: _Optional[bool] = ...) -> None: ...

class InboxQuestion(_message.Message):
    __slots__ = ("text", "asked_at_ms", "truncated", "recipient_user")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    ASKED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    TRUNCATED_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_USER_FIELD_NUMBER: _ClassVar[int]
    text: str
    asked_at_ms: int
    truncated: bool
    recipient_user: str
    def __init__(self, text: _Optional[str] = ..., asked_at_ms: _Optional[int] = ..., truncated: _Optional[bool] = ..., recipient_user: _Optional[str] = ...) -> None: ...

class GetQuestionRequest(_message.Message):
    __slots__ = ("run_id",)
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    def __init__(self, run_id: _Optional[str] = ...) -> None: ...

class AnswerQuestionRequest(_message.Message):
    __slots__ = ("run_id", "operation_id", "text")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    operation_id: str
    text: str
    def __init__(self, run_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class ProjectQuestion(_message.Message):
    __slots__ = ("run_id", "attempt_id", "project_id", "text", "asked_at_ms", "published_at_ms", "answer_run_id")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    ASKED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PUBLISHED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ANSWER_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    project_id: str
    text: str
    asked_at_ms: int
    published_at_ms: int
    answer_run_id: str
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., project_id: _Optional[str] = ..., text: _Optional[str] = ..., asked_at_ms: _Optional[int] = ..., published_at_ms: _Optional[int] = ..., answer_run_id: _Optional[str] = ...) -> None: ...

class AskQuestionRequest(_message.Message):
    __slots__ = ("operation_id", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class AttemptCapabilities(_message.Message):
    __slots__ = ("may_ask_project_question", "may_use_workstream", "may_read_mailbox", "may_send_tag_message", "may_start_work_session", "may_continue_work_session", "may_ask_work_session_question", "may_request_commit_review", "may_read_tag_sessions", "tag_portfolio", "project_ongoing", "may_schedule", "may_subscribe", "may_propose_context", "may_read_context", "time_zone", "open_work_sessions", "max_work_sessions", "memory_trusted", "may_stay_quiet", "may_read_own_session", "may_ask_tag", "delivery_note", "may_close_work_session", "may_set_session_summary", "may_message_session", "project_tasks", "may_delegate_project")
    MAY_ASK_PROJECT_QUESTION_FIELD_NUMBER: _ClassVar[int]
    MAY_USE_WORKSTREAM_FIELD_NUMBER: _ClassVar[int]
    MAY_READ_MAILBOX_FIELD_NUMBER: _ClassVar[int]
    MAY_SEND_TAG_MESSAGE_FIELD_NUMBER: _ClassVar[int]
    MAY_START_WORK_SESSION_FIELD_NUMBER: _ClassVar[int]
    MAY_CONTINUE_WORK_SESSION_FIELD_NUMBER: _ClassVar[int]
    MAY_ASK_WORK_SESSION_QUESTION_FIELD_NUMBER: _ClassVar[int]
    MAY_REQUEST_COMMIT_REVIEW_FIELD_NUMBER: _ClassVar[int]
    MAY_READ_TAG_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    TAG_PORTFOLIO_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ONGOING_FIELD_NUMBER: _ClassVar[int]
    MAY_SCHEDULE_FIELD_NUMBER: _ClassVar[int]
    MAY_SUBSCRIBE_FIELD_NUMBER: _ClassVar[int]
    MAY_PROPOSE_CONTEXT_FIELD_NUMBER: _ClassVar[int]
    MAY_READ_CONTEXT_FIELD_NUMBER: _ClassVar[int]
    TIME_ZONE_FIELD_NUMBER: _ClassVar[int]
    OPEN_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    MAX_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    MEMORY_TRUSTED_FIELD_NUMBER: _ClassVar[int]
    MAY_STAY_QUIET_FIELD_NUMBER: _ClassVar[int]
    MAY_READ_OWN_SESSION_FIELD_NUMBER: _ClassVar[int]
    MAY_ASK_TAG_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_NOTE_FIELD_NUMBER: _ClassVar[int]
    MAY_CLOSE_WORK_SESSION_FIELD_NUMBER: _ClassVar[int]
    MAY_SET_SESSION_SUMMARY_FIELD_NUMBER: _ClassVar[int]
    MAY_MESSAGE_SESSION_FIELD_NUMBER: _ClassVar[int]
    PROJECT_TASKS_FIELD_NUMBER: _ClassVar[int]
    MAY_DELEGATE_PROJECT_FIELD_NUMBER: _ClassVar[int]
    may_ask_project_question: bool
    may_use_workstream: bool
    may_read_mailbox: bool
    may_send_tag_message: bool
    may_start_work_session: bool
    may_continue_work_session: bool
    may_ask_work_session_question: bool
    may_request_commit_review: bool
    may_read_tag_sessions: bool
    tag_portfolio: str
    project_ongoing: bool
    may_schedule: bool
    may_subscribe: bool
    may_propose_context: bool
    may_read_context: bool
    time_zone: str
    open_work_sessions: int
    max_work_sessions: int
    memory_trusted: bool
    may_stay_quiet: bool
    may_read_own_session: bool
    may_ask_tag: bool
    delivery_note: str
    may_close_work_session: bool
    may_set_session_summary: bool
    may_message_session: bool
    project_tasks: ProjectTaskAccess
    may_delegate_project: bool
    def __init__(self, may_ask_project_question: _Optional[bool] = ..., may_use_workstream: _Optional[bool] = ..., may_read_mailbox: _Optional[bool] = ..., may_send_tag_message: _Optional[bool] = ..., may_start_work_session: _Optional[bool] = ..., may_continue_work_session: _Optional[bool] = ..., may_ask_work_session_question: _Optional[bool] = ..., may_request_commit_review: _Optional[bool] = ..., may_read_tag_sessions: _Optional[bool] = ..., tag_portfolio: _Optional[str] = ..., project_ongoing: _Optional[bool] = ..., may_schedule: _Optional[bool] = ..., may_subscribe: _Optional[bool] = ..., may_propose_context: _Optional[bool] = ..., may_read_context: _Optional[bool] = ..., time_zone: _Optional[str] = ..., open_work_sessions: _Optional[int] = ..., max_work_sessions: _Optional[int] = ..., memory_trusted: _Optional[bool] = ..., may_stay_quiet: _Optional[bool] = ..., may_read_own_session: _Optional[bool] = ..., may_ask_tag: _Optional[bool] = ..., delivery_note: _Optional[str] = ..., may_close_work_session: _Optional[bool] = ..., may_set_session_summary: _Optional[bool] = ..., may_message_session: _Optional[bool] = ..., project_tasks: _Optional[_Union[ProjectTaskAccess, str]] = ..., may_delegate_project: _Optional[bool] = ...) -> None: ...

class CloseWorkSessionRequest(_message.Message):
    __slots__ = ("work_session_id", "delivery_pulled", "discard")
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_PULLED_FIELD_NUMBER: _ClassVar[int]
    DISCARD_FIELD_NUMBER: _ClassVar[int]
    work_session_id: str
    delivery_pulled: bool
    discard: bool
    def __init__(self, work_session_id: _Optional[str] = ..., delivery_pulled: _Optional[bool] = ..., discard: _Optional[bool] = ...) -> None: ...

class CloseAttemptWorkSessionRequest(_message.Message):
    __slots__ = ("work_session_id", "discard", "replacement_work_session_id", "expected_original_commit", "expected_replacement_commit")
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    DISCARD_FIELD_NUMBER: _ClassVar[int]
    REPLACEMENT_WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_ORIGINAL_COMMIT_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REPLACEMENT_COMMIT_FIELD_NUMBER: _ClassVar[int]
    work_session_id: str
    discard: bool
    replacement_work_session_id: str
    expected_original_commit: str
    expected_replacement_commit: str
    def __init__(self, work_session_id: _Optional[str] = ..., discard: _Optional[bool] = ..., replacement_work_session_id: _Optional[str] = ..., expected_original_commit: _Optional[str] = ..., expected_replacement_commit: _Optional[str] = ...) -> None: ...

class WorkSession(_message.Message):
    __slots__ = ("work_session_id", "title", "parent_tag_id", "parent_session_id", "starter_run_id", "tag_id", "latest_run_id", "latest_run_state", "report_run_id", "report_run_state", "project_id", "workspace_delivery", "created_order", "question", "closed_at_ms", "close_reason", "steering_offered", "running_run_id", "interventions")
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    PARENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    PARENT_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    STARTER_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    LATEST_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    LATEST_RUN_STATE_FIELD_NUMBER: _ClassVar[int]
    REPORT_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    REPORT_RUN_STATE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_DELIVERY_FIELD_NUMBER: _ClassVar[int]
    CREATED_ORDER_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    CLOSED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CLOSE_REASON_FIELD_NUMBER: _ClassVar[int]
    STEERING_OFFERED_FIELD_NUMBER: _ClassVar[int]
    RUNNING_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    INTERVENTIONS_FIELD_NUMBER: _ClassVar[int]
    work_session_id: str
    title: str
    parent_tag_id: str
    parent_session_id: str
    starter_run_id: str
    tag_id: str
    latest_run_id: str
    latest_run_state: RunState
    report_run_id: str
    report_run_state: RunState
    project_id: str
    workspace_delivery: WorkspaceDeliveryReference
    created_order: int
    question: WorkSessionQuestion
    closed_at_ms: int
    close_reason: WorkSessionCloseReason
    steering_offered: bool
    running_run_id: str
    interventions: _containers.RepeatedCompositeFieldContainer[WorkSessionIntervention]
    def __init__(self, work_session_id: _Optional[str] = ..., title: _Optional[str] = ..., parent_tag_id: _Optional[str] = ..., parent_session_id: _Optional[str] = ..., starter_run_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., latest_run_id: _Optional[str] = ..., latest_run_state: _Optional[_Union[RunState, str]] = ..., report_run_id: _Optional[str] = ..., report_run_state: _Optional[_Union[RunState, str]] = ..., project_id: _Optional[str] = ..., workspace_delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ..., created_order: _Optional[int] = ..., question: _Optional[_Union[WorkSessionQuestion, _Mapping]] = ..., closed_at_ms: _Optional[int] = ..., close_reason: _Optional[_Union[WorkSessionCloseReason, str]] = ..., steering_offered: _Optional[bool] = ..., running_run_id: _Optional[str] = ..., interventions: _Optional[_Iterable[_Union[WorkSessionIntervention, _Mapping]]] = ...) -> None: ...

class WorkSessionIntervention(_message.Message):
    __slots__ = ("actor", "action", "run_id", "at_ms")
    ACTOR_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    AT_MS_FIELD_NUMBER: _ClassVar[int]
    actor: str
    action: str
    run_id: str
    at_ms: int
    def __init__(self, actor: _Optional[str] = ..., action: _Optional[str] = ..., run_id: _Optional[str] = ..., at_ms: _Optional[int] = ...) -> None: ...

class WorkSessionQuestion(_message.Message):
    __slots__ = ("work_session_id", "run_id", "attempt_id", "text", "asked_at_ms", "published_at_ms", "answer_run_id")
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    ASKED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PUBLISHED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ANSWER_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    work_session_id: str
    run_id: str
    attempt_id: str
    text: str
    asked_at_ms: int
    published_at_ms: int
    answer_run_id: str
    def __init__(self, work_session_id: _Optional[str] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., text: _Optional[str] = ..., asked_at_ms: _Optional[int] = ..., published_at_ms: _Optional[int] = ..., answer_run_id: _Optional[str] = ...) -> None: ...

class StartWorkSessionRequest(_message.Message):
    __slots__ = ("operation_id", "title", "instruction", "harness")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTION_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    title: str
    instruction: str
    harness: str
    def __init__(self, operation_id: _Optional[str] = ..., title: _Optional[str] = ..., instruction: _Optional[str] = ..., harness: _Optional[str] = ...) -> None: ...

class GetWorkSessionRequest(_message.Message):
    __slots__ = ("work_session_id", "report_run_id")
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    REPORT_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    work_session_id: str
    report_run_id: str
    def __init__(self, work_session_id: _Optional[str] = ..., report_run_id: _Optional[str] = ...) -> None: ...

class ContinueWorkSessionRequest(_message.Message):
    __slots__ = ("operation_id", "work_session_id", "message")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    work_session_id: str
    message: str
    def __init__(self, operation_id: _Optional[str] = ..., work_session_id: _Optional[str] = ..., message: _Optional[str] = ...) -> None: ...

class AskWorkSessionQuestionRequest(_message.Message):
    __slots__ = ("operation_id", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class ListWorkSessionsRequest(_message.Message):
    __slots__ = ("parent_tag_id", "parent_session_id", "starter_run_id", "limit", "cursor", "unlanded")
    PARENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    PARENT_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    STARTER_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    UNLANDED_FIELD_NUMBER: _ClassVar[int]
    parent_tag_id: str
    parent_session_id: str
    starter_run_id: str
    limit: int
    cursor: str
    unlanded: bool
    def __init__(self, parent_tag_id: _Optional[str] = ..., parent_session_id: _Optional[str] = ..., starter_run_id: _Optional[str] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ..., unlanded: _Optional[bool] = ...) -> None: ...

class ListWorkSessionsResponse(_message.Message):
    __slots__ = ("work_sessions", "next_cursor", "open_work_sessions", "max_work_sessions")
    WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    OPEN_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    MAX_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    work_sessions: _containers.RepeatedCompositeFieldContainer[WorkSession]
    next_cursor: str
    open_work_sessions: int
    max_work_sessions: int
    def __init__(self, work_sessions: _Optional[_Iterable[_Union[WorkSession, _Mapping]]] = ..., next_cursor: _Optional[str] = ..., open_work_sessions: _Optional[int] = ..., max_work_sessions: _Optional[int] = ...) -> None: ...

class WakeSessionConflictRequest(_message.Message):
    __slots__ = ("tag_id", "session_id", "other_tag_id", "other_session_id", "warning_id", "path", "first_line", "last_line", "label")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    OTHER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    OTHER_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    WARNING_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    FIRST_LINE_FIELD_NUMBER: _ClassVar[int]
    LAST_LINE_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    session_id: str
    other_tag_id: str
    other_session_id: str
    warning_id: str
    path: str
    first_line: int
    last_line: int
    label: str
    def __init__(self, tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., other_tag_id: _Optional[str] = ..., other_session_id: _Optional[str] = ..., warning_id: _Optional[str] = ..., path: _Optional[str] = ..., first_line: _Optional[int] = ..., last_line: _Optional[int] = ..., label: _Optional[str] = ...) -> None: ...

class WakeSessionConflictResponse(_message.Message):
    __slots__ = ("outcome", "run_id")
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    outcome: SessionConflictWake
    run_id: str
    def __init__(self, outcome: _Optional[_Union[SessionConflictWake, str]] = ..., run_id: _Optional[str] = ...) -> None: ...

class SubscribeMessagesRequest(_message.Message):
    __slots__ = ("after_sequence",)
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    after_sequence: int
    def __init__(self, after_sequence: _Optional[int] = ...) -> None: ...

class SubscribeMessagesResponse(_message.Message):
    __slots__ = ("messages", "through_sequence")
    MESSAGES_FIELD_NUMBER: _ClassVar[int]
    THROUGH_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    messages: _containers.RepeatedCompositeFieldContainer[TagMessage]
    through_sequence: int
    def __init__(self, messages: _Optional[_Iterable[_Union[TagMessage, _Mapping]]] = ..., through_sequence: _Optional[int] = ...) -> None: ...

class AcknowledgeMessagesRequest(_message.Message):
    __slots__ = ("message_ids", "read")
    MESSAGE_IDS_FIELD_NUMBER: _ClassVar[int]
    READ_FIELD_NUMBER: _ClassVar[int]
    message_ids: _containers.RepeatedScalarFieldContainer[str]
    read: bool
    def __init__(self, message_ids: _Optional[_Iterable[str]] = ..., read: _Optional[bool] = ...) -> None: ...

class AcknowledgeMessagesResponse(_message.Message):
    __slots__ = ("receipts",)
    RECEIPTS_FIELD_NUMBER: _ClassVar[int]
    receipts: _containers.RepeatedCompositeFieldContainer[MessageReceipt]
    def __init__(self, receipts: _Optional[_Iterable[_Union[MessageReceipt, _Mapping]]] = ...) -> None: ...

class MessageReceipt(_message.Message):
    __slots__ = ("message_id", "delivered_at_ms", "read_at_ms", "delivered_now")
    MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    READ_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_NOW_FIELD_NUMBER: _ClassVar[int]
    message_id: str
    delivered_at_ms: int
    read_at_ms: int
    delivered_now: bool
    def __init__(self, message_id: _Optional[str] = ..., delivered_at_ms: _Optional[int] = ..., read_at_ms: _Optional[int] = ..., delivered_now: _Optional[bool] = ...) -> None: ...

class GetTagMessageRequest(_message.Message):
    __slots__ = ("message_id",)
    MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    message_id: str
    def __init__(self, message_id: _Optional[str] = ...) -> None: ...

class ReportSessionConflictRequest(_message.Message):
    __slots__ = ("other_tag_id", "other_session_id", "warning_id", "path", "first_line", "last_line", "label")
    OTHER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    OTHER_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    WARNING_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    FIRST_LINE_FIELD_NUMBER: _ClassVar[int]
    LAST_LINE_FIELD_NUMBER: _ClassVar[int]
    LABEL_FIELD_NUMBER: _ClassVar[int]
    other_tag_id: str
    other_session_id: str
    warning_id: str
    path: str
    first_line: int
    last_line: int
    label: str
    def __init__(self, other_tag_id: _Optional[str] = ..., other_session_id: _Optional[str] = ..., warning_id: _Optional[str] = ..., path: _Optional[str] = ..., first_line: _Optional[int] = ..., last_line: _Optional[int] = ..., label: _Optional[str] = ...) -> None: ...

class ReportSessionConflictResponse(_message.Message):
    __slots__ = ("recorded", "session", "description")
    RECORDED_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    recorded: bool
    session: str
    description: str
    def __init__(self, recorded: _Optional[bool] = ..., session: _Optional[str] = ..., description: _Optional[str] = ...) -> None: ...

class MessageSessionRequest(_message.Message):
    __slots__ = ("operation_id", "session", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    session: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., session: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class MessageSessionResponse(_message.Message):
    __slots__ = ("message_id", "duplicate", "approval", "run_id")
    MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    message_id: str
    duplicate: bool
    approval: Approval
    run_id: str
    def __init__(self, message_id: _Optional[str] = ..., duplicate: _Optional[bool] = ..., approval: _Optional[_Union[Approval, _Mapping]] = ..., run_id: _Optional[str] = ...) -> None: ...

class AskAttemptTagRequest(_message.Message):
    __slots__ = ("operation_id", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class AskTagResponse(_message.Message):
    __slots__ = ("message_id", "duplicate", "wake_deferred")
    MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_FIELD_NUMBER: _ClassVar[int]
    WAKE_DEFERRED_FIELD_NUMBER: _ClassVar[int]
    message_id: str
    duplicate: bool
    wake_deferred: str
    def __init__(self, message_id: _Optional[str] = ..., duplicate: _Optional[bool] = ..., wake_deferred: _Optional[str] = ...) -> None: ...

class TagMessage(_message.Message):
    __slots__ = ("message_id", "sender_tag_id", "recipient_tag_id", "source_run_id", "workstream_post_id", "project_id", "text", "hops", "run_id", "state", "created_at_ms", "origin", "review", "kind", "delivery_sequence", "delivered_at_ms", "read_at_ms", "artifacts")
    MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    SENDER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    WORKSTREAM_POST_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    HOPS_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ORIGIN_FIELD_NUMBER: _ClassVar[int]
    REVIEW_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    READ_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    message_id: str
    sender_tag_id: str
    recipient_tag_id: str
    source_run_id: str
    workstream_post_id: str
    project_id: str
    text: str
    hops: int
    run_id: str
    state: TagMessageState
    created_at_ms: int
    origin: TagMessageOrigin
    review: CommitReview
    kind: MessageKind
    delivery_sequence: int
    delivered_at_ms: int
    read_at_ms: int
    artifacts: _containers.RepeatedCompositeFieldContainer[MessageArtifact]
    def __init__(self, message_id: _Optional[str] = ..., sender_tag_id: _Optional[str] = ..., recipient_tag_id: _Optional[str] = ..., source_run_id: _Optional[str] = ..., workstream_post_id: _Optional[str] = ..., project_id: _Optional[str] = ..., text: _Optional[str] = ..., hops: _Optional[int] = ..., run_id: _Optional[str] = ..., state: _Optional[_Union[TagMessageState, str]] = ..., created_at_ms: _Optional[int] = ..., origin: _Optional[_Union[TagMessageOrigin, str]] = ..., review: _Optional[_Union[CommitReview, _Mapping]] = ..., kind: _Optional[_Union[MessageKind, str]] = ..., delivery_sequence: _Optional[int] = ..., delivered_at_ms: _Optional[int] = ..., read_at_ms: _Optional[int] = ..., artifacts: _Optional[_Iterable[_Union[MessageArtifact, _Mapping]]] = ...) -> None: ...

class MessageArtifact(_message.Message):
    __slots__ = ("artifact_id", "title", "kind", "file_count", "byte_length", "durable")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    FILE_COUNT_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    DURABLE_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    title: str
    kind: str
    file_count: int
    byte_length: int
    durable: bool
    def __init__(self, artifact_id: _Optional[str] = ..., title: _Optional[str] = ..., kind: _Optional[str] = ..., file_count: _Optional[int] = ..., byte_length: _Optional[int] = ..., durable: _Optional[bool] = ...) -> None: ...

class CommitReviewSubmission(_message.Message):
    __slots__ = ("commit", "response")
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    RESPONSE_FIELD_NUMBER: _ClassVar[int]
    commit: str
    response: CommitReviewResponse
    def __init__(self, commit: _Optional[str] = ..., response: _Optional[_Union[CommitReviewResponse, _Mapping]] = ...) -> None: ...

class CommitReviewResponse(_message.Message):
    __slots__ = ("request_id", "verdict")
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    VERDICT_FIELD_NUMBER: _ClassVar[int]
    request_id: str
    verdict: CommitReviewDecision
    def __init__(self, request_id: _Optional[str] = ..., verdict: _Optional[_Union[CommitReviewDecision, str]] = ...) -> None: ...

class CommitReviewVerdict(_message.Message):
    __slots__ = ("decision", "summary", "run_id", "recorded_at_ms")
    DECISION_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    RECORDED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    decision: CommitReviewDecision
    summary: str
    run_id: str
    recorded_at_ms: int
    def __init__(self, decision: _Optional[_Union[CommitReviewDecision, str]] = ..., summary: _Optional[str] = ..., run_id: _Optional[str] = ..., recorded_at_ms: _Optional[int] = ...) -> None: ...

class CommitReview(_message.Message):
    __slots__ = ("request_id", "project_id", "commit", "workspace_id", "source_run_id", "requester_tag_id", "reviewer_tag_id", "requested_at_ms", "verdict")
    REQUEST_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    REQUESTER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    REVIEWER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    REQUESTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    VERDICT_FIELD_NUMBER: _ClassVar[int]
    request_id: str
    project_id: str
    commit: str
    workspace_id: str
    source_run_id: str
    requester_tag_id: str
    reviewer_tag_id: str
    requested_at_ms: int
    verdict: CommitReviewVerdict
    def __init__(self, request_id: _Optional[str] = ..., project_id: _Optional[str] = ..., commit: _Optional[str] = ..., workspace_id: _Optional[str] = ..., source_run_id: _Optional[str] = ..., requester_tag_id: _Optional[str] = ..., reviewer_tag_id: _Optional[str] = ..., requested_at_ms: _Optional[int] = ..., verdict: _Optional[_Union[CommitReviewVerdict, _Mapping]] = ...) -> None: ...

class SendAttemptTagMessageRequest(_message.Message):
    __slots__ = ("operation_id", "recipient_tag_id", "text", "review", "kind", "recipient_project_id", "reply_to", "artifact_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVIEW_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    recipient_tag_id: str
    text: str
    review: CommitReviewSubmission
    kind: MessageKind
    recipient_project_id: str
    reply_to: str
    artifact_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., recipient_tag_id: _Optional[str] = ..., text: _Optional[str] = ..., review: _Optional[_Union[CommitReviewSubmission, _Mapping]] = ..., kind: _Optional[_Union[MessageKind, str]] = ..., recipient_project_id: _Optional[str] = ..., reply_to: _Optional[str] = ..., artifact_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class SendTagMessageResponse(_message.Message):
    __slots__ = ("message", "duplicate", "approval", "review", "wake_deferred")
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    REVIEW_FIELD_NUMBER: _ClassVar[int]
    WAKE_DEFERRED_FIELD_NUMBER: _ClassVar[int]
    message: TagMessage
    duplicate: bool
    approval: Approval
    review: CommitReview
    wake_deferred: str
    def __init__(self, message: _Optional[_Union[TagMessage, _Mapping]] = ..., duplicate: _Optional[bool] = ..., approval: _Optional[_Union[Approval, _Mapping]] = ..., review: _Optional[_Union[CommitReview, _Mapping]] = ..., wake_deferred: _Optional[str] = ...) -> None: ...

class ChangeMailboxGrantRequest(_message.Message):
    __slots__ = ("operation_id", "sender_tag_id", "recipient_tag_id", "granted")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    SENDER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    GRANTED_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    sender_tag_id: str
    recipient_tag_id: str
    granted: bool
    def __init__(self, operation_id: _Optional[str] = ..., sender_tag_id: _Optional[str] = ..., recipient_tag_id: _Optional[str] = ..., granted: _Optional[bool] = ...) -> None: ...

class ChangeMailboxGrantResponse(_message.Message):
    __slots__ = ("changed",)
    CHANGED_FIELD_NUMBER: _ClassVar[int]
    changed: bool
    def __init__(self, changed: _Optional[bool] = ...) -> None: ...

class ListMailboxGrantsRequest(_message.Message):
    __slots__ = ("tag_id", "limit", "cursor")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    limit: int
    cursor: str
    def __init__(self, tag_id: _Optional[str] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class MailboxGrant(_message.Message):
    __slots__ = ("sender_tag_id", "recipient_tag_id", "granted_by", "granted_at_ms")
    SENDER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    GRANTED_BY_FIELD_NUMBER: _ClassVar[int]
    GRANTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    sender_tag_id: str
    recipient_tag_id: str
    granted_by: str
    granted_at_ms: int
    def __init__(self, sender_tag_id: _Optional[str] = ..., recipient_tag_id: _Optional[str] = ..., granted_by: _Optional[str] = ..., granted_at_ms: _Optional[int] = ...) -> None: ...

class ListMailboxGrantsResponse(_message.Message):
    __slots__ = ("grants", "next_cursor")
    GRANTS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    grants: _containers.RepeatedCompositeFieldContainer[MailboxGrant]
    next_cursor: str
    def __init__(self, grants: _Optional[_Iterable[_Union[MailboxGrant, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class ListMailboxMessagesRequest(_message.Message):
    __slots__ = ("tag_id", "limit", "cursor")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    limit: int
    cursor: str
    def __init__(self, tag_id: _Optional[str] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListMailboxMessagesResponse(_message.Message):
    __slots__ = ("messages", "next_cursor")
    MESSAGES_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    messages: _containers.RepeatedCompositeFieldContainer[TagMessage]
    next_cursor: str
    def __init__(self, messages: _Optional[_Iterable[_Union[TagMessage, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class ReadMailboxRequest(_message.Message):
    __slots__ = ("limit", "cursor")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    limit: int
    cursor: str
    def __init__(self, limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ReportAttemptMilestoneRequest(_message.Message):
    __slots__ = ("milestone", "reply", "quiet", "project_signal")
    MILESTONE_FIELD_NUMBER: _ClassVar[int]
    REPLY_FIELD_NUMBER: _ClassVar[int]
    QUIET_FIELD_NUMBER: _ClassVar[int]
    PROJECT_SIGNAL_FIELD_NUMBER: _ClassVar[int]
    milestone: AttemptMilestone
    reply: str
    quiet: bool
    project_signal: ProjectSignal
    def __init__(self, milestone: _Optional[_Union[AttemptMilestone, str]] = ..., reply: _Optional[str] = ..., quiet: _Optional[bool] = ..., project_signal: _Optional[_Union[ProjectSignal, str]] = ...) -> None: ...

class ReportAttemptMilestoneResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListHeldCheckpointsRequest(_message.Message):
    __slots__ = ("after_sha256", "limit")
    AFTER_SHA256_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    after_sha256: str
    limit: int
    def __init__(self, after_sha256: _Optional[str] = ..., limit: _Optional[int] = ...) -> None: ...

class ListHeldCheckpointsResponse(_message.Message):
    __slots__ = ("sha256", "next_after_sha256")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    NEXT_AFTER_SHA256_FIELD_NUMBER: _ClassVar[int]
    sha256: _containers.RepeatedScalarFieldContainer[str]
    next_after_sha256: str
    def __init__(self, sha256: _Optional[_Iterable[str]] = ..., next_after_sha256: _Optional[str] = ...) -> None: ...

class ReportHostRequest(_message.Message):
    __slots__ = ("sequence", "capacity", "available_slots", "readiness", "reason", "harness_kind", "workspace_ids", "execution_profile", "disk_space", "labels", "harnesses", "machine_id")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    CAPACITY_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_SLOTS_FIELD_NUMBER: _ClassVar[int]
    READINESS_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_IDS_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_PROFILE_FIELD_NUMBER: _ClassVar[int]
    DISK_SPACE_FIELD_NUMBER: _ClassVar[int]
    LABELS_FIELD_NUMBER: _ClassVar[int]
    HARNESSES_FIELD_NUMBER: _ClassVar[int]
    MACHINE_ID_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    capacity: int
    available_slots: int
    readiness: HostReadiness
    reason: HostReadinessReason
    harness_kind: HarnessKind
    workspace_ids: _containers.RepeatedScalarFieldContainer[str]
    execution_profile: HarnessExecutionProfile
    disk_space: HostDiskSpace
    labels: _containers.RepeatedScalarFieldContainer[str]
    harnesses: _containers.RepeatedCompositeFieldContainer[HostHarnessCapacity]
    machine_id: str
    def __init__(self, sequence: _Optional[int] = ..., capacity: _Optional[int] = ..., available_slots: _Optional[int] = ..., readiness: _Optional[_Union[HostReadiness, str]] = ..., reason: _Optional[_Union[HostReadinessReason, str]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., workspace_ids: _Optional[_Iterable[str]] = ..., execution_profile: _Optional[_Union[HarnessExecutionProfile, _Mapping]] = ..., disk_space: _Optional[_Union[HostDiskSpace, _Mapping]] = ..., labels: _Optional[_Iterable[str]] = ..., harnesses: _Optional[_Iterable[_Union[HostHarnessCapacity, _Mapping]]] = ..., machine_id: _Optional[str] = ...) -> None: ...

class HostDiskSpace(_message.Message):
    __slots__ = ("free_bytes", "total_bytes")
    FREE_BYTES_FIELD_NUMBER: _ClassVar[int]
    TOTAL_BYTES_FIELD_NUMBER: _ClassVar[int]
    free_bytes: int
    total_bytes: int
    def __init__(self, free_bytes: _Optional[int] = ..., total_bytes: _Optional[int] = ...) -> None: ...

class HostHarnessCapacity(_message.Message):
    __slots__ = ("harness_kind", "execution_profile", "capacity", "available_slots")
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_PROFILE_FIELD_NUMBER: _ClassVar[int]
    CAPACITY_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_SLOTS_FIELD_NUMBER: _ClassVar[int]
    harness_kind: HarnessKind
    execution_profile: HarnessExecutionProfile
    capacity: int
    available_slots: int
    def __init__(self, harness_kind: _Optional[_Union[HarnessKind, str]] = ..., execution_profile: _Optional[_Union[HarnessExecutionProfile, _Mapping]] = ..., capacity: _Optional[int] = ..., available_slots: _Optional[int] = ...) -> None: ...

class HostHarnessCapacities(_message.Message):
    __slots__ = ("harnesses",)
    HARNESSES_FIELD_NUMBER: _ClassVar[int]
    harnesses: _containers.RepeatedCompositeFieldContainer[HostHarnessCapacity]
    def __init__(self, harnesses: _Optional[_Iterable[_Union[HostHarnessCapacity, _Mapping]]] = ...) -> None: ...

class WorkerHostStatus(_message.Message):
    __slots__ = ("host_id", "generation", "phase", "draining", "capacity", "available_slots", "active_attempts", "reason", "harness_kind", "workspace_ids", "enrolled_at_ms", "last_seen_at_ms", "presence_expires_at_ms", "revoked_at_ms", "execution_profile", "disk_space", "labels", "granted_labels", "ephemeral", "removed_at_ms", "harnesses", "credential_revision", "uncertain_attempts", "total_uncertain_attempts", "contribution", "all_tags", "tag_ids", "work_session_tag_ids")
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    GENERATION_FIELD_NUMBER: _ClassVar[int]
    PHASE_FIELD_NUMBER: _ClassVar[int]
    DRAINING_FIELD_NUMBER: _ClassVar[int]
    CAPACITY_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_SLOTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_IDS_FIELD_NUMBER: _ClassVar[int]
    ENROLLED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    LAST_SEEN_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PRESENCE_EXPIRES_AT_MS_FIELD_NUMBER: _ClassVar[int]
    REVOKED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_PROFILE_FIELD_NUMBER: _ClassVar[int]
    DISK_SPACE_FIELD_NUMBER: _ClassVar[int]
    LABELS_FIELD_NUMBER: _ClassVar[int]
    GRANTED_LABELS_FIELD_NUMBER: _ClassVar[int]
    EPHEMERAL_FIELD_NUMBER: _ClassVar[int]
    REMOVED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    HARNESSES_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_REVISION_FIELD_NUMBER: _ClassVar[int]
    UNCERTAIN_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    TOTAL_UNCERTAIN_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    CONTRIBUTION_FIELD_NUMBER: _ClassVar[int]
    ALL_TAGS_FIELD_NUMBER: _ClassVar[int]
    TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    generation: int
    phase: HostPhase
    draining: bool
    capacity: int
    available_slots: int
    active_attempts: int
    reason: HostReadinessReason
    harness_kind: HarnessKind
    workspace_ids: _containers.RepeatedScalarFieldContainer[str]
    enrolled_at_ms: int
    last_seen_at_ms: int
    presence_expires_at_ms: int
    revoked_at_ms: int
    execution_profile: HarnessExecutionProfile
    disk_space: HostDiskSpace
    labels: _containers.RepeatedScalarFieldContainer[str]
    granted_labels: _containers.RepeatedScalarFieldContainer[str]
    ephemeral: bool
    removed_at_ms: int
    harnesses: _containers.RepeatedCompositeFieldContainer[HostHarnessCapacity]
    credential_revision: int
    uncertain_attempts: _containers.RepeatedCompositeFieldContainer[HostUncertainAttempt]
    total_uncertain_attempts: int
    contribution: HostContribution
    all_tags: bool
    tag_ids: _containers.RepeatedScalarFieldContainer[str]
    work_session_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, host_id: _Optional[str] = ..., generation: _Optional[int] = ..., phase: _Optional[_Union[HostPhase, str]] = ..., draining: _Optional[bool] = ..., capacity: _Optional[int] = ..., available_slots: _Optional[int] = ..., active_attempts: _Optional[int] = ..., reason: _Optional[_Union[HostReadinessReason, str]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., workspace_ids: _Optional[_Iterable[str]] = ..., enrolled_at_ms: _Optional[int] = ..., last_seen_at_ms: _Optional[int] = ..., presence_expires_at_ms: _Optional[int] = ..., revoked_at_ms: _Optional[int] = ..., execution_profile: _Optional[_Union[HarnessExecutionProfile, _Mapping]] = ..., disk_space: _Optional[_Union[HostDiskSpace, _Mapping]] = ..., labels: _Optional[_Iterable[str]] = ..., granted_labels: _Optional[_Iterable[str]] = ..., ephemeral: _Optional[bool] = ..., removed_at_ms: _Optional[int] = ..., harnesses: _Optional[_Iterable[_Union[HostHarnessCapacity, _Mapping]]] = ..., credential_revision: _Optional[int] = ..., uncertain_attempts: _Optional[_Iterable[_Union[HostUncertainAttempt, _Mapping]]] = ..., total_uncertain_attempts: _Optional[int] = ..., contribution: _Optional[_Union[HostContribution, _Mapping]] = ..., all_tags: _Optional[bool] = ..., tag_ids: _Optional[_Iterable[str]] = ..., work_session_tag_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class HostContribution(_message.Message):
    __slots__ = ("deliveries", "work_session_deliveries", "landed", "last_delivered_at_ms")
    DELIVERIES_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_DELIVERIES_FIELD_NUMBER: _ClassVar[int]
    LANDED_FIELD_NUMBER: _ClassVar[int]
    LAST_DELIVERED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    deliveries: int
    work_session_deliveries: int
    landed: int
    last_delivered_at_ms: int
    def __init__(self, deliveries: _Optional[int] = ..., work_session_deliveries: _Optional[int] = ..., landed: _Optional[int] = ..., last_delivered_at_ms: _Optional[int] = ...) -> None: ...

class HostUncertainAttempt(_message.Message):
    __slots__ = ("run_id", "attempt_id", "harness_kind", "reason", "since_ms", "cleanup_observed", "cancelled")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    CLEANUP_OBSERVED_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    harness_kind: HarnessKind
    reason: str
    since_ms: int
    cleanup_observed: bool
    cancelled: bool
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., reason: _Optional[str] = ..., since_ms: _Optional[int] = ..., cleanup_observed: _Optional[bool] = ..., cancelled: _Optional[bool] = ...) -> None: ...

class ListHostsRequest(_message.Message):
    __slots__ = ("limit", "cursor")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    limit: int
    cursor: str
    def __init__(self, limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListHostsResponse(_message.Message):
    __slots__ = ("hosts", "next_cursor")
    HOSTS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    hosts: _containers.RepeatedCompositeFieldContainer[WorkerHostStatus]
    next_cursor: str
    def __init__(self, hosts: _Optional[_Iterable[_Union[WorkerHostStatus, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class GetHostRequest(_message.Message):
    __slots__ = ("host_id",)
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    def __init__(self, host_id: _Optional[str] = ...) -> None: ...

class SetHostDrainingRequest(_message.Message):
    __slots__ = ("host_id", "draining")
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    DRAINING_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    draining: bool
    def __init__(self, host_id: _Optional[str] = ..., draining: _Optional[bool] = ...) -> None: ...

class BindHostTagsRequest(_message.Message):
    __slots__ = ("operation_id", "host_id", "tag_ids", "work_session_tag_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    host_id: str
    tag_ids: _containers.RepeatedScalarFieldContainer[str]
    work_session_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., host_id: _Optional[str] = ..., tag_ids: _Optional[_Iterable[str]] = ..., work_session_tag_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class UnbindHostTagsRequest(_message.Message):
    __slots__ = ("operation_id", "host_id", "tag_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    host_id: str
    tag_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., host_id: _Optional[str] = ..., tag_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class BlobHolder(_message.Message):
    __slots__ = ("host_id", "attempt_id")
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    attempt_id: str
    def __init__(self, host_id: _Optional[str] = ..., attempt_id: _Optional[str] = ...) -> None: ...

class HeldWorkspaceDelivery(_message.Message):
    __slots__ = ("delivery", "holder", "workspace", "session_branch", "minted_credentials_only")
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    HOLDER_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    SESSION_BRANCH_FIELD_NUMBER: _ClassVar[int]
    MINTED_CREDENTIALS_ONLY_FIELD_NUMBER: _ClassVar[int]
    delivery: WorkspaceDeliveryReference
    holder: BlobHolder
    workspace: _workspaces_pb2.Workspace
    session_branch: str
    minted_credentials_only: bool
    def __init__(self, delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ..., holder: _Optional[_Union[BlobHolder, _Mapping]] = ..., workspace: _Optional[_Union[_workspaces_pb2.Workspace, _Mapping]] = ..., session_branch: _Optional[str] = ..., minted_credentials_only: _Optional[bool] = ...) -> None: ...

class HarnessWorkspaceRequest(_message.Message):
    __slots__ = ("read", "write", "edit", "glob", "grep", "list", "command")
    READ_FIELD_NUMBER: _ClassVar[int]
    WRITE_FIELD_NUMBER: _ClassVar[int]
    EDIT_FIELD_NUMBER: _ClassVar[int]
    GLOB_FIELD_NUMBER: _ClassVar[int]
    GREP_FIELD_NUMBER: _ClassVar[int]
    LIST_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    read: WorkspaceRead
    write: WorkspaceWrite
    edit: WorkspaceEdit
    glob: WorkspaceGlob
    grep: WorkspaceGrep
    list: WorkspaceList
    command: WorkspaceCommand
    def __init__(self, read: _Optional[_Union[WorkspaceRead, _Mapping]] = ..., write: _Optional[_Union[WorkspaceWrite, _Mapping]] = ..., edit: _Optional[_Union[WorkspaceEdit, _Mapping]] = ..., glob: _Optional[_Union[WorkspaceGlob, _Mapping]] = ..., grep: _Optional[_Union[WorkspaceGrep, _Mapping]] = ..., list: _Optional[_Union[WorkspaceList, _Mapping]] = ..., command: _Optional[_Union[WorkspaceCommand, _Mapping]] = ...) -> None: ...

class WorkspaceRead(_message.Message):
    __slots__ = ("path", "offset", "limit")
    PATH_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    path: str
    offset: int
    limit: int
    def __init__(self, path: _Optional[str] = ..., offset: _Optional[int] = ..., limit: _Optional[int] = ...) -> None: ...

class WorkspaceWrite(_message.Message):
    __slots__ = ("path", "content")
    PATH_FIELD_NUMBER: _ClassVar[int]
    CONTENT_FIELD_NUMBER: _ClassVar[int]
    path: str
    content: str
    def __init__(self, path: _Optional[str] = ..., content: _Optional[str] = ...) -> None: ...

class WorkspaceEdit(_message.Message):
    __slots__ = ("path", "old_text", "new_text", "replace_all")
    PATH_FIELD_NUMBER: _ClassVar[int]
    OLD_TEXT_FIELD_NUMBER: _ClassVar[int]
    NEW_TEXT_FIELD_NUMBER: _ClassVar[int]
    REPLACE_ALL_FIELD_NUMBER: _ClassVar[int]
    path: str
    old_text: str
    new_text: str
    replace_all: bool
    def __init__(self, path: _Optional[str] = ..., old_text: _Optional[str] = ..., new_text: _Optional[str] = ..., replace_all: _Optional[bool] = ...) -> None: ...

class WorkspaceGlob(_message.Message):
    __slots__ = ("pattern", "path")
    PATTERN_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    pattern: str
    path: str
    def __init__(self, pattern: _Optional[str] = ..., path: _Optional[str] = ...) -> None: ...

class WorkspaceGrep(_message.Message):
    __slots__ = ("pattern", "path", "glob", "mode", "head_limit", "offset")
    PATTERN_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    GLOB_FIELD_NUMBER: _ClassVar[int]
    MODE_FIELD_NUMBER: _ClassVar[int]
    HEAD_LIMIT_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    pattern: str
    path: str
    glob: str
    mode: WorkspaceGrepMode
    head_limit: int
    offset: int
    def __init__(self, pattern: _Optional[str] = ..., path: _Optional[str] = ..., glob: _Optional[str] = ..., mode: _Optional[_Union[WorkspaceGrepMode, str]] = ..., head_limit: _Optional[int] = ..., offset: _Optional[int] = ...) -> None: ...

class WorkspaceList(_message.Message):
    __slots__ = ("path",)
    PATH_FIELD_NUMBER: _ClassVar[int]
    path: str
    def __init__(self, path: _Optional[str] = ...) -> None: ...

class WorkspaceCommand(_message.Message):
    __slots__ = ("command", "timeout_ms")
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_MS_FIELD_NUMBER: _ClassVar[int]
    command: str
    timeout_ms: int
    def __init__(self, command: _Optional[str] = ..., timeout_ms: _Optional[int] = ...) -> None: ...

class HarnessWorkspaceResult(_message.Message):
    __slots__ = ("text", "is_error", "sandbox_lost")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    IS_ERROR_FIELD_NUMBER: _ClassVar[int]
    SANDBOX_LOST_FIELD_NUMBER: _ClassVar[int]
    text: str
    is_error: bool
    sandbox_lost: bool
    def __init__(self, text: _Optional[str] = ..., is_error: _Optional[bool] = ..., sandbox_lost: _Optional[bool] = ...) -> None: ...

class RemoteWorkspaceCopyFile(_message.Message):
    __slots__ = ("key", "size", "sha256")
    KEY_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    key: str
    size: int
    sha256: str
    def __init__(self, key: _Optional[str] = ..., size: _Optional[int] = ..., sha256: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceCopyHeader(_message.Message):
    __slots__ = ("path", "read_write")
    PATH_FIELD_NUMBER: _ClassVar[int]
    READ_WRITE_FIELD_NUMBER: _ClassVar[int]
    path: str
    read_write: bool
    def __init__(self, path: _Optional[str] = ..., read_write: _Optional[bool] = ...) -> None: ...

class RemoteWorkspaceCopyUpload(_message.Message):
    __slots__ = ("header", "file", "payload", "directory")
    HEADER_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    PAYLOAD_FIELD_NUMBER: _ClassVar[int]
    DIRECTORY_FIELD_NUMBER: _ClassVar[int]
    header: RemoteWorkspaceCopyHeader
    file: RemoteWorkspaceCopyFile
    payload: bytes
    directory: str
    def __init__(self, header: _Optional[_Union[RemoteWorkspaceCopyHeader, _Mapping]] = ..., file: _Optional[_Union[RemoteWorkspaceCopyFile, _Mapping]] = ..., payload: _Optional[bytes] = ..., directory: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceCopyStaged(_message.Message):
    __slots__ = ("files",)
    FILES_FIELD_NUMBER: _ClassVar[int]
    files: int
    def __init__(self, files: _Optional[int] = ...) -> None: ...

class RemoteWorkspaceCaptureCopyRequest(_message.Message):
    __slots__ = ("path", "max_bytes")
    PATH_FIELD_NUMBER: _ClassVar[int]
    MAX_BYTES_FIELD_NUMBER: _ClassVar[int]
    path: str
    max_bytes: int
    def __init__(self, path: _Optional[str] = ..., max_bytes: _Optional[int] = ...) -> None: ...

class RemoteWorkspaceCopyListed(_message.Message):
    __slots__ = ("skipped", "error_key", "error_reason")
    SKIPPED_FIELD_NUMBER: _ClassVar[int]
    ERROR_KEY_FIELD_NUMBER: _ClassVar[int]
    ERROR_REASON_FIELD_NUMBER: _ClassVar[int]
    skipped: int
    error_key: str
    error_reason: str
    def __init__(self, skipped: _Optional[int] = ..., error_key: _Optional[str] = ..., error_reason: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceCopyDownload(_message.Message):
    __slots__ = ("file", "listed", "payload")
    FILE_FIELD_NUMBER: _ClassVar[int]
    LISTED_FIELD_NUMBER: _ClassVar[int]
    PAYLOAD_FIELD_NUMBER: _ClassVar[int]
    file: RemoteWorkspaceCopyFile
    listed: RemoteWorkspaceCopyListed
    payload: bytes
    def __init__(self, file: _Optional[_Union[RemoteWorkspaceCopyFile, _Mapping]] = ..., listed: _Optional[_Union[RemoteWorkspaceCopyListed, _Mapping]] = ..., payload: _Optional[bytes] = ...) -> None: ...

class RemoteWorkspaceProviderBootstrap(_message.Message):
    __slots__ = ("token",)
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    token: str
    def __init__(self, token: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceOwner(_message.Message):
    __slots__ = ("host_id", "host_generation", "run_id", "attempt_id", "allocation_id")
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    HOST_GENERATION_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    ALLOCATION_ID_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    host_generation: int
    run_id: str
    attempt_id: str
    allocation_id: str
    def __init__(self, host_id: _Optional[str] = ..., host_generation: _Optional[int] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., allocation_id: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceAllocateRequest(_message.Message):
    __slots__ = ("owner", "timeout_ms", "allowed_actions", "environment", "prepared_artifact", "prepare", "file_scope", "egress", "dependency_cache", "codex_version")
    OWNER_FIELD_NUMBER: _ClassVar[int]
    TIMEOUT_MS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    ENVIRONMENT_FIELD_NUMBER: _ClassVar[int]
    PREPARED_ARTIFACT_FIELD_NUMBER: _ClassVar[int]
    PREPARE_FIELD_NUMBER: _ClassVar[int]
    FILE_SCOPE_FIELD_NUMBER: _ClassVar[int]
    EGRESS_FIELD_NUMBER: _ClassVar[int]
    DEPENDENCY_CACHE_FIELD_NUMBER: _ClassVar[int]
    CODEX_VERSION_FIELD_NUMBER: _ClassVar[int]
    owner: RemoteWorkspaceOwner
    timeout_ms: int
    allowed_actions: _containers.RepeatedScalarFieldContainer[str]
    environment: RemoteWorkspaceEnvironment
    prepared_artifact: str
    prepare: bool
    file_scope: _policy_pb2.FileScope
    egress: RemoteWorkspaceEgress
    dependency_cache: str
    codex_version: str
    def __init__(self, owner: _Optional[_Union[RemoteWorkspaceOwner, _Mapping]] = ..., timeout_ms: _Optional[int] = ..., allowed_actions: _Optional[_Iterable[str]] = ..., environment: _Optional[_Union[RemoteWorkspaceEnvironment, _Mapping]] = ..., prepared_artifact: _Optional[str] = ..., prepare: _Optional[bool] = ..., file_scope: _Optional[_Union[_policy_pb2.FileScope, _Mapping]] = ..., egress: _Optional[_Union[RemoteWorkspaceEgress, _Mapping]] = ..., dependency_cache: _Optional[str] = ..., codex_version: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceEnvironment(_message.Message):
    __slots__ = ("image", "dockerfile_commands", "user", "setup_commands")
    IMAGE_FIELD_NUMBER: _ClassVar[int]
    DOCKERFILE_COMMANDS_FIELD_NUMBER: _ClassVar[int]
    USER_FIELD_NUMBER: _ClassVar[int]
    SETUP_COMMANDS_FIELD_NUMBER: _ClassVar[int]
    image: str
    dockerfile_commands: _containers.RepeatedScalarFieldContainer[str]
    user: str
    setup_commands: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, image: _Optional[str] = ..., dockerfile_commands: _Optional[_Iterable[str]] = ..., user: _Optional[str] = ..., setup_commands: _Optional[_Iterable[str]] = ...) -> None: ...

class RemoteWorkspaceAllocation(_message.Message):
    __slots__ = ("sandbox_id",)
    SANDBOX_ID_FIELD_NUMBER: _ClassVar[int]
    sandbox_id: str
    def __init__(self, sandbox_id: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceEgress(_message.Message):
    __slots__ = ("proxy", "variables", "ca_pem")
    class VariablesEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    PROXY_FIELD_NUMBER: _ClassVar[int]
    VARIABLES_FIELD_NUMBER: _ClassVar[int]
    CA_PEM_FIELD_NUMBER: _ClassVar[int]
    proxy: str
    variables: _containers.ScalarMap[str, str]
    ca_pem: str
    def __init__(self, proxy: _Optional[str] = ..., variables: _Optional[_Mapping[str, str]] = ..., ca_pem: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceSnapshotRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RemoteWorkspaceSnapshot(_message.Message):
    __slots__ = ("artifact",)
    ARTIFACT_FIELD_NUMBER: _ClassVar[int]
    artifact: str
    def __init__(self, artifact: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceRemoveArtifactRequest(_message.Message):
    __slots__ = ("artifact",)
    ARTIFACT_FIELD_NUMBER: _ClassVar[int]
    artifact: str
    def __init__(self, artifact: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceRemoveArtifactResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RemoteWorkspaceStageHeader(_message.Message):
    __slots__ = ("start_commit", "bundle", "input_files", "mcp_commit")
    START_COMMIT_FIELD_NUMBER: _ClassVar[int]
    BUNDLE_FIELD_NUMBER: _ClassVar[int]
    INPUT_FILES_FIELD_NUMBER: _ClassVar[int]
    MCP_COMMIT_FIELD_NUMBER: _ClassVar[int]
    start_commit: str
    bundle: BlobReference
    input_files: _containers.RepeatedCompositeFieldContainer[ArtifactInputFile]
    mcp_commit: str
    def __init__(self, start_commit: _Optional[str] = ..., bundle: _Optional[_Union[BlobReference, _Mapping]] = ..., input_files: _Optional[_Iterable[_Union[ArtifactInputFile, _Mapping]]] = ..., mcp_commit: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceStageChunk(_message.Message):
    __slots__ = ("header", "payload")
    HEADER_FIELD_NUMBER: _ClassVar[int]
    PAYLOAD_FIELD_NUMBER: _ClassVar[int]
    header: RemoteWorkspaceStageHeader
    payload: bytes
    def __init__(self, header: _Optional[_Union[RemoteWorkspaceStageHeader, _Mapping]] = ..., payload: _Optional[bytes] = ...) -> None: ...

class RemoteWorkspaceStageResponse(_message.Message):
    __slots__ = ("input_files",)
    INPUT_FILES_FIELD_NUMBER: _ClassVar[int]
    input_files: _containers.RepeatedCompositeFieldContainer[ArtifactInputFile]
    def __init__(self, input_files: _Optional[_Iterable[_Union[ArtifactInputFile, _Mapping]]] = ...) -> None: ...

class RemoteWorkspaceCaptureRequest(_message.Message):
    __slots__ = ("keep",)
    KEEP_FIELD_NUMBER: _ClassVar[int]
    keep: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, keep: _Optional[_Iterable[str]] = ...) -> None: ...

class RemoteWorkspaceCaptureChunk(_message.Message):
    __slots__ = ("tree", "payload")
    TREE_FIELD_NUMBER: _ClassVar[int]
    PAYLOAD_FIELD_NUMBER: _ClassVar[int]
    tree: BlobReference
    payload: bytes
    def __init__(self, tree: _Optional[_Union[BlobReference, _Mapping]] = ..., payload: _Optional[bytes] = ...) -> None: ...

class RemoteWorkspaceStopRequest(_message.Message):
    __slots__ = ("owner", "sandbox_id")
    OWNER_FIELD_NUMBER: _ClassVar[int]
    SANDBOX_ID_FIELD_NUMBER: _ClassVar[int]
    owner: RemoteWorkspaceOwner
    sandbox_id: str
    def __init__(self, owner: _Optional[_Union[RemoteWorkspaceOwner, _Mapping]] = ..., sandbox_id: _Optional[str] = ...) -> None: ...

class RemoteWorkspaceStopResponse(_message.Message):
    __slots__ = ("stopped_sandbox_id",)
    STOPPED_SANDBOX_ID_FIELD_NUMBER: _ClassVar[int]
    stopped_sandbox_id: str
    def __init__(self, stopped_sandbox_id: _Optional[str] = ...) -> None: ...

class RemoteMcpServerStart(_message.Message):
    __slots__ = ("name", "command", "args")
    NAME_FIELD_NUMBER: _ClassVar[int]
    COMMAND_FIELD_NUMBER: _ClassVar[int]
    ARGS_FIELD_NUMBER: _ClassVar[int]
    name: str
    command: str
    args: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, name: _Optional[str] = ..., command: _Optional[str] = ..., args: _Optional[_Iterable[str]] = ...) -> None: ...

class RemoteCodexExecServerStart(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RemoteStdioServerStart(_message.Message):
    __slots__ = ("mcp", "codex_exec_server")
    MCP_FIELD_NUMBER: _ClassVar[int]
    CODEX_EXEC_SERVER_FIELD_NUMBER: _ClassVar[int]
    mcp: RemoteMcpServerStart
    codex_exec_server: RemoteCodexExecServerStart
    def __init__(self, mcp: _Optional[_Union[RemoteMcpServerStart, _Mapping]] = ..., codex_exec_server: _Optional[_Union[RemoteCodexExecServerStart, _Mapping]] = ...) -> None: ...

class RemoteStdioServerInput(_message.Message):
    __slots__ = ("start", "stdin")
    START_FIELD_NUMBER: _ClassVar[int]
    STDIN_FIELD_NUMBER: _ClassVar[int]
    start: RemoteStdioServerStart
    stdin: bytes
    def __init__(self, start: _Optional[_Union[RemoteStdioServerStart, _Mapping]] = ..., stdin: _Optional[bytes] = ...) -> None: ...

class RemoteStdioServerOutput(_message.Message):
    __slots__ = ("stdout",)
    STDOUT_FIELD_NUMBER: _ClassVar[int]
    stdout: bytes
    def __init__(self, stdout: _Optional[bytes] = ...) -> None: ...

class HarnessAskQuestionRequest(_message.Message):
    __slots__ = ("operation_id", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class HarnessReadWorkstreamRequest(_message.Message):
    __slots__ = ("after_sequence", "limit", "cursor")
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    after_sequence: int
    limit: int
    cursor: str
    def __init__(self, after_sequence: _Optional[int] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class HarnessPostWorkstreamRequest(_message.Message):
    __slots__ = ("operation_id", "body", "to_tag_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    TO_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    body: str
    to_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., body: _Optional[str] = ..., to_tag_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class HarnessCloseWorkSessionRequest(_message.Message):
    __slots__ = ("work_session_id", "discard", "replacement_work_session_id", "expected_original_commit", "expected_replacement_commit")
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    DISCARD_FIELD_NUMBER: _ClassVar[int]
    REPLACEMENT_WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_ORIGINAL_COMMIT_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REPLACEMENT_COMMIT_FIELD_NUMBER: _ClassVar[int]
    work_session_id: str
    discard: bool
    replacement_work_session_id: str
    expected_original_commit: str
    expected_replacement_commit: str
    def __init__(self, work_session_id: _Optional[str] = ..., discard: _Optional[bool] = ..., replacement_work_session_id: _Optional[str] = ..., expected_original_commit: _Optional[str] = ..., expected_replacement_commit: _Optional[str] = ...) -> None: ...

class HarnessContinueWorkSessionRequest(_message.Message):
    __slots__ = ("operation_id", "work_session_id", "message")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    work_session_id: str
    message: str
    def __init__(self, operation_id: _Optional[str] = ..., work_session_id: _Optional[str] = ..., message: _Optional[str] = ...) -> None: ...

class HarnessAskWorkSessionQuestionRequest(_message.Message):
    __slots__ = ("operation_id", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class HarnessStartWorkSessionRequest(_message.Message):
    __slots__ = ("operation_id", "title", "instruction", "harness")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTION_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    title: str
    instruction: str
    harness: str
    def __init__(self, operation_id: _Optional[str] = ..., title: _Optional[str] = ..., instruction: _Optional[str] = ..., harness: _Optional[str] = ...) -> None: ...

class HarnessSendTagMessageRequest(_message.Message):
    __slots__ = ("operation_id", "recipient_tag_id", "text", "review", "kind", "recipient_project_id", "reply_to", "artifact_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REVIEW_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RECIPIENT_PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    REPLY_TO_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    recipient_tag_id: str
    text: str
    review: CommitReviewSubmission
    kind: MessageKind
    recipient_project_id: str
    reply_to: str
    artifact_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., recipient_tag_id: _Optional[str] = ..., text: _Optional[str] = ..., review: _Optional[_Union[CommitReviewSubmission, _Mapping]] = ..., kind: _Optional[_Union[MessageKind, str]] = ..., recipient_project_id: _Optional[str] = ..., reply_to: _Optional[str] = ..., artifact_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class HarnessWaitForMessagesRequest(_message.Message):
    __slots__ = ("after_sequence", "wait_ms")
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    after_sequence: int
    wait_ms: int
    def __init__(self, after_sequence: _Optional[int] = ..., wait_ms: _Optional[int] = ...) -> None: ...

class HarnessAskTagRequest(_message.Message):
    __slots__ = ("operation_id", "text")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    text: str
    def __init__(self, operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class HarnessReadMailboxRequest(_message.Message):
    __slots__ = ("limit", "cursor")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    limit: int
    cursor: str
    def __init__(self, limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class HarnessReadReviewPatchRequest(_message.Message):
    __slots__ = ("review_id", "offset")
    REVIEW_ID_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    review_id: str
    offset: int
    def __init__(self, review_id: _Optional[str] = ..., offset: _Optional[int] = ...) -> None: ...

class HarnessReviewPatch(_message.Message):
    __slots__ = ("review_id", "offset", "data", "next_offset", "delivery")
    REVIEW_ID_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    NEXT_OFFSET_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    review_id: str
    offset: int
    data: bytes
    next_offset: int
    delivery: WorkspaceDeliveryReference
    def __init__(self, review_id: _Optional[str] = ..., offset: _Optional[int] = ..., data: _Optional[bytes] = ..., next_offset: _Optional[int] = ..., delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ...) -> None: ...

class HarnessReadReviewFileRequest(_message.Message):
    __slots__ = ("review_id", "path", "offset")
    REVIEW_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    review_id: str
    path: str
    offset: int
    def __init__(self, review_id: _Optional[str] = ..., path: _Optional[str] = ..., offset: _Optional[int] = ...) -> None: ...

class HarnessReviewFile(_message.Message):
    __slots__ = ("review_id", "path", "offset", "data", "next_offset", "sha256", "byte_length", "delivery")
    REVIEW_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    DATA_FIELD_NUMBER: _ClassVar[int]
    NEXT_OFFSET_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    review_id: str
    path: str
    offset: int
    data: bytes
    next_offset: int
    sha256: str
    byte_length: int
    delivery: WorkspaceDeliveryReference
    def __init__(self, review_id: _Optional[str] = ..., path: _Optional[str] = ..., offset: _Optional[int] = ..., data: _Optional[bytes] = ..., next_offset: _Optional[int] = ..., sha256: _Optional[str] = ..., byte_length: _Optional[int] = ..., delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ...) -> None: ...

class QueueInputRequest(_message.Message):
    __slots__ = ("run_id", "operation_id", "text")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    operation_id: str
    text: str
    def __init__(self, run_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., text: _Optional[str] = ...) -> None: ...

class GetInputRequest(_message.Message):
    __slots__ = ("input_id",)
    INPUT_ID_FIELD_NUMBER: _ClassVar[int]
    input_id: str
    def __init__(self, input_id: _Optional[str] = ...) -> None: ...

class ResolveInputRequest(_message.Message):
    __slots__ = ("input_id", "operation_id", "decision", "evidence")
    INPUT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DECISION_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    input_id: str
    operation_id: str
    decision: LiveInputDecision
    evidence: str
    def __init__(self, input_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., decision: _Optional[_Union[LiveInputDecision, str]] = ..., evidence: _Optional[str] = ...) -> None: ...

class LiveInput(_message.Message):
    __slots__ = ("input_id", "run_id", "attempt_id", "follower_run_id", "text", "state", "order")
    INPUT_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    FOLLOWER_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    input_id: str
    run_id: str
    attempt_id: str
    follower_run_id: str
    text: str
    state: LiveInputState
    order: int
    def __init__(self, input_id: _Optional[str] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., follower_run_id: _Optional[str] = ..., text: _Optional[str] = ..., state: _Optional[_Union[LiveInputState, str]] = ..., order: _Optional[int] = ...) -> None: ...

class TakeInputRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TakeInputResponse(_message.Message):
    __slots__ = ("input", "valid_for_ms")
    INPUT_FIELD_NUMBER: _ClassVar[int]
    VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    input: LiveInput
    valid_for_ms: int
    def __init__(self, input: _Optional[_Union[LiveInput, _Mapping]] = ..., valid_for_ms: _Optional[int] = ...) -> None: ...

class HarnessTakeLiveInputRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class HarnessSettleLiveInputRequest(_message.Message):
    __slots__ = ("input_id", "receipt")
    INPUT_ID_FIELD_NUMBER: _ClassVar[int]
    RECEIPT_FIELD_NUMBER: _ClassVar[int]
    input_id: str
    receipt: LiveInputReceipt
    def __init__(self, input_id: _Optional[str] = ..., receipt: _Optional[_Union[LiveInputReceipt, str]] = ...) -> None: ...

class SettleInputRequest(_message.Message):
    __slots__ = ("input_id", "receipt")
    INPUT_ID_FIELD_NUMBER: _ClassVar[int]
    RECEIPT_FIELD_NUMBER: _ClassVar[int]
    input_id: str
    receipt: LiveInputReceipt
    def __init__(self, input_id: _Optional[str] = ..., receipt: _Optional[_Union[LiveInputReceipt, str]] = ...) -> None: ...

class CreateAuthKeyRequest(_message.Message):
    __slots__ = ("operation_id", "key_digest", "expires_in_ms", "allowed_tag_ids", "all_tags", "work_session_tag_ids", "reusable", "ephemeral", "labels", "name", "role")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    KEY_DIGEST_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_IN_MS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    ALL_TAGS_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    REUSABLE_FIELD_NUMBER: _ClassVar[int]
    EPHEMERAL_FIELD_NUMBER: _ClassVar[int]
    LABELS_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    key_digest: bytes
    expires_in_ms: int
    allowed_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    all_tags: bool
    work_session_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    reusable: bool
    ephemeral: bool
    labels: _containers.RepeatedScalarFieldContainer[str]
    name: str
    role: PrincipalRole
    def __init__(self, operation_id: _Optional[str] = ..., key_digest: _Optional[bytes] = ..., expires_in_ms: _Optional[int] = ..., allowed_tag_ids: _Optional[_Iterable[str]] = ..., all_tags: _Optional[bool] = ..., work_session_tag_ids: _Optional[_Iterable[str]] = ..., reusable: _Optional[bool] = ..., ephemeral: _Optional[bool] = ..., labels: _Optional[_Iterable[str]] = ..., name: _Optional[str] = ..., role: _Optional[_Union[PrincipalRole, str]] = ...) -> None: ...

class AuthKey(_message.Message):
    __slots__ = ("expires_at_ms", "allowed_tag_ids", "all_tags", "work_session_tag_ids", "reusable", "ephemeral", "labels", "revoked", "name", "created_at_ms", "used", "role", "user")
    EXPIRES_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    ALL_TAGS_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    REUSABLE_FIELD_NUMBER: _ClassVar[int]
    EPHEMERAL_FIELD_NUMBER: _ClassVar[int]
    LABELS_FIELD_NUMBER: _ClassVar[int]
    REVOKED_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    USED_FIELD_NUMBER: _ClassVar[int]
    ROLE_FIELD_NUMBER: _ClassVar[int]
    USER_FIELD_NUMBER: _ClassVar[int]
    expires_at_ms: int
    allowed_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    all_tags: bool
    work_session_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    reusable: bool
    ephemeral: bool
    labels: _containers.RepeatedScalarFieldContainer[str]
    revoked: bool
    name: str
    created_at_ms: int
    used: bool
    role: PrincipalRole
    user: str
    def __init__(self, expires_at_ms: _Optional[int] = ..., allowed_tag_ids: _Optional[_Iterable[str]] = ..., all_tags: _Optional[bool] = ..., work_session_tag_ids: _Optional[_Iterable[str]] = ..., reusable: _Optional[bool] = ..., ephemeral: _Optional[bool] = ..., labels: _Optional[_Iterable[str]] = ..., revoked: _Optional[bool] = ..., name: _Optional[str] = ..., created_at_ms: _Optional[int] = ..., used: _Optional[bool] = ..., role: _Optional[_Union[PrincipalRole, str]] = ..., user: _Optional[str] = ...) -> None: ...

class RegisterHostRequest(_message.Message):
    __slots__ = ("incarnation_id",)
    INCARNATION_ID_FIELD_NUMBER: _ClassVar[int]
    incarnation_id: str
    def __init__(self, incarnation_id: _Optional[str] = ...) -> None: ...

class HostRecord(_message.Message):
    __slots__ = ("host_id", "generation", "revoked", "data_endpoint", "messaging_endpoint")
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    GENERATION_FIELD_NUMBER: _ClassVar[int]
    REVOKED_FIELD_NUMBER: _ClassVar[int]
    DATA_ENDPOINT_FIELD_NUMBER: _ClassVar[int]
    MESSAGING_ENDPOINT_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    generation: int
    revoked: bool
    data_endpoint: str
    messaging_endpoint: str
    def __init__(self, host_id: _Optional[str] = ..., generation: _Optional[int] = ..., revoked: _Optional[bool] = ..., data_endpoint: _Optional[str] = ..., messaging_endpoint: _Optional[str] = ...) -> None: ...

class PutTagRequest(_message.Message):
    __slots__ = ("tag_id", "instructions", "allowed_actions", "workspace", "harness_kind", "approval_rules", "execution", "name", "expected_revision", "lead", "max_work_sessions", "work_session_harness", "memory", "start_rate", "volume", "sponsor", "home_team", "permission_sets", "context_sets", "resource_sets")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_RULES_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    MAX_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_HARNESS_FIELD_NUMBER: _ClassVar[int]
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    START_RATE_FIELD_NUMBER: _ClassVar[int]
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    SPONSOR_FIELD_NUMBER: _ClassVar[int]
    HOME_TEAM_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_SETS_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_SETS_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_SETS_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    instructions: str
    allowed_actions: _containers.RepeatedScalarFieldContainer[str]
    workspace: WorkspaceSpec
    harness_kind: HarnessKind
    approval_rules: _containers.RepeatedCompositeFieldContainer[ApprovalRule]
    execution: _policy_pb2.PolicyExecutionSettings
    name: str
    expected_revision: int
    lead: bool
    max_work_sessions: int
    work_session_harness: str
    memory: bool
    start_rate: StartRate
    volume: str
    sponsor: str
    home_team: str
    permission_sets: PolicySetReferences
    context_sets: PolicySetReferences
    resource_sets: PolicySetReferences
    def __init__(self, tag_id: _Optional[str] = ..., instructions: _Optional[str] = ..., allowed_actions: _Optional[_Iterable[str]] = ..., workspace: _Optional[_Union[WorkspaceSpec, _Mapping]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., approval_rules: _Optional[_Iterable[_Union[ApprovalRule, _Mapping]]] = ..., execution: _Optional[_Union[_policy_pb2.PolicyExecutionSettings, _Mapping]] = ..., name: _Optional[str] = ..., expected_revision: _Optional[int] = ..., lead: _Optional[bool] = ..., max_work_sessions: _Optional[int] = ..., work_session_harness: _Optional[str] = ..., memory: _Optional[bool] = ..., start_rate: _Optional[_Union[StartRate, _Mapping]] = ..., volume: _Optional[str] = ..., sponsor: _Optional[str] = ..., home_team: _Optional[str] = ..., permission_sets: _Optional[_Union[PolicySetReferences, _Mapping]] = ..., context_sets: _Optional[_Union[PolicySetReferences, _Mapping]] = ..., resource_sets: _Optional[_Union[PolicySetReferences, _Mapping]] = ...) -> None: ...

class PolicySetReferences(_message.Message):
    __slots__ = ("ids",)
    IDS_FIELD_NUMBER: _ClassVar[int]
    ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, ids: _Optional[_Iterable[str]] = ...) -> None: ...

class StartRate(_message.Message):
    __slots__ = ("starts", "per_ms")
    STARTS_FIELD_NUMBER: _ClassVar[int]
    PER_MS_FIELD_NUMBER: _ClassVar[int]
    starts: int
    per_ms: int
    def __init__(self, starts: _Optional[int] = ..., per_ms: _Optional[int] = ...) -> None: ...

class Tag(_message.Message):
    __slots__ = ("tag_id", "instructions", "allowed_actions", "revision", "workspace", "harness_kind", "approval_rules", "execution", "name", "retired_at_ms", "runs_on", "lead", "max_work_sessions", "open_work_sessions", "work_session_harness", "memory", "memory_reviewed_at_ms", "attention", "start_rate", "volume", "starts_in_window", "native_memory", "idle_projects", "owner", "sponsor", "home_team", "permission_set_ids", "context_set_ids", "resource_set_ids", "harness_support")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_RULES_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    RETIRED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    RUNS_ON_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    MAX_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    OPEN_WORK_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_HARNESS_FIELD_NUMBER: _ClassVar[int]
    MEMORY_FIELD_NUMBER: _ClassVar[int]
    MEMORY_REVIEWED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ATTENTION_FIELD_NUMBER: _ClassVar[int]
    START_RATE_FIELD_NUMBER: _ClassVar[int]
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    STARTS_IN_WINDOW_FIELD_NUMBER: _ClassVar[int]
    NATIVE_MEMORY_FIELD_NUMBER: _ClassVar[int]
    IDLE_PROJECTS_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    SPONSOR_FIELD_NUMBER: _ClassVar[int]
    HOME_TEAM_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_SET_IDS_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_SET_IDS_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_SET_IDS_FIELD_NUMBER: _ClassVar[int]
    HARNESS_SUPPORT_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    instructions: str
    allowed_actions: _containers.RepeatedScalarFieldContainer[str]
    revision: int
    workspace: WorkspaceSpec
    harness_kind: HarnessKind
    approval_rules: _containers.RepeatedCompositeFieldContainer[ApprovalRule]
    execution: _policy_pb2.PolicyExecutionSettings
    name: str
    retired_at_ms: int
    runs_on: _containers.RepeatedScalarFieldContainer[str]
    lead: bool
    max_work_sessions: int
    open_work_sessions: int
    work_session_harness: str
    memory: bool
    memory_reviewed_at_ms: int
    attention: AttentionSummary
    start_rate: StartRate
    volume: str
    starts_in_window: int
    native_memory: _containers.RepeatedCompositeFieldContainer[NativeMemoryStore]
    idle_projects: _containers.RepeatedCompositeFieldContainer[IdleProject]
    owner: str
    sponsor: str
    home_team: str
    permission_set_ids: _containers.RepeatedScalarFieldContainer[str]
    context_set_ids: _containers.RepeatedScalarFieldContainer[str]
    resource_set_ids: _containers.RepeatedScalarFieldContainer[str]
    harness_support: HarnessSupport
    def __init__(self, tag_id: _Optional[str] = ..., instructions: _Optional[str] = ..., allowed_actions: _Optional[_Iterable[str]] = ..., revision: _Optional[int] = ..., workspace: _Optional[_Union[WorkspaceSpec, _Mapping]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., approval_rules: _Optional[_Iterable[_Union[ApprovalRule, _Mapping]]] = ..., execution: _Optional[_Union[_policy_pb2.PolicyExecutionSettings, _Mapping]] = ..., name: _Optional[str] = ..., retired_at_ms: _Optional[int] = ..., runs_on: _Optional[_Iterable[str]] = ..., lead: _Optional[bool] = ..., max_work_sessions: _Optional[int] = ..., open_work_sessions: _Optional[int] = ..., work_session_harness: _Optional[str] = ..., memory: _Optional[bool] = ..., memory_reviewed_at_ms: _Optional[int] = ..., attention: _Optional[_Union[AttentionSummary, _Mapping]] = ..., start_rate: _Optional[_Union[StartRate, _Mapping]] = ..., volume: _Optional[str] = ..., starts_in_window: _Optional[int] = ..., native_memory: _Optional[_Iterable[_Union[NativeMemoryStore, _Mapping]]] = ..., idle_projects: _Optional[_Iterable[_Union[IdleProject, _Mapping]]] = ..., owner: _Optional[str] = ..., sponsor: _Optional[str] = ..., home_team: _Optional[str] = ..., permission_set_ids: _Optional[_Iterable[str]] = ..., context_set_ids: _Optional[_Iterable[str]] = ..., resource_set_ids: _Optional[_Iterable[str]] = ..., harness_support: _Optional[_Union[HarnessSupport, _Mapping]] = ...) -> None: ...

class HarnessSupport(_message.Message):
    __slots__ = ("harness_kind", "capabilities", "partial", "gaps", "confirmed")
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    CAPABILITIES_FIELD_NUMBER: _ClassVar[int]
    PARTIAL_FIELD_NUMBER: _ClassVar[int]
    GAPS_FIELD_NUMBER: _ClassVar[int]
    CONFIRMED_FIELD_NUMBER: _ClassVar[int]
    harness_kind: HarnessKind
    capabilities: _containers.RepeatedScalarFieldContainer[str]
    partial: _containers.RepeatedScalarFieldContainer[str]
    gaps: _containers.RepeatedCompositeFieldContainer[HarnessGap]
    confirmed: bool
    def __init__(self, harness_kind: _Optional[_Union[HarnessKind, str]] = ..., capabilities: _Optional[_Iterable[str]] = ..., partial: _Optional[_Iterable[str]] = ..., gaps: _Optional[_Iterable[_Union[HarnessGap, _Mapping]]] = ..., confirmed: _Optional[bool] = ...) -> None: ...

class HarnessGap(_message.Message):
    __slots__ = ("capability", "setting", "effect", "detail")
    CAPABILITY_FIELD_NUMBER: _ClassVar[int]
    CLASS_FIELD_NUMBER: _ClassVar[int]
    SETTING_FIELD_NUMBER: _ClassVar[int]
    EFFECT_FIELD_NUMBER: _ClassVar[int]
    DETAIL_FIELD_NUMBER: _ClassVar[int]
    capability: str
    setting: str
    effect: str
    detail: str
    def __init__(self, capability: _Optional[str] = ..., setting: _Optional[str] = ..., effect: _Optional[str] = ..., detail: _Optional[str] = ..., **kwargs) -> None: ...

class GetOrganizationRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetServerInfoRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ServerInfo(_message.Message):
    __slots__ = ("release", "protocol", "schema_version", "database", "capabilities")
    RELEASE_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    SCHEMA_VERSION_FIELD_NUMBER: _ClassVar[int]
    DATABASE_FIELD_NUMBER: _ClassVar[int]
    CAPABILITIES_FIELD_NUMBER: _ClassVar[int]
    release: str
    protocol: str
    schema_version: int
    database: str
    capabilities: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, release: _Optional[str] = ..., protocol: _Optional[str] = ..., schema_version: _Optional[int] = ..., database: _Optional[str] = ..., capabilities: _Optional[_Iterable[str]] = ...) -> None: ...

class Organization(_message.Message):
    __slots__ = ("users", "tags", "teams", "truncated")
    USERS_FIELD_NUMBER: _ClassVar[int]
    TAGS_FIELD_NUMBER: _ClassVar[int]
    TEAMS_FIELD_NUMBER: _ClassVar[int]
    TRUNCATED_FIELD_NUMBER: _ClassVar[int]
    users: _containers.RepeatedCompositeFieldContainer[OrganizationUser]
    tags: _containers.RepeatedCompositeFieldContainer[OrganizationTag]
    teams: _containers.RepeatedCompositeFieldContainer[OrganizationTeam]
    truncated: bool
    def __init__(self, users: _Optional[_Iterable[_Union[OrganizationUser, _Mapping]]] = ..., tags: _Optional[_Iterable[_Union[OrganizationTag, _Mapping]]] = ..., teams: _Optional[_Iterable[_Union[OrganizationTeam, _Mapping]]] = ..., truncated: _Optional[bool] = ...) -> None: ...

class OrganizationUser(_message.Message):
    __slots__ = ("name", "display_name")
    NAME_FIELD_NUMBER: _ClassVar[int]
    DISPLAY_NAME_FIELD_NUMBER: _ClassVar[int]
    name: str
    display_name: str
    def __init__(self, name: _Optional[str] = ..., display_name: _Optional[str] = ...) -> None: ...

class OrganizationTag(_message.Message):
    __slots__ = ("tag_id", "name", "role_ids", "owner", "sponsor", "lead", "home_team", "sponsor_source", "sponsor_team")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    ROLE_IDS_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    SPONSOR_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    HOME_TEAM_FIELD_NUMBER: _ClassVar[int]
    SPONSOR_SOURCE_FIELD_NUMBER: _ClassVar[int]
    SPONSOR_TEAM_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    name: str
    role_ids: _containers.RepeatedScalarFieldContainer[str]
    owner: str
    sponsor: str
    lead: bool
    home_team: str
    sponsor_source: SponsorSource
    sponsor_team: str
    def __init__(self, tag_id: _Optional[str] = ..., name: _Optional[str] = ..., role_ids: _Optional[_Iterable[str]] = ..., owner: _Optional[str] = ..., sponsor: _Optional[str] = ..., lead: _Optional[bool] = ..., home_team: _Optional[str] = ..., sponsor_source: _Optional[_Union[SponsorSource, str]] = ..., sponsor_team: _Optional[str] = ...) -> None: ...

class OrganizationTeam(_message.Message):
    __slots__ = ("team_id", "name", "member_tag_ids", "parent", "lead", "member_users", "halted_at_ms", "stopped_by")
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MEMBER_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    MEMBER_USERS_FIELD_NUMBER: _ClassVar[int]
    HALTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    STOPPED_BY_FIELD_NUMBER: _ClassVar[int]
    team_id: str
    name: str
    member_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    parent: str
    lead: str
    member_users: _containers.RepeatedScalarFieldContainer[str]
    halted_at_ms: int
    stopped_by: str
    def __init__(self, team_id: _Optional[str] = ..., name: _Optional[str] = ..., member_tag_ids: _Optional[_Iterable[str]] = ..., parent: _Optional[str] = ..., lead: _Optional[str] = ..., member_users: _Optional[_Iterable[str]] = ..., halted_at_ms: _Optional[int] = ..., stopped_by: _Optional[str] = ...) -> None: ...

class IdleProject(_message.Message):
    __slots__ = ("project_id", "outcome", "idle_since_ms")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    IDLE_SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    outcome: str
    idle_since_ms: int
    def __init__(self, project_id: _Optional[str] = ..., outcome: _Optional[str] = ..., idle_since_ms: _Optional[int] = ...) -> None: ...

class AttentionSummary(_message.Message):
    __slots__ = ("posted", "read", "answered", "quiet", "window_days")
    POSTED_FIELD_NUMBER: _ClassVar[int]
    READ_FIELD_NUMBER: _ClassVar[int]
    ANSWERED_FIELD_NUMBER: _ClassVar[int]
    QUIET_FIELD_NUMBER: _ClassVar[int]
    WINDOW_DAYS_FIELD_NUMBER: _ClassVar[int]
    posted: int
    read: int
    answered: int
    quiet: int
    window_days: int
    def __init__(self, posted: _Optional[int] = ..., read: _Optional[int] = ..., answered: _Optional[int] = ..., quiet: _Optional[int] = ..., window_days: _Optional[int] = ...) -> None: ...

class ListRunsRequest(_message.Message):
    __slots__ = ("tag_id", "session_id", "limit", "cursor")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    session_id: str
    limit: int
    cursor: str
    def __init__(self, tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListRunsResponse(_message.Message):
    __slots__ = ("runs", "next_cursor")
    RUNS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    runs: _containers.RepeatedCompositeFieldContainer[Run]
    next_cursor: str
    def __init__(self, runs: _Optional[_Iterable[_Union[Run, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class ListTagsRequest(_message.Message):
    __slots__ = ("limit", "cursor", "include_retired")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_RETIRED_FIELD_NUMBER: _ClassVar[int]
    limit: int
    cursor: str
    include_retired: bool
    def __init__(self, limit: _Optional[int] = ..., cursor: _Optional[str] = ..., include_retired: _Optional[bool] = ...) -> None: ...

class ListTagsResponse(_message.Message):
    __slots__ = ("tags", "next_cursor")
    TAGS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    tags: _containers.RepeatedCompositeFieldContainer[Tag]
    next_cursor: str
    def __init__(self, tags: _Optional[_Iterable[_Union[Tag, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class GetTagRequest(_message.Message):
    __slots__ = ("tag_id",)
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    def __init__(self, tag_id: _Optional[str] = ...) -> None: ...

class TagSettlement(_message.Message):
    __slots__ = ("pending",)
    PENDING_FIELD_NUMBER: _ClassVar[int]
    pending: int
    def __init__(self, pending: _Optional[int] = ...) -> None: ...

class RetireTagRequest(_message.Message):
    __slots__ = ("tag_id", "dry_run")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    dry_run: bool
    def __init__(self, tag_id: _Optional[str] = ..., dry_run: _Optional[bool] = ...) -> None: ...

class RetireTagResponse(_message.Message):
    __slots__ = ("tag", "blockers", "surface_locations", "host_bindings", "mailbox_grants", "role_assignments")
    TAG_FIELD_NUMBER: _ClassVar[int]
    BLOCKERS_FIELD_NUMBER: _ClassVar[int]
    SURFACE_LOCATIONS_FIELD_NUMBER: _ClassVar[int]
    HOST_BINDINGS_FIELD_NUMBER: _ClassVar[int]
    MAILBOX_GRANTS_FIELD_NUMBER: _ClassVar[int]
    ROLE_ASSIGNMENTS_FIELD_NUMBER: _ClassVar[int]
    tag: Tag
    blockers: _containers.RepeatedScalarFieldContainer[str]
    surface_locations: int
    host_bindings: int
    mailbox_grants: int
    role_assignments: int
    def __init__(self, tag: _Optional[_Union[Tag, _Mapping]] = ..., blockers: _Optional[_Iterable[str]] = ..., surface_locations: _Optional[int] = ..., host_bindings: _Optional[int] = ..., mailbox_grants: _Optional[int] = ..., role_assignments: _Optional[int] = ...) -> None: ...

class Conversation(_message.Message):
    __slots__ = ("tag_id", "conversation_id", "session_id", "preview", "preview_from_tag", "last_activity_at_ms", "latest_order", "read_order", "unread_count", "working", "latest_work_session_report_id", "asking")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FROM_TAG_FIELD_NUMBER: _ClassVar[int]
    LAST_ACTIVITY_AT_MS_FIELD_NUMBER: _ClassVar[int]
    LATEST_ORDER_FIELD_NUMBER: _ClassVar[int]
    READ_ORDER_FIELD_NUMBER: _ClassVar[int]
    UNREAD_COUNT_FIELD_NUMBER: _ClassVar[int]
    WORKING_FIELD_NUMBER: _ClassVar[int]
    LATEST_WORK_SESSION_REPORT_ID_FIELD_NUMBER: _ClassVar[int]
    ASKING_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    conversation_id: str
    session_id: str
    preview: str
    preview_from_tag: bool
    last_activity_at_ms: int
    latest_order: int
    read_order: int
    unread_count: int
    working: bool
    latest_work_session_report_id: str
    asking: bool
    def __init__(self, tag_id: _Optional[str] = ..., conversation_id: _Optional[str] = ..., session_id: _Optional[str] = ..., preview: _Optional[str] = ..., preview_from_tag: _Optional[bool] = ..., last_activity_at_ms: _Optional[int] = ..., latest_order: _Optional[int] = ..., read_order: _Optional[int] = ..., unread_count: _Optional[int] = ..., working: _Optional[bool] = ..., latest_work_session_report_id: _Optional[str] = ..., asking: _Optional[bool] = ...) -> None: ...

class ConversationMessage(_message.Message):
    __slots__ = ("run", "live_input", "work_session_report_id", "events", "events_truncated", "order", "sent_at_ms", "completed_at_ms", "schedule_id", "work_session_close_reason")
    RUN_FIELD_NUMBER: _ClassVar[int]
    LIVE_INPUT_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_REPORT_ID_FIELD_NUMBER: _ClassVar[int]
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    EVENTS_TRUNCATED_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    SENT_AT_MS_FIELD_NUMBER: _ClassVar[int]
    COMPLETED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    SCHEDULE_ID_FIELD_NUMBER: _ClassVar[int]
    WORK_SESSION_CLOSE_REASON_FIELD_NUMBER: _ClassVar[int]
    run: Run
    live_input: LiveInput
    work_session_report_id: str
    events: _containers.RepeatedCompositeFieldContainer[RunEvent]
    events_truncated: bool
    order: int
    sent_at_ms: int
    completed_at_ms: int
    schedule_id: str
    work_session_close_reason: WorkSessionCloseReason
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ..., live_input: _Optional[_Union[LiveInput, _Mapping]] = ..., work_session_report_id: _Optional[str] = ..., events: _Optional[_Iterable[_Union[RunEvent, _Mapping]]] = ..., events_truncated: _Optional[bool] = ..., order: _Optional[int] = ..., sent_at_ms: _Optional[int] = ..., completed_at_ms: _Optional[int] = ..., schedule_id: _Optional[str] = ..., work_session_close_reason: _Optional[_Union[WorkSessionCloseReason, str]] = ...) -> None: ...

class ListConversationsRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListConversationsResponse(_message.Message):
    __slots__ = ("conversations",)
    CONVERSATIONS_FIELD_NUMBER: _ClassVar[int]
    conversations: _containers.RepeatedCompositeFieldContainer[Conversation]
    def __init__(self, conversations: _Optional[_Iterable[_Union[Conversation, _Mapping]]] = ...) -> None: ...

class ListMessagesRequest(_message.Message):
    __slots__ = ("tag_id", "limit", "cursor", "after", "conversation_id", "refresh_run_ids")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    REFRESH_RUN_IDS_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    limit: int
    cursor: str
    after: int
    conversation_id: str
    refresh_run_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, tag_id: _Optional[str] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ..., after: _Optional[int] = ..., conversation_id: _Optional[str] = ..., refresh_run_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class ListMessagesResponse(_message.Message):
    __slots__ = ("messages", "next_cursor", "conversation_id", "incremental")
    MESSAGES_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    INCREMENTAL_FIELD_NUMBER: _ClassVar[int]
    messages: _containers.RepeatedCompositeFieldContainer[ConversationMessage]
    next_cursor: str
    conversation_id: str
    incremental: bool
    def __init__(self, messages: _Optional[_Iterable[_Union[ConversationMessage, _Mapping]]] = ..., next_cursor: _Optional[str] = ..., conversation_id: _Optional[str] = ..., incremental: _Optional[bool] = ...) -> None: ...

class SendMessageRequest(_message.Message):
    __slots__ = ("tag_id", "text", "operation_id", "execution_limits", "output_policy")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_LIMITS_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_POLICY_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    text: str
    operation_id: str
    execution_limits: ExecutionLimits
    output_policy: RunOutputPolicy
    def __init__(self, tag_id: _Optional[str] = ..., text: _Optional[str] = ..., operation_id: _Optional[str] = ..., execution_limits: _Optional[_Union[ExecutionLimits, _Mapping]] = ..., output_policy: _Optional[_Union[RunOutputPolicy, _Mapping]] = ...) -> None: ...

class FollowConversationRequest(_message.Message):
    __slots__ = ("tag_id", "conversation_id", "after", "refresh_run_ids")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    REFRESH_RUN_IDS_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    conversation_id: str
    after: int
    refresh_run_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, tag_id: _Optional[str] = ..., conversation_id: _Optional[str] = ..., after: _Optional[int] = ..., refresh_run_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class FollowConversationResponse(_message.Message):
    __slots__ = ("messages", "waits", "texts")
    MESSAGES_FIELD_NUMBER: _ClassVar[int]
    WAITS_FIELD_NUMBER: _ClassVar[int]
    TEXTS_FIELD_NUMBER: _ClassVar[int]
    messages: ListMessagesResponse
    waits: _containers.RepeatedCompositeFieldContainer[TurnWait]
    texts: _containers.RepeatedCompositeFieldContainer[TurnText]
    def __init__(self, messages: _Optional[_Union[ListMessagesResponse, _Mapping]] = ..., waits: _Optional[_Iterable[_Union[TurnWait, _Mapping]]] = ..., texts: _Optional[_Iterable[_Union[TurnText, _Mapping]]] = ...) -> None: ...

class TurnWait(_message.Message):
    __slots__ = ("run_id", "reason")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    reason: str
    def __init__(self, run_id: _Optional[str] = ..., reason: _Optional[str] = ...) -> None: ...

class TurnText(_message.Message):
    __slots__ = ("run_id", "after_sequence", "text")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    after_sequence: int
    text: str
    def __init__(self, run_id: _Optional[str] = ..., after_sequence: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

class MarkConversationReadRequest(_message.Message):
    __slots__ = ("tag_id", "order")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    ORDER_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    order: int
    def __init__(self, tag_id: _Optional[str] = ..., order: _Optional[int] = ...) -> None: ...

class GetMessageRequest(_message.Message):
    __slots__ = ("tag_id", "run_id")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    run_id: str
    def __init__(self, tag_id: _Optional[str] = ..., run_id: _Optional[str] = ...) -> None: ...

class SubmitRunRequest(_message.Message):
    __slots__ = ("tag_id", "session_id", "operation_id", "prompt", "execution_limits", "output_policy", "input_artifacts")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_LIMITS_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_POLICY_FIELD_NUMBER: _ClassVar[int]
    INPUT_ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    session_id: str
    operation_id: str
    prompt: str
    execution_limits: ExecutionLimits
    output_policy: RunOutputPolicy
    input_artifacts: _containers.RepeatedCompositeFieldContainer[RunArtifactInputSelection]
    def __init__(self, tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., prompt: _Optional[str] = ..., execution_limits: _Optional[_Union[ExecutionLimits, _Mapping]] = ..., output_policy: _Optional[_Union[RunOutputPolicy, _Mapping]] = ..., input_artifacts: _Optional[_Iterable[_Union[RunArtifactInputSelection, _Mapping]]] = ...) -> None: ...

class ReportedCostLimit(_message.Message):
    __slots__ = ("currency", "amount_minor")
    CURRENCY_FIELD_NUMBER: _ClassVar[int]
    AMOUNT_MINOR_FIELD_NUMBER: _ClassVar[int]
    currency: str
    amount_minor: int
    def __init__(self, currency: _Optional[str] = ..., amount_minor: _Optional[int] = ...) -> None: ...

class ExecutionLimits(_message.Message):
    __slots__ = ("max_reported_tokens", "max_reported_cost", "max_native_agents")
    MAX_REPORTED_TOKENS_FIELD_NUMBER: _ClassVar[int]
    MAX_REPORTED_COST_FIELD_NUMBER: _ClassVar[int]
    MAX_NATIVE_AGENTS_FIELD_NUMBER: _ClassVar[int]
    max_reported_tokens: int
    max_reported_cost: ReportedCostLimit
    max_native_agents: int
    def __init__(self, max_reported_tokens: _Optional[int] = ..., max_reported_cost: _Optional[_Union[ReportedCostLimit, _Mapping]] = ..., max_native_agents: _Optional[int] = ...) -> None: ...

class Run(_message.Message):
    __slots__ = ("run_id", "tag_id", "session_id", "prompt", "instructions", "allowed_actions", "tag_revision", "state", "result", "attempt_id", "workspace", "workspace_delivery", "harness_kind", "approval_rules", "policy_snapshot", "execution_limits", "execution_selection", "attempt_execution", "artifacts", "output_policy", "input_artifacts", "quiet", "applied_execution_limits", "workspace_mount_writes", "execution_report", "network_logs", "waiting_for_holder", "revoked_actions", "traces", "accepted_at_ms", "claimed_at_ms", "started_at_ms", "finished_at_ms", "attempts", "provenance", "project_context", "target_host")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    TAG_REVISION_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_DELIVERY_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_RULES_FIELD_NUMBER: _ClassVar[int]
    POLICY_SNAPSHOT_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_LIMITS_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_SELECTION_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_EXECUTION_FIELD_NUMBER: _ClassVar[int]
    ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_POLICY_FIELD_NUMBER: _ClassVar[int]
    INPUT_ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    QUIET_FIELD_NUMBER: _ClassVar[int]
    APPLIED_EXECUTION_LIMITS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_MOUNT_WRITES_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_REPORT_FIELD_NUMBER: _ClassVar[int]
    NETWORK_LOGS_FIELD_NUMBER: _ClassVar[int]
    WAITING_FOR_HOLDER_FIELD_NUMBER: _ClassVar[int]
    REVOKED_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    TRACES_FIELD_NUMBER: _ClassVar[int]
    ACCEPTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CLAIMED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    FINISHED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    PROVENANCE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_CONTEXT_FIELD_NUMBER: _ClassVar[int]
    TARGET_HOST_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    tag_id: str
    session_id: str
    prompt: str
    instructions: str
    allowed_actions: _containers.RepeatedScalarFieldContainer[str]
    tag_revision: int
    state: RunState
    result: str
    attempt_id: str
    workspace: WorkspaceSpec
    workspace_delivery: WorkspaceDeliveryReference
    harness_kind: HarnessKind
    approval_rules: _containers.RepeatedCompositeFieldContainer[ApprovalRule]
    policy_snapshot: _policy_pb2.RunPolicySnapshot
    execution_limits: ExecutionLimits
    execution_selection: ExecutionSelection
    attempt_execution: AttemptExecutionSelection
    artifacts: _containers.RepeatedCompositeFieldContainer[ArtifactSelection]
    output_policy: RunOutputPolicy
    input_artifacts: _containers.RepeatedCompositeFieldContainer[AcceptedRunArtifactInput]
    quiet: bool
    applied_execution_limits: AppliedExecutionLimits
    workspace_mount_writes: _containers.RepeatedCompositeFieldContainer[AttemptWorkspaceMountWrites]
    execution_report: RunExecutionReport
    network_logs: _containers.RepeatedCompositeFieldContainer[AttemptNetworkLog]
    waiting_for_holder: str
    revoked_actions: _containers.RepeatedScalarFieldContainer[str]
    traces: _containers.RepeatedCompositeFieldContainer[RunTrace]
    accepted_at_ms: int
    claimed_at_ms: int
    started_at_ms: int
    finished_at_ms: int
    attempts: _containers.RepeatedCompositeFieldContainer[Attempt]
    provenance: RunProvenance
    project_context: ProjectContextGrant
    target_host: str
    def __init__(self, run_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., prompt: _Optional[str] = ..., instructions: _Optional[str] = ..., allowed_actions: _Optional[_Iterable[str]] = ..., tag_revision: _Optional[int] = ..., state: _Optional[_Union[RunState, str]] = ..., result: _Optional[str] = ..., attempt_id: _Optional[str] = ..., workspace: _Optional[_Union[WorkspaceSpec, _Mapping]] = ..., workspace_delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., approval_rules: _Optional[_Iterable[_Union[ApprovalRule, _Mapping]]] = ..., policy_snapshot: _Optional[_Union[_policy_pb2.RunPolicySnapshot, _Mapping]] = ..., execution_limits: _Optional[_Union[ExecutionLimits, _Mapping]] = ..., execution_selection: _Optional[_Union[ExecutionSelection, _Mapping]] = ..., attempt_execution: _Optional[_Union[AttemptExecutionSelection, _Mapping]] = ..., artifacts: _Optional[_Iterable[_Union[ArtifactSelection, _Mapping]]] = ..., output_policy: _Optional[_Union[RunOutputPolicy, _Mapping]] = ..., input_artifacts: _Optional[_Iterable[_Union[AcceptedRunArtifactInput, _Mapping]]] = ..., quiet: _Optional[bool] = ..., applied_execution_limits: _Optional[_Union[AppliedExecutionLimits, _Mapping]] = ..., workspace_mount_writes: _Optional[_Iterable[_Union[AttemptWorkspaceMountWrites, _Mapping]]] = ..., execution_report: _Optional[_Union[RunExecutionReport, _Mapping]] = ..., network_logs: _Optional[_Iterable[_Union[AttemptNetworkLog, _Mapping]]] = ..., waiting_for_holder: _Optional[str] = ..., revoked_actions: _Optional[_Iterable[str]] = ..., traces: _Optional[_Iterable[_Union[RunTrace, _Mapping]]] = ..., accepted_at_ms: _Optional[int] = ..., claimed_at_ms: _Optional[int] = ..., started_at_ms: _Optional[int] = ..., finished_at_ms: _Optional[int] = ..., attempts: _Optional[_Iterable[_Union[Attempt, _Mapping]]] = ..., provenance: _Optional[_Union[RunProvenance, _Mapping]] = ..., project_context: _Optional[_Union[ProjectContextGrant, _Mapping]] = ..., target_host: _Optional[str] = ...) -> None: ...

class ProjectContextGrant(_message.Message):
    __slots__ = ("project_id", "writable", "held_on_host_id")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    WRITABLE_FIELD_NUMBER: _ClassVar[int]
    HELD_ON_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    writable: bool
    held_on_host_id: str
    def __init__(self, project_id: _Optional[str] = ..., writable: _Optional[bool] = ..., held_on_host_id: _Optional[str] = ...) -> None: ...

class RunProvenance(_message.Message):
    __slots__ = ("attempt_hosts", "own_direct_input_id")
    class AttemptHostsEntry(_message.Message):
        __slots__ = ("key", "value")
        KEY_FIELD_NUMBER: _ClassVar[int]
        VALUE_FIELD_NUMBER: _ClassVar[int]
        key: str
        value: str
        def __init__(self, key: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...
    ATTEMPT_HOSTS_FIELD_NUMBER: _ClassVar[int]
    OWN_DIRECT_INPUT_ID_FIELD_NUMBER: _ClassVar[int]
    attempt_hosts: _containers.ScalarMap[str, str]
    own_direct_input_id: str
    def __init__(self, attempt_hosts: _Optional[_Mapping[str, str]] = ..., own_direct_input_id: _Optional[str] = ...) -> None: ...

class Attempt(_message.Message):
    __slots__ = ("attempt_id", "claimed_at_ms", "started_at_ms", "finished_at_ms", "cost_amount_minor", "cost_currency", "cost_estimated")
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    CLAIMED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    FINISHED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    COST_AMOUNT_MINOR_FIELD_NUMBER: _ClassVar[int]
    COST_CURRENCY_FIELD_NUMBER: _ClassVar[int]
    COST_ESTIMATED_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    claimed_at_ms: int
    started_at_ms: int
    finished_at_ms: int
    cost_amount_minor: int
    cost_currency: str
    cost_estimated: bool
    def __init__(self, attempt_id: _Optional[str] = ..., claimed_at_ms: _Optional[int] = ..., started_at_ms: _Optional[int] = ..., finished_at_ms: _Optional[int] = ..., cost_amount_minor: _Optional[int] = ..., cost_currency: _Optional[str] = ..., cost_estimated: _Optional[bool] = ...) -> None: ...

class ReportWaitingForHolderRequest(_message.Message):
    __slots__ = ("attempt", "waiting")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    WAITING_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    waiting: bool
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., waiting: _Optional[bool] = ...) -> None: ...

class RunExecutionReport(_message.Message):
    __slots__ = ("limit_outcome", "max_reported_tokens", "max_reported_cost", "max_native_agents", "limits_applied", "usage_complete", "complete", "cleanup", "cleanup_failure", "failure_detail")
    LIMIT_OUTCOME_FIELD_NUMBER: _ClassVar[int]
    MAX_REPORTED_TOKENS_FIELD_NUMBER: _ClassVar[int]
    MAX_REPORTED_COST_FIELD_NUMBER: _ClassVar[int]
    MAX_NATIVE_AGENTS_FIELD_NUMBER: _ClassVar[int]
    LIMITS_APPLIED_FIELD_NUMBER: _ClassVar[int]
    USAGE_COMPLETE_FIELD_NUMBER: _ClassVar[int]
    COMPLETE_FIELD_NUMBER: _ClassVar[int]
    CLEANUP_FIELD_NUMBER: _ClassVar[int]
    CLEANUP_FAILURE_FIELD_NUMBER: _ClassVar[int]
    FAILURE_DETAIL_FIELD_NUMBER: _ClassVar[int]
    limit_outcome: ExecutionLimitOutcome
    max_reported_tokens: ExecutionThreshold
    max_reported_cost: ExecutionThreshold
    max_native_agents: ExecutionThreshold
    limits_applied: bool
    usage_complete: bool
    complete: bool
    cleanup: AttemptCleanup
    cleanup_failure: _containers.RepeatedScalarFieldContainer[str]
    failure_detail: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, limit_outcome: _Optional[_Union[ExecutionLimitOutcome, str]] = ..., max_reported_tokens: _Optional[_Union[ExecutionThreshold, str]] = ..., max_reported_cost: _Optional[_Union[ExecutionThreshold, str]] = ..., max_native_agents: _Optional[_Union[ExecutionThreshold, str]] = ..., limits_applied: _Optional[bool] = ..., usage_complete: _Optional[bool] = ..., complete: _Optional[bool] = ..., cleanup: _Optional[_Union[AttemptCleanup, str]] = ..., cleanup_failure: _Optional[_Iterable[str]] = ..., failure_detail: _Optional[_Iterable[str]] = ...) -> None: ...

class ReportCleanupFailureRequest(_message.Message):
    __slots__ = ("attempt", "reasons")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    REASONS_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    reasons: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., reasons: _Optional[_Iterable[str]] = ...) -> None: ...

class ReportCleanupFailureResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class NetworkRequestRecord(_message.Message):
    __slots__ = ("at_ms", "method", "origin", "path", "allowed", "reason", "status", "credential")
    AT_MS_FIELD_NUMBER: _ClassVar[int]
    METHOD_FIELD_NUMBER: _ClassVar[int]
    ORIGIN_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_FIELD_NUMBER: _ClassVar[int]
    at_ms: int
    method: str
    origin: str
    path: str
    allowed: bool
    reason: str
    status: int
    credential: str
    def __init__(self, at_ms: _Optional[int] = ..., method: _Optional[str] = ..., origin: _Optional[str] = ..., path: _Optional[str] = ..., allowed: _Optional[bool] = ..., reason: _Optional[str] = ..., status: _Optional[int] = ..., credential: _Optional[str] = ...) -> None: ...

class NetworkLog(_message.Message):
    __slots__ = ("requests", "allowed", "denied", "unrecorded")
    REQUESTS_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_FIELD_NUMBER: _ClassVar[int]
    DENIED_FIELD_NUMBER: _ClassVar[int]
    UNRECORDED_FIELD_NUMBER: _ClassVar[int]
    requests: _containers.RepeatedCompositeFieldContainer[NetworkRequestRecord]
    allowed: int
    denied: int
    unrecorded: int
    def __init__(self, requests: _Optional[_Iterable[_Union[NetworkRequestRecord, _Mapping]]] = ..., allowed: _Optional[int] = ..., denied: _Optional[int] = ..., unrecorded: _Optional[int] = ...) -> None: ...

class AttemptNetworkLog(_message.Message):
    __slots__ = ("attempt_id", "log")
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    LOG_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    log: NetworkLog
    def __init__(self, attempt_id: _Optional[str] = ..., log: _Optional[_Union[NetworkLog, _Mapping]] = ...) -> None: ...

class ReportNetworkLogRequest(_message.Message):
    __slots__ = ("log",)
    LOG_FIELD_NUMBER: _ClassVar[int]
    log: NetworkLog
    def __init__(self, log: _Optional[_Union[NetworkLog, _Mapping]] = ...) -> None: ...

class ReportNetworkLogResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class LocateRunFilesRequest(_message.Message):
    __slots__ = ("run_id", "machine_id")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    MACHINE_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    machine_id: str
    def __init__(self, run_id: _Optional[str] = ..., machine_id: _Optional[str] = ...) -> None: ...

class RunFileLocations(_message.Message):
    __slots__ = ("locations",)
    LOCATIONS_FIELD_NUMBER: _ClassVar[int]
    locations: _containers.RepeatedCompositeFieldContainer[RunFileLocation]
    def __init__(self, locations: _Optional[_Iterable[_Union[RunFileLocation, _Mapping]]] = ...) -> None: ...

class RunFileLocation(_message.Message):
    __slots__ = ("id", "local_path", "live", "unavailable_reason", "host_id")
    ID_FIELD_NUMBER: _ClassVar[int]
    LOCAL_PATH_FIELD_NUMBER: _ClassVar[int]
    LIVE_FIELD_NUMBER: _ClassVar[int]
    UNAVAILABLE_REASON_FIELD_NUMBER: _ClassVar[int]
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    id: str
    local_path: RunFilesLocalPath
    live: bool
    unavailable_reason: str
    host_id: str
    def __init__(self, id: _Optional[str] = ..., local_path: _Optional[_Union[RunFilesLocalPath, _Mapping]] = ..., live: _Optional[bool] = ..., unavailable_reason: _Optional[str] = ..., host_id: _Optional[str] = ...) -> None: ...

class RunFilesLocalPath(_message.Message):
    __slots__ = ("path",)
    PATH_FIELD_NUMBER: _ClassVar[int]
    path: str
    def __init__(self, path: _Optional[str] = ...) -> None: ...

class ReportRunFilesLocationRequest(_message.Message):
    __slots__ = ("local_path",)
    LOCAL_PATH_FIELD_NUMBER: _ClassVar[int]
    local_path: str
    def __init__(self, local_path: _Optional[str] = ...) -> None: ...

class ReportRunFilesLocationResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ListNetworkLogsRequest(_message.Message):
    __slots__ = ("tag_id", "limit")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    limit: int
    def __init__(self, tag_id: _Optional[str] = ..., limit: _Optional[int] = ...) -> None: ...

class RunNetworkLog(_message.Message):
    __slots__ = ("run_id", "attempt_id", "log")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    LOG_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    log: NetworkLog
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., log: _Optional[_Union[NetworkLog, _Mapping]] = ...) -> None: ...

class ListNetworkLogsResponse(_message.Message):
    __slots__ = ("logs",)
    LOGS_FIELD_NUMBER: _ClassVar[int]
    logs: _containers.RepeatedCompositeFieldContainer[RunNetworkLog]
    def __init__(self, logs: _Optional[_Iterable[_Union[RunNetworkLog, _Mapping]]] = ...) -> None: ...

class ResolveWorkspaceRefRequest(_message.Message):
    __slots__ = ("attempt", "base_commit")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    BASE_COMMIT_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    base_commit: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., base_commit: _Optional[str] = ...) -> None: ...

class RunArtifactInputSelection(_message.Message):
    __slots__ = ("artifact_id", "paths", "require_accepted")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATHS_FIELD_NUMBER: _ClassVar[int]
    REQUIRE_ACCEPTED_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    paths: _containers.RepeatedScalarFieldContainer[str]
    require_accepted: bool
    def __init__(self, artifact_id: _Optional[str] = ..., paths: _Optional[_Iterable[str]] = ..., require_accepted: _Optional[bool] = ...) -> None: ...

class AcceptedRunArtifactInput(_message.Message):
    __slots__ = ("artifact_id", "source_run_id", "source_attempt_id", "files")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    source_run_id: str
    source_attempt_id: str
    files: _containers.RepeatedCompositeFieldContainer[ArtifactInputFile]
    def __init__(self, artifact_id: _Optional[str] = ..., source_run_id: _Optional[str] = ..., source_attempt_id: _Optional[str] = ..., files: _Optional[_Iterable[_Union[ArtifactInputFile, _Mapping]]] = ...) -> None: ...

class ArtifactInputFile(_message.Message):
    __slots__ = ("path", "blob")
    PATH_FIELD_NUMBER: _ClassVar[int]
    BLOB_FIELD_NUMBER: _ClassVar[int]
    path: str
    blob: BlobReference
    def __init__(self, path: _Optional[str] = ..., blob: _Optional[_Union[BlobReference, _Mapping]] = ...) -> None: ...

class AcceptedRunArtifactInputs(_message.Message):
    __slots__ = ("inputs",)
    INPUTS_FIELD_NUMBER: _ClassVar[int]
    inputs: _containers.RepeatedCompositeFieldContainer[AcceptedRunArtifactInput]
    def __init__(self, inputs: _Optional[_Iterable[_Union[AcceptedRunArtifactInput, _Mapping]]] = ...) -> None: ...

class OutputPathPatterns(_message.Message):
    __slots__ = ("patterns",)
    PATTERNS_FIELD_NUMBER: _ClassVar[int]
    patterns: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, patterns: _Optional[_Iterable[str]] = ...) -> None: ...

class RunOutputPolicy(_message.Message):
    __slots__ = ("directory", "required", "include", "exclude", "git", "max_files", "max_bytes")
    DIRECTORY_FIELD_NUMBER: _ClassVar[int]
    REQUIRED_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_FIELD_NUMBER: _ClassVar[int]
    EXCLUDE_FIELD_NUMBER: _ClassVar[int]
    GIT_FIELD_NUMBER: _ClassVar[int]
    MAX_FILES_FIELD_NUMBER: _ClassVar[int]
    MAX_BYTES_FIELD_NUMBER: _ClassVar[int]
    directory: str
    required: _containers.RepeatedScalarFieldContainer[str]
    include: OutputPathPatterns
    exclude: _containers.RepeatedScalarFieldContainer[str]
    git: OutputGitMode
    max_files: int
    max_bytes: int
    def __init__(self, directory: _Optional[str] = ..., required: _Optional[_Iterable[str]] = ..., include: _Optional[_Union[OutputPathPatterns, _Mapping]] = ..., exclude: _Optional[_Iterable[str]] = ..., git: _Optional[_Union[OutputGitMode, str]] = ..., max_files: _Optional[int] = ..., max_bytes: _Optional[int] = ...) -> None: ...

class ArtifactSelection(_message.Message):
    __slots__ = ("artifact_id", "paths")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATHS_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    paths: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, artifact_id: _Optional[str] = ..., paths: _Optional[_Iterable[str]] = ...) -> None: ...

class ExecutionSelection(_message.Message):
    __slots__ = ("model", "effort")
    MODEL_FIELD_NUMBER: _ClassVar[int]
    EFFORT_FIELD_NUMBER: _ClassVar[int]
    model: str
    effort: str
    def __init__(self, model: _Optional[str] = ..., effort: _Optional[str] = ...) -> None: ...

class HarnessExecutionProfile(_message.Message):
    __slots__ = ("model_ids", "default_model", "allow_unsandboxed_commands", "remote_file_workspace", "mcp_servers", "declared_run_outputs", "run_artifact_inputs", "workspace_mounts", "mcp_login_servers", "network_credentials", "network_sandbox", "unverified_workspace_provider", "remote_egress_relay", "volumes", "command_sandbox", "capabilities")
    MODEL_IDS_FIELD_NUMBER: _ClassVar[int]
    DEFAULT_MODEL_FIELD_NUMBER: _ClassVar[int]
    ALLOW_UNSANDBOXED_COMMANDS_FIELD_NUMBER: _ClassVar[int]
    REMOTE_FILE_WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    DECLARED_RUN_OUTPUTS_FIELD_NUMBER: _ClassVar[int]
    RUN_ARTIFACT_INPUTS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_MOUNTS_FIELD_NUMBER: _ClassVar[int]
    MCP_LOGIN_SERVERS_FIELD_NUMBER: _ClassVar[int]
    NETWORK_CREDENTIALS_FIELD_NUMBER: _ClassVar[int]
    NETWORK_SANDBOX_FIELD_NUMBER: _ClassVar[int]
    UNVERIFIED_WORKSPACE_PROVIDER_FIELD_NUMBER: _ClassVar[int]
    REMOTE_EGRESS_RELAY_FIELD_NUMBER: _ClassVar[int]
    VOLUMES_FIELD_NUMBER: _ClassVar[int]
    COMMAND_SANDBOX_FIELD_NUMBER: _ClassVar[int]
    CAPABILITIES_FIELD_NUMBER: _ClassVar[int]
    model_ids: _containers.RepeatedScalarFieldContainer[str]
    default_model: str
    allow_unsandboxed_commands: bool
    remote_file_workspace: bool
    mcp_servers: _containers.RepeatedCompositeFieldContainer[_mcp_pb2.McpServerCapability]
    declared_run_outputs: bool
    run_artifact_inputs: bool
    workspace_mounts: _containers.RepeatedCompositeFieldContainer[WorkspaceMountCapability]
    mcp_login_servers: _containers.RepeatedScalarFieldContainer[str]
    network_credentials: _containers.RepeatedScalarFieldContainer[str]
    network_sandbox: bool
    unverified_workspace_provider: bool
    remote_egress_relay: bool
    volumes: _containers.RepeatedCompositeFieldContainer[VolumeMapping]
    command_sandbox: bool
    capabilities: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, model_ids: _Optional[_Iterable[str]] = ..., default_model: _Optional[str] = ..., allow_unsandboxed_commands: _Optional[bool] = ..., remote_file_workspace: _Optional[bool] = ..., mcp_servers: _Optional[_Iterable[_Union[_mcp_pb2.McpServerCapability, _Mapping]]] = ..., declared_run_outputs: _Optional[bool] = ..., run_artifact_inputs: _Optional[bool] = ..., workspace_mounts: _Optional[_Iterable[_Union[WorkspaceMountCapability, _Mapping]]] = ..., mcp_login_servers: _Optional[_Iterable[str]] = ..., network_credentials: _Optional[_Iterable[str]] = ..., network_sandbox: _Optional[bool] = ..., unverified_workspace_provider: _Optional[bool] = ..., remote_egress_relay: _Optional[bool] = ..., volumes: _Optional[_Iterable[_Union[VolumeMapping, _Mapping]]] = ..., command_sandbox: _Optional[bool] = ..., capabilities: _Optional[_Iterable[str]] = ...) -> None: ...

class VolumeMapping(_message.Message):
    __slots__ = ("volume_id", "source")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ...) -> None: ...

class AttemptExecutionSelection(_message.Message):
    __slots__ = ("selection", "model_source", "harness_kind", "effort_applied", "remote_file_workspace", "mcp_servers", "run_artifact_inputs")
    SELECTION_FIELD_NUMBER: _ClassVar[int]
    MODEL_SOURCE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    EFFORT_APPLIED_FIELD_NUMBER: _ClassVar[int]
    REMOTE_FILE_WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    RUN_ARTIFACT_INPUTS_FIELD_NUMBER: _ClassVar[int]
    selection: ExecutionSelection
    model_source: ModelSource
    harness_kind: HarnessKind
    effort_applied: bool
    remote_file_workspace: bool
    mcp_servers: _containers.RepeatedCompositeFieldContainer[_mcp_pb2.McpServerCapability]
    run_artifact_inputs: bool
    def __init__(self, selection: _Optional[_Union[ExecutionSelection, _Mapping]] = ..., model_source: _Optional[_Union[ModelSource, str]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., effort_applied: _Optional[bool] = ..., remote_file_workspace: _Optional[bool] = ..., mcp_servers: _Optional[_Iterable[_Union[_mcp_pb2.McpServerCapability, _Mapping]]] = ..., run_artifact_inputs: _Optional[bool] = ...) -> None: ...

class GateAttemptToolRequest(_message.Message):
    __slots__ = ("operation_id", "action", "tool", "arguments_sha256", "subject")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    TOOL_FIELD_NUMBER: _ClassVar[int]
    ARGUMENTS_SHA256_FIELD_NUMBER: _ClassVar[int]
    SUBJECT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    action: str
    tool: str
    arguments_sha256: str
    subject: str
    def __init__(self, operation_id: _Optional[str] = ..., action: _Optional[str] = ..., tool: _Optional[str] = ..., arguments_sha256: _Optional[str] = ..., subject: _Optional[str] = ...) -> None: ...

class WorkspaceMcpRecord(_message.Message):
    __slots__ = ("digest", "servers")
    DIGEST_FIELD_NUMBER: _ClassVar[int]
    SERVERS_FIELD_NUMBER: _ClassVar[int]
    digest: str
    servers: _containers.RepeatedCompositeFieldContainer[_mcp_pb2.McpServerCapability]
    def __init__(self, digest: _Optional[str] = ..., servers: _Optional[_Iterable[_Union[_mcp_pb2.McpServerCapability, _Mapping]]] = ...) -> None: ...

class RecordWorkspaceMcpRequest(_message.Message):
    __slots__ = ("record",)
    RECORD_FIELD_NUMBER: _ClassVar[int]
    record: WorkspaceMcpRecord
    def __init__(self, record: _Optional[_Union[WorkspaceMcpRecord, _Mapping]] = ...) -> None: ...

class RecordWorkspaceMcpResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ReserveMcpEffectRequest(_message.Message):
    __slots__ = ("operation_id", "server", "tool", "arguments_json", "provider_binding", "tool_schema_sha256")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    SERVER_FIELD_NUMBER: _ClassVar[int]
    TOOL_FIELD_NUMBER: _ClassVar[int]
    ARGUMENTS_JSON_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_BINDING_FIELD_NUMBER: _ClassVar[int]
    TOOL_SCHEMA_SHA256_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    server: str
    tool: str
    arguments_json: str
    provider_binding: str
    tool_schema_sha256: str
    def __init__(self, operation_id: _Optional[str] = ..., server: _Optional[str] = ..., tool: _Optional[str] = ..., arguments_json: _Optional[str] = ..., provider_binding: _Optional[str] = ..., tool_schema_sha256: _Optional[str] = ...) -> None: ...

class ReserveMcpEffectResponse(_message.Message):
    __slots__ = ("approval", "dispatch_id", "result_json", "unconfirmed", "dispatch_valid_for_ms", "canonical_arguments_json", "ungated")
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    DISPATCH_ID_FIELD_NUMBER: _ClassVar[int]
    RESULT_JSON_FIELD_NUMBER: _ClassVar[int]
    UNCONFIRMED_FIELD_NUMBER: _ClassVar[int]
    DISPATCH_VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    CANONICAL_ARGUMENTS_JSON_FIELD_NUMBER: _ClassVar[int]
    UNGATED_FIELD_NUMBER: _ClassVar[int]
    approval: Approval
    dispatch_id: str
    result_json: str
    unconfirmed: bool
    dispatch_valid_for_ms: int
    canonical_arguments_json: str
    ungated: bool
    def __init__(self, approval: _Optional[_Union[Approval, _Mapping]] = ..., dispatch_id: _Optional[str] = ..., result_json: _Optional[str] = ..., unconfirmed: _Optional[bool] = ..., dispatch_valid_for_ms: _Optional[int] = ..., canonical_arguments_json: _Optional[str] = ..., ungated: _Optional[bool] = ...) -> None: ...

class SettleMcpEffectRequest(_message.Message):
    __slots__ = ("operation_id", "dispatch_id", "result_json")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DISPATCH_ID_FIELD_NUMBER: _ClassVar[int]
    RESULT_JSON_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    dispatch_id: str
    result_json: str
    def __init__(self, operation_id: _Optional[str] = ..., dispatch_id: _Optional[str] = ..., result_json: _Optional[str] = ...) -> None: ...

class SettleMcpEffectResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetRunRequest(_message.Message):
    __slots__ = ("run_id",)
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    def __init__(self, run_id: _Optional[str] = ...) -> None: ...

class GetSessionDeliveryRequest(_message.Message):
    __slots__ = ("session_id", "tag_id")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    tag_id: str
    def __init__(self, session_id: _Optional[str] = ..., tag_id: _Optional[str] = ...) -> None: ...

class SessionDelivery(_message.Message):
    __slots__ = ("run_id", "tag_id", "session_id", "delivery")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    tag_id: str
    session_id: str
    delivery: WorkspaceDeliveryReference
    def __init__(self, run_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ...) -> None: ...

class ListEventsRequest(_message.Message):
    __slots__ = ("run_id", "after_sequence", "limit")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    after_sequence: int
    limit: int
    def __init__(self, run_id: _Optional[str] = ..., after_sequence: _Optional[int] = ..., limit: _Optional[int] = ...) -> None: ...

class ListEventsResponse(_message.Message):
    __slots__ = ("events",)
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    events: _containers.RepeatedCompositeFieldContainer[RunEvent]
    def __init__(self, events: _Optional[_Iterable[_Union[RunEvent, _Mapping]]] = ...) -> None: ...

class CancelRunRequest(_message.Message):
    __slots__ = ("run_id",)
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    def __init__(self, run_id: _Optional[str] = ...) -> None: ...

class ClaimRunRequest(_message.Message):
    __slots__ = ("operation_id", "workspace_ids", "harness_kind", "context_contracts", "execution_profile", "gateway_workspace_ids", "wait_ms", "workspace_references")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_IDS_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_CONTRACTS_FIELD_NUMBER: _ClassVar[int]
    EXECUTION_PROFILE_FIELD_NUMBER: _ClassVar[int]
    GATEWAY_WORKSPACE_IDS_FIELD_NUMBER: _ClassVar[int]
    WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_REFERENCES_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    workspace_ids: _containers.RepeatedScalarFieldContainer[str]
    harness_kind: HarnessKind
    context_contracts: _containers.RepeatedCompositeFieldContainer[ContextContract]
    execution_profile: HarnessExecutionProfile
    gateway_workspace_ids: _containers.RepeatedScalarFieldContainer[str]
    wait_ms: int
    workspace_references: bool
    def __init__(self, operation_id: _Optional[str] = ..., workspace_ids: _Optional[_Iterable[str]] = ..., harness_kind: _Optional[_Union[HarnessKind, str]] = ..., context_contracts: _Optional[_Iterable[_Union[ContextContract, _Mapping]]] = ..., execution_profile: _Optional[_Union[HarnessExecutionProfile, _Mapping]] = ..., gateway_workspace_ids: _Optional[_Iterable[str]] = ..., wait_ms: _Optional[int] = ..., workspace_references: _Optional[bool] = ...) -> None: ...

class ClaimRunResponse(_message.Message):
    __slots__ = ("assignment",)
    ASSIGNMENT_FIELD_NUMBER: _ClassVar[int]
    assignment: Assignment
    def __init__(self, assignment: _Optional[_Union[Assignment, _Mapping]] = ...) -> None: ...

class Assignment(_message.Message):
    __slots__ = ("run", "attempt_id", "lease_token", "joined", "native_memory", "volume", "redelivery", "trace_store")
    RUN_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    JOINED_FIELD_NUMBER: _ClassVar[int]
    NATIVE_MEMORY_FIELD_NUMBER: _ClassVar[int]
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    REDELIVERY_FIELD_NUMBER: _ClassVar[int]
    TRACE_STORE_FIELD_NUMBER: _ClassVar[int]
    run: Run
    attempt_id: str
    lease_token: str
    joined: _containers.RepeatedCompositeFieldContainer[JoinedMessage]
    native_memory: NativeMemoryGrant
    volume: AssignedVolume
    redelivery: Redelivery
    trace_store: TraceStore
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ..., attempt_id: _Optional[str] = ..., lease_token: _Optional[str] = ..., joined: _Optional[_Iterable[_Union[JoinedMessage, _Mapping]]] = ..., native_memory: _Optional[_Union[NativeMemoryGrant, _Mapping]] = ..., volume: _Optional[_Union[AssignedVolume, _Mapping]] = ..., redelivery: _Optional[_Union[Redelivery, _Mapping]] = ..., trace_store: _Optional[_Union[TraceStore, _Mapping]] = ...) -> None: ...

class Redelivery(_message.Message):
    __slots__ = ("interrupted_attempts", "already_said")
    INTERRUPTED_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    ALREADY_SAID_FIELD_NUMBER: _ClassVar[int]
    interrupted_attempts: int
    already_said: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, interrupted_attempts: _Optional[int] = ..., already_said: _Optional[_Iterable[str]] = ...) -> None: ...

class NativeMemoryStore(_message.Message):
    __slots__ = ("tag_id", "harness", "audience", "host_id", "revision", "files", "bytes", "digest", "updated_at_ms", "run_id", "volume_id")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    AUDIENCE_FIELD_NUMBER: _ClassVar[int]
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    BYTES_FIELD_NUMBER: _ClassVar[int]
    DIGEST_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    harness: str
    audience: str
    host_id: str
    revision: int
    files: int
    bytes: int
    digest: str
    updated_at_ms: int
    run_id: str
    volume_id: str
    def __init__(self, tag_id: _Optional[str] = ..., harness: _Optional[str] = ..., audience: _Optional[str] = ..., host_id: _Optional[str] = ..., revision: _Optional[int] = ..., files: _Optional[int] = ..., bytes: _Optional[int] = ..., digest: _Optional[str] = ..., updated_at_ms: _Optional[int] = ..., run_id: _Optional[str] = ..., volume_id: _Optional[str] = ...) -> None: ...

class NativeMemoryGrant(_message.Message):
    __slots__ = ("scope", "reset_generation", "volume_head", "seeds", "trusted")
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    RESET_GENERATION_FIELD_NUMBER: _ClassVar[int]
    VOLUME_HEAD_FIELD_NUMBER: _ClassVar[int]
    SEEDS_FIELD_NUMBER: _ClassVar[int]
    TRUSTED_FIELD_NUMBER: _ClassVar[int]
    scope: str
    reset_generation: int
    volume_head: NativeMemoryVolumeHead
    seeds: _containers.RepeatedCompositeFieldContainer[NativeMemorySeed]
    trusted: bool
    def __init__(self, scope: _Optional[str] = ..., reset_generation: _Optional[int] = ..., volume_head: _Optional[_Union[NativeMemoryVolumeHead, _Mapping]] = ..., seeds: _Optional[_Iterable[_Union[NativeMemorySeed, _Mapping]]] = ..., trusted: _Optional[bool] = ...) -> None: ...

class NativeMemorySeed(_message.Message):
    __slots__ = ("seed_id", "text", "created_at_ms")
    SEED_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    seed_id: str
    text: str
    created_at_ms: int
    def __init__(self, seed_id: _Optional[str] = ..., text: _Optional[str] = ..., created_at_ms: _Optional[int] = ...) -> None: ...

class NativeMemoryVolumeHead(_message.Message):
    __slots__ = ("revision", "manifest")
    REVISION_FIELD_NUMBER: _ClassVar[int]
    MANIFEST_FIELD_NUMBER: _ClassVar[int]
    revision: int
    manifest: BlobReference
    def __init__(self, revision: _Optional[int] = ..., manifest: _Optional[_Union[BlobReference, _Mapping]] = ...) -> None: ...

class AssignedVolume(_message.Message):
    __slots__ = ("volume_id", "source", "revision")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    revision: int
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ..., revision: _Optional[int] = ...) -> None: ...

class JoinedMessage(_message.Message):
    __slots__ = ("run_id", "text", "sent_at_ms")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    SENT_AT_MS_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    text: str
    sent_at_ms: int
    def __init__(self, run_id: _Optional[str] = ..., text: _Optional[str] = ..., sent_at_ms: _Optional[int] = ...) -> None: ...

class StartRunRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "lease_token")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    lease_token: str
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., lease_token: _Optional[str] = ...) -> None: ...

class StartRunResponse(_message.Message):
    __slots__ = ("run", "attempt_credential")
    RUN_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_CREDENTIAL_FIELD_NUMBER: _ClassVar[int]
    run: Run
    attempt_credential: str
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ..., attempt_credential: _Optional[str] = ...) -> None: ...

class GetAttemptCapabilitiesRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetAttemptHistoryRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetContextPinsRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class InspectAttemptRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "lease_token")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    lease_token: str
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., lease_token: _Optional[str] = ...) -> None: ...

class AttemptAuthority(_message.Message):
    __slots__ = ("run", "valid_for_ms")
    RUN_FIELD_NUMBER: _ClassVar[int]
    VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    run: Run
    valid_for_ms: int
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ..., valid_for_ms: _Optional[int] = ...) -> None: ...

class ResolveAttemptRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "operation_id", "decision", "evidence", "confirmed_stopped")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DECISION_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    CONFIRMED_STOPPED_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    operation_id: str
    decision: AttemptDecision
    evidence: str
    confirmed_stopped: bool
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., decision: _Optional[_Union[AttemptDecision, str]] = ..., evidence: _Optional[str] = ..., confirmed_stopped: _Optional[bool] = ...) -> None: ...

class AttemptResolution(_message.Message):
    __slots__ = ("run_id", "attempt_id", "decision", "operator_id", "evidence", "resolved_at_ms", "worker_host_id", "client_id", "automatic")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    DECISION_FIELD_NUMBER: _ClassVar[int]
    OPERATOR_ID_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    WORKER_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    CLIENT_ID_FIELD_NUMBER: _ClassVar[int]
    AUTOMATIC_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    decision: AttemptDecision
    operator_id: str
    evidence: str
    resolved_at_ms: int
    worker_host_id: str
    client_id: str
    automatic: bool
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., decision: _Optional[_Union[AttemptDecision, str]] = ..., operator_id: _Optional[str] = ..., evidence: _Optional[str] = ..., resolved_at_ms: _Optional[int] = ..., worker_host_id: _Optional[str] = ..., client_id: _Optional[str] = ..., automatic: _Optional[bool] = ...) -> None: ...

class ReclaimAttemptRequest(_message.Message):
    __slots__ = ("attempt", "evidence")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    evidence: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., evidence: _Optional[str] = ...) -> None: ...

class ReportAppliedLimitsRequest(_message.Message):
    __slots__ = ("attempt", "applied")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    APPLIED_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    applied: AppliedExecutionLimits
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., applied: _Optional[_Union[AppliedExecutionLimits, _Mapping]] = ...) -> None: ...

class ReportAppliedLimitsResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class GetAttemptResolutionResponse(_message.Message):
    __slots__ = ("resolution",)
    RESOLUTION_FIELD_NUMBER: _ClassVar[int]
    resolution: AttemptResolution
    def __init__(self, resolution: _Optional[_Union[AttemptResolution, _Mapping]] = ...) -> None: ...

class ReportAttemptUsageRequest(_message.Message):
    __slots__ = ("sequence", "amount_minor", "currency", "estimated", "native_usage")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    AMOUNT_MINOR_FIELD_NUMBER: _ClassVar[int]
    CURRENCY_FIELD_NUMBER: _ClassVar[int]
    ESTIMATED_FIELD_NUMBER: _ClassVar[int]
    NATIVE_USAGE_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    amount_minor: int
    currency: str
    estimated: bool
    native_usage: NativeTokenUsage
    def __init__(self, sequence: _Optional[int] = ..., amount_minor: _Optional[int] = ..., currency: _Optional[str] = ..., estimated: _Optional[bool] = ..., native_usage: _Optional[_Union[NativeTokenUsage, _Mapping]] = ...) -> None: ...

class ReportAttemptUsageResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class NativeTokenUsage(_message.Message):
    __slots__ = ("input_tokens", "cached_input_tokens", "output_tokens", "observed_model", "total_tokens")
    INPUT_TOKENS_FIELD_NUMBER: _ClassVar[int]
    CACHED_INPUT_TOKENS_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_TOKENS_FIELD_NUMBER: _ClassVar[int]
    OBSERVED_MODEL_FIELD_NUMBER: _ClassVar[int]
    TOTAL_TOKENS_FIELD_NUMBER: _ClassVar[int]
    input_tokens: int
    cached_input_tokens: int
    output_tokens: int
    observed_model: str
    total_tokens: int
    def __init__(self, input_tokens: _Optional[int] = ..., cached_input_tokens: _Optional[int] = ..., output_tokens: _Optional[int] = ..., observed_model: _Optional[str] = ..., total_tokens: _Optional[int] = ...) -> None: ...

class ListNativeUsageRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "after_sequence", "limit")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    after_sequence: int
    limit: int
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., after_sequence: _Optional[int] = ..., limit: _Optional[int] = ...) -> None: ...

class ListNativeUsageResponse(_message.Message):
    __slots__ = ("reports",)
    REPORTS_FIELD_NUMBER: _ClassVar[int]
    reports: _containers.RepeatedCompositeFieldContainer[HarnessUsageRequest]
    def __init__(self, reports: _Optional[_Iterable[_Union[HarnessUsageRequest, _Mapping]]] = ...) -> None: ...

class HarnessUsageRequest(_message.Message):
    __slots__ = ("sequence", "native_usage", "amount_minor", "currency", "estimated")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    NATIVE_USAGE_FIELD_NUMBER: _ClassVar[int]
    AMOUNT_MINOR_FIELD_NUMBER: _ClassVar[int]
    CURRENCY_FIELD_NUMBER: _ClassVar[int]
    ESTIMATED_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    native_usage: NativeTokenUsage
    amount_minor: int
    currency: str
    estimated: bool
    def __init__(self, sequence: _Optional[int] = ..., native_usage: _Optional[_Union[NativeTokenUsage, _Mapping]] = ..., amount_minor: _Optional[int] = ..., currency: _Optional[str] = ..., estimated: _Optional[bool] = ...) -> None: ...

class AppendEventRequest(_message.Message):
    __slots__ = ("sequence", "text", "kind")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    text: str
    kind: RunEventKind
    def __init__(self, sequence: _Optional[int] = ..., text: _Optional[str] = ..., kind: _Optional[_Union[RunEventKind, str]] = ...) -> None: ...

class RunEvent(_message.Message):
    __slots__ = ("sequence", "text", "kind", "recorded_at_ms")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RECORDED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    text: str
    kind: RunEventKind
    recorded_at_ms: int
    def __init__(self, sequence: _Optional[int] = ..., text: _Optional[str] = ..., kind: _Optional[_Union[RunEventKind, str]] = ..., recorded_at_ms: _Optional[int] = ...) -> None: ...

class FinishRunRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "lease_token", "result", "succeeded", "project_signal", "checkpoint_sha256", "workspace_delivery", "waiting_approval_ids", "artifacts", "quiet", "failure_detail")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    SUCCEEDED_FIELD_NUMBER: _ClassVar[int]
    PROJECT_SIGNAL_FIELD_NUMBER: _ClassVar[int]
    CHECKPOINT_SHA256_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_DELIVERY_FIELD_NUMBER: _ClassVar[int]
    WAITING_APPROVAL_IDS_FIELD_NUMBER: _ClassVar[int]
    ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    QUIET_FIELD_NUMBER: _ClassVar[int]
    FAILURE_DETAIL_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    lease_token: str
    result: str
    succeeded: bool
    project_signal: ProjectSignal
    checkpoint_sha256: str
    workspace_delivery: WorkspaceDeliveryReference
    waiting_approval_ids: _containers.RepeatedScalarFieldContainer[str]
    artifacts: _containers.RepeatedCompositeFieldContainer[ArtifactSelection]
    quiet: bool
    failure_detail: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., lease_token: _Optional[str] = ..., result: _Optional[str] = ..., succeeded: _Optional[bool] = ..., project_signal: _Optional[_Union[ProjectSignal, str]] = ..., checkpoint_sha256: _Optional[str] = ..., workspace_delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ..., waiting_approval_ids: _Optional[_Iterable[str]] = ..., artifacts: _Optional[_Iterable[_Union[ArtifactSelection, _Mapping]]] = ..., quiet: _Optional[bool] = ..., failure_detail: _Optional[_Iterable[str]] = ...) -> None: ...

class HarnessAttachRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AppliedExecutionLimits(_message.Message):
    __slots__ = ("limits", "native_agents", "reported_tokens", "reported_cost")
    LIMITS_FIELD_NUMBER: _ClassVar[int]
    NATIVE_AGENTS_FIELD_NUMBER: _ClassVar[int]
    REPORTED_TOKENS_FIELD_NUMBER: _ClassVar[int]
    REPORTED_COST_FIELD_NUMBER: _ClassVar[int]
    limits: ExecutionLimits
    native_agents: ExecutionLimitEnforcement
    reported_tokens: ExecutionLimitEnforcement
    reported_cost: ExecutionLimitEnforcement
    def __init__(self, limits: _Optional[_Union[ExecutionLimits, _Mapping]] = ..., native_agents: _Optional[_Union[ExecutionLimitEnforcement, str]] = ..., reported_tokens: _Optional[_Union[ExecutionLimitEnforcement, str]] = ..., reported_cost: _Optional[_Union[ExecutionLimitEnforcement, str]] = ...) -> None: ...

class ConfirmExecutionLimitsResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class AdapterBootstrap(_message.Message):
    __slots__ = ("endpoint", "token")
    ENDPOINT_FIELD_NUMBER: _ClassVar[int]
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    endpoint: str
    token: str
    def __init__(self, endpoint: _Optional[str] = ..., token: _Optional[str] = ...) -> None: ...

class AttemptHistoryEntry(_message.Message):
    __slots__ = ("run_id", "prompt", "result", "messages")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    MESSAGES_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    prompt: str
    result: str
    messages: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, run_id: _Optional[str] = ..., prompt: _Optional[str] = ..., result: _Optional[str] = ..., messages: _Optional[_Iterable[str]] = ...) -> None: ...

class AttemptHistory(_message.Message):
    __slots__ = ("entries", "summary")
    ENTRIES_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    entries: _containers.RepeatedCompositeFieldContainer[AttemptHistoryEntry]
    summary: SessionSummary
    def __init__(self, entries: _Optional[_Iterable[_Union[AttemptHistoryEntry, _Mapping]]] = ..., summary: _Optional[_Union[SessionSummary, _Mapping]] = ...) -> None: ...

class SessionSummary(_message.Message):
    __slots__ = ("text", "reason", "harness", "run_id", "written_at_ms")
    TEXT_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    WRITTEN_AT_MS_FIELD_NUMBER: _ClassVar[int]
    text: str
    reason: SessionSummaryReason
    harness: HarnessKind
    run_id: str
    written_at_ms: int
    def __init__(self, text: _Optional[str] = ..., reason: _Optional[_Union[SessionSummaryReason, str]] = ..., harness: _Optional[_Union[HarnessKind, str]] = ..., run_id: _Optional[str] = ..., written_at_ms: _Optional[int] = ...) -> None: ...

class HarnessAttempt(_message.Message):
    __slots__ = ("run", "attempt_id", "checkpoint", "may_ask_project_question", "coordination", "resolved_skills", "history", "remote_workspace", "may_capture_artifacts", "may_acquire_artifacts", "may_materialize_artifacts", "summary")
    RUN_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    CHECKPOINT_FIELD_NUMBER: _ClassVar[int]
    MAY_ASK_PROJECT_QUESTION_FIELD_NUMBER: _ClassVar[int]
    COORDINATION_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_SKILLS_FIELD_NUMBER: _ClassVar[int]
    HISTORY_FIELD_NUMBER: _ClassVar[int]
    REMOTE_WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    MAY_CAPTURE_ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    MAY_ACQUIRE_ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    MAY_MATERIALIZE_ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    run: Run
    attempt_id: str
    checkpoint: SessionCheckpoint
    may_ask_project_question: bool
    coordination: AttemptCapabilities
    resolved_skills: _containers.RepeatedCompositeFieldContainer[ResolvedSkill]
    history: _containers.RepeatedCompositeFieldContainer[AttemptHistoryEntry]
    remote_workspace: bool
    may_capture_artifacts: bool
    may_acquire_artifacts: bool
    may_materialize_artifacts: bool
    summary: SessionSummary
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ..., attempt_id: _Optional[str] = ..., checkpoint: _Optional[_Union[SessionCheckpoint, _Mapping]] = ..., may_ask_project_question: _Optional[bool] = ..., coordination: _Optional[_Union[AttemptCapabilities, _Mapping]] = ..., resolved_skills: _Optional[_Iterable[_Union[ResolvedSkill, _Mapping]]] = ..., history: _Optional[_Iterable[_Union[AttemptHistoryEntry, _Mapping]]] = ..., remote_workspace: _Optional[bool] = ..., may_capture_artifacts: _Optional[bool] = ..., may_acquire_artifacts: _Optional[bool] = ..., may_materialize_artifacts: _Optional[bool] = ..., summary: _Optional[_Union[SessionSummary, _Mapping]] = ...) -> None: ...

class ContextContract(_message.Message):
    __slots__ = ("type", "version")
    TYPE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    type: str
    version: int
    def __init__(self, type: _Optional[str] = ..., version: _Optional[int] = ...) -> None: ...

class ContextPin(_message.Message):
    __slots__ = ("set_id", "item_id", "item_key", "reference", "version", "digest", "source")
    SET_ID_FIELD_NUMBER: _ClassVar[int]
    ITEM_ID_FIELD_NUMBER: _ClassVar[int]
    ITEM_KEY_FIELD_NUMBER: _ClassVar[int]
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    DIGEST_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    set_id: str
    item_id: str
    item_key: str
    reference: str
    version: str
    digest: str
    source: str
    def __init__(self, set_id: _Optional[str] = ..., item_id: _Optional[str] = ..., item_key: _Optional[str] = ..., reference: _Optional[str] = ..., version: _Optional[str] = ..., digest: _Optional[str] = ..., source: _Optional[str] = ...) -> None: ...

class SkippedSkill(_message.Message):
    __slots__ = ("reference", "source", "reason")
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    reference: str
    source: str
    reason: str
    def __init__(self, reference: _Optional[str] = ..., source: _Optional[str] = ..., reason: _Optional[str] = ...) -> None: ...

class OmittedContextItem(_message.Message):
    __slots__ = ("set_id", "item_id", "item_key", "type", "version", "reason")
    SET_ID_FIELD_NUMBER: _ClassVar[int]
    ITEM_ID_FIELD_NUMBER: _ClassVar[int]
    ITEM_KEY_FIELD_NUMBER: _ClassVar[int]
    TYPE_FIELD_NUMBER: _ClassVar[int]
    VERSION_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    set_id: str
    item_id: str
    item_key: str
    type: str
    version: int
    reason: str
    def __init__(self, set_id: _Optional[str] = ..., item_id: _Optional[str] = ..., item_key: _Optional[str] = ..., type: _Optional[str] = ..., version: _Optional[int] = ..., reason: _Optional[str] = ...) -> None: ...

class ContextResolutionManifest(_message.Message):
    __slots__ = ("pins", "omissions", "skipped")
    PINS_FIELD_NUMBER: _ClassVar[int]
    OMISSIONS_FIELD_NUMBER: _ClassVar[int]
    SKIPPED_FIELD_NUMBER: _ClassVar[int]
    pins: _containers.RepeatedCompositeFieldContainer[ContextPin]
    omissions: _containers.RepeatedCompositeFieldContainer[OmittedContextItem]
    skipped: _containers.RepeatedCompositeFieldContainer[SkippedSkill]
    def __init__(self, pins: _Optional[_Iterable[_Union[ContextPin, _Mapping]]] = ..., omissions: _Optional[_Iterable[_Union[OmittedContextItem, _Mapping]]] = ..., skipped: _Optional[_Iterable[_Union[SkippedSkill, _Mapping]]] = ...) -> None: ...

class ResolvedSkill(_message.Message):
    __slots__ = ("pin", "local_path")
    PIN_FIELD_NUMBER: _ClassVar[int]
    LOCAL_PATH_FIELD_NUMBER: _ClassVar[int]
    pin: ContextPin
    local_path: str
    def __init__(self, pin: _Optional[_Union[ContextPin, _Mapping]] = ..., local_path: _Optional[str] = ...) -> None: ...

class CommitContextResolutionRequest(_message.Message):
    __slots__ = ("manifest",)
    MANIFEST_FIELD_NUMBER: _ClassVar[int]
    manifest: ContextResolutionManifest
    def __init__(self, manifest: _Optional[_Union[ContextResolutionManifest, _Mapping]] = ...) -> None: ...

class SessionCheckpoint(_message.Message):
    __slots__ = ("harness", "format", "payload", "sha256")
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    FORMAT_FIELD_NUMBER: _ClassVar[int]
    PAYLOAD_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    harness: str
    format: str
    payload: bytes
    sha256: str
    def __init__(self, harness: _Optional[str] = ..., format: _Optional[str] = ..., payload: _Optional[bytes] = ..., sha256: _Optional[str] = ...) -> None: ...

class CheckpointReference(_message.Message):
    __slots__ = ("harness", "format", "byte_length", "sha256")
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    FORMAT_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    harness: str
    format: str
    byte_length: int
    sha256: str
    def __init__(self, harness: _Optional[str] = ..., format: _Optional[str] = ..., byte_length: _Optional[int] = ..., sha256: _Optional[str] = ...) -> None: ...

class GetCheckpointResponse(_message.Message):
    __slots__ = ("reference", "holder_host_id", "volume_id")
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    HOLDER_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    reference: CheckpointReference
    holder_host_id: str
    volume_id: str
    def __init__(self, reference: _Optional[_Union[CheckpointReference, _Mapping]] = ..., holder_host_id: _Optional[str] = ..., volume_id: _Optional[str] = ...) -> None: ...

class CommitCheckpointRequest(_message.Message):
    __slots__ = ("attempt", "reference")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    reference: CheckpointReference
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., reference: _Optional[_Union[CheckpointReference, _Mapping]] = ...) -> None: ...

class WorkspaceSpec(_message.Message):
    __slots__ = ("workspace_id", "base_commit", "remote", "mounts", "mcp_servers", "base_ref", "merge_commit", "author_name", "author_email", "co_author", "references")
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    BASE_COMMIT_FIELD_NUMBER: _ClassVar[int]
    REMOTE_FIELD_NUMBER: _ClassVar[int]
    MOUNTS_FIELD_NUMBER: _ClassVar[int]
    MCP_SERVERS_FIELD_NUMBER: _ClassVar[int]
    BASE_REF_FIELD_NUMBER: _ClassVar[int]
    MERGE_COMMIT_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_NAME_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_EMAIL_FIELD_NUMBER: _ClassVar[int]
    CO_AUTHOR_FIELD_NUMBER: _ClassVar[int]
    REFERENCES_FIELD_NUMBER: _ClassVar[int]
    workspace_id: str
    base_commit: str
    remote: _workspaces_pb2.Workspace
    mounts: _containers.RepeatedCompositeFieldContainer[WorkspaceCopyMount]
    mcp_servers: _containers.RepeatedScalarFieldContainer[str]
    base_ref: str
    merge_commit: str
    author_name: str
    author_email: str
    co_author: str
    references: _containers.RepeatedCompositeFieldContainer[WorkspaceReference]
    def __init__(self, workspace_id: _Optional[str] = ..., base_commit: _Optional[str] = ..., remote: _Optional[_Union[_workspaces_pb2.Workspace, _Mapping]] = ..., mounts: _Optional[_Iterable[_Union[WorkspaceCopyMount, _Mapping]]] = ..., mcp_servers: _Optional[_Iterable[str]] = ..., base_ref: _Optional[str] = ..., merge_commit: _Optional[str] = ..., author_name: _Optional[str] = ..., author_email: _Optional[str] = ..., co_author: _Optional[str] = ..., references: _Optional[_Iterable[_Union[WorkspaceReference, _Mapping]]] = ...) -> None: ...

class WorkspaceReference(_message.Message):
    __slots__ = ("workspace_id", "path", "base_ref", "base_commit", "remote", "destination")
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    BASE_REF_FIELD_NUMBER: _ClassVar[int]
    BASE_COMMIT_FIELD_NUMBER: _ClassVar[int]
    REMOTE_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    workspace_id: str
    path: str
    base_ref: str
    base_commit: str
    remote: _workspaces_pb2.Workspace
    destination: str
    def __init__(self, workspace_id: _Optional[str] = ..., path: _Optional[str] = ..., base_ref: _Optional[str] = ..., base_commit: _Optional[str] = ..., remote: _Optional[_Union[_workspaces_pb2.Workspace, _Mapping]] = ..., destination: _Optional[str] = ...) -> None: ...

class WorkspaceCopyMount(_message.Message):
    __slots__ = ("volume_id", "destination", "max_bytes", "volume", "read_write")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    MAX_BYTES_FIELD_NUMBER: _ClassVar[int]
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    READ_WRITE_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    destination: str
    max_bytes: int
    volume: WorkspaceVolume
    read_write: bool
    def __init__(self, volume_id: _Optional[str] = ..., destination: _Optional[str] = ..., max_bytes: _Optional[int] = ..., volume: _Optional[_Union[WorkspaceVolume, _Mapping]] = ..., read_write: _Optional[bool] = ...) -> None: ...

class WorkspaceMountCapability(_message.Message):
    __slots__ = ("volume_id", "source", "destination_root", "credential")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_ROOT_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    destination_root: str
    credential: str
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ..., destination_root: _Optional[str] = ..., credential: _Optional[str] = ...) -> None: ...

class WorkspaceVolume(_message.Message):
    __slots__ = ("volume_id", "source", "revision", "credential")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    CREDENTIAL_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    revision: int
    credential: str
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ..., revision: _Optional[int] = ..., credential: _Optional[str] = ...) -> None: ...

class WorkspaceMountWrittenFile(_message.Message):
    __slots__ = ("key", "size", "sha256")
    KEY_FIELD_NUMBER: _ClassVar[int]
    SIZE_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    key: str
    size: int
    sha256: str
    def __init__(self, key: _Optional[str] = ..., size: _Optional[int] = ..., sha256: _Optional[str] = ...) -> None: ...

class WorkspaceMountWrite(_message.Message):
    __slots__ = ("volume_id", "destination", "status", "files", "skipped", "error_key", "error_reason", "not_attempted")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    SKIPPED_FIELD_NUMBER: _ClassVar[int]
    ERROR_KEY_FIELD_NUMBER: _ClassVar[int]
    ERROR_REASON_FIELD_NUMBER: _ClassVar[int]
    NOT_ATTEMPTED_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    destination: str
    status: WorkspaceMountWriteStatus
    files: _containers.RepeatedCompositeFieldContainer[WorkspaceMountWrittenFile]
    skipped: int
    error_key: str
    error_reason: str
    not_attempted: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, volume_id: _Optional[str] = ..., destination: _Optional[str] = ..., status: _Optional[_Union[WorkspaceMountWriteStatus, str]] = ..., files: _Optional[_Iterable[_Union[WorkspaceMountWrittenFile, _Mapping]]] = ..., skipped: _Optional[int] = ..., error_key: _Optional[str] = ..., error_reason: _Optional[str] = ..., not_attempted: _Optional[_Iterable[str]] = ...) -> None: ...

class AttemptWorkspaceMountWrites(_message.Message):
    __slots__ = ("attempt_id", "writes")
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    WRITES_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    writes: _containers.RepeatedCompositeFieldContainer[WorkspaceMountWrite]
    def __init__(self, attempt_id: _Optional[str] = ..., writes: _Optional[_Iterable[_Union[WorkspaceMountWrite, _Mapping]]] = ...) -> None: ...

class WorkspaceSourceBundle(_message.Message):
    __slots__ = ("workspace", "bundle", "commit", "minted_credentials_only")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    BUNDLE_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    MINTED_CREDENTIALS_ONLY_FIELD_NUMBER: _ClassVar[int]
    workspace: _workspaces_pb2.Workspace
    bundle: BlobReference
    commit: str
    minted_credentials_only: bool
    def __init__(self, workspace: _Optional[_Union[_workspaces_pb2.Workspace, _Mapping]] = ..., bundle: _Optional[_Union[BlobReference, _Mapping]] = ..., commit: _Optional[str] = ..., minted_credentials_only: _Optional[bool] = ...) -> None: ...

class DownloadWorkspaceSourceRequest(_message.Message):
    __slots__ = ("attempt", "merge", "reference")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    MERGE_FIELD_NUMBER: _ClassVar[int]
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    merge: bool
    reference: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., merge: _Optional[bool] = ..., reference: _Optional[str] = ...) -> None: ...

class VerifyWorkspaceOutputRemoteRequest(_message.Message):
    __slots__ = ("attempt", "commit")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    commit: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., commit: _Optional[str] = ...) -> None: ...

class VerifyWorkspaceOutputRemoteResponse(_message.Message):
    __slots__ = ("remote",)
    REMOTE_FIELD_NUMBER: _ClassVar[int]
    remote: str
    def __init__(self, remote: _Optional[str] = ...) -> None: ...

class MintWorkspaceGitAccessRequest(_message.Message):
    __slots__ = ("attempt", "merge", "permission", "landing_id", "landing_lease_token", "review_id", "reference")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    MERGE_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_FIELD_NUMBER: _ClassVar[int]
    LANDING_ID_FIELD_NUMBER: _ClassVar[int]
    LANDING_LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    REVIEW_ID_FIELD_NUMBER: _ClassVar[int]
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    merge: bool
    permission: WorkspaceGitPermission
    landing_id: str
    landing_lease_token: str
    review_id: str
    reference: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., merge: _Optional[bool] = ..., permission: _Optional[_Union[WorkspaceGitPermission, str]] = ..., landing_id: _Optional[str] = ..., landing_lease_token: _Optional[str] = ..., review_id: _Optional[str] = ..., reference: _Optional[str] = ...) -> None: ...

class WorkspaceGitGrant(_message.Message):
    __slots__ = ("workspace", "commit", "https", "ssh", "expires_at_ms", "branch")
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    HTTPS_FIELD_NUMBER: _ClassVar[int]
    SSH_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_MS_FIELD_NUMBER: _ClassVar[int]
    BRANCH_FIELD_NUMBER: _ClassVar[int]
    workspace: _workspaces_pb2.Workspace
    commit: str
    https: HttpsGitCredential
    ssh: SshGitCredential
    expires_at_ms: int
    branch: str
    def __init__(self, workspace: _Optional[_Union[_workspaces_pb2.Workspace, _Mapping]] = ..., commit: _Optional[str] = ..., https: _Optional[_Union[HttpsGitCredential, _Mapping]] = ..., ssh: _Optional[_Union[SshGitCredential, _Mapping]] = ..., expires_at_ms: _Optional[int] = ..., branch: _Optional[str] = ...) -> None: ...

class HttpsGitCredential(_message.Message):
    __slots__ = ("username", "token")
    USERNAME_FIELD_NUMBER: _ClassVar[int]
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    username: str
    token: str
    def __init__(self, username: _Optional[str] = ..., token: _Optional[str] = ...) -> None: ...

class SshGitCredential(_message.Message):
    __slots__ = ("private_key", "known_hosts")
    PRIVATE_KEY_FIELD_NUMBER: _ClassVar[int]
    KNOWN_HOSTS_FIELD_NUMBER: _ClassVar[int]
    private_key: str
    known_hosts: str
    def __init__(self, private_key: _Optional[str] = ..., known_hosts: _Optional[str] = ...) -> None: ...

class BlobReference(_message.Message):
    __slots__ = ("sha256", "byte_length")
    SHA256_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    sha256: str
    byte_length: int
    def __init__(self, sha256: _Optional[str] = ..., byte_length: _Optional[int] = ...) -> None: ...

class WorkspaceDeliveryReference(_message.Message):
    __slots__ = ("workspace_id", "delivery_id", "base_commit", "start_commit", "head_commit", "committed", "changed_files", "patch", "bundle")
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_ID_FIELD_NUMBER: _ClassVar[int]
    BASE_COMMIT_FIELD_NUMBER: _ClassVar[int]
    START_COMMIT_FIELD_NUMBER: _ClassVar[int]
    HEAD_COMMIT_FIELD_NUMBER: _ClassVar[int]
    COMMITTED_FIELD_NUMBER: _ClassVar[int]
    CHANGED_FILES_FIELD_NUMBER: _ClassVar[int]
    PATCH_FIELD_NUMBER: _ClassVar[int]
    BUNDLE_FIELD_NUMBER: _ClassVar[int]
    workspace_id: str
    delivery_id: str
    base_commit: str
    start_commit: str
    head_commit: str
    committed: bool
    changed_files: int
    patch: BlobReference
    bundle: BlobReference
    def __init__(self, workspace_id: _Optional[str] = ..., delivery_id: _Optional[str] = ..., base_commit: _Optional[str] = ..., start_commit: _Optional[str] = ..., head_commit: _Optional[str] = ..., committed: _Optional[bool] = ..., changed_files: _Optional[int] = ..., patch: _Optional[_Union[BlobReference, _Mapping]] = ..., bundle: _Optional[_Union[BlobReference, _Mapping]] = ...) -> None: ...

class WorkspaceDeliveryRequest(_message.Message):
    __slots__ = ("attempt", "delivery")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    delivery: WorkspaceDeliveryReference
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ...) -> None: ...

class WorkspaceContinuation(_message.Message):
    __slots__ = ("delivery", "holder")
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    HOLDER_FIELD_NUMBER: _ClassVar[int]
    delivery: WorkspaceDeliveryReference
    holder: BlobHolder
    def __init__(self, delivery: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ..., holder: _Optional[_Union[BlobHolder, _Mapping]] = ...) -> None: ...

class WorkspaceDownload(_message.Message):
    __slots__ = ("reference", "chunk")
    REFERENCE_FIELD_NUMBER: _ClassVar[int]
    CHUNK_FIELD_NUMBER: _ClassVar[int]
    reference: WorkspaceDeliveryReference
    chunk: bytes
    def __init__(self, reference: _Optional[_Union[WorkspaceDeliveryReference, _Mapping]] = ..., chunk: _Optional[bytes] = ...) -> None: ...

class GetReviewArtifactRequest(_message.Message):
    __slots__ = ("attempt", "review_id")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    REVIEW_ID_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    review_id: str
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., review_id: _Optional[str] = ...) -> None: ...

class HarnessPublishRequest(_message.Message):
    __slots__ = ("sequence", "text", "kind")
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    sequence: int
    text: str
    kind: RunEventKind
    def __init__(self, sequence: _Optional[int] = ..., text: _Optional[str] = ..., kind: _Optional[_Union[RunEventKind, str]] = ...) -> None: ...

class HarnessPublishTextRequest(_message.Message):
    __slots__ = ("after_sequence", "text")
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    after_sequence: int
    text: str
    def __init__(self, after_sequence: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

class HarnessPublishTextResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class PublishRunTextRequest(_message.Message):
    __slots__ = ("after_sequence", "revision", "text")
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    after_sequence: int
    revision: int
    text: str
    def __init__(self, after_sequence: _Optional[int] = ..., revision: _Optional[int] = ..., text: _Optional[str] = ...) -> None: ...

class PublishRunTextResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class HarnessCompleteRequest(_message.Message):
    __slots__ = ("result", "succeeded", "project_signal", "checkpoint", "waiting_approval_ids", "quiet")
    RESULT_FIELD_NUMBER: _ClassVar[int]
    SUCCEEDED_FIELD_NUMBER: _ClassVar[int]
    PROJECT_SIGNAL_FIELD_NUMBER: _ClassVar[int]
    CHECKPOINT_FIELD_NUMBER: _ClassVar[int]
    WAITING_APPROVAL_IDS_FIELD_NUMBER: _ClassVar[int]
    QUIET_FIELD_NUMBER: _ClassVar[int]
    result: str
    succeeded: bool
    project_signal: ProjectSignal
    checkpoint: SessionCheckpoint
    waiting_approval_ids: _containers.RepeatedScalarFieldContainer[str]
    quiet: bool
    def __init__(self, result: _Optional[str] = ..., succeeded: _Optional[bool] = ..., project_signal: _Optional[_Union[ProjectSignal, str]] = ..., checkpoint: _Optional[_Union[SessionCheckpoint, _Mapping]] = ..., waiting_approval_ids: _Optional[_Iterable[str]] = ..., quiet: _Optional[bool] = ...) -> None: ...

class HarnessCompleteResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class RunTrace(_message.Message):
    __slots__ = ("attempt_id", "backend", "volume_id", "holder_host_id", "key_prefix", "harness", "normalized", "schema_version", "step_count", "created_at_ms", "closed_at_ms", "objects", "indexed_steps", "index_partial")
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    BACKEND_FIELD_NUMBER: _ClassVar[int]
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    HOLDER_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    KEY_PREFIX_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    NORMALIZED_FIELD_NUMBER: _ClassVar[int]
    SCHEMA_VERSION_FIELD_NUMBER: _ClassVar[int]
    STEP_COUNT_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CLOSED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    OBJECTS_FIELD_NUMBER: _ClassVar[int]
    INDEXED_STEPS_FIELD_NUMBER: _ClassVar[int]
    INDEX_PARTIAL_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    backend: TraceBackend
    volume_id: str
    holder_host_id: str
    key_prefix: str
    harness: str
    normalized: bool
    schema_version: str
    step_count: int
    created_at_ms: int
    closed_at_ms: int
    objects: _containers.RepeatedCompositeFieldContainer[TraceObject]
    indexed_steps: int
    index_partial: bool
    def __init__(self, attempt_id: _Optional[str] = ..., backend: _Optional[_Union[TraceBackend, str]] = ..., volume_id: _Optional[str] = ..., holder_host_id: _Optional[str] = ..., key_prefix: _Optional[str] = ..., harness: _Optional[str] = ..., normalized: _Optional[bool] = ..., schema_version: _Optional[str] = ..., step_count: _Optional[int] = ..., created_at_ms: _Optional[int] = ..., closed_at_ms: _Optional[int] = ..., objects: _Optional[_Iterable[_Union[TraceObject, _Mapping]]] = ..., indexed_steps: _Optional[int] = ..., index_partial: _Optional[bool] = ...) -> None: ...

class TraceStore(_message.Message):
    __slots__ = ("backend", "volume_id", "search_index")
    BACKEND_FIELD_NUMBER: _ClassVar[int]
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SEARCH_INDEX_FIELD_NUMBER: _ClassVar[int]
    backend: TraceBackend
    volume_id: str
    search_index: bool
    def __init__(self, backend: _Optional[_Union[TraceBackend, str]] = ..., volume_id: _Optional[str] = ..., search_index: _Optional[bool] = ...) -> None: ...

class TraceObject(_message.Message):
    __slots__ = ("name", "segment", "byte_length", "sha256")
    NAME_FIELD_NUMBER: _ClassVar[int]
    SEGMENT_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    SHA256_FIELD_NUMBER: _ClassVar[int]
    name: str
    segment: int
    byte_length: int
    sha256: str
    def __init__(self, name: _Optional[str] = ..., segment: _Optional[int] = ..., byte_length: _Optional[int] = ..., sha256: _Optional[str] = ...) -> None: ...

class PutTraceObjectRequest(_message.Message):
    __slots__ = ("attempt", "object", "content", "part", "parts")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    OBJECT_FIELD_NUMBER: _ClassVar[int]
    CONTENT_FIELD_NUMBER: _ClassVar[int]
    PART_FIELD_NUMBER: _ClassVar[int]
    PARTS_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    object: TraceObject
    content: bytes
    part: int
    parts: int
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., object: _Optional[_Union[TraceObject, _Mapping]] = ..., content: _Optional[bytes] = ..., part: _Optional[int] = ..., parts: _Optional[int] = ...) -> None: ...

class PutTraceObjectResponse(_message.Message):
    __slots__ = ("key_prefix",)
    KEY_PREFIX_FIELD_NUMBER: _ClassVar[int]
    key_prefix: str
    def __init__(self, key_prefix: _Optional[str] = ...) -> None: ...

class CloseTraceRequest(_message.Message):
    __slots__ = ("attempt", "normalized", "schema_version", "step_count")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    NORMALIZED_FIELD_NUMBER: _ClassVar[int]
    SCHEMA_VERSION_FIELD_NUMBER: _ClassVar[int]
    STEP_COUNT_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    normalized: bool
    schema_version: str
    step_count: int
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., normalized: _Optional[bool] = ..., schema_version: _Optional[str] = ..., step_count: _Optional[int] = ...) -> None: ...

class CloseTraceResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class TraceIndexStep(_message.Message):
    __slots__ = ("trajectory_id", "step", "source", "text", "output")
    TRAJECTORY_ID_FIELD_NUMBER: _ClassVar[int]
    STEP_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    OUTPUT_FIELD_NUMBER: _ClassVar[int]
    trajectory_id: str
    step: int
    source: str
    text: str
    output: str
    def __init__(self, trajectory_id: _Optional[str] = ..., step: _Optional[int] = ..., source: _Optional[str] = ..., text: _Optional[str] = ..., output: _Optional[str] = ...) -> None: ...

class IndexTraceStepsRequest(_message.Message):
    __slots__ = ("attempt", "steps", "partial")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    PARTIAL_FIELD_NUMBER: _ClassVar[int]
    attempt: InspectAttemptRequest
    steps: _containers.RepeatedCompositeFieldContainer[TraceIndexStep]
    partial: bool
    def __init__(self, attempt: _Optional[_Union[InspectAttemptRequest, _Mapping]] = ..., steps: _Optional[_Iterable[_Union[TraceIndexStep, _Mapping]]] = ..., partial: _Optional[bool] = ...) -> None: ...

class IndexTraceStepsResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class CreateProjectRequest(_message.Message):
    __slots__ = ("operation_id", "project_id", "owner_tag_id", "outcome", "ongoing", "deadline_ms", "budget_limit_minor", "budget_currency", "runtime_actions", "notification_run_id", "instructions", "workspace")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OWNER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    ONGOING_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_MS_FIELD_NUMBER: _ClassVar[int]
    BUDGET_LIMIT_MINOR_FIELD_NUMBER: _ClassVar[int]
    BUDGET_CURRENCY_FIELD_NUMBER: _ClassVar[int]
    RUNTIME_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    NOTIFICATION_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    project_id: str
    owner_tag_id: str
    outcome: str
    ongoing: bool
    deadline_ms: int
    budget_limit_minor: int
    budget_currency: str
    runtime_actions: RuntimeActions
    notification_run_id: str
    instructions: str
    workspace: WorkspaceSpec
    def __init__(self, operation_id: _Optional[str] = ..., project_id: _Optional[str] = ..., owner_tag_id: _Optional[str] = ..., outcome: _Optional[str] = ..., ongoing: _Optional[bool] = ..., deadline_ms: _Optional[int] = ..., budget_limit_minor: _Optional[int] = ..., budget_currency: _Optional[str] = ..., runtime_actions: _Optional[_Union[RuntimeActions, _Mapping]] = ..., notification_run_id: _Optional[str] = ..., instructions: _Optional[str] = ..., workspace: _Optional[_Union[WorkspaceSpec, _Mapping]] = ...) -> None: ...

class RecoverProjectRequest(_message.Message):
    __slots__ = ("source_project_id", "successor")
    SOURCE_PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    SUCCESSOR_FIELD_NUMBER: _ClassVar[int]
    source_project_id: str
    successor: CreateProjectRequest
    def __init__(self, source_project_id: _Optional[str] = ..., successor: _Optional[_Union[CreateProjectRequest, _Mapping]] = ...) -> None: ...

class RuntimeActions(_message.Message):
    __slots__ = ("actions",)
    ACTIONS_FIELD_NUMBER: _ClassVar[int]
    actions: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, actions: _Optional[_Iterable[str]] = ...) -> None: ...

class Project(_message.Message):
    __slots__ = ("project_id", "owner_tag_id", "session_id", "outcome", "ongoing", "starting_run_id", "status", "revision", "deadline_ms", "budget_limit_minor", "budget_currency", "paused_at_ms", "reported_spend_minor", "runtime_actions", "completion_summary", "cancelled_at_ms", "cancellation_reason", "created_by", "notification_run_id", "idle_since_ms", "created_at_ms", "updated_at_ms", "closed_at_ms", "instructions", "workspace", "context_host_id")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OWNER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    ONGOING_FIELD_NUMBER: _ClassVar[int]
    STARTING_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_MS_FIELD_NUMBER: _ClassVar[int]
    BUDGET_LIMIT_MINOR_FIELD_NUMBER: _ClassVar[int]
    BUDGET_CURRENCY_FIELD_NUMBER: _ClassVar[int]
    PAUSED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    REPORTED_SPEND_MINOR_FIELD_NUMBER: _ClassVar[int]
    RUNTIME_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    COMPLETION_SUMMARY_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CANCELLATION_REASON_FIELD_NUMBER: _ClassVar[int]
    CREATED_BY_FIELD_NUMBER: _ClassVar[int]
    NOTIFICATION_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    IDLE_SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CLOSED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    owner_tag_id: str
    session_id: str
    outcome: str
    ongoing: bool
    starting_run_id: str
    status: ProjectStatus
    revision: int
    deadline_ms: int
    budget_limit_minor: int
    budget_currency: str
    paused_at_ms: int
    reported_spend_minor: int
    runtime_actions: RuntimeActions
    completion_summary: str
    cancelled_at_ms: int
    cancellation_reason: str
    created_by: str
    notification_run_id: str
    idle_since_ms: int
    created_at_ms: int
    updated_at_ms: int
    closed_at_ms: int
    instructions: str
    workspace: WorkspaceSpec
    context_host_id: str
    def __init__(self, project_id: _Optional[str] = ..., owner_tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., outcome: _Optional[str] = ..., ongoing: _Optional[bool] = ..., starting_run_id: _Optional[str] = ..., status: _Optional[_Union[ProjectStatus, str]] = ..., revision: _Optional[int] = ..., deadline_ms: _Optional[int] = ..., budget_limit_minor: _Optional[int] = ..., budget_currency: _Optional[str] = ..., paused_at_ms: _Optional[int] = ..., reported_spend_minor: _Optional[int] = ..., runtime_actions: _Optional[_Union[RuntimeActions, _Mapping]] = ..., completion_summary: _Optional[str] = ..., cancelled_at_ms: _Optional[int] = ..., cancellation_reason: _Optional[str] = ..., created_by: _Optional[str] = ..., notification_run_id: _Optional[str] = ..., idle_since_ms: _Optional[int] = ..., created_at_ms: _Optional[int] = ..., updated_at_ms: _Optional[int] = ..., closed_at_ms: _Optional[int] = ..., instructions: _Optional[str] = ..., workspace: _Optional[_Union[WorkspaceSpec, _Mapping]] = ..., context_host_id: _Optional[str] = ...) -> None: ...

class TeamWakeLimits(_message.Message):
    __slots__ = ("mutual_per_run", "per_tag_per_hour", "per_project_per_hour")
    MUTUAL_PER_RUN_FIELD_NUMBER: _ClassVar[int]
    PER_TAG_PER_HOUR_FIELD_NUMBER: _ClassVar[int]
    PER_PROJECT_PER_HOUR_FIELD_NUMBER: _ClassVar[int]
    mutual_per_run: int
    per_tag_per_hour: int
    per_project_per_hour: int
    def __init__(self, mutual_per_run: _Optional[int] = ..., per_tag_per_hour: _Optional[int] = ..., per_project_per_hour: _Optional[int] = ...) -> None: ...

class Team(_message.Message):
    __slots__ = ("team_id", "name", "member_tag_ids", "revision", "created_at_ms", "updated_at_ms", "wake_limits", "halted_at_ms", "parent", "lead", "member_users", "resource_set_ids")
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MEMBER_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    WAKE_LIMITS_FIELD_NUMBER: _ClassVar[int]
    HALTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    MEMBER_USERS_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_SET_IDS_FIELD_NUMBER: _ClassVar[int]
    team_id: str
    name: str
    member_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    revision: int
    created_at_ms: int
    updated_at_ms: int
    wake_limits: TeamWakeLimits
    halted_at_ms: int
    parent: str
    lead: str
    member_users: _containers.RepeatedScalarFieldContainer[str]
    resource_set_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, team_id: _Optional[str] = ..., name: _Optional[str] = ..., member_tag_ids: _Optional[_Iterable[str]] = ..., revision: _Optional[int] = ..., created_at_ms: _Optional[int] = ..., updated_at_ms: _Optional[int] = ..., wake_limits: _Optional[_Union[TeamWakeLimits, _Mapping]] = ..., halted_at_ms: _Optional[int] = ..., parent: _Optional[str] = ..., lead: _Optional[str] = ..., member_users: _Optional[_Iterable[str]] = ..., resource_set_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class CreateTeamRequest(_message.Message):
    __slots__ = ("operation_id", "team_id", "name", "member_tag_ids", "wake_limits", "parent", "lead", "member_users", "resource_set_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MEMBER_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    WAKE_LIMITS_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    MEMBER_USERS_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_SET_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    team_id: str
    name: str
    member_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    wake_limits: TeamWakeLimits
    parent: str
    lead: str
    member_users: _containers.RepeatedScalarFieldContainer[str]
    resource_set_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., team_id: _Optional[str] = ..., name: _Optional[str] = ..., member_tag_ids: _Optional[_Iterable[str]] = ..., wake_limits: _Optional[_Union[TeamWakeLimits, _Mapping]] = ..., parent: _Optional[str] = ..., lead: _Optional[str] = ..., member_users: _Optional[_Iterable[str]] = ..., resource_set_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class GetTeamRequest(_message.Message):
    __slots__ = ("team",)
    TEAM_FIELD_NUMBER: _ClassVar[int]
    team: str
    def __init__(self, team: _Optional[str] = ...) -> None: ...

class ListTeamsRequest(_message.Message):
    __slots__ = ("member_tag_id", "limit", "cursor")
    MEMBER_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    member_tag_id: str
    limit: int
    cursor: str
    def __init__(self, member_tag_id: _Optional[str] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListTeamsResponse(_message.Message):
    __slots__ = ("teams", "next_cursor")
    TEAMS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    teams: _containers.RepeatedCompositeFieldContainer[Team]
    next_cursor: str
    def __init__(self, teams: _Optional[_Iterable[_Union[Team, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class TeamMembers(_message.Message):
    __slots__ = ("tag_ids",)
    TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    tag_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, tag_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class TeamUsers(_message.Message):
    __slots__ = ("names",)
    NAMES_FIELD_NUMBER: _ClassVar[int]
    names: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, names: _Optional[_Iterable[str]] = ...) -> None: ...

class UpdateTeamRequest(_message.Message):
    __slots__ = ("operation_id", "team", "expected_revision", "name", "members", "wake_limits", "halted", "parent", "lead", "member_users", "resource_sets")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    MEMBERS_FIELD_NUMBER: _ClassVar[int]
    WAKE_LIMITS_FIELD_NUMBER: _ClassVar[int]
    HALTED_FIELD_NUMBER: _ClassVar[int]
    PARENT_FIELD_NUMBER: _ClassVar[int]
    LEAD_FIELD_NUMBER: _ClassVar[int]
    MEMBER_USERS_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_SETS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    team: str
    expected_revision: int
    name: str
    members: TeamMembers
    wake_limits: TeamWakeLimits
    halted: bool
    parent: str
    lead: str
    member_users: TeamUsers
    resource_sets: PolicySetReferences
    def __init__(self, operation_id: _Optional[str] = ..., team: _Optional[str] = ..., expected_revision: _Optional[int] = ..., name: _Optional[str] = ..., members: _Optional[_Union[TeamMembers, _Mapping]] = ..., wake_limits: _Optional[_Union[TeamWakeLimits, _Mapping]] = ..., halted: _Optional[bool] = ..., parent: _Optional[str] = ..., lead: _Optional[str] = ..., member_users: _Optional[_Union[TeamUsers, _Mapping]] = ..., resource_sets: _Optional[_Union[PolicySetReferences, _Mapping]] = ...) -> None: ...

class DeleteTeamRequest(_message.Message):
    __slots__ = ("operation_id", "team", "dry_run")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    team: str
    dry_run: bool
    def __init__(self, operation_id: _Optional[str] = ..., team: _Optional[str] = ..., dry_run: _Optional[bool] = ...) -> None: ...

class WorkstreamPost(_message.Message):
    __slots__ = ("post_id", "team_id", "author_tag_id", "to_tag_ids", "body", "source_run_id", "sequence", "created_at_ms")
    POST_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    AUTHOR_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    TO_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    SOURCE_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    post_id: str
    team_id: str
    author_tag_id: str
    to_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    body: str
    source_run_id: str
    sequence: int
    created_at_ms: int
    def __init__(self, post_id: _Optional[str] = ..., team_id: _Optional[str] = ..., author_tag_id: _Optional[str] = ..., to_tag_ids: _Optional[_Iterable[str]] = ..., body: _Optional[str] = ..., source_run_id: _Optional[str] = ..., sequence: _Optional[int] = ..., created_at_ms: _Optional[int] = ...) -> None: ...

class ListWorkstreamPostsRequest(_message.Message):
    __slots__ = ("team", "after_sequence", "limit", "cursor")
    TEAM_FIELD_NUMBER: _ClassVar[int]
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    team: str
    after_sequence: int
    limit: int
    cursor: str
    def __init__(self, team: _Optional[str] = ..., after_sequence: _Optional[int] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ListWorkstreamPostsResponse(_message.Message):
    __slots__ = ("posts", "next_cursor")
    POSTS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    posts: _containers.RepeatedCompositeFieldContainer[WorkstreamPost]
    next_cursor: str
    def __init__(self, posts: _Optional[_Iterable[_Union[WorkstreamPost, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class ReadAttemptWorkstreamRequest(_message.Message):
    __slots__ = ("after_sequence", "limit", "cursor")
    AFTER_SEQUENCE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    CURSOR_FIELD_NUMBER: _ClassVar[int]
    after_sequence: int
    limit: int
    cursor: str
    def __init__(self, after_sequence: _Optional[int] = ..., limit: _Optional[int] = ..., cursor: _Optional[str] = ...) -> None: ...

class ReadAttemptWorkstreamResponse(_message.Message):
    __slots__ = ("team", "page")
    TEAM_FIELD_NUMBER: _ClassVar[int]
    PAGE_FIELD_NUMBER: _ClassVar[int]
    team: Team
    page: ListWorkstreamPostsResponse
    def __init__(self, team: _Optional[_Union[Team, _Mapping]] = ..., page: _Optional[_Union[ListWorkstreamPostsResponse, _Mapping]] = ...) -> None: ...

class PostAttemptWorkstreamRequest(_message.Message):
    __slots__ = ("operation_id", "body", "to_tag_ids")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    TO_TAG_IDS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    body: str
    to_tag_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., body: _Optional[str] = ..., to_tag_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class PostAttemptWorkstreamResponse(_message.Message):
    __slots__ = ("post", "duplicate", "approval")
    POST_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    post: WorkstreamPost
    duplicate: bool
    approval: Approval
    def __init__(self, post: _Optional[_Union[WorkstreamPost, _Mapping]] = ..., duplicate: _Optional[bool] = ..., approval: _Optional[_Union[Approval, _Mapping]] = ...) -> None: ...

class GetProjectRequest(_message.Message):
    __slots__ = ("project_id",)
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    def __init__(self, project_id: _Optional[str] = ...) -> None: ...

class ListProjectsRequest(_message.Message):
    __slots__ = ("limit", "after_id")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    AFTER_ID_FIELD_NUMBER: _ClassVar[int]
    limit: int
    after_id: str
    def __init__(self, limit: _Optional[int] = ..., after_id: _Optional[str] = ...) -> None: ...

class ListProjectsResponse(_message.Message):
    __slots__ = ("projects", "next_cursor")
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    NEXT_CURSOR_FIELD_NUMBER: _ClassVar[int]
    projects: _containers.RepeatedCompositeFieldContainer[Project]
    next_cursor: str
    def __init__(self, projects: _Optional[_Iterable[_Union[Project, _Mapping]]] = ..., next_cursor: _Optional[str] = ...) -> None: ...

class ListProjectCommitReviewsRequest(_message.Message):
    __slots__ = ("project_id", "limit", "before_order")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    limit: int
    before_order: int
    def __init__(self, project_id: _Optional[str] = ..., limit: _Optional[int] = ..., before_order: _Optional[int] = ...) -> None: ...

class ListProjectCommitReviewsResponse(_message.Message):
    __slots__ = ("reviews", "next_before_order")
    REVIEWS_FIELD_NUMBER: _ClassVar[int]
    NEXT_BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    reviews: _containers.RepeatedCompositeFieldContainer[CommitReview]
    next_before_order: int
    def __init__(self, reviews: _Optional[_Iterable[_Union[CommitReview, _Mapping]]] = ..., next_before_order: _Optional[int] = ...) -> None: ...

class SetProjectLimitsRequest(_message.Message):
    __slots__ = ("project_id", "operation_id", "deadline_ms", "clear_deadline", "budget_limit_minor", "budget_currency", "clear_budget", "expected_revision")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_MS_FIELD_NUMBER: _ClassVar[int]
    CLEAR_DEADLINE_FIELD_NUMBER: _ClassVar[int]
    BUDGET_LIMIT_MINOR_FIELD_NUMBER: _ClassVar[int]
    BUDGET_CURRENCY_FIELD_NUMBER: _ClassVar[int]
    CLEAR_BUDGET_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    operation_id: str
    deadline_ms: int
    clear_deadline: bool
    budget_limit_minor: int
    budget_currency: str
    clear_budget: bool
    expected_revision: int
    def __init__(self, project_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., deadline_ms: _Optional[int] = ..., clear_deadline: _Optional[bool] = ..., budget_limit_minor: _Optional[int] = ..., budget_currency: _Optional[str] = ..., clear_budget: _Optional[bool] = ..., expected_revision: _Optional[int] = ...) -> None: ...

class SetProjectRuntimeActionsRequest(_message.Message):
    __slots__ = ("project_id", "operation_id", "expected_revision", "runtime_actions")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    RUNTIME_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    operation_id: str
    expected_revision: int
    runtime_actions: RuntimeActions
    def __init__(self, project_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., expected_revision: _Optional[int] = ..., runtime_actions: _Optional[_Union[RuntimeActions, _Mapping]] = ...) -> None: ...

class SetProjectInstructionsRequest(_message.Message):
    __slots__ = ("project_id", "operation_id", "expected_revision", "instructions")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    operation_id: str
    expected_revision: int
    instructions: str
    def __init__(self, project_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., expected_revision: _Optional[int] = ..., instructions: _Optional[str] = ...) -> None: ...

class ProjectTask(_message.Message):
    __slots__ = ("project_id", "number", "title", "state", "owner_session_id", "note", "position", "updated_at_ms", "revision", "holder_session_ids")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    OWNER_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    POSITION_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    HOLDER_SESSION_IDS_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    number: int
    title: str
    state: ProjectTaskState
    owner_session_id: str
    note: str
    position: int
    updated_at_ms: int
    revision: int
    holder_session_ids: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, project_id: _Optional[str] = ..., number: _Optional[int] = ..., title: _Optional[str] = ..., state: _Optional[_Union[ProjectTaskState, str]] = ..., owner_session_id: _Optional[str] = ..., note: _Optional[str] = ..., position: _Optional[int] = ..., updated_at_ms: _Optional[int] = ..., revision: _Optional[int] = ..., holder_session_ids: _Optional[_Iterable[str]] = ...) -> None: ...

class ListProjectTasksRequest(_message.Message):
    __slots__ = ("project_id", "include_done")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_DONE_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    include_done: bool
    def __init__(self, project_id: _Optional[str] = ..., include_done: _Optional[bool] = ...) -> None: ...

class ListProjectTasksResponse(_message.Message):
    __slots__ = ("tasks", "done")
    TASKS_FIELD_NUMBER: _ClassVar[int]
    DONE_FIELD_NUMBER: _ClassVar[int]
    tasks: _containers.RepeatedCompositeFieldContainer[ProjectTask]
    done: int
    def __init__(self, tasks: _Optional[_Iterable[_Union[ProjectTask, _Mapping]]] = ..., done: _Optional[int] = ...) -> None: ...

class CreateProjectTaskRequest(_message.Message):
    __slots__ = ("project_id", "title", "note", "position")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    POSITION_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    title: str
    note: str
    position: int
    def __init__(self, project_id: _Optional[str] = ..., title: _Optional[str] = ..., note: _Optional[str] = ..., position: _Optional[int] = ...) -> None: ...

class UpdateProjectTaskRequest(_message.Message):
    __slots__ = ("project_id", "number", "title", "state", "note", "position", "expected_revision")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    POSITION_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    number: int
    title: str
    state: ProjectTaskState
    note: str
    position: int
    expected_revision: int
    def __init__(self, project_id: _Optional[str] = ..., number: _Optional[int] = ..., title: _Optional[str] = ..., state: _Optional[_Union[ProjectTaskState, str]] = ..., note: _Optional[str] = ..., position: _Optional[int] = ..., expected_revision: _Optional[int] = ...) -> None: ...

class UpdateProjectTaskResponse(_message.Message):
    __slots__ = ("task", "wake")
    TASK_FIELD_NUMBER: _ClassVar[int]
    WAKE_FIELD_NUMBER: _ClassVar[int]
    task: ProjectTask
    wake: str
    def __init__(self, task: _Optional[_Union[ProjectTask, _Mapping]] = ..., wake: _Optional[str] = ...) -> None: ...

class ClaimProjectTaskRequest(_message.Message):
    __slots__ = ("number", "expected_revision")
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    number: int
    expected_revision: int
    def __init__(self, number: _Optional[int] = ..., expected_revision: _Optional[int] = ...) -> None: ...

class ProjectActionRequest(_message.Message):
    __slots__ = ("project_id", "operation_id", "reason")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    operation_id: str
    reason: str
    def __init__(self, project_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., reason: _Optional[str] = ...) -> None: ...

class ReviewProjectRequest(_message.Message):
    __slots__ = ("project_id", "operation_id", "approved", "feedback")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    APPROVED_FIELD_NUMBER: _ClassVar[int]
    FEEDBACK_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    operation_id: str
    approved: bool
    feedback: str
    def __init__(self, project_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., approved: _Optional[bool] = ..., feedback: _Optional[str] = ...) -> None: ...

class CompleteProjectRequest(_message.Message):
    __slots__ = ("project_id", "operation_id", "summary", "expected_revision", "override_reason")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    OVERRIDE_REASON_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    operation_id: str
    summary: str
    expected_revision: int
    override_reason: str
    def __init__(self, project_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., summary: _Optional[str] = ..., expected_revision: _Optional[int] = ..., override_reason: _Optional[str] = ...) -> None: ...

class ReplyDestination(_message.Message):
    __slots__ = ("conversation_id", "thread_id")
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    THREAD_ID_FIELD_NUMBER: _ClassVar[int]
    conversation_id: str
    thread_id: str
    def __init__(self, conversation_id: _Optional[str] = ..., thread_id: _Optional[str] = ...) -> None: ...

class AcceptEventRequest(_message.Message):
    __slots__ = ("account_id", "event_id", "tag_id", "session_id", "prompt", "destination", "requested_execution")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    REQUESTED_EXECUTION_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    event_id: str
    tag_id: str
    session_id: str
    prompt: str
    destination: ReplyDestination
    requested_execution: ExecutionSelection
    def __init__(self, account_id: _Optional[str] = ..., event_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., prompt: _Optional[str] = ..., destination: _Optional[_Union[ReplyDestination, _Mapping]] = ..., requested_execution: _Optional[_Union[ExecutionSelection, _Mapping]] = ...) -> None: ...

class AcceptSlackEventRequest(_message.Message):
    __slots__ = ("account_id", "event_id", "team_id", "channel_id", "message_ts", "thread_ts", "prompt", "mention_tag_id", "actor_id")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_ID_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_TS_FIELD_NUMBER: _ClassVar[int]
    THREAD_TS_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    MENTION_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    ACTOR_ID_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    event_id: str
    team_id: str
    channel_id: str
    message_ts: str
    thread_ts: str
    prompt: str
    mention_tag_id: str
    actor_id: str
    def __init__(self, account_id: _Optional[str] = ..., event_id: _Optional[str] = ..., team_id: _Optional[str] = ..., channel_id: _Optional[str] = ..., message_ts: _Optional[str] = ..., thread_ts: _Optional[str] = ..., prompt: _Optional[str] = ..., mention_tag_id: _Optional[str] = ..., actor_id: _Optional[str] = ...) -> None: ...

class AcceptSlackEventResponse(_message.Message):
    __slots__ = ("run",)
    RUN_FIELD_NUMBER: _ClassVar[int]
    run: Run
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ...) -> None: ...

class AcceptGithubEventRequest(_message.Message):
    __slots__ = ("account_id", "delivery_id", "repository_id", "repository", "number", "source_id", "kind", "action", "prompt", "tag_id", "is_pull_request")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_ID_FIELD_NUMBER: _ClassVar[int]
    REPOSITORY_ID_FIELD_NUMBER: _ClassVar[int]
    REPOSITORY_FIELD_NUMBER: _ClassVar[int]
    NUMBER_FIELD_NUMBER: _ClassVar[int]
    SOURCE_ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    IS_PULL_REQUEST_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    delivery_id: str
    repository_id: int
    repository: str
    number: int
    source_id: int
    kind: GithubEventKind
    action: GithubEventAction
    prompt: str
    tag_id: str
    is_pull_request: bool
    def __init__(self, account_id: _Optional[str] = ..., delivery_id: _Optional[str] = ..., repository_id: _Optional[int] = ..., repository: _Optional[str] = ..., number: _Optional[int] = ..., source_id: _Optional[int] = ..., kind: _Optional[_Union[GithubEventKind, str]] = ..., action: _Optional[_Union[GithubEventAction, str]] = ..., prompt: _Optional[str] = ..., tag_id: _Optional[str] = ..., is_pull_request: _Optional[bool] = ...) -> None: ...

class AcceptGithubEventResponse(_message.Message):
    __slots__ = ("run",)
    RUN_FIELD_NUMBER: _ClassVar[int]
    run: Run
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ...) -> None: ...

class AcceptLinearEventRequest(_message.Message):
    __slots__ = ("account_id", "delivery_id", "workspace_id", "team_id", "issue_id", "source_id", "kind", "action", "prompt", "tag_id")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_ID_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    ISSUE_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_ID_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    delivery_id: str
    workspace_id: str
    team_id: str
    issue_id: str
    source_id: str
    kind: LinearEventKind
    action: LinearEventAction
    prompt: str
    tag_id: str
    def __init__(self, account_id: _Optional[str] = ..., delivery_id: _Optional[str] = ..., workspace_id: _Optional[str] = ..., team_id: _Optional[str] = ..., issue_id: _Optional[str] = ..., source_id: _Optional[str] = ..., kind: _Optional[_Union[LinearEventKind, str]] = ..., action: _Optional[_Union[LinearEventAction, str]] = ..., prompt: _Optional[str] = ..., tag_id: _Optional[str] = ...) -> None: ...

class AcceptLinearEventResponse(_message.Message):
    __slots__ = ("run",)
    RUN_FIELD_NUMBER: _ClassVar[int]
    run: Run
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ...) -> None: ...

class AcceptLarkEventRequest(_message.Message):
    __slots__ = ("account_id", "domain", "app_id", "tenant_key", "event_id", "chat_id", "message_id", "root_message_id", "actor_id", "prompt", "mention_tag_id", "direct")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    DOMAIN_FIELD_NUMBER: _ClassVar[int]
    APP_ID_FIELD_NUMBER: _ClassVar[int]
    TENANT_KEY_FIELD_NUMBER: _ClassVar[int]
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    CHAT_ID_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    ROOT_MESSAGE_ID_FIELD_NUMBER: _ClassVar[int]
    ACTOR_ID_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    MENTION_TAG_ID_FIELD_NUMBER: _ClassVar[int]
    DIRECT_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    domain: LarkDomain
    app_id: str
    tenant_key: str
    event_id: str
    chat_id: str
    message_id: str
    root_message_id: str
    actor_id: str
    prompt: str
    mention_tag_id: str
    direct: bool
    def __init__(self, account_id: _Optional[str] = ..., domain: _Optional[_Union[LarkDomain, str]] = ..., app_id: _Optional[str] = ..., tenant_key: _Optional[str] = ..., event_id: _Optional[str] = ..., chat_id: _Optional[str] = ..., message_id: _Optional[str] = ..., root_message_id: _Optional[str] = ..., actor_id: _Optional[str] = ..., prompt: _Optional[str] = ..., mention_tag_id: _Optional[str] = ..., direct: _Optional[bool] = ...) -> None: ...

class AcceptLarkEventResponse(_message.Message):
    __slots__ = ("run",)
    RUN_FIELD_NUMBER: _ClassVar[int]
    run: Run
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ...) -> None: ...

class AcceptMicrosoftTeamsActivityRequest(_message.Message):
    __slots__ = ("account_id", "app_id", "tenant_id", "team_id", "channel_id", "conversation_id", "activity_id", "root_activity_id", "actor_id", "service_url", "prompt", "tag_id")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    APP_ID_FIELD_NUMBER: _ClassVar[int]
    TENANT_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_ID_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    ACTIVITY_ID_FIELD_NUMBER: _ClassVar[int]
    ROOT_ACTIVITY_ID_FIELD_NUMBER: _ClassVar[int]
    ACTOR_ID_FIELD_NUMBER: _ClassVar[int]
    SERVICE_URL_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    app_id: str
    tenant_id: str
    team_id: str
    channel_id: str
    conversation_id: str
    activity_id: str
    root_activity_id: str
    actor_id: str
    service_url: str
    prompt: str
    tag_id: str
    def __init__(self, account_id: _Optional[str] = ..., app_id: _Optional[str] = ..., tenant_id: _Optional[str] = ..., team_id: _Optional[str] = ..., channel_id: _Optional[str] = ..., conversation_id: _Optional[str] = ..., activity_id: _Optional[str] = ..., root_activity_id: _Optional[str] = ..., actor_id: _Optional[str] = ..., service_url: _Optional[str] = ..., prompt: _Optional[str] = ..., tag_id: _Optional[str] = ...) -> None: ...

class AcceptMicrosoftTeamsActivityResponse(_message.Message):
    __slots__ = ("run",)
    RUN_FIELD_NUMBER: _ClassVar[int]
    run: Run
    def __init__(self, run: _Optional[_Union[Run, _Mapping]] = ...) -> None: ...

class GetMicrosoftTeamsReplyRouteRequest(_message.Message):
    __slots__ = ("reply_id", "lease_token")
    REPLY_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    reply_id: str
    lease_token: str
    def __init__(self, reply_id: _Optional[str] = ..., lease_token: _Optional[str] = ...) -> None: ...

class MicrosoftTeamsReplyRoute(_message.Message):
    __slots__ = ("service_url", "conversation_id", "root_activity_id", "app_id", "tenant_id", "team_id", "channel_id")
    SERVICE_URL_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_ID_FIELD_NUMBER: _ClassVar[int]
    ROOT_ACTIVITY_ID_FIELD_NUMBER: _ClassVar[int]
    APP_ID_FIELD_NUMBER: _ClassVar[int]
    TENANT_ID_FIELD_NUMBER: _ClassVar[int]
    TEAM_ID_FIELD_NUMBER: _ClassVar[int]
    CHANNEL_ID_FIELD_NUMBER: _ClassVar[int]
    service_url: str
    conversation_id: str
    root_activity_id: str
    app_id: str
    tenant_id: str
    team_id: str
    channel_id: str
    def __init__(self, service_url: _Optional[str] = ..., conversation_id: _Optional[str] = ..., root_activity_id: _Optional[str] = ..., app_id: _Optional[str] = ..., tenant_id: _Optional[str] = ..., team_id: _Optional[str] = ..., channel_id: _Optional[str] = ...) -> None: ...

class Reply(_message.Message):
    __slots__ = ("reply_id", "run_id", "account_id", "destination", "text", "state", "provider_receipt", "result_card", "replace_provider_receipt")
    REPLY_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_RECEIPT_FIELD_NUMBER: _ClassVar[int]
    RESULT_CARD_FIELD_NUMBER: _ClassVar[int]
    REPLACE_PROVIDER_RECEIPT_FIELD_NUMBER: _ClassVar[int]
    reply_id: str
    run_id: str
    account_id: str
    destination: ReplyDestination
    text: str
    state: ReplyState
    provider_receipt: str
    result_card: ReplyResultCard
    replace_provider_receipt: str
    def __init__(self, reply_id: _Optional[str] = ..., run_id: _Optional[str] = ..., account_id: _Optional[str] = ..., destination: _Optional[_Union[ReplyDestination, _Mapping]] = ..., text: _Optional[str] = ..., state: _Optional[_Union[ReplyState, str]] = ..., provider_receipt: _Optional[str] = ..., result_card: _Optional[_Union[ReplyResultCard, _Mapping]] = ..., replace_provider_receipt: _Optional[str] = ...) -> None: ...

class ReplyResultCard(_message.Message):
    __slots__ = ("branch", "pull_request_url")
    BRANCH_FIELD_NUMBER: _ClassVar[int]
    PULL_REQUEST_URL_FIELD_NUMBER: _ClassVar[int]
    branch: str
    pull_request_url: str
    def __init__(self, branch: _Optional[str] = ..., pull_request_url: _Optional[str] = ...) -> None: ...

class ClaimReplyRequest(_message.Message):
    __slots__ = ("operation_id", "wait_ms", "connector_lease_token")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    CONNECTOR_LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    wait_ms: int
    connector_lease_token: str
    def __init__(self, operation_id: _Optional[str] = ..., wait_ms: _Optional[int] = ..., connector_lease_token: _Optional[str] = ...) -> None: ...

class ClaimReplyResponse(_message.Message):
    __slots__ = ("reply", "lease_token")
    REPLY_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    reply: Reply
    lease_token: str
    def __init__(self, reply: _Optional[_Union[Reply, _Mapping]] = ..., lease_token: _Optional[str] = ...) -> None: ...

class SettleReplyRequest(_message.Message):
    __slots__ = ("reply_id", "lease_token", "state", "provider_receipt")
    REPLY_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_RECEIPT_FIELD_NUMBER: _ClassVar[int]
    reply_id: str
    lease_token: str
    state: ReplyState
    provider_receipt: str
    def __init__(self, reply_id: _Optional[str] = ..., lease_token: _Optional[str] = ..., state: _Optional[_Union[ReplyState, str]] = ..., provider_receipt: _Optional[str] = ...) -> None: ...

class RenewReplyRequest(_message.Message):
    __slots__ = ("reply_id", "lease_token")
    REPLY_ID_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    reply_id: str
    lease_token: str
    def __init__(self, reply_id: _Optional[str] = ..., lease_token: _Optional[str] = ...) -> None: ...

class ReplyLease(_message.Message):
    __slots__ = ("valid_for_ms",)
    VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    valid_for_ms: int
    def __init__(self, valid_for_ms: _Optional[int] = ...) -> None: ...

class GetReplyDeliveryRequest(_message.Message):
    __slots__ = ("reply_id",)
    REPLY_ID_FIELD_NUMBER: _ClassVar[int]
    reply_id: str
    def __init__(self, reply_id: _Optional[str] = ...) -> None: ...

class ReplyDeliveryAudit(_message.Message):
    __slots__ = ("kind", "principal", "evidence", "recorded_at_ms", "state", "provider_receipt")
    KIND_FIELD_NUMBER: _ClassVar[int]
    PRINCIPAL_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    RECORDED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_RECEIPT_FIELD_NUMBER: _ClassVar[int]
    kind: str
    principal: str
    evidence: str
    recorded_at_ms: int
    state: ReplyState
    provider_receipt: str
    def __init__(self, kind: _Optional[str] = ..., principal: _Optional[str] = ..., evidence: _Optional[str] = ..., recorded_at_ms: _Optional[int] = ..., state: _Optional[_Union[ReplyState, str]] = ..., provider_receipt: _Optional[str] = ...) -> None: ...

class ReplyDelivery(_message.Message):
    __slots__ = ("reply", "lease_expires_at_ms", "audit")
    REPLY_FIELD_NUMBER: _ClassVar[int]
    LEASE_EXPIRES_AT_MS_FIELD_NUMBER: _ClassVar[int]
    AUDIT_FIELD_NUMBER: _ClassVar[int]
    reply: Reply
    lease_expires_at_ms: int
    audit: _containers.RepeatedCompositeFieldContainer[ReplyDeliveryAudit]
    def __init__(self, reply: _Optional[_Union[Reply, _Mapping]] = ..., lease_expires_at_ms: _Optional[int] = ..., audit: _Optional[_Iterable[_Union[ReplyDeliveryAudit, _Mapping]]] = ...) -> None: ...

class ListReplyDeliveriesRequest(_message.Message):
    __slots__ = ("account_id", "state", "limit", "before_order")
    ACCOUNT_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    account_id: str
    state: ReplyState
    limit: int
    before_order: int
    def __init__(self, account_id: _Optional[str] = ..., state: _Optional[_Union[ReplyState, str]] = ..., limit: _Optional[int] = ..., before_order: _Optional[int] = ...) -> None: ...

class ListReplyDeliveriesResponse(_message.Message):
    __slots__ = ("deliveries", "next_before_order")
    DELIVERIES_FIELD_NUMBER: _ClassVar[int]
    NEXT_BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    deliveries: _containers.RepeatedCompositeFieldContainer[ReplyDelivery]
    next_before_order: int
    def __init__(self, deliveries: _Optional[_Iterable[_Union[ReplyDelivery, _Mapping]]] = ..., next_before_order: _Optional[int] = ...) -> None: ...

class ResolveReplyRequest(_message.Message):
    __slots__ = ("reply_id", "operation_id", "state", "provider_receipt", "evidence")
    REPLY_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_RECEIPT_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    reply_id: str
    operation_id: str
    state: ReplyState
    provider_receipt: str
    evidence: str
    def __init__(self, reply_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., state: _Optional[_Union[ReplyState, str]] = ..., provider_receipt: _Optional[str] = ..., evidence: _Optional[str] = ...) -> None: ...

class ClaimConnectorRequest(_message.Message):
    __slots__ = ("owner_id",)
    OWNER_ID_FIELD_NUMBER: _ClassVar[int]
    owner_id: str
    def __init__(self, owner_id: _Optional[str] = ...) -> None: ...

class RenewConnectorRequest(_message.Message):
    __slots__ = ("lease_token",)
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    lease_token: str
    def __init__(self, lease_token: _Optional[str] = ...) -> None: ...

class ReleaseConnectorRequest(_message.Message):
    __slots__ = ("lease_token",)
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    lease_token: str
    def __init__(self, lease_token: _Optional[str] = ...) -> None: ...

class ReleaseConnectorResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class ConnectorLease(_message.Message):
    __slots__ = ("granted", "lease_token", "fence", "valid_for_ms", "retry_after_ms")
    GRANTED_FIELD_NUMBER: _ClassVar[int]
    LEASE_TOKEN_FIELD_NUMBER: _ClassVar[int]
    FENCE_FIELD_NUMBER: _ClassVar[int]
    VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    RETRY_AFTER_MS_FIELD_NUMBER: _ClassVar[int]
    granted: bool
    lease_token: str
    fence: int
    valid_for_ms: int
    retry_after_ms: int
    def __init__(self, granted: _Optional[bool] = ..., lease_token: _Optional[str] = ..., fence: _Optional[int] = ..., valid_for_ms: _Optional[int] = ..., retry_after_ms: _Optional[int] = ...) -> None: ...

class DelegateProjectRequest(_message.Message):
    __slots__ = ("operation_id", "project_id", "tag_id", "statement", "budget_minor")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    STATEMENT_FIELD_NUMBER: _ClassVar[int]
    BUDGET_MINOR_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    project_id: str
    tag_id: str
    statement: str
    budget_minor: int
    def __init__(self, operation_id: _Optional[str] = ..., project_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., statement: _Optional[str] = ..., budget_minor: _Optional[int] = ...) -> None: ...

class DecideDelegationRequest(_message.Message):
    __slots__ = ("operation_id", "delegation_id", "approve", "reason", "preauthorize_minor")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DELEGATION_ID_FIELD_NUMBER: _ClassVar[int]
    APPROVE_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    PREAUTHORIZE_MINOR_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    delegation_id: str
    approve: bool
    reason: str
    preauthorize_minor: int
    def __init__(self, operation_id: _Optional[str] = ..., delegation_id: _Optional[str] = ..., approve: _Optional[bool] = ..., reason: _Optional[str] = ..., preauthorize_minor: _Optional[int] = ...) -> None: ...

class ProjectDelegation(_message.Message):
    __slots__ = ("delegation_id", "project_id", "tag_id", "statement", "budget_minor", "state", "child_project_id", "reason")
    DELEGATION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    STATEMENT_FIELD_NUMBER: _ClassVar[int]
    BUDGET_MINOR_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    CHILD_PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    delegation_id: str
    project_id: str
    tag_id: str
    statement: str
    budget_minor: int
    state: str
    child_project_id: str
    reason: str
    def __init__(self, delegation_id: _Optional[str] = ..., project_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., statement: _Optional[str] = ..., budget_minor: _Optional[int] = ..., state: _Optional[str] = ..., child_project_id: _Optional[str] = ..., reason: _Optional[str] = ...) -> None: ...

class ListDelegationsRequest(_message.Message):
    __slots__ = ("project_id",)
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    def __init__(self, project_id: _Optional[str] = ...) -> None: ...

class ListDelegationsResponse(_message.Message):
    __slots__ = ("delegations",)
    DELEGATIONS_FIELD_NUMBER: _ClassVar[int]
    delegations: _containers.RepeatedCompositeFieldContainer[ProjectDelegation]
    def __init__(self, delegations: _Optional[_Iterable[_Union[ProjectDelegation, _Mapping]]] = ...) -> None: ...
