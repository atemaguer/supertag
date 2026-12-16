from . import runtime_pb2 as _runtime_pb2
from google.protobuf.internal import containers as _containers
from google.protobuf.internal import enum_type_wrapper as _enum_type_wrapper
from google.protobuf import descriptor as _descriptor
from google.protobuf import message as _message
from collections.abc import Iterable as _Iterable, Mapping as _Mapping
from typing import ClassVar as _ClassVar, Optional as _Optional, Union as _Union

DESCRIPTOR: _descriptor.FileDescriptor

class ArtifactDelivery(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ARTIFACT_DELIVERY_UNSPECIFIED: _ClassVar[ArtifactDelivery]
    ARTIFACT_DELIVERY_READ: _ClassVar[ArtifactDelivery]
    ARTIFACT_DELIVERY_MATERIALIZE: _ClassVar[ArtifactDelivery]

class ArtifactAcquisitionState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ARTIFACT_ACQUISITION_STATE_UNSPECIFIED: _ClassVar[ArtifactAcquisitionState]
    ARTIFACT_ACQUISITION_STATE_AUTHORIZED: _ClassVar[ArtifactAcquisitionState]
    ARTIFACT_ACQUISITION_STATE_DELIVERED: _ClassVar[ArtifactAcquisitionState]
    ARTIFACT_ACQUISITION_STATE_FAILED: _ClassVar[ArtifactAcquisitionState]
    ARTIFACT_ACQUISITION_STATE_UNCERTAIN: _ClassVar[ArtifactAcquisitionState]

class ArtifactVolumeCopyState(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    ARTIFACT_VOLUME_COPY_STATE_UNSPECIFIED: _ClassVar[ArtifactVolumeCopyState]
    ARTIFACT_VOLUME_COPY_STATE_RESERVED: _ClassVar[ArtifactVolumeCopyState]
    ARTIFACT_VOLUME_COPY_STATE_VERIFIED: _ClassVar[ArtifactVolumeCopyState]

class VolumeObjectPurpose(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    VOLUME_OBJECT_PURPOSE_UNSPECIFIED: _ClassVar[VolumeObjectPurpose]
    VOLUME_OBJECT_PURPOSE_SESSION_CHECKPOINT: _ClassVar[VolumeObjectPurpose]
    VOLUME_OBJECT_PURPOSE_NATIVE_MEMORY_BLOB: _ClassVar[VolumeObjectPurpose]
    VOLUME_OBJECT_PURPOSE_ACQUIRED_FILE: _ClassVar[VolumeObjectPurpose]
    VOLUME_OBJECT_PURPOSE_TRACE_OBJECT: _ClassVar[VolumeObjectPurpose]
    VOLUME_OBJECT_PURPOSE_TAG_CONTEXT: _ClassVar[VolumeObjectPurpose]

class VolumeAccess(int, metaclass=_enum_type_wrapper.EnumTypeWrapper):
    __slots__ = ()
    VOLUME_ACCESS_UNSPECIFIED: _ClassVar[VolumeAccess]
    VOLUME_ACCESS_WRITE: _ClassVar[VolumeAccess]
    VOLUME_ACCESS_READ: _ClassVar[VolumeAccess]
ARTIFACT_DELIVERY_UNSPECIFIED: ArtifactDelivery
ARTIFACT_DELIVERY_READ: ArtifactDelivery
ARTIFACT_DELIVERY_MATERIALIZE: ArtifactDelivery
ARTIFACT_ACQUISITION_STATE_UNSPECIFIED: ArtifactAcquisitionState
ARTIFACT_ACQUISITION_STATE_AUTHORIZED: ArtifactAcquisitionState
ARTIFACT_ACQUISITION_STATE_DELIVERED: ArtifactAcquisitionState
ARTIFACT_ACQUISITION_STATE_FAILED: ArtifactAcquisitionState
ARTIFACT_ACQUISITION_STATE_UNCERTAIN: ArtifactAcquisitionState
ARTIFACT_VOLUME_COPY_STATE_UNSPECIFIED: ArtifactVolumeCopyState
ARTIFACT_VOLUME_COPY_STATE_RESERVED: ArtifactVolumeCopyState
ARTIFACT_VOLUME_COPY_STATE_VERIFIED: ArtifactVolumeCopyState
VOLUME_OBJECT_PURPOSE_UNSPECIFIED: VolumeObjectPurpose
VOLUME_OBJECT_PURPOSE_SESSION_CHECKPOINT: VolumeObjectPurpose
VOLUME_OBJECT_PURPOSE_NATIVE_MEMORY_BLOB: VolumeObjectPurpose
VOLUME_OBJECT_PURPOSE_ACQUIRED_FILE: VolumeObjectPurpose
VOLUME_OBJECT_PURPOSE_TRACE_OBJECT: VolumeObjectPurpose
VOLUME_OBJECT_PURPOSE_TAG_CONTEXT: VolumeObjectPurpose
VOLUME_ACCESS_UNSPECIFIED: VolumeAccess
VOLUME_ACCESS_WRITE: VolumeAccess
VOLUME_ACCESS_READ: VolumeAccess

class ArtifactDescription(_message.Message):
    __slots__ = ("title", "kind", "summary")
    TITLE_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    title: str
    kind: str
    summary: str
    def __init__(self, title: _Optional[str] = ..., kind: _Optional[str] = ..., summary: _Optional[str] = ...) -> None: ...

class ArtifactFile(_message.Message):
    __slots__ = ("path", "blob", "git_output")
    PATH_FIELD_NUMBER: _ClassVar[int]
    BLOB_FIELD_NUMBER: _ClassVar[int]
    GIT_OUTPUT_FIELD_NUMBER: _ClassVar[int]
    path: str
    blob: _runtime_pb2.BlobReference
    git_output: GitOutputSnapshot
    def __init__(self, path: _Optional[str] = ..., blob: _Optional[_Union[_runtime_pb2.BlobReference, _Mapping]] = ..., git_output: _Optional[_Union[GitOutputSnapshot, _Mapping]] = ...) -> None: ...

class GitOutputSnapshot(_message.Message):
    __slots__ = ("start_commit", "head_commit", "remote", "tracked_paths", "deleted_paths", "referenced_paths")
    START_COMMIT_FIELD_NUMBER: _ClassVar[int]
    HEAD_COMMIT_FIELD_NUMBER: _ClassVar[int]
    REMOTE_FIELD_NUMBER: _ClassVar[int]
    TRACKED_PATHS_FIELD_NUMBER: _ClassVar[int]
    DELETED_PATHS_FIELD_NUMBER: _ClassVar[int]
    REFERENCED_PATHS_FIELD_NUMBER: _ClassVar[int]
    start_commit: str
    head_commit: str
    remote: str
    tracked_paths: _containers.RepeatedScalarFieldContainer[str]
    deleted_paths: _containers.RepeatedScalarFieldContainer[str]
    referenced_paths: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, start_commit: _Optional[str] = ..., head_commit: _Optional[str] = ..., remote: _Optional[str] = ..., tracked_paths: _Optional[_Iterable[str]] = ..., deleted_paths: _Optional[_Iterable[str]] = ..., referenced_paths: _Optional[_Iterable[str]] = ...) -> None: ...

class ArtifactProducer(_message.Message):
    __slots__ = ("run_id", "attempt_id", "tag_id", "session_id", "project_id", "harness_kind", "native_session_id")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    PROJECT_ID_FIELD_NUMBER: _ClassVar[int]
    HARNESS_KIND_FIELD_NUMBER: _ClassVar[int]
    NATIVE_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    attempt_id: str
    tag_id: str
    session_id: str
    project_id: str
    harness_kind: _runtime_pb2.HarnessKind
    native_session_id: str
    def __init__(self, run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., project_id: _Optional[str] = ..., harness_kind: _Optional[_Union[_runtime_pb2.HarnessKind, str]] = ..., native_session_id: _Optional[str] = ...) -> None: ...

class ArtifactSummary(_message.Message):
    __slots__ = ("artifact_id", "description", "producer", "file_count", "byte_length", "captured_at_ms", "declared_run_output")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    PRODUCER_FIELD_NUMBER: _ClassVar[int]
    FILE_COUNT_FIELD_NUMBER: _ClassVar[int]
    BYTE_LENGTH_FIELD_NUMBER: _ClassVar[int]
    CAPTURED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    DECLARED_RUN_OUTPUT_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    description: ArtifactDescription
    producer: ArtifactProducer
    file_count: int
    byte_length: int
    captured_at_ms: int
    declared_run_output: bool
    def __init__(self, artifact_id: _Optional[str] = ..., description: _Optional[_Union[ArtifactDescription, _Mapping]] = ..., producer: _Optional[_Union[ArtifactProducer, _Mapping]] = ..., file_count: _Optional[int] = ..., byte_length: _Optional[int] = ..., captured_at_ms: _Optional[int] = ..., declared_run_output: _Optional[bool] = ...) -> None: ...

class CapturedArtifact(_message.Message):
    __slots__ = ("summary", "files", "inputs", "volume_copies")
    SUMMARY_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    INPUTS_FIELD_NUMBER: _ClassVar[int]
    VOLUME_COPIES_FIELD_NUMBER: _ClassVar[int]
    summary: ArtifactSummary
    files: _containers.RepeatedCompositeFieldContainer[ArtifactFile]
    inputs: _containers.RepeatedCompositeFieldContainer[_runtime_pb2.ArtifactSelection]
    volume_copies: _containers.RepeatedCompositeFieldContainer[ArtifactVolumeCopy]
    def __init__(self, summary: _Optional[_Union[ArtifactSummary, _Mapping]] = ..., files: _Optional[_Iterable[_Union[ArtifactFile, _Mapping]]] = ..., inputs: _Optional[_Iterable[_Union[_runtime_pb2.ArtifactSelection, _Mapping]]] = ..., volume_copies: _Optional[_Iterable[_Union[ArtifactVolumeCopy, _Mapping]]] = ...) -> None: ...

class ArtifactAcquisition(_message.Message):
    __slots__ = ("acquisition_id", "operation_id", "run_id", "attempt_id", "artifact_id", "files", "delivery", "destination", "state", "created_at_ms", "updated_at_ms")
    ACQUISITION_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    UPDATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    acquisition_id: str
    operation_id: str
    run_id: str
    attempt_id: str
    artifact_id: str
    files: _containers.RepeatedCompositeFieldContainer[ArtifactFile]
    delivery: ArtifactDelivery
    destination: str
    state: ArtifactAcquisitionState
    created_at_ms: int
    updated_at_ms: int
    def __init__(self, acquisition_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., artifact_id: _Optional[str] = ..., files: _Optional[_Iterable[_Union[ArtifactFile, _Mapping]]] = ..., delivery: _Optional[_Union[ArtifactDelivery, str]] = ..., destination: _Optional[str] = ..., state: _Optional[_Union[ArtifactAcquisitionState, str]] = ..., created_at_ms: _Optional[int] = ..., updated_at_ms: _Optional[int] = ...) -> None: ...

class FindAttemptArtifactsRequest(_message.Message):
    __slots__ = ("query", "kind", "run_id", "limit", "before_order")
    QUERY_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    query: str
    kind: str
    run_id: str
    limit: int
    before_order: int
    def __init__(self, query: _Optional[str] = ..., kind: _Optional[str] = ..., run_id: _Optional[str] = ..., limit: _Optional[int] = ..., before_order: _Optional[int] = ...) -> None: ...

class InspectAttemptArtifactRequest(_message.Message):
    __slots__ = ("artifact_id",)
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    def __init__(self, artifact_id: _Optional[str] = ...) -> None: ...

class AcquireArtifactRequest(_message.Message):
    __slots__ = ("operation_id", "artifact_id", "paths", "delivery", "destination")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATHS_FIELD_NUMBER: _ClassVar[int]
    DELIVERY_FIELD_NUMBER: _ClassVar[int]
    DESTINATION_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    artifact_id: str
    paths: _containers.RepeatedScalarFieldContainer[str]
    delivery: ArtifactDelivery
    destination: str
    def __init__(self, operation_id: _Optional[str] = ..., artifact_id: _Optional[str] = ..., paths: _Optional[_Iterable[str]] = ..., delivery: _Optional[_Union[ArtifactDelivery, str]] = ..., destination: _Optional[str] = ...) -> None: ...

class SettleArtifactAcquisitionRequest(_message.Message):
    __slots__ = ("acquisition_id", "state")
    ACQUISITION_ID_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    acquisition_id: str
    state: ArtifactAcquisitionState
    def __init__(self, acquisition_id: _Optional[str] = ..., state: _Optional[_Union[ArtifactAcquisitionState, str]] = ...) -> None: ...

class GetAcquiredArtifactFileRequest(_message.Message):
    __slots__ = ("acquisition_id", "path")
    ACQUISITION_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    acquisition_id: str
    path: str
    def __init__(self, acquisition_id: _Optional[str] = ..., path: _Optional[str] = ...) -> None: ...

class HarnessFindArtifactsRequest(_message.Message):
    __slots__ = ("query", "kind", "run_id", "limit", "before_order")
    QUERY_FIELD_NUMBER: _ClassVar[int]
    KIND_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    query: str
    kind: str
    run_id: str
    limit: int
    before_order: int
    def __init__(self, query: _Optional[str] = ..., kind: _Optional[str] = ..., run_id: _Optional[str] = ..., limit: _Optional[int] = ..., before_order: _Optional[int] = ...) -> None: ...

class HarnessReadArtifactRequest(_message.Message):
    __slots__ = ("operation_id", "artifact_id", "path", "offset", "limit")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    artifact_id: str
    path: str
    offset: int
    limit: int
    def __init__(self, operation_id: _Optional[str] = ..., artifact_id: _Optional[str] = ..., path: _Optional[str] = ..., offset: _Optional[int] = ..., limit: _Optional[int] = ...) -> None: ...

class HarnessArtifactPage(_message.Message):
    __slots__ = ("acquisition", "path", "text", "offset", "next_offset", "truncated")
    ACQUISITION_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    TEXT_FIELD_NUMBER: _ClassVar[int]
    OFFSET_FIELD_NUMBER: _ClassVar[int]
    NEXT_OFFSET_FIELD_NUMBER: _ClassVar[int]
    TRUNCATED_FIELD_NUMBER: _ClassVar[int]
    acquisition: ArtifactAcquisition
    path: str
    text: str
    offset: int
    next_offset: int
    truncated: bool
    def __init__(self, acquisition: _Optional[_Union[ArtifactAcquisition, _Mapping]] = ..., path: _Optional[str] = ..., text: _Optional[str] = ..., offset: _Optional[int] = ..., next_offset: _Optional[int] = ..., truncated: _Optional[bool] = ...) -> None: ...

class HarnessAttachArtifactRequest(_message.Message):
    __slots__ = ("operation_id", "artifact_id", "paths")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATHS_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    artifact_id: str
    paths: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, operation_id: _Optional[str] = ..., artifact_id: _Optional[str] = ..., paths: _Optional[_Iterable[str]] = ...) -> None: ...

class HarnessAttachedArtifact(_message.Message):
    __slots__ = ("acquisition", "local_path")
    ACQUISITION_FIELD_NUMBER: _ClassVar[int]
    LOCAL_PATH_FIELD_NUMBER: _ClassVar[int]
    acquisition: ArtifactAcquisition
    local_path: str
    def __init__(self, acquisition: _Optional[_Union[ArtifactAcquisition, _Mapping]] = ..., local_path: _Optional[str] = ...) -> None: ...

class HarnessCaptureArtifactRequest(_message.Message):
    __slots__ = ("operation_id", "description", "paths", "native_session_id")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    PATHS_FIELD_NUMBER: _ClassVar[int]
    NATIVE_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    description: ArtifactDescription
    paths: _containers.RepeatedScalarFieldContainer[str]
    native_session_id: str
    def __init__(self, operation_id: _Optional[str] = ..., description: _Optional[_Union[ArtifactDescription, _Mapping]] = ..., paths: _Optional[_Iterable[str]] = ..., native_session_id: _Optional[str] = ...) -> None: ...

class CommitArtifactCaptureRequest(_message.Message):
    __slots__ = ("operation_id", "description", "files", "native_session_id", "managed_run_output", "declared_run_output", "source_storage_id")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    DESCRIPTION_FIELD_NUMBER: _ClassVar[int]
    FILES_FIELD_NUMBER: _ClassVar[int]
    NATIVE_SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    MANAGED_RUN_OUTPUT_FIELD_NUMBER: _ClassVar[int]
    DECLARED_RUN_OUTPUT_FIELD_NUMBER: _ClassVar[int]
    SOURCE_STORAGE_ID_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    description: ArtifactDescription
    files: _containers.RepeatedCompositeFieldContainer[ArtifactFile]
    native_session_id: str
    managed_run_output: bool
    declared_run_output: bool
    source_storage_id: str
    def __init__(self, operation_id: _Optional[str] = ..., description: _Optional[_Union[ArtifactDescription, _Mapping]] = ..., files: _Optional[_Iterable[_Union[ArtifactFile, _Mapping]]] = ..., native_session_id: _Optional[str] = ..., managed_run_output: _Optional[bool] = ..., declared_run_output: _Optional[bool] = ..., source_storage_id: _Optional[str] = ...) -> None: ...

class GetCapturedArtifactRequest(_message.Message):
    __slots__ = ("artifact_id",)
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    def __init__(self, artifact_id: _Optional[str] = ...) -> None: ...

class ListCapturedArtifactsRequest(_message.Message):
    __slots__ = ("run_id", "limit", "before_order")
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    run_id: str
    limit: int
    before_order: int
    def __init__(self, run_id: _Optional[str] = ..., limit: _Optional[int] = ..., before_order: _Optional[int] = ...) -> None: ...

class ListCapturedArtifactsResponse(_message.Message):
    __slots__ = ("artifacts", "next_before_order")
    ARTIFACTS_FIELD_NUMBER: _ClassVar[int]
    NEXT_BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    artifacts: _containers.RepeatedCompositeFieldContainer[ArtifactSummary]
    next_before_order: int
    def __init__(self, artifacts: _Optional[_Iterable[_Union[ArtifactSummary, _Mapping]]] = ..., next_before_order: _Optional[int] = ...) -> None: ...

class DownloadArtifactFileRequest(_message.Message):
    __slots__ = ("artifact_id", "path")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    path: str
    def __init__(self, artifact_id: _Optional[str] = ..., path: _Optional[str] = ...) -> None: ...

class ArtifactDownload(_message.Message):
    __slots__ = ("file", "chunk")
    FILE_FIELD_NUMBER: _ClassVar[int]
    CHUNK_FIELD_NUMBER: _ClassVar[int]
    file: ArtifactFile
    chunk: bytes
    def __init__(self, file: _Optional[_Union[ArtifactFile, _Mapping]] = ..., chunk: _Optional[bytes] = ...) -> None: ...

class GetTraceObjectRequest(_message.Message):
    __slots__ = ("attempt_id", "name", "segment", "part")
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    NAME_FIELD_NUMBER: _ClassVar[int]
    SEGMENT_FIELD_NUMBER: _ClassVar[int]
    PART_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    name: str
    segment: int
    part: int
    def __init__(self, attempt_id: _Optional[str] = ..., name: _Optional[str] = ..., segment: _Optional[int] = ..., part: _Optional[int] = ...) -> None: ...

class StoredTraceObject(_message.Message):
    __slots__ = ("object", "backend", "content", "volume", "presigned", "key", "holder_host_id", "parts")
    OBJECT_FIELD_NUMBER: _ClassVar[int]
    BACKEND_FIELD_NUMBER: _ClassVar[int]
    CONTENT_FIELD_NUMBER: _ClassVar[int]
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    PRESIGNED_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    HOLDER_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    PARTS_FIELD_NUMBER: _ClassVar[int]
    object: _runtime_pb2.TraceObject
    backend: _runtime_pb2.TraceBackend
    content: bytes
    volume: ArtifactVolume
    presigned: ArtifactVolumeUpload
    key: str
    holder_host_id: str
    parts: int
    def __init__(self, object: _Optional[_Union[_runtime_pb2.TraceObject, _Mapping]] = ..., backend: _Optional[_Union[_runtime_pb2.TraceBackend, str]] = ..., content: _Optional[bytes] = ..., volume: _Optional[_Union[ArtifactVolume, _Mapping]] = ..., presigned: _Optional[_Union[ArtifactVolumeUpload, _Mapping]] = ..., key: _Optional[str] = ..., holder_host_id: _Optional[str] = ..., parts: _Optional[int] = ...) -> None: ...

class DeleteTraceRequest(_message.Message):
    __slots__ = ("attempt_id",)
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    attempt_id: str
    def __init__(self, attempt_id: _Optional[str] = ...) -> None: ...

class DeleteTraceResponse(_message.Message):
    __slots__ = ("host_keys",)
    HOST_KEYS_FIELD_NUMBER: _ClassVar[int]
    host_keys: _containers.RepeatedScalarFieldContainer[str]
    def __init__(self, host_keys: _Optional[_Iterable[str]] = ...) -> None: ...

class SearchTracesRequest(_message.Message):
    __slots__ = ("query", "tag_id", "session_id", "harness", "since_ms", "until_ms", "limit", "before")
    QUERY_FIELD_NUMBER: _ClassVar[int]
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    SINCE_MS_FIELD_NUMBER: _ClassVar[int]
    UNTIL_MS_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_FIELD_NUMBER: _ClassVar[int]
    query: str
    tag_id: str
    session_id: str
    harness: str
    since_ms: int
    until_ms: int
    limit: int
    before: int
    def __init__(self, query: _Optional[str] = ..., tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., harness: _Optional[str] = ..., since_ms: _Optional[int] = ..., until_ms: _Optional[int] = ..., limit: _Optional[int] = ..., before: _Optional[int] = ...) -> None: ...

class TraceSearchHit(_message.Message):
    __slots__ = ("tag_id", "session_id", "run_id", "attempt_id", "trajectory_id", "step", "source", "harness", "at_ms", "snippet")
    TAG_ID_FIELD_NUMBER: _ClassVar[int]
    SESSION_ID_FIELD_NUMBER: _ClassVar[int]
    RUN_ID_FIELD_NUMBER: _ClassVar[int]
    ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    TRAJECTORY_ID_FIELD_NUMBER: _ClassVar[int]
    STEP_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    HARNESS_FIELD_NUMBER: _ClassVar[int]
    AT_MS_FIELD_NUMBER: _ClassVar[int]
    SNIPPET_FIELD_NUMBER: _ClassVar[int]
    tag_id: str
    session_id: str
    run_id: str
    attempt_id: str
    trajectory_id: str
    step: int
    source: str
    harness: str
    at_ms: int
    snippet: str
    def __init__(self, tag_id: _Optional[str] = ..., session_id: _Optional[str] = ..., run_id: _Optional[str] = ..., attempt_id: _Optional[str] = ..., trajectory_id: _Optional[str] = ..., step: _Optional[int] = ..., source: _Optional[str] = ..., harness: _Optional[str] = ..., at_ms: _Optional[int] = ..., snippet: _Optional[str] = ...) -> None: ...

class SearchTracesResponse(_message.Message):
    __slots__ = ("hits", "next_before")
    HITS_FIELD_NUMBER: _ClassVar[int]
    NEXT_BEFORE_FIELD_NUMBER: _ClassVar[int]
    hits: _containers.RepeatedCompositeFieldContainer[TraceSearchHit]
    next_before: int
    def __init__(self, hits: _Optional[_Iterable[_Union[TraceSearchHit, _Mapping]]] = ..., next_before: _Optional[int] = ...) -> None: ...

class ArtifactVolume(_message.Message):
    __slots__ = ("volume_id", "source", "revision")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    REVISION_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    revision: int
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ..., revision: _Optional[int] = ...) -> None: ...

