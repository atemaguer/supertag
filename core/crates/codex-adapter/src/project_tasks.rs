//! A Project's task list as Codex tools: `list_tasks`, `create_task`, `update_task`, and
//! `claim_task`. The Project's conversation creates, edits, orders and cancels Tasks; a Work
//! Session of the Project claims one and changes the state and note of a Task it claimed. The
//! Control Plane enforces both; the tools a turn registers follow its capabilities.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use supertag_protocol::{
    MAX_MESSAGE_BYTES,
    v2::{
        AttemptCapabilities, ClaimProjectTaskRequest, CreateProjectTaskRequest,
        ListProjectTasksRequest, ProjectTask, ProjectTaskAccess, ProjectTaskState,
        UpdateProjectTaskRequest, UpdateProjectTaskResponse,
        harness_tag_sessions_client::HarnessTagSessionsClient,
    },
};
use tonic::transport::Channel;

use crate::coordination::response;

const TITLE_MAX: usize = 200;
const NOTE_MAX: usize = 500;
const STATES: [(&str, ProjectTaskState); 5] = [
    ("open", ProjectTaskState::Open),
    ("in_progress", ProjectTaskState::InProgress),
    ("blocked", ProjectTaskState::Blocked),
    ("done", ProjectTaskState::Done),
    ("cancelled", ProjectTaskState::Cancelled),
];

/// The same words as the TypeScript adapters' tools.
pub(crate) const LIST_DESCRIPTION: &str = "List active Tasks with number, revision, title, state, holder history and note. Set includeDone to see done and cancelled Tasks too. After a stale revision, read the Task again and reconsider the change.";
pub(crate) const CREATE_DESCRIPTION: &str = "Add a Task with a title of up to 200 characters, an optional note of up to 500 and a position starting at 1 (last by default). A matching active title returns the existing Task. A Project holds at most 200 active Tasks.";
pub(crate) const UPDATE_DESCRIPTION: &str = "Change a Task's title, state, note or position (from 1). Use the revision you read as expectedRevision. Setting open releases the claim. Setting cancelled permanently cancels the Task and keeps its history.";
pub(crate) const WORK_UPDATE_DESCRIPTION: &str = "Change the state or note of your claimed Task. Use the latest returned revision as expectedRevision. open releases it, blocked tells the Project's conversation what you need in your note, and done finishes it.";
pub(crate) const CLAIM_DESCRIPTION: &str = "Claim one open Task before working on it. Use the revision you read as expectedRevision. Use the returned revision for the next update. Blocking keeps the claim. Opening or finishing releases it.";

/// Which task tools a turn offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Access {
    #[default]
    None,
    /// A Work Session of the Project: `list_tasks`, `claim_task`, and `update_task` of the state
    /// and note of a Task it claimed.
    Work,
    /// The Project's conversation: `list_tasks`, `create_task`, and `update_task`.
    Coordinate,
}

impl Access {
    pub(crate) fn new(capabilities: &AttemptCapabilities) -> Self {
        match capabilities.project_tasks() {
            ProjectTaskAccess::Work => Self::Work,
            ProjectTaskAccess::Coordinate => Self::Coordinate,
            ProjectTaskAccess::Unspecified => Self::None,
        }
    }

    pub(crate) fn offered(self) -> bool {
        self != Self::None
    }

