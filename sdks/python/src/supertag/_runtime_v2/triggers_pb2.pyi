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
TRIGGER_DELIVERY_OUTCOME_UNSPECIFIED: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_ACCEPTED: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_FILTERED: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_DUPLICATE: TriggerDeliveryOutcome
TRIGGER_DELIVERY_OUTCOME_BAD_SIGNATURE: TriggerDeliveryOutcome

class Trigger(_message.Message):
    __slots__ = ("trigger_id", "tag_id", "session_id", "secret_file", "dedupe", "prompt", "filter", "enabled", "revision", "created_at_ms", "updated_at_ms")
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FILE_FIELD_NUMBER: _ClassVar[int]
    DEDUPE_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    FILTER_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    tag_id: str
    session_id: str
    secret_file: str
    dedupe: str
    prompt: str
    filter: str
    enabled: bool
    revision: int
    created_at_ms: int
    updated_at_ms: int
    def __init__(self, trigger_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., secret_file: _Optional[str] = ..., dedupe: _Optional[str] = ..., prompt: _Optional[str] = ..., filter: _Optional[str] = ..., enabled: _Optional[bool] = ..., revision: _Optional[int] = ..., created_at_ms: _Optional[int] = ..., updated_at_ms: _Optional[int] = ...) -> None: ...

class PutTriggerRequest(_message.Message):
    __slots__ = ("trigger_id", "tag_id", "session_id", "secret_file", "dedupe", "prompt", "filter", "enabled")
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    SECRET_FILE_FIELD_NUMBER: _ClassVar[int]
    DEDUPE_FIELD_NUMBER: _ClassVar[int]
    PROMPT_FIELD_NUMBER: _ClassVar[int]
    FILTER_FIELD_NUMBER: _ClassVar[int]
    ENABLED_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    tag_id: str
    session_id: str
    secret_file: str
    dedupe: str
    prompt: str
    filter: str
    enabled: bool
    def __init__(self, trigger_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., secret_file: _Optional[str] = ..., dedupe: _Optional[str] = ..., prompt: _Optional[str] = ..., filter: _Optional[str] = ..., enabled: _Optional[bool] = ...) -> None: ...

class GetTriggerRequest(_message.Message):
    __slots__ = ("trigger_id",)
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    def __init__(self, trigger_id: _Optional[str] = ...) -> None: ...

class ListTriggersRequest(_message.Message):
    __slots__ = ("tag_id",)
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    def __init__(self, tag_id: _Optional[str] = ...) -> None: ...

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
    __slots__ = ("delivery_id", "trigger_id", "outcome", "received_at_ms", "dedupe_id", "task_id", "body_bytes")
    DELIVERY_ID_FIELD_NUMBER: _ClassVar[int]
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    OUTCOME_FIELD_NUMBER: _ClassVar[int]
    RECEIVED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DEDUPE_ID_FIELD_NUMBER: _ClassVar[int]
    TASK_ID_FIELD_NUMBER: _ClassVar[int]
    BODY_BYTES_FIELD_NUMBER: _ClassVar[int]
    delivery_id: str
    trigger_id: str
    outcome: TriggerDeliveryOutcome
    received_at_ms: int
    dedupe_id: str
    task_id: str
    body_bytes: int
    def __init__(self, delivery_id: _Optional[str] = ..., trigger_id: _Optional[str] = ..., outcome: _Optional[_Union[TriggerDeliveryOutcome, str]] = ..., received_at_ms: _Optional[int] = ..., dedupe_id: _Optional[str] = ..., task_id: _Optional[str] = ..., body_bytes: _Optional[int] = ...) -> None: ...

class DeliverTriggerEventRequest(_message.Message):
    __slots__ = ("trigger_id", "body", "signature_valid")
    TRIGGER_ID_FIELD_NUMBER: _ClassVar[int]
    BODY_FIELD_NUMBER: _ClassVar[int]
    SIGNATURE_VALID_FIELD_NUMBER: _ClassVar[int]
    trigger_id: str
    body: bytes
    signature_valid: bool
    def __init__(self, trigger_id: _Optional[str] = ..., body: _Optional[bytes] = ..., signature_valid: _Optional[bool] = ...) -> None: ...