class PutArtifactVolumeRequest(_message.Message):
    __slots__ = ("operation_id", "volume_id", "source", "expected_revision")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    volume_id: str
    source: str
    expected_revision: int
    def __init__(self, operation_id: _Optional[str] = ..., volume_id: _Optional[str] = ..., source: _Optional[str] = ..., expected_revision: _Optional[int] = ...) -> None: ...

class GetArtifactVolumeRequest(_message.Message):
    __slots__ = ("volume_id",)
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    def __init__(self, volume_id: _Optional[str] = ...) -> None: ...

class ListArtifactVolumesRequest(_message.Message):
    __slots__ = ("limit", "after_id")
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    AFTER_ID_FIELD_NUMBER: _ClassVar[int]
    limit: int
    after_id: str
    def __init__(self, limit: _Optional[int] = ..., after_id: _Optional[str] = ...) -> None: ...

class ListArtifactVolumesResponse(_message.Message):
    __slots__ = ("volumes", "next_after_id")
    VOLUMES_FIELD_NUMBER: _ClassVar[int]
    NEXT_AFTER_ID_FIELD_NUMBER: _ClassVar[int]
    volumes: _containers.RepeatedCompositeFieldContainer[ArtifactVolume]
    next_after_id: str
    def __init__(self, volumes: _Optional[_Iterable[_Union[ArtifactVolume, _Mapping]]] = ..., next_after_id: _Optional[str] = ...) -> None: ...

