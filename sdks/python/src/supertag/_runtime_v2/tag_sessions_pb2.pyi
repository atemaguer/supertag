from . import runtime_pb2 as _runtime_pb2
from . import artifact_pb2 as _artifact_pb2
from . import project_overview_pb2 as _project_overview_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class TagSessionAudience(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TAG_SESSION_AUDIENCE_UNSPECIFIED: _ClassVar[TagSessionAudience]
    TAG_SESSION_AUDIENCE_SHARED: _ClassVar[TagSessionAudience]
    TAG_SESSION_AUDIENCE_PRIVATE: _ClassVar[TagSessionAudience]

class TagSessionKind(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TAG_SESSION_KIND_UNSPECIFIED: _ClassVar[TagSessionKind]
    TAG_SESSION_KIND_CONVERSATION: _ClassVar[TagSessionKind]
    TAG_SESSION_KIND_THREAD: _ClassVar[TagSessionKind]
    TAG_SESSION_KIND_PROJECT: _ClassVar[TagSessionKind]
    TAG_SESSION_KIND_WORK: _ClassVar[TagSessionKind]
    TAG_SESSION_KIND_INBOX: _ClassVar[TagSessionKind]

class TagSessionState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TAG_SESSION_STATE_UNSPECIFIED: _ClassVar[TagSessionState]
    TAG_SESSION_STATE_RUNNING: _ClassVar[TagSessionState]
    TAG_SESSION_STATE_WAITING: _ClassVar[TagSessionState]
    TAG_SESSION_STATE_OPEN: _ClassVar[TagSessionState]
    TAG_SESSION_STATE_CLOSED: _ClassVar[TagSessionState]

class TagSessionWaitingOn(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TAG_SESSION_WAITING_ON_UNSPECIFIED: _ClassVar[TagSessionWaitingOn]
    TAG_SESSION_WAITING_ON_PERSON: _ClassVar[TagSessionWaitingOn]
    TAG_SESSION_WAITING_ON_APPROVAL: _ClassVar[TagSessionWaitingOn]
    TAG_SESSION_WAITING_ON_TAG: _ClassVar[TagSessionWaitingOn]
TAG_SESSION_AUDIENCE_UNSPECIFIED: TagSessionAudience
TAG_SESSION_AUDIENCE_SHARED: TagSessionAudience
TAG_SESSION_AUDIENCE_PRIVATE: TagSessionAudience
TAG_SESSION_KIND_UNSPECIFIED: TagSessionKind
TAG_SESSION_KIND_CONVERSATION: TagSessionKind
TAG_SESSION_KIND_THREAD: TagSessionKind
TAG_SESSION_KIND_PROJECT: TagSessionKind
TAG_SESSION_KIND_WORK: TagSessionKind
TAG_SESSION_KIND_INBOX: TagSessionKind
TAG_SESSION_STATE_UNSPECIFIED: TagSessionState
TAG_SESSION_STATE_RUNNING: TagSessionState
TAG_SESSION_STATE_WAITING: TagSessionState
TAG_SESSION_STATE_OPEN: TagSessionState
TAG_SESSION_STATE_CLOSED: TagSessionState
TAG_SESSION_WAITING_ON_UNSPECIFIED: TagSessionWaitingOn
TAG_SESSION_WAITING_ON_PERSON: TagSessionWaitingOn
TAG_SESSION_WAITING_ON_APPROVAL: TagSessionWaitingOn
TAG_SESSION_WAITING_ON_TAG: TagSessionWaitingOn

class TagSessionDelivery(_message.Message):
    __slots__ = ("workspace_id", "branch", "commit", "delivered_at_ms", "landing")
    WORKSPACE_ID_FIELD_NUMBER: _ClassVar[int]
    BRANCH_FIELD_NUMBER: _ClassVar[int]
    COMMIT_FIELD_NUMBER: _ClassVar[int]
    DELIVERED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    LANDING_FIELD_NUMBER: _ClassVar[int]
    workspace_id: str
    branch: str
    commit: str
    delivered_at_ms: int
    landing: str
    def __init__(self, workspace_id: _Optional[str] = ..., branch: _Optional[str] = ..., commit: _Optional[str] = ..., delivered_at_ms: _Optional[int] = ..., landing: _Optional[str] = ...) -> None: ...

class TagSessionSummary(_message.Message):
    __slots__ = ("session_id", "audience", "provider", "scope", "first_request", "last_interaction_at_ms", "kind", "parent_session_id", "project_id", "title", "state", "waiting_on", "waiting_for", "closed_reason", "may_continue", "may_close", "harness", "deliveries", "summary")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    AUDIENCE_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    FIRST_REQUEST_FIELD_NUMBER: _ClassVar[int]
    LAST_INTERACTION_AT_MS_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    PARENT_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    TITLE_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    WAITING_ON_FIELD_NUMBER: _ClassVar[int]
    WAITING_FOR_FIELD_NUMBER: _ClassVar[int]
    CLOSED_REASON_FIELD_NUMBER: _ClassVar[int]
    MAY_CONTINUE_FIELD_NUMBER: _ClassVar[int]
    MAY_CLOSE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    DELIVERIES_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    audience: TagSessionAudience
    provider: str
    scope: str
    first_request: str
    last_interaction_at_ms: int
    kind: TagSessionKind
    parent_session_id: str
    project_id: str
    title: str
    state: TagSessionState
    waiting_on: TagSessionWaitingOn
    waiting_for: str
    closed_reason: str
    may_continue: bool
    may_close: bool
    harness: _runtime_pb2.HarnessKind
    deliveries: _containers.RepeatedCompositeFieldContainer[TagSessionDelivery]
    summary: _runtime_pb2.SessionSummary
    def __init__(self, session_id: _Optional[str] = ..., audience: _Optional[_Union[TagSessionAudience, str]] = ..., provider: _Optional[str] = ..., scope: _Optional[str] = ..., first_request: _Optional[str] = ..., last_interaction_at_ms: _Optional[int] = ..., kind: _Optional[_Union[TagSessionKind, str]] = ..., parent_session_id: _Optional[str] = ..., project_id: _Optional[str] = ..., title: _Optional[str] = ..., state: _Optional[_Union[TagSessionState, str]] = ..., waiting_on: _Optional[_Union[TagSessionWaitingOn, str]] = ..., waiting_for: _Optional[str] = ..., closed_reason: _Optional[str] = ..., may_continue: _Optional[bool] = ..., may_close: _Optional[bool] = ..., harness: _Optional[_Union[_runtime_pb2.HarnessKind, str]] = ..., deliveries: _Optional[_Iterable[_Union[TagSessionDelivery, _Mapping]]] = ..., summary: _Optional[_Union[_runtime_pb2.SessionSummary, _Mapping]] = ...) -> None: ...

class ListTagSessionsRequest(_message.Message):
    __slots__ = ("limit", "offset", "kinds", "states", "started_here", "all")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    KINDS_FIELD_NUMBER: _ClassVar[int]
    STATES_FIELD_NUMBER: _ClassVar[int]
    STARTED_HERE_FIELD_NUMBER: _ClassVar[int]
    ALL_FIELD_NUMBER: _ClassVar[int]
    limit: int
    offset: int
    kinds: _containers.RepeatedScalarFieldContainer[TagSessionKind]
    states: _containers.RepeatedScalarFieldContainer[TagSessionState]
    started_here: bool
    all: bool
    def __init__(self, limit: _Optional[int] = ..., offset: _Optional[int] = ..., kinds: _Optional[_Iterable[_Union[TagSessionKind, str]]] = ..., states: _Optional[_Iterable[_Union[TagSessionState, str]]] = ..., started_here: _Optional[bool] = ..., all: _Optional[bool] = ...) -> None: ...

class ListTagSessionsResponse(_message.Message):
    __slots__ = ("sessions",)
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    sessions: _containers.RepeatedCompositeFieldContainer[TagSessionSummary]
    def __init__(self, sessions: _Optional[_Iterable[_Union[TagSessionSummary, _Mapping]]] = ...) -> None: ...

class SearchTagSessionsRequest(_message.Message):
    __slots__ = ("query", "limit")
    QUERY_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    query: str
    limit: int
    def __init__(self, query: _Optional[str] = ..., limit: _Optional[int] = ...) -> None: ...

class TagSessionSearchHit(_message.Message):
    __slots__ = ("session_id", "run_id", "completed_at_ms", "provider", "scope", "request_excerpt", "result_excerpt")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    COMPLETED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PROVIDER_FIELD_NUMBER: _ClassVar[int]
    SCOPE_FIELD_NUMBER: _ClassVar[int]
    REQUEST_EXCERPT_FIELD_NUMBER: _ClassVar[int]
    RESULT_EXCERPT_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    run_id: str
    completed_at_ms: int
    provider: str
    scope: str
    request_excerpt: str
    result_excerpt: str
    def __init__(self, session_id: _Optional[str] = ..., run_id: _Optional[str] = ..., completed_at_ms: _Optional[int] = ..., provider: _Optional[str] = ..., scope: _Optional[str] = ..., request_excerpt: _Optional[str] = ..., result_excerpt: _Optional[str] = ...) -> None: ...

class SearchTagSessionsResponse(_message.Message):
    __slots__ = ("matches",)
    MATCHES_FIELD_NUMBER: _ClassVar[int]
    matches: _containers.RepeatedCompositeFieldContainer[TagSessionSearchHit]
    def __init__(self, matches: _Optional[_Iterable[_Union[TagSessionSearchHit, _Mapping]]] = ...) -> None: ...

class ReadTagSessionRequest(_message.Message):
    __slots__ = ("session_id", "limit", "before")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    limit: int
    before: int
    def __init__(self, session_id: _Optional[str] = ..., limit: _Optional[int] = ..., before: _Optional[int] = ...) -> None: ...

class TagSessionEntry(_message.Message):
    __slots__ = ("run_id", "state", "request", "result", "completed_at_ms")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    REQUEST_FIELD_NUMBER: _ClassVar[int]
    RESULT_FIELD_NUMBER: _ClassVar[int]
    COMPLETED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    state: _runtime_pb2.RunState
    request: str
    result: str
    completed_at_ms: int
    def __init__(self, run_id: _Optional[str] = ..., state: _Optional[_Union[_runtime_pb2.RunState, str]] = ..., request: _Optional[str] = ..., result: _Optional[str] = ..., completed_at_ms: _Optional[int] = ...) -> None: ...

class ReadTagSessionResponse(_message.Message):
    __slots__ = ("session", "entries", "next_before", "summary")
    SESSION_FIELD_NUMBER: _ClassVar[int]
    ENTRIES_FIELD_NUMBER: _ClassVar[int]
    NEXT_BEFORE_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    session: TagSessionSummary
    entries: _containers.RepeatedCompositeFieldContainer[TagSessionEntry]
    next_before: int
    summary: _runtime_pb2.SessionSummary
    def __init__(self, session: _Optional[_Union[TagSessionSummary, _Mapping]] = ..., entries: _Optional[_Iterable[_Union[TagSessionEntry, _Mapping]]] = ..., next_before: _Optional[int] = ..., summary: _Optional[_Union[_runtime_pb2.SessionSummary, _Mapping]] = ...) -> None: ...

class SetTagSessionSummaryRequest(_message.Message):
    __slots__ = ("text",)
    TEXT_FIELD_NUMBER: _ClassVar[int]
    text: str
    def __init__(self, text: _Optional[str] = ...) -> None: ...

class SetTagSessionSummaryResponse(_message.Message):
    __slots__ = ("summary",)
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    summary: _runtime_pb2.SessionSummary
    def __init__(self, summary: _Optional[_Union[_runtime_pb2.SessionSummary, _Mapping]] = ...) -> None: ...

class ReadTagTurnRequest(_message.Message):
    __slots__ = ("run_id", "after", "limit")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    after: int
    limit: int
    def __init__(self, run_id: _Optional[str] = ..., after: _Optional[int] = ..., limit: _Optional[int] = ...) -> None: ...

class ReadTagTurnResponse(_message.Message):
    __slots__ = ("session_id", "state", "events", "next_after", "trace")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    EVENTS_FIELD_NUMBER: _ClassVar[int]
    NEXT_AFTER_FIELD_NUMBER: _ClassVar[int]
    TRACE_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    state: _runtime_pb2.RunState
    events: _containers.RepeatedCompositeFieldContainer[_runtime_pb2.RunEvent]
    next_after: int
    trace: TagTurnTrace
    def __init__(self, session_id: _Optional[str] = ..., state: _Optional[_Union[_runtime_pb2.RunState, str]] = ..., events: _Optional[_Iterable[_Union[_runtime_pb2.RunEvent, _Mapping]]] = ..., next_after: _Optional[int] = ..., trace: _Optional[_Union[TagTurnTrace, _Mapping]] = ...) -> None: ...

class TagTurnTrace(_message.Message):
    __slots__ = ("attempt_id", "normalized", "step_count")
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    NORMALIZED_FIELD_NUMBER: _ClassVar[int]
    STEP_COUNT_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    normalized: bool
    step_count: int
    def __init__(self, attempt_id: _Optional[str] = ..., normalized: _Optional[bool] = ..., step_count: _Optional[int] = ...) -> None: ...

class FindTagTraceRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "part")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    PART_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    part: int
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., part: _Optional[int] = ...) -> None: ...

class FindTagTraceResponse(_message.Message):
    __slots__ = ("session_id", "trace", "normalized")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    TRACE_FIELD_NUMBER: _ClassVar[int]
    NORMALIZED_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    trace: _runtime_pb2.RunTrace
    normalized: _artifact_pb2.StoredTraceObject
    def __init__(self, session_id: _Optional[str] = ..., trace: _Optional[_Union[_runtime_pb2.RunTrace, _Mapping]] = ..., normalized: _Optional[_Union[_artifact_pb2.StoredTraceObject, _Mapping]] = ...) -> None: ...

class ReadTagTraceRequest(_message.Message):
    __slots__ = ("run_id", "attempt_id", "after", "limit", "trajectory_id")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    AFTER_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    TRAJECTORY_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    after: int
    limit: int
    trajectory_id: str
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., after: _Optional[int] = ..., limit: _Optional[int] = ..., trajectory_id: _Optional[str] = ...) -> None: ...

