//! The Memory rows of `get`, `describe`, and `delete`: a Tag's memory, the files its harness
//! keeps itself (such as Claude Code's auto-memory or Codex's memories folder), which a Worker
//! Host keeps. People read it here and delete any memory, and tell the Tag to change one. A
//! memory a Work Session proposed waits beside the Tag's own for its daily review.
//!
//! Memory never passes through the Control Plane: these commands read it from the memory
//! endpoint of each Worker Host `supertag up` runs on this machine, a socket in the host's state
//! directory. The Control Plane says only who each store is for and which hosts hold one.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};
use clap::Args;
use serde_json::{Value, json};
use supertag_protocol::negotiation::ProtocolChannel;
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        GetTagRequest, NativeMemoryStore, Project, ResetNativeMemoryRequest, Tag,
        memories_client::MemoriesClient, operator_client::OperatorClient,
    },
};
use supertag_worker_host::memory::{self as native, Record, Reply, Request};

use crate::{Connection, connect_operator, request};

/// Options for `supertag get memories`.
#[derive(Args)]
pub struct ListArgs {
    /// Only this Tag's memory.
    #[arg(long, conflicts_with = "id")]
    tag: Option<String>,
}

/// Options for `supertag delete memory`.
#[derive(Args)]
pub struct DeleteArgs {
    /// Instead of one memory, drop all of this Tag's memory: each Worker Host deletes its copies
    /// before it next runs one of the Tag's Tasks, and those on this machine at once. Operators
    /// only.
    #[arg(long, value_name = "TAG")]
    pub(crate) tag: Option<String>,
    /// Check that the memory exists and show what would be deleted, without deleting it.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

fn client(channel: ProtocolChannel) -> MemoriesClient<ProtocolChannel> {
    MemoriesClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

fn operator(channel: ProtocolChannel) -> OperatorClient<ProtocolChannel> {
    OperatorClient::new(channel)
        .max_decoding_message_size(MAX_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_MESSAGE_BYTES)
}

/// A Worker Host `supertag up` runs on this machine, and its memory endpoint.
struct LocalHost {
    host_id: Option<String>,
    socket: PathBuf,
}

/// A local Worker Host's ID, and its memory socket or why it has none.
type HostEndpoint = (Option<String>, std::result::Result<PathBuf, String>);

/// Each Worker Host the local services in `state` run, and its memory socket, or why it has
/// none: the reason its Worklet recorded when the endpoint could not listen, or that it has not
/// started listening yet.
fn host_endpoints(state: Option<&Path>) -> Result<Vec<HostEndpoint>> {
    let Some(state) = state else {
        return Ok(vec![]);
    };
    let crate::lifecycle::Supervisor::Running(status) = crate::lifecycle::inspect(state)? else {
        return Ok(vec![]);
    };
    Ok(status
        .services
        .into_iter()
        .filter(|service| service.kind == crate::lifecycle::HOST)
        .filter(|service| service.pid.is_some_and(crate::lifecycle::alive))
        .filter_map(|service| {
            let directory = service.state_directory?;
            let endpoint = match native::Endpoint::read(&directory) {
                Some(native::Endpoint::Listening { socket }) if socket.exists() => Ok(socket),
                Some(native::Endpoint::Failed { error }) => {
                    Err(format!("its memory endpoint did not start: {error}"))
                }
                _ => Err("its memory endpoint is not listening yet".to_owned()),
            };
            Some((service.host_id, endpoint))
        })
        .collect())
}

/// The Worker Hosts the local services in `state` run whose memory endpoint is listening.
fn local_hosts(state: Option<&Path>) -> Result<Vec<LocalHost>> {
    Ok(host_endpoints(state)?
        .into_iter()
        .filter_map(|(host_id, endpoint)| endpoint.ok().map(|socket| LocalHost { host_id, socket }))
        .collect())
}

/// Each Worker Host running here whose memory endpoint isn't listening, and why, for
/// `supertag status` and the memory commands.
pub(crate) fn endpoint_problems(state: Option<&Path>) -> Vec<String> {
    host_endpoints(state)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(host_id, endpoint)| {
            endpoint.err().map(|problem| {
                format!(
                    "Worker Host {} runs here, but {problem}",
                    host_id.as_deref().unwrap_or("that is starting")
                )
            })
        })
        .collect()
}

/// Why a command finds no harness memory on this machine, when it can't look.
fn no_local_hosts(state: Option<&Path>) -> String {
    match state {
        None => "A Tag's memory is kept by the Worker Host that ran its turns and is read only on that machine; this command reaches a shared Gateway, so it lists none.".into(),
        Some(state) => {
            let problems = endpoint_problems(Some(state));
            if problems.is_empty() {
                format!(
                    "No Worker Host runs from {}, so no memory is listed; it is read only on the machine whose Worker Host keeps it.",
                    state.display()
                )
            } else {
                format!("{}, so no memory is listed from it.", problems.join("; "))
            }
        }
    }
}

/// Who each of a Tag's stores is for, as the Control Plane recorded it, by harness and scope.
type Audiences = BTreeMap<(String, String, String), Option<String>>;

fn audiences_of(tag: &Tag, audiences: &mut Audiences) {
    for store in &tag.native_memory {
        audiences.insert(
            (
                tag.tag_id.clone(),
                store.harness.clone(),
                supertag_protocol::native_memory_scope(store.audience.as_deref()),
            ),
            store.audience.clone(),
        );
    }
}

async fn get_tag(channel: &ProtocolChannel, token: &str, tag_id: String) -> Result<Tag> {
    Ok(operator(channel.clone())
        .get_tag(request(GetTagRequest { tag_id }, token)?)
        .await?
        .into_inner())
}

/// Who each store of the records' Tags is for. A Tag the Control Plane no longer has leaves its
/// records without a person.
async fn audiences(channel: &ProtocolChannel, token: &str, records: &[Record]) -> Audiences {
    let mut audiences = Audiences::new();
    let tags: BTreeSet<&str> = records
        .iter()
        .map(|record| record.tag_id.as_str())
        .collect();
    for tag in tags {
        if let Ok(tag) = get_tag(channel, token, tag.to_owned()).await {
            audiences_of(&tag, &mut audiences);
        }
    }
    audiences
}

fn native_json(record: &Record, host: Option<&str>, audiences: &Audiences) -> Value {
    let audience = audiences
        .get(&(
            record.tag_id.clone(),
            record.harness.clone(),
            record.scope.clone(),
        ))
        .cloned()
        .flatten();
    json!({
        "memory_id": record.memory_id,
        "tag_id": record.tag_id,
        "harness": record.harness,
        "shared": record.scope == "shared",
        "audience": audience,
        "scope": record.scope,
        "kind": record.kind,
        "title": record.title,
        "hook": record.hook,
        "text": record.text,
        "truncated": record.truncated,
        // Whether the turn that last changed it may write the Tag's memory; null when unknown.
        "trust": record.trust,
        // `owned`, the Tag's own; `proposed`, a Work Session's change waiting for the review.
        "status": record.status,
        "source": {
            "host_id": host,
            "native_id": record.native_id,
            "path": record.path,
            "revision": record.revision,
        },
        "source_task_id": record.provenance.as_ref().map(|turn| &turn.task_id),
        "source_session_id": record.provenance.as_ref().map(|turn| &turn.session_id),
        "content_hash": record.content_hash,
        "created_at": at(record.created_at_ms),
        "updated_at": at(record.updated_at_ms),
    })
}

/// The memory of `tag`, or every Tag, on this machine's Worker Hosts: the records, with what the
/// reader should know when some are kept elsewhere or none can be read here.
async fn list_native(
    (channel, token): (&ProtocolChannel, &str),
    state: Option<&Path>,
    tag: Option<&Tag>,
) -> Result<serde_json::Map<String, Value>> {
    let hosts = local_hosts(state)?;
    let mut found = vec![];
    for host in &hosts {
        let reply = native::call(
            &host.socket,
            &Request::List {
                tag_id: tag.map(|tag| tag.tag_id.clone()),
                viewer: None,
            },
        )
        .await?;
        let Reply::Memories { memories } = reply else {
            bail!("the memory endpoint answered a list with something else");
        };
        found.extend(
            memories
                .into_iter()
                .map(|record| (host.host_id.clone(), record)),
        );
    }
    found.sort_by(|(_, a), (_, b)| b.updated_at_ms.cmp(&a.updated_at_ms));
    let records: Vec<Record> = found.iter().map(|(_, record)| record.clone()).collect();
    let mut audiences = audiences(channel, token, &records).await;
    if let Some(tag) = tag {
        audiences_of(tag, &mut audiences);
    }
    let mut out = serde_json::Map::new();
    out.insert(
        "memories".into(),
        found
            .iter()
            .map(|(host, record)| native_json(record, host.as_deref(), &audiences))
            .collect(),
    );
    if hosts.is_empty() {
        out.insert("unavailable".into(), no_local_hosts(state).into());
    } else {
        let problems = endpoint_problems(state);
        if !problems.is_empty() {
            out.insert(
                "unavailable".into(),
                format!("{}, so no memory is listed from it.", problems.join("; ")).into(),
            );
        }
    }
    // The hosts the Control Plane says hold some of the Tag's memory that don't run here.
    if let Some(tag) = tag {
        let here: BTreeSet<&str> = hosts
            .iter()
            .filter_map(|host| host.host_id.as_deref())
            .collect();
        let elsewhere: BTreeSet<&str> = tag
            .native_memory
            .iter()
            .map(|store| store.host_id.as_str())
            .filter(|host| !host.is_empty() && !here.contains(host))
            .collect();
        if !elsewhere.is_empty() {
            out.insert("kept_on".into(), json!(elsewhere));
        }
    }
    Ok(out)
}

pub(crate) async fn list(connection: Connection, args: ListArgs) -> Result<Value> {
    let state = crate::local_state_of(&connection)?;
    let (channel, token) = connect_operator(connection).await?;
    let tag = match &args.tag {
        Some(tag) => Some(get_tag(&channel, &token, tag.clone()).await?),
        None => None,
    };
    let out = list_native((&channel, &token), state.as_deref(), tag.as_ref()).await?;
    Ok(Value::Object(out))
}

/// `project context ID [FILE]`: the files of a Project's context on this machine's Worker
/// Hosts, and the text of one. The files never pass through the Control Plane, which says only
/// which host holds them (`kept_on`).
pub(crate) async fn project_context(
    state: Option<&Path>,
    project: &Project,
    file: Option<String>,
) -> Result<Value> {
    let hosts = local_hosts(state)?;
    let mut out = serde_json::Map::new();
    out.insert("project_id".into(), project.project_id.clone().into());
    let request = Request::ProjectContext {
        project_id: project.project_id.clone(),
        file: file.clone(),
    };
    for host in &hosts {
        let Reply::ProjectContext { files, text } = native::call(&host.socket, &request).await?
        else {
            bail!("the memory endpoint answered with something else");
        };
        let Some(files) = files else {
            continue;
        };
        if let Some(file) = &file {
            let Some(text) = text else {
                bail!(
                    "Project {} has no context file {file}; supertag project context {} lists them",
                    project.project_id,
                    project.project_id
                );
            };
            out.insert("file".into(), file.clone().into());
            out.insert("text".into(), text.into());
        }
        out.insert("host_id".into(), json!(host.host_id));
        out.insert("files".into(), json!(files));
        return Ok(Value::Object(out));
    }
    out.insert("files".into(), json!([]));
    let here = |holder: &str| {
        hosts
            .iter()
            .any(|host| host.host_id.as_deref() == Some(holder))
    };
    let holder = project.context_host_id.as_str();
    let why = if holder.is_empty() {
        "No turn of the Project's conversation has started its context yet.".to_owned()
    } else if here(holder) {
        format!("Worker Host {holder} holds no context files for the Project yet.")
    } else {
        out.insert("kept_on".into(), holder.into());
        match hosts.is_empty() {
            true => format!(
                "The Project's context is kept on Worker Host {holder} and is read only on that machine. {}",
                no_local_hosts(state).replace("memory", "context")
            ),
            false => format!(
                "The Project's context is kept on Worker Host {holder}, which does not run on this machine; it is read only there."
            ),
        }
    };
    out.insert("unavailable".into(), why.into());
    Ok(Value::Object(out))
}

/// Calls each local Worker Host's memory endpoint about one memory until one has it.
async fn on_local_host(
    state: Option<&Path>,
    memory_id: &str,
    call: impl Fn(String) -> Request,
) -> Result<(Option<String>, Record)> {
    let hosts = local_hosts(state)?;
    if hosts.is_empty() {
        bail!("{}", no_local_hosts(state));
    }
    let mut missing = None;
    for host in hosts {
        match native::call(&host.socket, &call(memory_id.to_owned())).await {
            Ok(Reply::Memory { memory }) => return Ok((host.host_id, *memory)),
            Ok(_) => bail!("the memory endpoint answered with something else"),
            Err(error) => missing = Some(error),
        }
    }
    Err(missing.expect("at least one host was asked"))
}

/// `get memory hmem_…` and `describe memory hmem_…`: one memory from this machine.
pub(crate) async fn fetch(connection: Connection, memory_id: String) -> Result<Value> {
    check_id(&memory_id)?;
    let state = crate::local_state_of(&connection)?;
    let (host, record) = on_local_host(state.as_deref(), &memory_id, |memory_id| Request::Get {
        memory_id,
        tag_id: None,
        viewer: None,
    })
    .await?;
    let (channel, token) = connect_operator(connection).await?;
    let audiences = audiences(&channel, &token, std::slice::from_ref(&record)).await;
    Ok(native_json(&record, host.as_deref(), &audiences))
}

/// A memory's ID: `hmem_` and its digest.
fn check_id(memory_id: &str) -> Result<()> {
    if !memory_id.starts_with(native::ID_PREFIX) {
        bail!(
            "{memory_id} names no memory; memory IDs start with {}",
            native::ID_PREFIX
        );
    }
    Ok(())
}

/// Deletes one memory or proposal at once, or with `--tag`, all of a Tag's memory.
pub(crate) async fn delete(
    connection: Connection,
    id: Option<String>,
    args: DeleteArgs,
) -> Result<Value> {
    let state = crate::local_state_of(&connection)?;
    if let Some(id) = &id {
        check_id(id)?;
        let dry_run = args.dry_run;
        let (host, record) = on_local_host(state.as_deref(), id, |memory_id| Request::Delete {
            memory_id,
            tag_id: None,
            viewer: None,
            dry_run,
        })
        .await?;
        let (channel, token) = connect_operator(connection).await?;
        let audiences = audiences(&channel, &token, std::slice::from_ref(&record)).await;
        return Ok(native_json(&record, host.as_deref(), &audiences));
    }
    let (channel, token) = connect_operator(connection).await?;
    if let Some(tag_id) = args.tag {
        let tag = get_tag(&channel, &token, tag_id).await?;
        if args.dry_run {
            return Ok(json!({
                "tag_id": tag.tag_id,
                "native_memory": tag.native_memory.iter().map(native_store_json).collect::<Vec<_>>(),
            }));
        }
        let reset = client(channel)
            .reset_native(request(
                ResetNativeMemoryRequest {
                    tag_id: tag.tag_id.clone(),
                },
                &token,
            )?)
            .await?
            .into_inner();
        // The hosts on this machine drop their copies now rather than before the Tag's next turn,
        // so the memory no longer shows here either.
        for host in local_hosts(state.as_deref())? {
            let reset = native::call(
                &host.socket,
                &Request::Reset {
                    tag_id: tag.tag_id.clone(),
                    generation: reset.reset_generation,
                },
            )
            .await;
            if let Err(error) = reset {
                supertag_protocol::terminal_text::warn(&format!(
                    "Worker Host {} keeps its copy until the Tag's next turn there: {error:#}",
                    host.host_id.as_deref().unwrap_or("on this machine")
                ));
            }
        }
        return Ok(json!({
            "tag_id": tag.tag_id,
            "native_memory": reset.stores.iter().map(native_store_json).collect::<Vec<_>>(),
            "reset_generation": reset.reset_generation,
        }));
    }
    bail!("name a memory ID, or --tag TAG")
}

/// The memory counters of `tag`, or every Tag, from this machine's Worker Hosts: how much each
/// store is used, as numbers only. `None` when no Worker Host runs here. Counters are an aside
/// to the commands that show them: a host that can't answer is warned about and left out.
pub(crate) async fn local_stats(state: Option<&Path>, tag: Option<&str>) -> Result<Option<Value>> {
    let hosts = local_hosts(state)?;
    if hosts.is_empty() {
        return Ok(None);
    }
    let mut stores = vec![];
    for host in &hosts {
        let reply = native::call(
            &host.socket,
            &Request::Stats {
                tag_id: tag.map(str::to_owned),
                viewer: None,
            },
        )
        .await;
        let found = match reply {
            Ok(Reply::Stats { stores }) => stores,
            Ok(_) => bail!("the memory endpoint answered for its counters with something else"),
            Err(error) => {
                supertag_protocol::terminal_text::warn(&format!(
                    "Worker Host {} did not report its memory counters: {error:#}",
                    host.host_id.as_deref().unwrap_or("on this machine")
                ));
                continue;
            }
        };
        for store in found {
            let mut value = serde_json::to_value(&store)?;
            value["host_id"] = json!(host.host_id);
            value["shared"] = json!(store.scope == "shared");
            value["oldest_updated_at"] = store.oldest_updated_at_ms.map_or(Value::Null, at);
            stores.push(value);
        }
    }
    Ok(Some(Value::Array(stores)))
}

/// One line per store of [`local_stats`], for `supertag metrics`.
pub(crate) fn stats_text(stores: &Value) -> String {
    let Some(stores) = stores.as_array().filter(|stores| !stores.is_empty()) else {
        return "Memory on this machine: no Tag has memory here yet\n".into();
    };
    let mut text = String::from("Memory on this machine:\n");
    for store in stores {
        let n = |field: &str| store["counters"][field].as_u64().unwrap_or(0);
        let turns = n("turns");
        text.push_str(&format!(
            "  {} {} {}: {} memories, {} proposals waiting; {} turns, {} loaded memory ({} lines on average, {} cut short), {} reads of memory files; written {}, updated {}, deleted {}; {} reviews changed {}; proposals {} created, {} merged, {} dropped, {} expired; {} seeds\n",
            crate::terminal::text(store["tag_id"].as_str().unwrap_or_default()),
            store["harness"].as_str().unwrap_or_default(),
            if store["shared"] == true { "shared" } else { "private" },
            store["memories"],
            store["proposals_waiting"],
            turns,
            n("turns_loaded"),
            n("loaded_lines").checked_div(n("turns_loaded")).unwrap_or(0),
            n("truncated_turns"),
            n("recalls"),
            n("written"),
            n("updated"),
            n("deleted"),
            n("review_turns"),
            n("review_written") + n("review_updated") + n("review_deleted"),
            n("proposals_created"),
            n("proposals_merged"),
            n("proposals_dropped"),
            n("proposals_expired"),
            n("seeds_delivered"),
        ));
    }
    text
}

fn at(ms: i64) -> Value {
    chrono::DateTime::from_timestamp_millis(ms).map_or(Value::Null, |time| {
        json!(time.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    })
}

/// One Worker Host's copy of a Tag's harness-native memory.
pub(crate) fn native_store_json(store: &NativeMemoryStore) -> Value {
    json!({
        "harness": store.harness,
        "shared": store.audience.is_none(),
        "audience": store.audience,
        // A host's own copy names the host; the store on the Tag's Volume names the Volume.
        "host_id": (!store.host_id.is_empty()).then_some(&store.host_id),
        "volume_id": (!store.volume_id.is_empty()).then_some(&store.volume_id),
        "revision": store.revision,
        "files": store.files,
        "bytes": store.bytes,
        "digest": store.digest,
        "updated_at": at(store.updated_at_ms),
        "task_id": store.task_id,
    })
}