class DeleteArtifactVolumeRequest(_message.Message):
    __slots__ = ("operation_id", "volume_id", "expected_revision", "dry_run")
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    EXPECTED_REVISION_FIELD_NUMBER: _ClassVar[int]
    DRY_RUN_FIELD_NUMBER: _ClassVar[int]
    operation_id: str
    volume_id: str
    expected_revision: int
    dry_run: bool
    def __init__(self, operation_id: _Optional[str] = ..., volume_id: _Optional[str] = ..., expected_revision: _Optional[int] = ..., dry_run: _Optional[bool] = ...) -> None: ...

class DeleteArtifactVolumeResponse(_message.Message):
    __slots__ = ("deleted",)
    DELETED_FIELD_NUMBER: _ClassVar[int]
    deleted: bool
    def __init__(self, deleted: _Optional[bool] = ...) -> None: ...

class ArtifactVolumeCopy(_message.Message):
    __slots__ = ("copy_id", "operation_id", "volume", "artifact_id", "file", "storage_key", "state", "created_at_ms", "verified_at_ms", "upload", "host_attested")
    COPY_ID_FIELD_NUMBER: _ClassVar[int]
    OPERATION_ID_FIELD_NUMBER: _ClassVar[int]
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    STORAGE_KEY_FIELD_NUMBER: _ClassVar[int]
    STATE_FIELD_NUMBER: _ClassVar[int]
    CREATED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    VERIFIED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    UPLOAD_FIELD_NUMBER: _ClassVar[int]
    HOST_ATTESTED_FIELD_NUMBER: _ClassVar[int]
    copy_id: str
    operation_id: str
    volume: ArtifactVolume
    artifact_id: str
    file: ArtifactFile
    storage_key: str
    state: ArtifactVolumeCopyState
    created_at_ms: int
    verified_at_ms: int
    upload: ArtifactVolumeUpload
    host_attested: bool
    def __init__(self, copy_id: _Optional[str] = ..., operation_id: _Optional[str] = ..., volume: _Optional[_Union[ArtifactVolume, _Mapping]] = ..., artifact_id: _Optional[str] = ..., file: _Optional[_Union[ArtifactFile, _Mapping]] = ..., storage_key: _Optional[str] = ..., state: _Optional[_Union[ArtifactVolumeCopyState, str]] = ..., created_at_ms: _Optional[int] = ..., verified_at_ms: _Optional[int] = ..., upload: _Optional[_Union[ArtifactVolumeUpload, _Mapping]] = ..., host_attested: _Optional[bool] = ...) -> None: ...