class ReadTagTraceResponse(_message.Message):
    __slots__ = ("session_id", "attempt_id", "harness", "schema_version", "step_count", "steps", "next_after", "cuts", "subagents", "unreadable")
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    SCHEMA_VERSION_FIELD_NUMBER: _ClassVar[int]
    STEP_COUNT_FIELD_NUMBER: _ClassVar[int]
    STEPS_FIELD_NUMBER: _ClassVar[int]
    NEXT_AFTER_FIELD_NUMBER: _ClassVar[int]
    CUTS_FIELD_NUMBER: _ClassVar[int]
    SUBAGENTS_FIELD_NUMBER: _ClassVar[int]
    UNREADABLE_FIELD_NUMBER: _ClassVar[int]
    session_id: str
    attempt_id: str
    harness: str
    schema_version: str
    step_count: int
    steps: _containers.RepeatedScalarFieldContainer[str]
    next_after: int
    cuts: _containers.RepeatedScalarFieldContainer[str]
    subagents: _containers.RepeatedCompositeFieldContainer[TagTraceSubagent]
    unreadable: str
    def __init__(self, session_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., harness: _Optional[str] = ..., schema_version: _Optional[str] = ..., step_count: _Optional[int] = ..., steps: _Optional[_Iterable[str]] = ..., next_after: _Optional[int] = ..., cuts: _Optional[_Iterable[str]] = ..., subagents: _Optional[_Iterable[_Union[TagTraceSubagent, _Mapping]]] = ..., unreadable: _Optional[str] = ...) -> None: ...

