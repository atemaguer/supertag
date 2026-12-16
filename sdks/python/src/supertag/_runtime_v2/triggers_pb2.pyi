from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class TriggerDeliveryOutcome(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    TRIGGER_DELIVERY_OUTCOME_UNSPECIFIED: _ClassVar[TriggerDeliveryOutcome]
    TRIGGER_DELIVERY_OUTCOME_ACCEPTED: _ClassVar[TriggerDeliveryOutcome]
    TRIGGER_DELIVERY_OUTCOME_FILTERED: _ClassVar[TriggerDeliveryOutcome]
    TRIGGER_DELIVERY_OUTCOME_DUPLICATE: _ClassVar[TriggerDeliveryOutcome]
    TRIGGER_DELIVERY_OUTCOME_BAD_SIGNATURE: _ClassVar[TriggerDeliveryOutcome]
    TRIGGER_DELIVERY_OUTCOME_REFUSED: _ClassVar[TriggerDeliveryOutcome]
TRIGGER_DELIVERY_OUTCOME_UNSPECIFIED: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_ACCEPTED: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_FILTERED: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_DUPLICATE: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_BAD_SIGNATURE: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_REFUSED: TriggerDeliveryOutcome

class Trigger(_message.Message):
    __slots__ = ("trigger_id", "tag_id", "session_id", "secret", "dedupe", "prompt", "filter", "enabled", "revision", "created_at_ms", "updated_at_ms", "project_id", "project_closed", "role_id", "responsibility_id")
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    DEDUPE_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    FILTER_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_CLOSED_FIELD_NUMBER: _ClassVar[int]
    ROLE_ID_FIELD_NUMBER: _ClassVar[int]
    RESPONSIBILITY_ID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    tag_id: str
    session_id: str
    secret: str
    dedupe: str
    prompt: str
    filter: str
    enabled: bool
    revision: int
    created_at_ms: int
    updated_at_ms: int
    project_id: str
    project_closed: bool
    role_id: str
    responsibility_id: str
    def __init__(self, trigger_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., secret: _Optional[str] = ..., dedupe: _Optional[str] = ..., prompt: _Optional[str] = ..., filter: _Optional[str] = ..., enabled: _Optional[bool] = ..., revision: _Optional[int] = ..., created_at_ms: _Optional[int] = ..., updated_at_ms: _Optional[int] = ..., project_id: _Optional[str] = ..., project_closed: _Optional[bool] = ..., role_id: _Optional[str] = ..., responsibility_id: _Optional[str] = ...) -> None: ...

class PutTriggerRequest(_message.Message):
    __slots__ = ("trigger_id", "tag_id", "session_id", "secret", "dedupe", "prompt", "filter", "enabled", "project_id", "role_id", "responsibility_id")
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    DEDUPE_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    FILTER_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    ROLE_ID_FIELD_NUMBER: _ClassVar[int]
    RESPONSIBILITY_ID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    tag_id: str
    session_id: str
    secret: str
    dedupe: str
    prompt: str
    filter: str
    enabled: bool
    project_id: str
    role_id: str
    responsibility_id: str
    def __init__(self, trigger_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., secret: _Optional[str] = ..., dedupe: _Optional[str] = ..., prompt: _Optional[str] = ..., filter: _Optional[str] = ..., enabled: _Optional[bool] = ..., project_id: _Optional[str] = ..., role_id: _Optional[str] = ..., responsibility_id: _Optional[str] = ...) -> None: ...

class GetTriggerRequest(_message.Message):
    __slots__ = ("trigger_id",)
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    def __init__(self, trigger_id: _Optional[str] = ...) -> None: ...

class ListTriggersRequest(_message.Message):
    __slots__ = ("tag_id", "project_id")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    project_id: str
    def __init__(self, tag_id: _Optional[str] = ..., project_id: _Optional[str] = ...) -> None: ...

class ListTriggersResponse(_message.Message):
    __slots__ = ("triggers",)
    TRIGGERS_FIELD_NUMBER: _ClassVar[int]
    triggers: _containers.RepeatedCompositeFieldContainer[Trigger]
    def __init__(self, triggers: _Optional[_Iterable[_Union[Trigger, _Mapping]]] = ...) -> None: ...

class ListTriggerDeliveriesRequest(_message.Message):
    __slots__ = ("trigger_id",)
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    def __init__(self, trigger_id: _Optional[str] = ...) -> None: ...

class ListTriggerDeliveriesResponse(_message.Message):
    __slots__ = ("deliveries",)
    DELIVERIES_FIELD_NUMBER: _ClassVar[int]
    deliveries: _containers.RepeatedCompositeFieldContainer[TriggerDelivery]
    def __init__(self, deliveries: _Optional[_Iterable[_Union[TriggerDelivery, _Mapping]]] = ...) -> None: ...

class TriggerDelivery(_message.Message):
    __slots__ = ("delivery_id", "trigger_id", "outcome", "received_at_ms", "dedupe_id", "run_id", "body_bytes", "reason")
    DELIVERY_ID_FIELD_NUMBER: _ClassVar[int]
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    RECEIVED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DEDUPE_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    BODY_BYTES_FIELD_NUMBER: _ClassVar[int]
    REASON_FIELD_NUMBER: _ClassVar[int]
    delivery_id: str
    trigger_id: str
    outcome: TriggerDeliveryOutcome
    received_at_ms: int
    dedupe_id: str
    run_id: str
    body_bytes: int
    reason: str
    def __init__(self, delivery_id: _Optional[str] = ..., trigger_id: _Optional[str] = ..., outcome: _Optional[_Union[TriggerDeliveryOutcome, str]] = ..., received_at_ms: _Optional[int] = ..., dedupe_id: _Optional[str] = ..., run_id: _Optional[str] = ..., body_bytes: _Optional[int] = ..., reason: _Optional[str] = ...) -> None: ...

class DeliverTriggerEventRequest(_message.Message):
    __slots__ = ("trigger_id", "body", "signature_valid")
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    SIGNATURE_VALID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    body: bytes
    signature_valid: bool
    def __init__(self, trigger_id: _Optional[str] = ..., body: _Optional[bytes] = ..., signature_valid: _Optional[bool] = ...) -> None: ...

class EventSource(_message.Message):
    __slots__ = ("id", "secret", "event_type", "resource", "allowed_tags", "revision", "subscribers", "recent", "data_schema", "example_tags")
    ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FIELD_NUMBER: _ClassVar[int]
    EVENT_TYPE_FIELD_NUMBER: _ClassVar[int]
    RESOURCE_FIELD_NUMBER: _ClassVar[int]
    ALLOWED_TAGS_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    SUBSCRIBERS_FIELD_NUMBER: _ClassVar[int]
    RECENT_FIELD_NUMBER: _ClassVar[int]
    DATA_SCHEMA_FIELD_NUMBER: _ClassVar[int]
    EXAMPLE_TAGS_FIELD_NUMBER: _ClassVar[int]
    id: str
    secret: str
    event_type: str
    resource: str
    allowed_tags: _containers.RepeatedScalarFieldContainer[str]
    revision: int
    subscribers: _containers.RepeatedScalarFieldContainer[str]
    recent: _containers.RepeatedCompositeFieldContainer[EventReceipt]
    data_schema: str
    example_tags: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, id: _Optional[str] = ..., secret: _Optional[str] = ..., event_type: _Optional[str] = ..., resource: _Optional[str] = ..., allowed_tags: _Optional[_Iterable[str]] = ..., revision: _Optional[int] = ..., subscribers: _Optional[_Iterable[str]] = ..., recent: _Optional[_Iterable[_Union[EventReceipt, _Mapping]]] = ..., data_schema: _Optional[str] = ..., example_tags: _Optional[_Iterable[str]] = ...) -> None: ...