class VolumeObjectGrantRequest(_message.Message):
    __slots__ = ("attempt", "purpose", "access", "native_memory_blob", "acquisition_id", "path", "trace_object")
    ATTEMPT_FIELD_NUMBER: _ClassVar[int]
    PURPOSE_FIELD_NUMBER: _ClassVar[int]
    ACCESS_FIELD_NUMBER: _ClassVar[int]
    NATIVE_MEMORY_BLOB_FIELD_NUMBER: _ClassVar[int]
    ACQUISITION_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    TRACE_OBJECT_FIELD_NUMBER: _ClassVar[int]
    attempt: _runtime_pb2.InspectAttemptRequest
    purpose: VolumeObjectPurpose
    access: VolumeAccess
    native_memory_blob: _runtime_pb2.BlobReference
    acquisition_id: str
    path: str
    trace_object: _runtime_pb2.TraceObject
    def __init__(self, attempt: _Optional[_Union[_runtime_pb2.InspectAttemptRequest, _Mapping]] = ..., purpose: _Optional[_Union[VolumeObjectPurpose, str]] = ..., access: _Optional[_Union[VolumeAccess, str]] = ..., native_memory_blob: _Optional[_Union[_runtime_pb2.BlobReference, _Mapping]] = ..., acquisition_id: _Optional[str] = ..., path: _Optional[str] = ..., trace_object: _Optional[_Union[_runtime_pb2.TraceObject, _Mapping]] = ...) -> None: ...

