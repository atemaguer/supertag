from . import runtime_pb2 as _runtime_pb2
from . import spend_pb2 as _spend_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class GetMetricsRequest(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class MetricSnapshot(_message.Message):
    __slots__ = ("captured_at_ms", "resources", "runs", "usage", "scheduling", "mailbox", "reply_delivery", "recovery", "admission", "maintenance")
    CAPTURED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    RESOURCES_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    USAGE_FIELD_NUMBER: _ClassVar[int]
    SCHEDULING_FIELD_NUMBER: _ClassVar[int]
    MAILBOX_FIELD_NUMBER: _ClassVar[int]
    REPLY_DELIVERY_FIELD_NUMBER: _ClassVar[int]
    RECOVERY_FIELD_NUMBER: _ClassVar[int]
    ADMISSION_FIELD_NUMBER: _ClassVar[int]
    MAINTENANCE_FIELD_NUMBER: _ClassVar[int]
    captured_at_ms: int
    resources: MetricResources
    runs: MetricRunCounts
    usage: MetricUsage
    scheduling: MetricScheduling
    mailbox: MetricBacklog
    reply_delivery: MetricReplyDelivery
    recovery: MetricRecovery
    admission: MetricAdmission
    maintenance: MetricMaintenance
    def __init__(self, captured_at_ms: _Optional[int] = ..., resources: _Optional[_Union[MetricResources, _Mapping]] = ..., runs: _Optional[_Union[MetricRunCounts, _Mapping]] = ..., usage: _Optional[_Union[MetricUsage, _Mapping]] = ..., scheduling: _Optional[_Union[MetricScheduling, _Mapping]] = ..., mailbox: _Optional[_Union[MetricBacklog, _Mapping]] = ..., reply_delivery: _Optional[_Union[MetricReplyDelivery, _Mapping]] = ..., recovery: _Optional[_Union[MetricRecovery, _Mapping]] = ..., admission: _Optional[_Union[MetricAdmission, _Mapping]] = ..., maintenance: _Optional[_Union[MetricMaintenance, _Mapping]] = ...) -> None: ...

class MetricMaintenance(_message.Message):
    __slots__ = ("failing", "oldest_failing_since_ms")
    FAILING_FIELD_NUMBER: _ClassVar[int]
    OLDEST_FAILING_SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    failing: int
    oldest_failing_since_ms: int
    def __init__(self, failing: _Optional[int] = ..., oldest_failing_since_ms: _Optional[int] = ...) -> None: ...

class MetricAdmission(_message.Message):
    __slots__ = ("since_ms", "surfaces")
    SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    SURFACES_FIELD_NUMBER: _ClassVar[int]
    since_ms: int
    surfaces: _containers.RepeatedCompositeFieldContainer[MetricSurfaceAdmission]
    def __init__(self, since_ms: _Optional[int] = ..., surfaces: _Optional[_Iterable[_Union[MetricSurfaceAdmission, _Mapping]]] = ...) -> None: ...

class MetricSurfaceAdmission(_message.Message):
    __slots__ = ("surface", "admitted", "failed", "average_ms", "maximum_ms", "over_deadline")
    SURFACE_FIELD_NUMBER: _ClassVar[int]
    ADMITTED_FIELD_NUMBER: _ClassVar[int]
    FAILED_FIELD_NUMBER: _ClassVar[int]
    AVERAGE_MS_FIELD_NUMBER: _ClassVar[int]
    MAXIMUM_MS_FIELD_NUMBER: _ClassVar[int]
    OVER_DEADLINE_FIELD_NUMBER: _ClassVar[int]
    surface: str
    admitted: int
    failed: int
    average_ms: int
    maximum_ms: int
    over_deadline: int
    def __init__(self, surface: _Optional[str] = ..., admitted: _Optional[int] = ..., failed: _Optional[int] = ..., average_ms: _Optional[int] = ..., maximum_ms: _Optional[int] = ..., over_deadline: _Optional[int] = ...) -> None: ...

class MetricRecovery(_message.Message):
    __slots__ = ("awaiting_decision", "cleanup_unconfirmed", "resolved_failed", "resolved_retried", "blocked_sessions", "unknown_live_inputs")
    AWAITING_DECISION_FIELD_NUMBER: _ClassVar[int]
    CLEANUP_UNCONFIRMED_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_FAILED_FIELD_NUMBER: _ClassVar[int]
    RESOLVED_RETRIED_FIELD_NUMBER: _ClassVar[int]
    BLOCKED_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    UNKNOWN_LIVE_INPUTS_FIELD_NUMBER: _ClassVar[int]
    awaiting_decision: int
    cleanup_unconfirmed: int
    resolved_failed: int
    resolved_retried: int
    blocked_sessions: int
    unknown_live_inputs: int
    def __init__(self, awaiting_decision: _Optional[int] = ..., cleanup_unconfirmed: _Optional[int] = ..., resolved_failed: _Optional[int] = ..., resolved_retried: _Optional[int] = ..., blocked_sessions: _Optional[int] = ..., unknown_live_inputs: _Optional[int] = ...) -> None: ...

class MetricResources(_message.Message):
    __slots__ = ("tags", "roles", "role_assignments", "surface_accounts", "permission_sets", "context_sets", "sessions")
    TAGS_FIELD_NUMBER: _ClassVar[int]
    ROLES_FIELD_NUMBER: _ClassVar[int]
    ROLE_ASSIGNMENTS_FIELD_NUMBER: _ClassVar[int]
    SURFACE_ACCOUNTS_FIELD_NUMBER: _ClassVar[int]
    PERMISSION_SETS_FIELD_NUMBER: _ClassVar[int]
    CONTEXT_SETS_FIELD_NUMBER: _ClassVar[int]
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    tags: int
    roles: int
    role_assignments: int
    surface_accounts: int
    permission_sets: int
    context_sets: int
    sessions: int
    def __init__(self, tags: _Optional[int] = ..., roles: _Optional[int] = ..., role_assignments: _Optional[int] = ..., surface_accounts: _Optional[int] = ..., permission_sets: _Optional[int] = ..., context_sets: _Optional[int] = ..., sessions: _Optional[int] = ...) -> None: ...

class MetricRunCounts(_message.Message):
    __slots__ = ("total", "queued", "claimed", "running", "uncertain", "succeeded", "failed", "cancelled")
    TOTAL_FIELD_NUMBER: _ClassVar[int]
    QUEUED_FIELD_NUMBER: _ClassVar[int]
    CLAIMED_FIELD_NUMBER: _ClassVar[int]
    RUNNING_FIELD_NUMBER: _ClassVar[int]
    UNCERTAIN_FIELD_NUMBER: _ClassVar[int]
    SUCCEEDED_FIELD_NUMBER: _ClassVar[int]
    FAILED_FIELD_NUMBER: _ClassVar[int]
    CANCELLED_FIELD_NUMBER: _ClassVar[int]
    total: int
    queued: int
    claimed: int
    running: int
    uncertain: int
    succeeded: int
    failed: int
    cancelled: int
    def __init__(self, total: _Optional[int] = ..., queued: _Optional[int] = ..., claimed: _Optional[int] = ..., running: _Optional[int] = ..., uncertain: _Optional[int] = ..., succeeded: _Optional[int] = ..., failed: _Optional[int] = ..., cancelled: _Optional[int] = ...) -> None: ...

class MetricUsage(_message.Message):
    __slots__ = ("attempts", "reported_tokens", "unknown_token_attempts", "reported_cost", "unknown_cost_attempts", "estimated_cost_attempts")
    ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    REPORTED_TOKENS_FIELD_NUMBER: _ClassVar[int]
    UNKNOWN_TOKEN_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    REPORTED_COST_FIELD_NUMBER: _ClassVar[int]
    UNKNOWN_COST_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    ESTIMATED_COST_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    attempts: int
    reported_tokens: int
    unknown_token_attempts: int
    reported_cost: _containers.RepeatedCompositeFieldContainer[_spend_pb2.SpendAmount]
    unknown_cost_attempts: int
    estimated_cost_attempts: int
    def __init__(self, attempts: _Optional[int] = ..., reported_tokens: _Optional[int] = ..., unknown_token_attempts: _Optional[int] = ..., reported_cost: _Optional[_Iterable[_Union[_spend_pb2.SpendAmount, _Mapping]]] = ..., unknown_cost_attempts: _Optional[int] = ..., estimated_cost_attempts: _Optional[int] = ...) -> None: ...

class MetricScheduling(_message.Message):
    __slots__ = ("queued", "worker_hosts", "oldest_queued_at_ms", "placed_runs", "average_queue_wait_ms", "maximum_queue_wait_ms", "started_attempts", "average_start_wait_ms", "maximum_start_wait_ms", "workspace_ready", "adapter_attached", "first_event", "finalization")
    QUEUED_FIELD_NUMBER: _ClassVar[int]
    WORKER_HOSTS_FIELD_NUMBER: _ClassVar[int]
    OLDEST_QUEUED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PLACED_RUNS_FIELD_NUMBER: _ClassVar[int]
    AVERAGE_QUEUE_WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    MAXIMUM_QUEUE_WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    STARTED_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    AVERAGE_START_WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    MAXIMUM_START_WAIT_MS_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_READY_FIELD_NUMBER: _ClassVar[int]
    ADAPTER_ATTACHED_FIELD_NUMBER: _ClassVar[int]
    FIRST_EVENT_FIELD_NUMBER: _ClassVar[int]
    FINALIZATION_FIELD_NUMBER: _ClassVar[int]
    queued: int
    worker_hosts: _containers.RepeatedCompositeFieldContainer[MetricWorkerHost]
    oldest_queued_at_ms: int
    placed_runs: int
    average_queue_wait_ms: int
    maximum_queue_wait_ms: int
    started_attempts: int
    average_start_wait_ms: int
    maximum_start_wait_ms: int
    workspace_ready: MetricPhase
    adapter_attached: MetricPhase
    first_event: MetricPhase
    finalization: MetricPhase
    def __init__(self, queued: _Optional[int] = ..., worker_hosts: _Optional[_Iterable[_Union[MetricWorkerHost, _Mapping]]] = ..., oldest_queued_at_ms: _Optional[int] = ..., placed_runs: _Optional[int] = ..., average_queue_wait_ms: _Optional[int] = ..., maximum_queue_wait_ms: _Optional[int] = ..., started_attempts: _Optional[int] = ..., average_start_wait_ms: _Optional[int] = ..., maximum_start_wait_ms: _Optional[int] = ..., workspace_ready: _Optional[_Union[MetricPhase, _Mapping]] = ..., adapter_attached: _Optional[_Union[MetricPhase, _Mapping]] = ..., first_event: _Optional[_Union[MetricPhase, _Mapping]] = ..., finalization: _Optional[_Union[MetricPhase, _Mapping]] = ...) -> None: ...

class MetricPhase(_message.Message):
    __slots__ = ("attempts", "median_ms", "maximum_ms")
    ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    MEDIAN_MS_FIELD_NUMBER: _ClassVar[int]
    MAXIMUM_MS_FIELD_NUMBER: _ClassVar[int]
    attempts: int
    median_ms: int
    maximum_ms: int
    def __init__(self, attempts: _Optional[int] = ..., median_ms: _Optional[int] = ..., maximum_ms: _Optional[int] = ...) -> None: ...

class MetricWorkerHost(_message.Message):
    __slots__ = ("host_id", "phase", "draining", "capacity", "available_slots", "active_attempts")
    HOST_ID_FIELD_NUMBER: _ClassVar[int]
    PHASE_FIELD_NUMBER: _ClassVar[int]
    DRAINING_FIELD_NUMBER: _ClassVar[int]
    CAPACITY_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_SLOTS_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    host_id: str
    phase: _runtime_pb2.HostPhase
    draining: bool
    capacity: int
    available_slots: int
    active_attempts: int
    def __init__(self, host_id: _Optional[str] = ..., phase: _Optional[_Union[_runtime_pb2.HostPhase, str]] = ..., draining: _Optional[bool] = ..., capacity: _Optional[int] = ..., available_slots: _Optional[int] = ..., active_attempts: _Optional[int] = ...) -> None: ...

class MetricBacklog(_message.Message):
    __slots__ = ("pending", "oldest_pending_at_ms")
    PENDING_FIELD_NUMBER: _ClassVar[int]
    OLDEST_PENDING_AT_MS_FIELD_NUMBER: _ClassVar[int]
    pending: int
    oldest_pending_at_ms: int
    def __init__(self, pending: _Optional[int] = ..., oldest_pending_at_ms: _Optional[int] = ...) -> None: ...

class MetricReplyDelivery(_message.Message):
    __slots__ = ("backlog", "failed")
    BACKLOG_FIELD_NUMBER: _ClassVar[int]
    FAILED_FIELD_NUMBER: _ClassVar[int]
    backlog: int
    failed: int
    def __init__(self, backlog: _Optional[int] = ..., failed: _Optional[int] = ...) -> None: ...
