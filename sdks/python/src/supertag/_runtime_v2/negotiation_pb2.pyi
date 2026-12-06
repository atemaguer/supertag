from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ServiceRole(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    SERVICE_ROLE_UNSPECIFIED: _ClassVar[ServiceRole]
    SERVICE_ROLE_CONTROL_PLANE: _ClassVar[ServiceRole]
    SERVICE_ROLE_GATEWAY: _ClassVar[ServiceRole]
    SERVICE_ROLE_WORKER_HOST: _ClassVar[ServiceRole]
    SERVICE_ROLE_CLIENT: _ClassVar[ServiceRole]

class ProtocolStatus(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    PROTOCOL_STATUS_UNSPECIFIED: _ClassVar[ProtocolStatus]
    PROTOCOL_STATUS_CURRENT: _ClassVar[ProtocolStatus]
    PROTOCOL_STATUS_DEPRECATED: _ClassVar[ProtocolStatus]
    PROTOCOL_STATUS_UNSUPPORTED: _ClassVar[ProtocolStatus]
SERVICE_ROLE_UNSPECIFIED: ServiceRole
SERVICE_ROLE_CONTROL_PLANE: ServiceRole
SERVICE_ROLE_GATEWAY: ServiceRole
SERVICE_ROLE_WORKER_HOST: ServiceRole
SERVICE_ROLE_CLIENT: ServiceRole
PROTOCOL_STATUS_UNSPECIFIED: ProtocolStatus
PROTOCOL_STATUS_CURRENT: ProtocolStatus
PROTOCOL_STATUS_DEPRECATED: ProtocolStatus
PROTOCOL_STATUS_UNSUPPORTED: ProtocolStatus

class NegotiateProtocolRequest(_message.Message):
    __slots__ = ("role", "protocol_versions", "build_version", "protocol_minor", "protocol")
    ROLE_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_VERSIONS_FIELD_NUMBER: _ClassVar[int]
    BUILD_VERSION_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_MINOR_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    role: ServiceRole
    protocol_versions: _containers.RepeatedScalarFieldContainer[int]
    build_version: str
    protocol_minor: int
    protocol: str
    def __init__(self, role: _Optional[_Union[ServiceRole, str]] = ..., protocol_versions: _Optional[_Iterable[int]] = ..., build_version: _Optional[str] = ..., protocol_minor: _Optional[int] = ..., protocol: _Optional[str] = ...) -> None: ...

class NegotiateProtocolResponse(_message.Message):
    __slots__ = ("role", "protocol_version", "protocol_versions", "build_version", "protocol_minor", "protocol", "status", "sunset_at_ms", "minimum_version", "upgrade_to")
    ROLE_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_VERSION_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_VERSIONS_FIELD_NUMBER: _ClassVar[int]
    BUILD_VERSION_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_MINOR_FIELD_NUMBER: _ClassVar[int]
    PROTOCOL_FIELD_NUMBER: _ClassVar[int]
    STATUS_FIELD_NUMBER: _ClassVar[int]
    SUNSET_AT_MS_FIELD_NUMBER: _ClassVar[int]
    MINIMUM_VERSION_FIELD_NUMBER: _ClassVar[int]
    UPGRADE_TO_FIELD_NUMBER: _ClassVar[int]
    role: ServiceRole
    protocol_version: int
    protocol_versions: _containers.RepeatedScalarFieldContainer[int]
    build_version: str
    protocol_minor: int
    protocol: str
    status: ProtocolStatus
    sunset_at_ms: int
    minimum_version: str
    upgrade_to: str
    def __init__(self, role: _Optional[_Union[ServiceRole, str]] = ..., protocol_version: _Optional[int] = ..., protocol_versions: _Optional[_Iterable[int]] = ..., build_version: _Optional[str] = ..., protocol_minor: _Optional[int] = ..., protocol: _Optional[str] = ..., status: _Optional[_Union[ProtocolStatus, str]] = ..., sunset_at_ms: _Optional[int] = ..., minimum_version: _Optional[str] = ..., upgrade_to: _Optional[str] = ...) -> None: ...