class ListVolumeGarbageRequest(_message.Message):
    __slots__ = ("volume_id", "source", "limit")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    limit: int
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ..., limit: _Optional[int] = ...) -> None: ...

class VolumeGarbageObject(_message.Message):
    __slots__ = ("key", "blob", "queued_at_ms")
    KEY_FIELD_NUMBER: _ClassVar[int]
    BLOB_FIELD_NUMBER: _ClassVar[int]
    QUEUED_AT_MS_FIELD_NUMBER: _ClassVar[int]
    key: str
    blob: _runtime_pb2.BlobReference
    queued_at_ms: int
    def __init__(self, key: _Optional[str] = ..., blob: _Optional[_Union[_runtime_pb2.BlobReference, _Mapping]] = ..., queued_at_ms: _Optional[int] = ...) -> None: ...

class ListVolumeGarbageResponse(_message.Message):
    __slots__ = ("objects",)
    OBJECTS_FIELD_NUMBER: _ClassVar[int]
    objects: _containers.RepeatedCompositeFieldContainer[VolumeGarbageObject]
    def __init__(self, objects: _Optional[_Iterable[_Union[VolumeGarbageObject, _Mapping]]] = ...) -> None: ...

class ForgetVolumeGarbageRequest(_message.Message):
    __slots__ = ("volume_id", "source", "objects")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    SOURCE_FIELD_NUMBER: _ClassVar[int]
    OBJECTS_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    source: str
    objects: _containers.RepeatedCompositeFieldContainer[VolumeGarbageObject]
    def __init__(self, volume_id: _Optional[str] = ..., source: _Optional[str] = ..., objects: _Optional[_Iterable[_Union[VolumeGarbageObject, _Mapping]]] = ...) -> None: ...