class TagTraceSubagent(_message.Message):
    __slots__ = ("trajectory_id", "step_count")
    TRAJECTORY_ID_FIELD_NUMBER: _ClassVar[int]
    STEP_COUNT_FIELD_NUMBER: _ClassVar[int]
    trajectory_id: str
    step_count: int
    def __init__(self, trajectory_id: _Optional[str] = ..., step_count: _Optional[int] = ...) -> None: ...

class TagProjectSummary(_message.Message):
    __slots__ = ("project_id", "status", "outcome", "deadline_ms", "updated_at_ms", "home_provider", "home_scope")
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_MS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    HOME_PROVIDER_FIELD_NUMBER: _ClassVar[int]
    HOME_SCOPE_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    status: _runtime_pb2.ProjectStatus
    outcome: str
    deadline_ms: int
    updated_at_ms: int
    home_provider: str
    home_scope: str
    def __init__(self, project_id: _Optional[str] = ..., status: _Optional[_Union[_runtime_pb2.ProjectStatus, str]] = ..., outcome: _Optional[str] = ..., deadline_ms: _Optional[int] = ..., updated_at_ms: _Optional[int] = ..., home_provider: _Optional[str] = ..., home_scope: _Optional[str] = ...) -> None: ...

class ListTagProjectsRequest(_message.Message):
    __slots__ = ("limit", "offset")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    limit: int
    offset: int
    def __init__(self, limit: _Optional[int] = ..., offset: _Optional[int] = ...) -> None: ...

