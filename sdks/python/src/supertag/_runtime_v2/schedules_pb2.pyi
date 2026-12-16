from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ScheduleState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SCHEDULE_STATE_UNSPECIFIED: _ClassVar[ScheduleState]
    SCHEDULE_STATE_STAGED: _ClassVar[ScheduleState]
    SCHEDULE_STATE_ACTIVE: _ClassVar[ScheduleState]
    SCHEDULE_STATE_PAUSED: _ClassVar[ScheduleState]
    SCHEDULE_STATE_DONE: _ClassVar[ScheduleState]
    SCHEDULE_STATE_CANCELLED: _ClassVar[ScheduleState]
SCHEDULE_STATE_UNSPECIFIED: ScheduleState
SCHEDULE_STATE_STAGED: ScheduleState
SCHEDULE_STATE_ACTIVE: ScheduleState
SCHEDULE_STATE_PAUSED: ScheduleState
SCHEDULE_STATE_DONE: ScheduleState
SCHEDULE_STATE_CANCELLED: ScheduleState

class TagContextFilesRequest(_message.Message):
    __slots__ = ("patch_json", "rationale")
    PATCH_JSON_FIELD_NUMBER: _ClassVar[int]
    RATIONALE_FIELD_NUMBER: _ClassVar[int]
    patch_json: str
    rationale: str
    def __init__(self, patch_json: _Optional[str] = ..., rationale: _Optional[str] = ...) -> None: ...

class ScheduleRecurrence(_message.Message):
    __slots__ = ("cron", "time_zone")
    CRON_FIELD_NUMBER: _ClassVar[int]
    TIME_ZONE_FIELD_NUMBER: _ClassVar[int]
    cron: str
    time_zone: str
    def __init__(self, cron: _Optional[str] = ..., time_zone: _Optional[str] = ...) -> None: ...

class Schedule(_message.Message):
    __slots__ = ("schedule_id", "tag_id", "session_id", "note", "at_ms", "every", "state", "next_due_at_ms", "created_by", "created_at_ms", "project_id", "fire_count", "missed_count", "last_run_id", "last_fired_at_ms", "audience", "revision", "role_id", "responsibility_id")
    SCHEDULE_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    AT_MS_FIELD_NUMBER: _ClassVar[int]
    EVERY_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    NEXT_DUE_AT_MS_FIELD_NUMBER: _ClassVar[int]
    CREATED_BY_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    FIRE_COUNT_FIELD_NUMBER: _ClassVar[int]
    MISSED_COUNT_FIELD_NUMBER: _ClassVar[int]
    LAST_RUN_ID_FIELD_NUMBER: _ClassVar[int]
    LAST_FIRED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    AUDIENCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    ROLE_ID_FIELD_NUMBER: _ClassVar[int]
    RESPONSIBILITY_ID_FIELD_NUMBER: _ClassVar[int]
    schedule_id: str
    tag_id: str
    session_id: str
    note: str
    at_ms: int
    every: ScheduleRecurrence
    state: ScheduleState
    next_due_at_ms: int
    created_by: str
    created_at_ms: int
    project_id: str
    fire_count: int
    missed_count: int
    last_run_id: str
    last_fired_at_ms: int
    audience: str
    revision: int
    role_id: str
    responsibility_id: str
    def __init__(self, schedule_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., note: _Optional[str] = ..., at_ms: _Optional[int] = ..., every: _Optional[_Union[ScheduleRecurrence, _Mapping]] = ..., state: _Optional[_Union[ScheduleState, str]] = ..., next_due_at_ms: _Optional[int] = ..., created_by: _Optional[str] = ..., created_at_ms: _Optional[int] = ..., project_id: _Optional[str] = ..., fire_count: _Optional[int] = ..., missed_count: _Optional[int] = ..., last_run_id: _Optional[str] = ..., last_fired_at_ms: _Optional[int] = ..., audience: _Optional[str] = ..., revision: _Optional[int] = ..., role_id: _Optional[str] = ..., responsibility_id: _Optional[str] = ...) -> None: ...

class CreateScheduleRequest(_message.Message):
    __slots__ = ("operation_id", "tag_id", "note", "at", "every", "time_zone", "project_id", "role_id", "responsibility_id")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    EVERY_FIELD_NUMBER: _ClassVar[int]
    TIME_ZONE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    ROLE_ID_FIELD_NUMBER: _ClassVar[int]
    RESPONSIBILITY_ID_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    tag_id: str
    note: str
    at: str
    every: str
    time_zone: str
    project_id: str
    role_id: str
    responsibility_id: str
    def __init__(self, operation_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., note: _Optional[str] = ..., at: _Optional[str] = ..., every: _Optional[str] = ..., time_zone: _Optional[str] = ..., project_id: _Optional[str] = ..., role_id: _Optional[str] = ..., responsibility_id: _Optional[str] = ...) -> None: ...

class GetScheduleRequest(_message.Message):
    __slots__ = ("schedule_id",)
    SCHEDULE_ID_FIELD_NUMBER: _ClassVar[int]
    schedule_id: str
    def __init__(self, schedule_id: _Optional[str] = ...) -> None: ...