class ForgetVolumeGarbageResponse(_message.Message):
    __slots__ = ()
    def __init__(self) -> None: ...

class VolumeObjectGrant(_message.Message):
    __slots__ = ("volume", "key", "blob", "presigned")
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    KEY_FIELD_NUMBER: _ClassVar[int]
    BLOB_FIELD_NUMBER: _ClassVar[int]
    PRESIGNED_FIELD_NUMBER: _ClassVar[int]
    volume: ArtifactVolume
    key: str
    blob: _runtime_pb2.BlobReference
    presigned: ArtifactVolumeUpload
    def __init__(self, volume: _Optional[_Union[ArtifactVolume, _Mapping]] = ..., key: _Optional[str] = ..., blob: _Optional[_Union[_runtime_pb2.BlobReference, _Mapping]] = ..., presigned: _Optional[_Union[ArtifactVolumeUpload, _Mapping]] = ...) -> None: ...

class ArtifactVolumeUpload(_message.Message):
    __slots__ = ("url", "headers", "expires_at_ms")
    URL_FIELD_NUMBER: _ClassVar[int]
    HEADERS_FIELD_NUMBER: _ClassVar[int]
    EXPIRES_AT_MS_FIELD_NUMBER: _ClassVar[int]
    url: str
    headers: _containers.RepeatedCompositeFieldContainer[ArtifactVolumeUploadHeader]
    expires_at_ms: int
    def __init__(self, url: _Optional[str] = ..., headers: _Optional[_Iterable[_Union[ArtifactVolumeUploadHeader, _Mapping]]] = ..., expires_at_ms: _Optional[int] = ...) -> None: ...