class ListTagProjectsResponse(_message.Message):
    __slots__ = ("projects", "total")
    PROJECTS_FIELD_NUMBER: _ClassVar[int]
    TOTAL_FIELD_NUMBER: _ClassVar[int]
    projects: _containers.RepeatedCompositeFieldContainer[TagProjectSummary]
    total: int
    def __init__(self, projects: _Optional[_Iterable[_Union[TagProjectSummary, _Mapping]]] = ..., total: _Optional[int] = ...) -> None: ...

class ReadTagProjectRequest(_message.Message):
    __slots__ = ("project_id",)
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    project_id: str
    def __init__(self, project_id: _Optional[str] = ...) -> None: ...

class TagProjectView(_message.Message):
    __slots__ = ("project", "pool", "deadline", "notices", "sessions", "total_sessions", "as_of_ms", "tasks", "done_tasks")
    PROJECT_FIELD_NUMBER: _ClassVar[int]
    POOL_FIELD_NUMBER: _ClassVar[int]
    DEADLINE_FIELD_NUMBER: _ClassVar[int]
    NOTICES_FIELD_NUMBER: _ClassVar[int]
    SESSIONS_FIELD_NUMBER: _ClassVar[int]
    TOTAL_SESSIONS_FIELD_NUMBER: _ClassVar[int]
    AS_OF_MS_FIELD_NUMBER: _ClassVar[int]
    TASKS_FIELD_NUMBER: _ClassVar[int]
    DONE_TASKS_FIELD_NUMBER: _ClassVar[int]
    project: _runtime_pb2.Project
    pool: _project_overview_pb2.ProjectBudgetPool
    deadline: _project_overview_pb2.ProjectDeadlineView
    notices: _containers.RepeatedCompositeFieldContainer[_project_overview_pb2.ProjectLimitNotice]
    sessions: _containers.RepeatedCompositeFieldContainer[_project_overview_pb2.ProjectSessionView]
    total_sessions: int
    as_of_ms: int
    tasks: _containers.RepeatedCompositeFieldContainer[_runtime_pb2.ProjectTask]
    done_tasks: int
    def __init__(self, project: _Optional[_Union[_runtime_pb2.Project, _Mapping]] = ..., pool: _Optional[_Union[_project_overview_pb2.ProjectBudgetPool, _Mapping]] = ..., deadline: _Optional[_Union[_project_overview_pb2.ProjectDeadlineView, _Mapping]] = ..., notices: _Optional[_Iterable[_Union[_project_overview_pb2.ProjectLimitNotice, _Mapping]]] = ..., sessions: _Optional[_Iterable[_Union[_project_overview_pb2.ProjectSessionView, _Mapping]]] = ..., total_sessions: _Optional[int] = ..., as_of_ms: _Optional[int] = ..., tasks: _Optional[_Iterable[_Union[_runtime_pb2.ProjectTask, _Mapping]]] = ..., done_tasks: _Optional[int] = ...) -> None: ...