class PutScheduleRequest(_message.Message):
    __slots__ = ("schedule_id", "tag_id", "note", "every", "time_zone", "project_id", "role_id", "responsibility_id")
    SCHEDULE_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    EVERY_FIELD_NUMBER: _ClassVar[int]
    TIME_ZONE_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    ROLE_ID_FIELD_NUMBER: _ClassVar[int]
    RESPONSIBILITY_ID_FIELD_NUMBER: _ClassVar[int]
    schedule_id: str
    tag_id: str
    note: str
    every: str
    time_zone: str
    project_id: str
    role_id: str
    responsibility_id: str
    def __init__(self, schedule_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., note: _Optional[str] = ..., every: _Optional[str] = ..., time_zone: _Optional[str] = ..., project_id: _Optional[str] = ..., role_id: _Optional[str] = ..., responsibility_id: _Optional[str] = ...) -> None: ...

class BackfillScheduleRequest(_message.Message):
    __slots__ = ("schedule_id", "from_ms")
    SCHEDULE_ID_FIELD_NUMBER: _ClassVar[int]
    FROM_MS_FIELD_NUMBER: _ClassVar[int]
    schedule_id: str
    from_ms: int
    def __init__(self, schedule_id: _Optional[str] = ..., from_ms: _Optional[int] = ...) -> None: ...

class BackfillScheduleResponse(_message.Message):
    __slots__ = ("schedule", "run_ids", "skipped")
    SCHEDULE_FIELD_NUMBER: _ClassVar[int]
    RUN_IDS_FIELD_NUMBER: _ClassVar[int]
    SKIPPED_FIELD_NUMBER: _ClassVar[int]
    schedule: Schedule
    run_ids: _containers.RepeatedScalarFieldContainer[str]
    skipped: int
    def __init__(self, schedule: _Optional[_Union[Schedule, _Mapping]] = ..., run_ids: _Optional[_Iterable[str]] = ..., skipped: _Optional[int] = ...) -> None: ...

class ListSchedulesRequest(_message.Message):
    __slots__ = ("tag_id", "include_finished")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    INCLUDE_FINISHED_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    include_finished: bool
    def __init__(self, tag_id: _Optional[str] = ..., include_finished: _Optional[bool] = ...) -> None: ...

class ListSchedulesResponse(_message.Message):
    __slots__ = ("schedules",)
    SCHEDULES_FIELD_NUMBER: _ClassVar[int]
    schedules: _containers.RepeatedCompositeFieldContainer[Schedule]
    def __init__(self, schedules: _Optional[_Iterable[_Union[Schedule, _Mapping]]] = ...) -> None: ...

class CreateAttemptScheduleRequest(_message.Message):
    __slots__ = ("operation_id", "note", "at", "every", "time_zone")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    NOTE_FIELD_NUMBER: _ClassVar[int]
    AT_FIELD_NUMBER: _ClassVar[int]
    EVERY_FIELD_NUMBER: _ClassVar[int]
    TIME_ZONE_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    note: str
    at: str
    every: str
    time_zone: str
    def __init__(self, operation_id: _Optional[str] = ..., note: _Optional[str] = ..., at: _Optional[str] = ..., every: _Optional[str] = ..., time_zone: _Optional[str] = ...) -> None: ...

class CancelAttemptScheduleRequest(_message.Message):
    __slots__ = ("schedule_id",)
    SCHEDULE_ID_FIELD_NUMBER: _ClassVar[int]
    schedule_id: str
    def __init__(self, schedule_id: _Optional[str] = ...) -> None: ...

class AttemptScheduleResponse(_message.Message):
    __slots__ = ("schedule", "pending", "time_zone")
    SCHEDULE_FIELD_NUMBER: _ClassVar[int]
    PENDING_FIELD_NUMBER: _ClassVar[int]
    TIME_ZONE_FIELD_NUMBER: _ClassVar[int]
    schedule: Schedule
    pending: _containers.RepeatedCompositeFieldContainer[Schedule]
    time_zone: str
    def __init__(self, schedule: _Optional[_Union[Schedule, _Mapping]] = ..., pending: _Optional[_Iterable[_Union[Schedule, _Mapping]]] = ..., time_zone: _Optional[str] = ...) -> None: ...

class SubscriptionRequest(_message.Message):
    __slots__ = ("source", "unsubscribe", "instructions", "filter", "examples", "preview")
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    UNSUBSCRIBE_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    FILTER_FIELD_NUMBER: _ClassVar[int]
    EXAMPLES_FIELD_NUMBER: _ClassVar[int]
    PREVIEW_FIELD_NUMBER: _ClassVar[int]
    source: str
    unsubscribe: bool
    instructions: str
    filter: str
    examples: bool
    preview: bool
    def __init__(self, source: _Optional[str] = ..., unsubscribe: _Optional[bool] = ..., instructions: _Optional[str] = ..., filter: _Optional[str] = ..., examples: _Optional[bool] = ..., preview: _Optional[bool] = ...) -> None: ...

class SubscriptionResult(_message.Message):
    __slots__ = ("summary",)
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    summary: str
    def __init__(self, summary: _Optional[str] = ...) -> None: ...