class ArtifactVolumeUploadHeader(_message.Message):
    __slots__ = ("name", "value")
    NAME_FIELD_NUMBER: _ClassVar[int]
    VALUE_FIELD_NUMBER: _ClassVar[int]
    name: str
    value: str
    def __init__(self, name: _Optional[str] = ..., value: _Optional[str] = ...) -> None: ...

class GetArtifactVolumeCopyRequest(_message.Message):
    __slots__ = ("copy_id",)
    COPY_ID_FIELD_NUMBER: _ClassVar[int]
    copy_id: str
    def __init__(self, copy_id: _Optional[str] = ...) -> None: ...

class ListArtifactVolumeCopiesRequest(_message.Message):
    __slots__ = ("volume_id", "limit", "before_order")
    VOLUME_ID_FIELD_NUMBER: _ClassVar[int]
    LIMIT_FIELD_NUMBER: _ClassVar[int]
    BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    volume_id: str
    limit: int
    before_order: int
    def __init__(self, volume_id: _Optional[str] = ..., limit: _Optional[int] = ..., before_order: _Optional[int] = ...) -> None: ...

class ListArtifactVolumeCopiesResponse(_message.Message):
    __slots__ = ("copies", "next_before_order")
    COPIES_FIELD_NUMBER: _ClassVar[int]
    NEXT_BEFORE_ORDER_FIELD_NUMBER: _ClassVar[int]
    copies: _containers.RepeatedCompositeFieldContainer[ArtifactVolumeCopy]
    next_before_order: int
    def __init__(self, copies: _Optional[_Iterable[_Union[ArtifactVolumeCopy, _Mapping]]] = ..., next_before_order: _Optional[int] = ...) -> None: ...