class PublishEventRequest(_message.Message):
    __slots__ = ("source", "revision", "body")
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    source: str
    revision: int
    body: bytes
    def __init__(self, source: _Optional[str] = ..., revision: _Optional[int] = ..., body: _Optional[bytes] = ...) -> None: ...

class EventReceipt(_message.Message):
    __slots__ = ("event_id", "run_ids", "throttled", "duplicate")
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_IDS_FIELD_NUMBER: _ClassVar[int]
    THROTTLED_FIELD_NUMBER: _ClassVar[int]
    DUPLICATE_FIELD_NUMBER: _ClassVar[int]
    event_id: str
    run_ids: _containers.RepeatedScalarFieldContainer[str]
    throttled: _containers.RepeatedScalarFieldContainer[str]
    duplicate: bool
    def __init__(self, event_id: _Optional[str] = ..., run_ids: _Optional[_Iterable[str]] = ..., throttled: _Optional[_Iterable[str]] = ..., duplicate: _Optional[bool] = ...) -> None: ...

class HistoricalExample(_message.Message):
    __slots__ = ("event_id", "occurred_at_ms", "data_json")
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    OCCURRED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DATA_JSON_FIELD_NUMBER: _ClassVar[int]
    event_id: str
    occurred_at_ms: int
    data_json: str
    def __init__(self, event_id: _Optional[str] = ..., occurred_at_ms: _Optional[int] = ..., data_json: _Optional[str] = ...) -> None: ...