    pub(crate) fn suffix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Work => "+project-tasks-work-v2",
            Self::Coordinate => "+project-tasks-v2",
        }
    }

    /// Whether this turn offers `call`.
    pub(crate) fn allows(self, call: &Call) -> bool {
        match (self, call) {
            (Self::None, _) => false,
            (_, Call::List(_)) => true,
            (Self::Work, Call::Claim(_)) => true,
            (Self::Work, Call::Update(update)) => {
                update.title.is_none()
                    && update.position.is_none()
                    && update.state.as_deref() != Some("cancelled")
            }
            (Self::Coordinate, Call::Create(_) | Call::Update(_)) => true,
            _ => false,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Call {
    List(Listing),
    Create(Creation),
    Update(Update),
    Claim(Claim),
}

impl Call {
    fn name(&self) -> &'static str {
        match self {
            Call::List(_) => "list_tasks",
            Call::Create(_) => "create_task",
            Call::Update(_) => "update_task",
            Call::Claim(_) => "claim_task",
        }
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Listing {
    #[serde(default)]
    include_done: bool,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Creation {
    title: String,
    #[serde(default)]
    note: String,
    position: Option<u32>,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Update {
    number: u32,
    title: Option<String>,
    state: Option<String>,
    note: Option<String>,
    position: Option<u32>,
    #[serde(rename = "expectedRevision")]
    expected_revision: u64,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Claim {
    number: u32,
    #[serde(rename = "expectedRevision")]
    expected_revision: u64,
}

fn title(value: &str) -> Result<()> {
    let value = value.trim();
    ensure!(
        !value.is_empty()
            && value.chars().count() <= TITLE_MAX
            && !value.chars().any(char::is_control),
        "title must be text of 1 to {TITLE_MAX} characters on one line"
    );
    Ok(())
}

fn note(value: &str) -> Result<()> {
    ensure!(
        value.trim().chars().count() <= NOTE_MAX && !value.contains('\0'),
        "note must be text of at most {NOTE_MAX} characters"
    );
    Ok(())
}

fn state(value: &str) -> Result<ProjectTaskState> {
    STATES
        .iter()
        .find(|(name, _)| *name == value)
        .map(|(_, state)| *state)
        .context("state must be one of open, in_progress, blocked, done, or cancelled")
}

fn state_name(state: ProjectTaskState) -> &'static str {
    STATES
        .iter()
        .find(|(_, known)| *known == state)
        .map_or("open", |(name, _)| name)
}

/// The tool a Codex call names, when it is one of these.
pub(crate) fn arguments(params: &Value) -> Result<Option<Call>> {
    let Some(input) = params.get("arguments") else {
        return Ok(None);
    };
    let parse = |kind: &str| -> Result<Value> {
        ensure!(input.is_object(), "invalid Codex {kind} arguments");
        Ok(input.clone())
    };
    let call = match params["tool"].as_str() {
        Some("list_tasks") => Call::List(
            serde_json::from_value(parse("list_tasks")?)
                .context("invalid Codex list_tasks arguments")?,
        ),
        Some("create_task") => {
            let creation: Creation = serde_json::from_value(parse("create_task")?)
                .context("invalid Codex create_task arguments")?;
            title(&creation.title)?;
            note(&creation.note)?;
            ensure!(
                creation.position.is_none_or(|position| position > 0),
                "position counts from 1"
            );
            Call::Create(creation)
        }
        Some("update_task") => {
            let update: Update = serde_json::from_value(parse("update_task")?)
                .context("invalid Codex update_task arguments")?;
            ensure!(update.number > 0, "number counts from 1");
            ensure!(
                update.expected_revision > 0,
                "expectedRevision counts from 1"
            );
            update.title.as_deref().map(title).transpose()?;
            update.note.as_deref().map(note).transpose()?;
            update.state.as_deref().map(state).transpose()?;
            ensure!(
                update.position.is_none_or(|position| position > 0),
                "position counts from 1"
            );
            Call::Update(update)
        }
        Some("claim_task") => {
            let claim: Claim = serde_json::from_value(parse("claim_task")?)
                .context("invalid Codex claim_task arguments")?;
            ensure!(claim.number > 0, "number counts from 1");
            ensure!(
                claim.expected_revision > 0,
                "expectedRevision counts from 1"
            );
            Call::Claim(claim)
        }
        _ => return Ok(None),
    };
    Ok(Some(call))
}

pub(crate) fn tool_specs(access: Access) -> Vec<Value> {
    let number = json!({"type":"integer","minimum":1,"description":"The Task's number, as the list names it."});
    let revision =
        json!({"type":"integer","minimum":1,"description":"The revision of the Task you read."});
    let states = json!({"type":"string","enum":STATES.iter()
        .filter(|(_, state)| access == Access::Coordinate || *state != ProjectTaskState::Cancelled)
        .map(|(name, _)| name).collect::<Vec<_>>()});
    let note_schema = json!({"type":"string","maxLength":NOTE_MAX});
    let list = json!({
        "type":"function","name":"list_tasks",
        "description":LIST_DESCRIPTION,
        "inputSchema":{"type":"object","properties":{
            "includeDone":{"type":"boolean"}
        },"additionalProperties":false}
    });
    match access {
        Access::None => vec![],
        Access::Work => vec![
            list,
            json!({
                "type":"function","name":"claim_task",
                "description":CLAIM_DESCRIPTION,
                "inputSchema":{"type":"object","properties":{"number":number,"expectedRevision":revision},
                    "required":["number","expectedRevision"],"additionalProperties":false}
            }),
            json!({
                "type":"function","name":"update_task",
                "description":WORK_UPDATE_DESCRIPTION,
                "inputSchema":{"type":"object","properties":{
                    "number":number,"expectedRevision":revision,"state":states,"note":note_schema
                },"required":["number","expectedRevision"],"additionalProperties":false}
            }),
        ],
        Access::Coordinate => vec![
            list,
            json!({
                "type":"function","name":"create_task",
                "description":CREATE_DESCRIPTION,
                "inputSchema":{"type":"object","properties":{
                    "title":{"type":"string","minLength":1,"maxLength":TITLE_MAX},
                    "note":note_schema,
                    "position":{"type":"integer","minimum":1}
                },"required":["title"],"additionalProperties":false}
            }),
            json!({
                "type":"function","name":"update_task",
                "description":UPDATE_DESCRIPTION,
                "inputSchema":{"type":"object","properties":{
                    "number":number,"expectedRevision":revision,
                    "title":{"type":"string","minLength":1,"maxLength":TITLE_MAX},
                    "state":states,
                    "note":note_schema,
                    "position":{"type":"integer","minimum":1}
                },"required":["number","expectedRevision"],"additionalProperties":false}
            }),
        ],
    }
}

/// A Task as the tools return it. The same shape as the TypeScript tools'.
pub(crate) fn task_view(task: &ProjectTask) -> Value {
    let mut value = json!({
        "number": task.number,
        "revision": task.revision,
        "holderSessionIds": task.holder_session_ids,
        "title": task.title,
        "state": state_name(task.state()),
        "position": task.position,
    });
    if !task.owner_session_id.is_empty() {
        value["claimedBy"] = json!(task.owner_session_id);
    }
    if !task.note.is_empty() {
        value["note"] = json!(task.note);
    }
    value
}

fn change_view(change: UpdateProjectTaskResponse) -> Value {
    let mut value = json!({"task": change.task.as_ref().map(task_view)});
    if !change.wake.is_empty() {
        value["wake"] = json!(change.wake);
    }
    value
}

pub(crate) struct Client {
    client: HarnessTagSessionsClient<Channel>,
}

impl Client {
    pub(crate) fn new(channel: Channel) -> Self {
        Self {
            client: HarnessTagSessionsClient::new(channel)
                .max_decoding_message_size(MAX_MESSAGE_BYTES)
                .max_encoding_message_size(MAX_MESSAGE_BYTES),
        }
    }

    pub(crate) async fn call(
        &mut self,
        call: &Call,
        token: &str,
        secrets: &[String],
    ) -> Result<Value> {
        fn request<T>(message: T, token: &str) -> Result<tonic::Request<T>, tonic::Status> {
            crate::request(message, token)
                .map_err(|_| tonic::Status::unauthenticated("invalid execution credential"))
        }
        let redact = |text: &str| crate::auth::redact(text.trim().to_owned(), secrets);
        let budget = crate::coordination::CALL_BUDGET;
        let result: std::result::Result<Value, crate::coordination::Failure> = match call {
            Call::List(listing) => {
                let input = ListProjectTasksRequest {
                    project_id: String::new(),
                    include_done: listing.include_done,
                };
                crate::coordination::confirm(budget, async || {
                    self.client.list_tasks(request(input.clone(), token)?).await
                })
                .await
                .map(|listed| {
                    json!({
                        "tasks": listed.tasks.iter().map(task_view).collect::<Vec<_>>(),
                        "done": listed.done,
                    })
                })
            }
            Call::Create(creation) => {
                let input = CreateProjectTaskRequest {
                    project_id: String::new(),
                    title: redact(&creation.title),
                    note: redact(&creation.note),
                    position: creation.position.unwrap_or_default(),
                };
                crate::coordination::confirm(budget, async || {
                    self.client
                        .create_task(request(input.clone(), token)?)
                        .await
                })
                .await
                .map(|task| task_view(&task))
            }
            Call::Update(update) => {
                let input = UpdateProjectTaskRequest {
                    project_id: String::new(),
                    number: update.number,
                    title: update.title.as_deref().map(redact),
                    state: update
                        .state
                        .as_deref()
                        .map(state)
                        .transpose()?
                        .unwrap_or(ProjectTaskState::Unspecified) as i32,
                    note: update.note.as_deref().map(redact),
                    position: update.position.unwrap_or_default(),
                    expected_revision: update.expected_revision,
                };
                crate::coordination::confirm(budget, async || {
                    self.client
                        .update_task(request(input.clone(), token)?)
                        .await
                })
                .await
                .map(change_view)
            }
            Call::Claim(claim) => {
                let input = ClaimProjectTaskRequest {
                    number: claim.number,
                    expected_revision: claim.expected_revision,
                };
                crate::coordination::confirm(budget, async || {
                    self.client.claim_task(request(input, token)?).await
                })
                .await
                .map(change_view)
            }
        };
        Ok(match result {
            Ok(value) => response(crate::auth::redact(value.to_string(), secrets), true),
            Err(failure) => {
                let tool = call.name();
                let unknown = match call {
                    Call::Claim(_) | Call::Update(_) => format!(
                        "{tool} got no answer from SuperTag. Check list_tasks with includeDone before retrying."
                    ),
                    _ => crate::coordination::no_answer(tool),
                };
                crate::coordination::failed(tool, failure, &unknown, secrets)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(tool: &str, arguments: Value) -> Result<Option<Call>> {
        super::arguments(&json!({"namespace":"supertag","tool":tool,"arguments":arguments}))
    }

    #[test]
    fn arguments_are_bounded_as_the_control_plane_bounds_them() {
        assert!(matches!(
            call("list_tasks", json!({})).unwrap(),
            Some(Call::List(Listing {
                include_done: false
            }))
        ));
        assert!(call("list_tasks", json!({"includeDone":true})).is_ok());
        assert!(call("list_tasks", json!({"all":true})).is_err());
        assert!(call("create_task", json!({"title":"Parser"})).is_ok());
        assert!(call("create_task", json!({"title":" "})).is_err());
        assert!(call("create_task", json!({"title":"a".repeat(201)})).is_err());
        assert!(call("create_task", json!({"title":"a\nb"})).is_err());
        assert!(call("create_task", json!({"title":"x","note":"n".repeat(501)})).is_err());
        assert!(call("create_task", json!({"title":"x","position":0})).is_err());
        assert!(
            call(
                "update_task",
                json!({"expectedRevision":1,"number":1,"state":"blocked","note":"why"})
            )
            .is_ok()
        );
        assert!(
            call(
                "update_task",
                json!({"expectedRevision":1,"number":1,"state":"stuck"})
            )
            .is_err()
        );
        assert!(call("update_task", json!({"expectedRevision":1,"number":0})).is_err());
        assert!(
            call(
                "update_task",
                json!({"expectedRevision":1,"number":1,"owner":"me"})
            )
            .is_err()
        );
        assert!(call("claim_task", json!({"expectedRevision":1,"number":3})).is_ok());
        assert!(call("claim_task", json!({"number":3})).is_err());
        assert!(call("update_task", json!({"number":3,"expectedRevision":0})).is_err());
        assert!(
            call(
                "update_task",
                json!({"number":3,"expectedRevision":1,"remove":true})
            )
            .is_err()
        );
        assert!(call("read_project", json!({})).unwrap().is_none());
    }

    #[test]
    fn a_work_session_claims_and_updates_only_state_and_note() {
        let names = |access| {
            tool_specs(access)
                .iter()
                .map(|spec| spec["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(Access::Work),
            ["list_tasks", "claim_task", "update_task"]
        );
        assert_eq!(
            names(Access::Coordinate),
            ["list_tasks", "create_task", "update_task"]
        );
        assert!(names(Access::None).is_empty());
        for access in [Access::Work, Access::Coordinate] {
            assert!(
                tool_specs(access)
                    .iter()
                    .all(|spec| spec["inputSchema"]["additionalProperties"] == false)
            );
        }
        let parse = |tool: &str, input: Value| call(tool, input).unwrap().unwrap();
        let work = Access::Work;
        assert!(work.allows(&parse(
            "claim_task",
            json!({"expectedRevision":1,"number":1})
        )));
        assert!(work.allows(&parse(
            "update_task",
            json!({"expectedRevision":1,"number":1,"state":"done"})
        )));
        assert!(!work.allows(&parse(
            "update_task",
            json!({"expectedRevision":1,"number":1,"title":"x"})
        )));
        assert!(!work.allows(&parse(
            "update_task",
            json!({"expectedRevision":1,"number":1,"state":"cancelled"})
        )));
        assert!(!work.allows(&parse("create_task", json!({"title":"x"}))));
        let lead = Access::Coordinate;
        assert!(lead.allows(&parse("create_task", json!({"title":"x"}))));
        assert!(lead.allows(&parse(
            "update_task",
            json!({"expectedRevision":1,"number":1,"state":"cancelled"})
        )));
        assert!(!lead.allows(&parse(
            "claim_task",
            json!({"expectedRevision":1,"number":1})
        )));
        assert!(!Access::None.allows(&parse("list_tasks", json!({}))));
    }

    #[test]
    fn a_task_names_its_holder_and_note_when_it_has_them() {
        assert_eq!(
            task_view(&ProjectTask {
                number: 2,
                revision: 4,
                holder_session_ids: vec!["work/1".into()],
                title: "Docs".into(),
                state: ProjectTaskState::Blocked as i32,
                owner_session_id: "work/1".into(),
                note: "Needs a token".into(),
                position: 1,
                ..Default::default()
            }),
            json!({"number":2,"revision":4,"holderSessionIds":["work/1"],"title":"Docs","state":"blocked","position":1,
                   "claimedBy":"work/1","note":"Needs a token"})
        );
        assert_eq!(
            task_view(&ProjectTask {
                number: 3,
                revision: 1,
                title: "Parser".into(),
                state: ProjectTaskState::Open as i32,
                position: 2,
                ..Default::default()
            }),
            json!({"number":3,"revision":1,"holderSessionIds":[],"title":"Parser","state":"open","position":2})
        );
    }
}
