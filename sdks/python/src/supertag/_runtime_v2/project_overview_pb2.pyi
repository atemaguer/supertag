from . import runtime_pb2 as _runtime_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ProjectBudgetMeasure(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_BUDGET_MEASURE_UNSPECIFIED: _ClassVar[ProjectBudgetMeasure]
    PROJECT_BUDGET_MEASURE_UNLIMITED: _ClassVar[ProjectBudgetMeasure]
    PROJECT_BUDGET_MEASURE_UNMEASURED: _ClassVar[ProjectBudgetMeasure]
    PROJECT_BUDGET_MEASURE_PROVIDER_REPORTED_COST: _ClassVar[ProjectBudgetMeasure]

class ProjectAttentionKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_ATTENTION_KIND_UNSPECIFIED: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_QUESTION: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_REVIEW: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_LIMITED: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_PAUSED: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_BLOCKED: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_APPROVALS: _ClassVar[ProjectAttentionKind]
    PROJECT_ATTENTION_KIND_CANCELLED: _ClassVar[ProjectAttentionKind]

class ProjectSessionStatus(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_SESSION_STATUS_UNSPECIFIED: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_NOT_STARTED: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_QUEUED: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_RUNNING: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_WAITING: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_SUCCEEDED: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_FAILED: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_CANCELLED: _ClassVar[ProjectSessionStatus]
    PROJECT_SESSION_STATUS_UNCERTAIN: _ClassVar[ProjectSessionStatus]

class ProjectSessionStage(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROJECT_SESSION_STAGE_UNSPECIFIED: _ClassVar[ProjectSessionStage]
    PROJECT_SESSION_STAGE_WAITING_ON_PERSON: _ClassVar[ProjectSessionStage]
    PROJECT_SESSION_STAGE_WORKING: _ClassVar[ProjectSessionStage]
    PROJECT_SESSION_STAGE_IN_REVIEW: _ClassVar[ProjectSessionStage]
    PROJECT_SESSION_STAGE_LANDED: _ClassVar[ProjectSessionStage]
PROJECT_BUDGET_MEASURE_UNSPECIFIED: ProjectBudgetMeasure
PROJECT_BUDGET_MEASURE_UNLIMITED: ProjectBudgetMeasure
PROJECT_BUDGET_MEASURE_UNMEASURED: ProjectBudgetMeasure
PROJECT_BUDGET_MEASURE_PROVIDER_REPORTED_COST: ProjectBudgetMeasure
PROJECT_ATTENTION_KIND_UNSPECIFIED: ProjectAttentionKind
PROJECT_ATTENTION_KIND_QUESTION: ProjectAttentionKind
PROJECT_ATTENTION_KIND_REVIEW: ProjectAttentionKind
PROJECT_ATTENTION_KIND_LIMITED: ProjectAttentionKind
PROJECT_ATTENTION_KIND_PAUSED: ProjectAttentionKind
PROJECT_ATTENTION_KIND_BLOCKED: ProjectAttentionKind
PROJECT_ATTENTION_KIND_APPROVALS: ProjectAttentionKind
PROJECT_ATTENTION_KIND_CANCELLED: ProjectAttentionKind
PROJECT_SESSION_STATUS_UNSPECIFIED: ProjectSessionStatus
PROJECT_SESSION_STATUS_NOT_STARTED: ProjectSessionStatus
PROJECT_SESSION_STATUS_QUEUED: ProjectSessionStatus
PROJECT_SESSION_STATUS_RUNNING: ProjectSessionStatus
PROJECT_SESSION_STATUS_WAITING: ProjectSessionStatus
PROJECT_SESSION_STATUS_SUCCEEDED: ProjectSessionStatus
PROJECT_SESSION_STATUS_FAILED: ProjectSessionStatus
PROJECT_SESSION_STATUS_CANCELLED: ProjectSessionStatus
PROJECT_SESSION_STATUS_UNCERTAIN: ProjectSessionStatus
PROJECT_SESSION_STAGE_UNSPECIFIED: ProjectSessionStage
PROJECT_SESSION_STAGE_WAITING_ON_PERSON: ProjectSessionStage
PROJECT_SESSION_STAGE_WORKING: ProjectSessionStage
PROJECT_SESSION_STAGE_IN_REVIEW: ProjectSessionStage
PROJECT_SESSION_STAGE_LANDED: ProjectSessionStage

class GetProjectOverviewRequest(_message.Message):
    __slots__ = ("project_id", "limit", "offset")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    limit: int
    offset: int
    def __init__(self, project_id: _Optional[str] = ..., limit: _Optional[int] = ..., offset: _Optional[int] = ...) -> None: ...

class ProjectOverview(_message.Message):
    __slots__ = ("project", "as_of_ms", "pool", "deadline", "attention", "sessions", "conversation", "runs", "total_runs", "next_offset", "notices", "pending_approvals", "total_sessions", "tasks", "done_tasks", "project_created_at_ms", "project_updated_at_ms")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    AS_OF_MS_FIELD_NUMBER: _ClassVar[int]
    POOL_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_FIELD_NUMBER: _ClassVar[int]
    ATTENTION_FIELD_NUMBER: _ClassVar[int]
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    CONVERSATION_FIELD_NUMBER: _ClassVar[int]
    RUNS_FIELD_NUMBER: _ClassVar[int]
    TOTAL_RUNS_FIELD_NUMBER: _ClassVar[int]
    NEXT_OFFSET_FIELD_NUMBER: _ClassVar[int]
    NOTICES_FIELD_NUMBER: _ClassVar[int]
    PENDING_APPROVALS_FIELD_NUMBER: _ClassVar[int]
    TOTAL_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    TASKS_FIELD_NUMBER: _ClassVar[int]
    DONE_TASKS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    project: _runtime_pb2.Project
    as_of_ms: int
    pool: ProjectBudgetPool
    deadline: ProjectDeadlineView
    attention: _containers.RepeatedCompositeFieldContainer[ProjectAttention]
    sessions: _containers.RepeatedCompositeFieldContainer[ProjectSessionView]
    conversation: _containers.RepeatedCompositeFieldContainer[ProjectTurn]
    runs: _containers.RepeatedCompositeFieldContainer[ProjectTurn]
    total_runs: int
    next_offset: int
    notices: _containers.RepeatedCompositeFieldContainer[ProjectLimitNotice]
    pending_approvals: int
    total_sessions: int
    tasks: _containers.RepeatedCompositeFieldContainer[_runtime_pb2.ProjectTask]
    done_tasks: int
    project_created_at_ms: int
    project_updated_at_ms: int
    def __init__(self, project: _Optional[_Union[_runtime_pb2.Project, _Mapping]] = ..., as_of_ms: _Optional[int] = ..., pool: _Optional[_Union[ProjectBudgetPool, _Mapping]] = ..., deadline: _Optional[_Union[ProjectDeadlineView, _Mapping]] = ..., attention: _Optional[_Iterable[_Union[ProjectAttention, _Mapping]]] = ..., sessions: _Optional[_Iterable[_Union[ProjectSessionView, _Mapping]]] = ..., conversation: _Optional[_Iterable[_Union[ProjectTurn, _Mapping]]] = ..., runs: _Optional[_Iterable[_Union[ProjectTurn, _Mapping]]] = ..., total_runs: _Optional[int] = ..., next_offset: _Optional[int] = ..., notices: _Optional[_Iterable[_Union[ProjectLimitNotice, _Mapping]]] = ..., pending_approvals: _Optional[int] = ..., total_sessions: _Optional[int] = ..., tasks: _Optional[_Iterable[_Union[_runtime_pb2.ProjectTask, _Mapping]]] = ..., done_tasks: _Optional[int] = ..., project_created_at_ms: _Optional[int] = ..., project_updated_at_ms: _Optional[int] = ...) -> None: ...

class ProjectBudgetPool(_message.Message):
    __slots__ = ("measure", "currency", "limit_minor", "spent_minor", "available_minor", "overrun_minor", "exhausted", "unknown_cost_attempts", "estimated_cost_attempts")
    MEASURE_FIELD_NUMBER: _ClassVar[int]
    CURRENCY_FIELD_NUMBER: _ClassVar[int]
    LIMIT_MINOR_FIELD_NUMBER: _ClassVar[int]
    SPENT_MINOR_FIELD_NUMBER: _ClassVar[int]
    AVAILABLE_MINOR_FIELD_NUMBER: _ClassVar[int]
    OVERRUN_MINOR_FIELD_NUMBER: _ClassVar[int]
    EXHAUSTED_FIELD_NUMBER: _ClassVar[int]
    UNKNOWN_COST_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    ESTIMATED_COST_ATTEMPTS_FIELD_NUMBER: _ClassVar[int]
    measure: ProjectBudgetMeasure
    currency: str
    limit_minor: int
    spent_minor: int
    available_minor: int
    overrun_minor: int
    exhausted: bool
    unknown_cost_attempts: int
    estimated_cost_attempts: int
    def __init__(self, measure: _Optional[_Union[ProjectBudgetMeasure, str]] = ..., currency: _Optional[str] = ..., limit_minor: _Optional[int] = ..., spent_minor: _Optional[int] = ..., available_minor: _Optional[int] = ..., overrun_minor: _Optional[int] = ..., exhausted: _Optional[bool] = ..., unknown_cost_attempts: _Optional[int] = ..., estimated_cost_attempts: _Optional[int] = ...) -> None: ...

class ProjectDeadlineView(_message.Message):
    __slots__ = ("at_ms", "passed", "grace_ends_at_ms", "remaining")
    AT_MS_FIELD_NUMBER: _ClassVar[int]
    PASSED_FIELD_NUMBER: _ClassVar[int]
    GRACE_ENDS_AT_MS_FIELD_NUMBER: _ClassVar[int]
    REMAINING_FIELD_NUMBER: _ClassVar[int]
    at_ms: int
    passed: bool
    grace_ends_at_ms: int
    remaining: str
    def __init__(self, at_ms: _Optional[int] = ..., passed: _Optional[bool] = ..., grace_ends_at_ms: _Optional[int] = ..., remaining: _Optional[str] = ...) -> None: ...

class ProjectLimitNotice(_message.Message):
    __slots__ = ("key", "kind", "at_ms", "message")
    KEY_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    AT_MS_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    key: str
    kind: str
    at_ms: int
    message: str
    def __init__(self, key: _Optional[str] = ..., kind: _Optional[str] = ..., at_ms: _Optional[int] = ..., message: _Optional[str] = ...) -> None: ...

class ProjectAttention(_message.Message):
    __slots__ = ("kind", "message", "next_actions", "run_id", "tag_id")
    KIND_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    NEXT_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    kind: ProjectAttentionKind
    message: str
    next_actions: _containers.RepeatedScalarFieldContainer[str]
    run_id: str
    tag_id: str
    def __init__(self, kind: _Optional[_Union[ProjectAttentionKind, str]] = ..., message: _Optional[str] = ..., next_actions: _Optional[_Iterable[str]] = ..., run_id: _Optional[str] = ..., tag_id: _Optional[str] = ...) -> None: ...

class ProjectSessionView(_message.Message):
    __slots__ = ("session_id", "tag_id", "owner", "title", "parent_session_id", "status", "question", "run_count", "latest_run_id", "delivery", "failure", "latest_completed_at_ms", "started_at_ms", "stage", "summary", "waiting_on", "approval", "landing")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    OWNER_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    PARENT_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    QUESTION_FIELD_NUMBER: _ClassVar[int]
    RUN_COUNT_FIELD_NUMBER: _ClassVar[int]
    LATEST_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    FAILURE_FIELD_NUMBER: _ClassVar[int]
    LATEST_COMPLETED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    STARTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    STAGE_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    APPROVAL_FIELD_NUMBER: _ClassVar[int]
    LANDING_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    tag_id: str
    owner: bool
    title: str
    parent_session_id: str
    status: ProjectSessionStatus
    question: str
    run_count: int
    latest_run_id: str
    delivery: ProjectSessionDelivery
    failure: ProjectSessionFailure
    latest_completed_at_ms: int
    started_at_ms: int
    stage: ProjectSessionStage
    summary: str
    waiting_on: str
    approval: str
    landing: str
    def __init__(self, session_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., owner: _Optional[bool] = ..., title: _Optional[str] = ..., parent_session_id: _Optional[str] = ..., status: _Optional[_Union[ProjectSessionStatus, str]] = ..., question: _Optional[str] = ..., run_count: _Optional[int] = ..., latest_run_id: _Optional[str] = ..., delivery: _Optional[_Union[ProjectSessionDelivery, _Mapping]] = ..., failure: _Optional[_Union[ProjectSessionFailure, _Mapping]] = ..., latest_completed_at_ms: _Optional[int] = ..., started_at_ms: _Optional[int] = ..., stage: _Optional[_Union[ProjectSessionStage, str]] = ..., summary: _Optional[str] = ..., waiting_on: _Optional[str] = ..., approval: _Optional[str] = ..., landing: _Optional[str] = ...) -> None: ...

class ProjectSessionDelivery(_message.Message):
    __slots__ = ("run_id", "workspace_id", "base_commit", "head_commit", "committed", "changed_files", "patch", "branch")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    BASE_COMMIT_FIELD_NUMBER: _ClassVar[int]
    HEAD_COMMIT_FIELD_NUMBER: _ClassVar[int]
    COMMITTED_FIELD_NUMBER: _ClassVar[int]
    CHANGED_FILES_FIELD_NUMBER: _ClassVar[int]
    PATCH_FIELD_NUMBER: _ClassVar[int]
    BRANCH_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    workspace_id: str
    base_commit: str
    head_commit: str
    committed: bool
    changed_files: int
    patch: bool
    branch: str
    def __init__(self, run_id: _Optional[str] = ..., workspace_id: _Optional[str] = ..., base_commit: _Optional[str] = ..., head_commit: _Optional[str] = ..., committed: _Optional[bool] = ..., changed_files: _Optional[int] = ..., patch: _Optional[bool] = ..., branch: _Optional[str] = ...) -> None: ...

class ProjectSessionFailure(_message.Message):
    __slots__ = ("run_id", "state", "harness_kind", "message", "next_actions")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    MESSAGE_FIELD_NUMBER: _ClassVar[int]
    NEXT_ACTIONS_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    state: _runtime_pb2.RunState
    harness_kind: _runtime_pb2.HarnessKind
    message: str
    next_actions: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, run_id: _Optional[str] = ..., state: _Optional[_Union[_runtime_pb2.RunState, str]] = ..., harness_kind: _Optional[_Union[_runtime_pb2.HarnessKind, str]] = ..., message: _Optional[str] = ..., next_actions: _Optional[_Iterable[str]] = ...) -> None: ...

class ProjectTurn(_message.Message):
    __slots__ = ("run_id", "tag_id", "session_id", "state", "kind", "prompt", "result", "completed_at_ms", "failure")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    COMPLETED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    FAILURE_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    tag_id: str
    session_id: str
    state: _runtime_pb2.RunState
    kind: str
    prompt: str
    result: str
    completed_at_ms: int
    failure: ProjectSessionFailure
    def __init__(self, run_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., state: _Optional[_Union[_runtime_pb2.RunState, str]] = ..., kind: _Optional[str] = ..., prompt: _Optional[str] = ..., result: _Optional[str] = ..., completed_at_ms: _Optional[int] = ..., failure: _Optional[_Union[ProjectSessionFailure, _Mapping]] = ...) -> None: ...