class ArtifactVolumeLocation(_message.Message):
    __slots__ = ("volume", "storage_key")
    VOLUME_FIELD_NUMBER: _ClassVar[int]
    STORAGE_KEY_FIELD_NUMBER: _ClassVar[int]
    volume: ArtifactVolume
    storage_key: str
    def __init__(self, volume: _Optional[_Union[ArtifactVolume, _Mapping]] = ..., storage_key: _Optional[str] = ...) -> None: ...

class RegisterArtifactSourceRequest(_message.Message):
    __slots__ = ("storage_id",)
    STORAGE_ID_FIELD_NUMBER: _ClassVar[int]
    storage_id: str
    def __init__(self, storage_id: _Optional[str] = ...) -> None: ...

class RegisterArtifactSourceResponse(_message.Message):
    __slots__ = ("storage_id",)
    STORAGE_ID_FIELD_NUMBER: _ClassVar[int]
    storage_id: str
    def __init__(self, storage_id: _Optional[str] = ...) -> None: ...

class ArtifactTransferGrant(_message.Message):
    __slots__ = ("token", "source_host_id", "valid_for_ms", "file")
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    SOURCE_HOST_ID_FIELD_NUMBER: _ClassVar[int]
    VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    token: str
    source_host_id: str
    valid_for_ms: int
    file: ArtifactFile
    def __init__(self, token: _Optional[str] = ..., source_host_id: _Optional[str] = ..., valid_for_ms: _Optional[int] = ..., file: _Optional[_Union[ArtifactFile, _Mapping]] = ...) -> None: ...

class WorkerArtifactDownloadRequest(_message.Message):
    __slots__ = ("artifact_id", "path", "blob")
    ARTIFACT_ID_FIELD_NUMBER: _ClassVar[int]
    PATH_FIELD_NUMBER: _ClassVar[int]
    BLOB_FIELD_NUMBER: _ClassVar[int]
    artifact_id: str
    path: str
    blob: _runtime_pb2.BlobReference
    def __init__(self, artifact_id: _Optional[str] = ..., path: _Optional[str] = ..., blob: _Optional[_Union[_runtime_pb2.BlobReference, _Mapping]] = ...) -> None: ...

class AuthorizeArtifactTransferRequest(_message.Message):
    __slots__ = ("token", "file")
    TOKEN_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    token: str
    file: WorkerArtifactDownloadRequest
    def __init__(self, token: _Optional[str] = ..., file: _Optional[_Union[WorkerArtifactDownloadRequest, _Mapping]] = ...) -> None: ...

class AuthorizedArtifactTransfer(_message.Message):
    __slots__ = ("producer_attempt_id", "file", "valid_for_ms")
    PRODUCER_ATTEMPT_ID_FIELD_NUMBER: _ClassVar[int]
    FILE_FIELD_NUMBER: _ClassVar[int]
    VALID_FOR_MS_FIELD_NUMBER: _ClassVar[int]
    producer_attempt_id: str
    file: ArtifactFile
    valid_for_ms: int
    def __init__(self, producer_attempt_id: _Optional[str] = ..., file: _Optional[_Union[ArtifactFile, _Mapping]] = ..., valid_for_ms: _Optional[int] = ...) -> None: ...