class ImportExamplesRequest(_message.Message):
    __slots__ = ("source", "revision", "examples")
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    EXAMPLES_FIELD_NUMBER: _ClassVar[int]
    source: str
    revision: int
    examples: _containers.RepeatedCompositeFieldContainer[HistoricalExample]
    def __init__(self, source: _Optional[str] = ..., revision: _Optional[int] = ..., examples: _Optional[_Iterable[_Union[HistoricalExample, _Mapping]]] = ...) -> None: ...

class ImportExamplesResponse(_message.Message):
    __slots__ = ("available",)
    AVAILABLE_FIELD_NUMBER: _ClassVar[int]
    available: int
    def __init__(self, available: _Optional[int] = ...) -> None: ...

class InspectSubscriptionRequest(_message.Message):
    __slots__ = ("source", "tag_id")
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    source: str
    tag_id: str
    def __init__(self, source: _Optional[str] = ..., tag_id: _Optional[str] = ...) -> None: ...

class FilterEvidence(_message.Message):
    __slots__ = ("tested_at_ms", "samples", "matched", "imported")
    TESTED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    SAMPLES_FIELD_NUMBER: _ClassVar[int]
    MATCHED_FIELD_NUMBER: _ClassVar[int]
    IMPORTED_FIELD_NUMBER: _ClassVar[int]
    tested_at_ms: int
    samples: int
    matched: int
    imported: int
    def __init__(self, tested_at_ms: _Optional[int] = ..., samples: _Optional[int] = ..., matched: _Optional[int] = ..., imported: _Optional[int] = ...) -> None: ...

class SubscriptionChange(_message.Message):
    __slots__ = ("position", "action", "revision", "changed_at_ms", "instructions", "filter", "run_id", "project_id", "evidence")
    POSITION_FIELD_NUMBER: _ClassVar[int]
    ACTION_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    CHANGED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    INSTRUCTIONS_FIELD_NUMBER: _ClassVar[int]
    FILTER_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    EVIDENCE_FIELD_NUMBER: _ClassVar[int]
    position: int
    action: str
    revision: int
    changed_at_ms: int
    instructions: str
    filter: str
    run_id: str
    project_id: str
    evidence: FilterEvidence
    def __init__(self, position: _Optional[int] = ..., action: _Optional[str] = ..., revision: _Optional[int] = ..., changed_at_ms: _Optional[int] = ..., instructions: _Optional[str] = ..., filter: _Optional[str] = ..., run_id: _Optional[str] = ..., project_id: _Optional[str] = ..., evidence: _Optional[_Union[FilterEvidence, _Mapping]] = ...) -> None: ...

class SubscriptionDelivery(_message.Message):
    __slots__ = ("event_id", "received_at_ms", "outcome", "run_id", "change_position")
    EVENT_ID_FIELD_NUMBER: _ClassVar[int]
    RECEIVED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    CHANGE_POSITION_FIELD_NUMBER: _ClassVar[int]
    event_id: str
    received_at_ms: int
    outcome: str
    run_id: str
    change_position: int
    def __init__(self, event_id: _Optional[str] = ..., received_at_ms: _Optional[int] = ..., outcome: _Optional[str] = ..., run_id: _Optional[str] = ..., change_position: _Optional[int] = ...) -> None: ...

class SubscriptionInspection(_message.Message):
    __slots__ = ("source", "tag_id", "revision", "granted", "examples", "active", "history", "deliveries")
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    GRANTED_FIELD_NUMBER: _ClassVar[int]
    EXAMPLES_FIELD_NUMBER: _ClassVar[int]
    ACTIVE_FIELD_NUMBER: _ClassVar[int]
    HISTORY_FIELD_NUMBER: _ClassVar[int]
    DELIVERIES_FIELD_NUMBER: _ClassVar[int]
    source: str
    tag_id: str
    revision: int
    granted: bool
    examples: bool
    active: SubscriptionChange
    history: _containers.RepeatedCompositeFieldContainer[SubscriptionChange]
    deliveries: _containers.RepeatedCompositeFieldContainer[SubscriptionDelivery]
    def __init__(self, source: _Optional[str] = ..., tag_id: _Optional[str] = ..., revision: _Optional[int] = ..., granted: _Optional[bool] = ..., examples: _Optional[bool] = ..., active: _Optional[_Union[SubscriptionChange, _Mapping]] = ..., history: _Optional[_Iterable[_Union[SubscriptionChange, _Mapping]]] = ..., deliveries: _Optional[_Iterable[_Union[SubscriptionDelivery, _Mapping]]] = ...) -> None: ...
