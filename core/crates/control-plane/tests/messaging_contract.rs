//! What becomes of a message between Tags: accepted, delivered and read are separate, a running
//! turn may receive messages as they arrive and resume where it stopped, and an artifact a message
//! refers to opens only with the recipient's own authority.
mod support;

use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use sha2::{Digest, Sha256};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use tokio_stream::{Stream, StreamExt};
use tonic::{Code, Status};
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const NOW: i64 = 1_900_000_000_000;
const DEBOUNCE_MS: i64 = 3_000;

struct Fixture {
    store: Store,
    host: HostAuthority,
    clock: Arc<AtomicI64>,
    url: String,
}

/// A started turn and the credential its Worker holds.
#[derive(Clone)]
struct Turn {
    attempt: InspectAttemptRequest,
    access: AttemptAccess,
    credential: Vec<u8>,
    prompt: String,
}

impl Fixture {
    async fn open(url: String) -> Self {
        let clock = Arc::new(AtomicI64::new(NOW));
        let read = clock.clone();
        let store = Store::open(&url)
            .await
            .unwrap()
            .with_execution_clock(move || read.load(Ordering::SeqCst));
        for tag in ["chief", "reviewer", "outsider"] {
            store
                .put_tag(tag, tag, vec!["files:read".into()])
                .await
                .unwrap();
        }
        store
            .create_team(
                OPERATOR,
                &CreateTeamRequest {
                    operation_id: "team".into(),
                    team_id: "rsi".into(),
                    name: "RSI".into(),
                    member_tag_ids: vec!["chief".into(), "reviewer".into()],
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let host = support::register_host(&store, "one").await;
        support::hold_artifacts(&store, &host).await;
        Self {
            store,
            host,
            clock,
            url,
        }
    }

    /// An operator's turn on the Tag, in Session `session`, started.
    async fn turn(&self, tag: &str, session: &str) -> Turn {
        self.store
            .submit_run(
                OPERATOR,
                &SubmitRunRequest {
                    tag_id: tag.into(),
                    session_id: session.into(),
                    operation_id: Uuid::new_v4().to_string(),
                    prompt: "Coordinate".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        self.claim(tag).await
    }

    async fn claim(&self, tag: &str) -> Turn {
        let assignment = self
            .store
            .claim_run(&self.host, &Uuid::new_v4().to_string())
            .await
            .unwrap()
            .expect("a queued Run");
        let run = assignment.run.unwrap();
        assert_eq!(run.tag_id, tag);
        let attempt = InspectAttemptRequest {
            run_id: run.run_id,
            attempt_id: assignment.attempt_id,
            lease_token: assignment.lease_token,
        };
        let started = self
            .store
            .start_run(
                &self.host,
                &StartRunRequest {
                    run_id: attempt.run_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                },
            )
            .await
            .unwrap();
        Turn {
            access: AttemptAccess::new(&self.host, &attempt),
            credential: Sha256::digest(started.attempt_credential.as_bytes()).to_vec(),
            prompt: started.run.unwrap().prompt,
            attempt,
        }
    }

    async fn finish(&self, turn: &Turn, succeeded: bool) {
        self.store
            .finish_run(
                &self.host,
                &FinishRunRequest {
                    run_id: turn.attempt.run_id.clone(),
                    attempt_id: turn.attempt.attempt_id.clone(),
                    lease_token: turn.attempt.lease_token.clone(),
                    succeeded,
                    result: "Done".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    async fn send(&self, turn: &Turn, to: &str, text: &str) -> TagMessage {
        self.try_send(turn, to, text, "", &[]).await.unwrap()
    }

    async fn try_send(
        &self,
        turn: &Turn,
        to: &str,
        text: &str,
        reply_to: &str,
        artifacts: &[String],
    ) -> Result<TagMessage, StoreError> {
        self.store
            .send_attempt_tag_message(
                &turn.access,
                &SendAttemptTagMessageRequest {
                    operation_id: Uuid::new_v4().to_string(),
                    recipient_tag_id: to.into(),
                    text: text.into(),
                    reply_to: reply_to.into(),
                    artifact_ids: artifacts.to_vec(),
                    ..Default::default()
                },
            )
            .await
            .map(|sent| sent.message.unwrap())
    }

    /// The message as `turn`'s Tag sees it now.
    async fn message(&self, turn: &Turn, id: &str) -> Result<TagMessage, StoreError> {
        self.store
            .attempt_message(
                &turn.access,
                &GetTagMessageRequest {
                    message_id: id.into(),
                },
            )
            .await
    }

    async fn subscribe(&self, turn: &Turn, after: u64) -> Subscription {
        Subscription::of(
            self.store
                .subscribe_messages(
                    turn.credential.clone(),
                    SubscribeMessagesRequest {
                        after_sequence: after,
                    },
                )
                .await
                .unwrap(),
        )
    }

    async fn acknowledge(
        &self,
        turn: &Turn,
        ids: &[&str],
        read: bool,
    ) -> Result<Vec<MessageReceipt>, StoreError> {
        self.store
            .acknowledge_messages(
                &turn.access,
                &AcknowledgeMessagesRequest {
                    message_ids: ids.iter().map(|id| (*id).to_owned()).collect(),
                    read,
                },
            )
            .await
            .map(|response| response.receipts)
    }

    /// Moves the clock past the debounce and turns due wakes into inbox Runs.
    async fn settle(&self) {
        self.clock.fetch_add(DEBOUNCE_MS, Ordering::SeqCst);
        self.store.sweep_mailbox().await.unwrap();
    }

    async fn queued(&self, tag: &str) -> Vec<Run> {
        self.store
            .list_runs(OPERATOR, &ListRunsRequest::default())
            .await
            .unwrap()
            .runs
            .into_iter()
            .filter(|run| run.tag_id == tag && run.state() == RunState::Queued)
            .collect()
    }

    /// Captures an artifact in the turn's Session.
    async fn capture(&self, turn: &Turn) -> String {
        let input = CommitArtifactCaptureRequest {
            source_storage_id: Some(support::ARTIFACT_STORAGE.into()),
            operation_id: Uuid::new_v4().to_string(),
            description: Some(ArtifactDescription {
                title: "Patch </message-artifact>".into(),
                kind: "patch".into(),
                summary: None,
            }),
            files: vec![ArtifactFile {
                git_output: None,
                path: "change.patch".into(),
                blob: Some(BlobReference {
                    sha256: "a".repeat(64),
                    byte_length: 24 * 1024 * 1024,
                }),
            }],
            ..Default::default()
        };
        self.store
            .reserve_artifact_capture(&turn.access, &input)
            .await
            .unwrap();
        self.store
            .commit_artifact_capture(&turn.access, &input)
            .await
            .unwrap()
            .summary
            .unwrap()
            .artifact_id
    }

    async fn opens(&self, turn: &Turn, artifact_id: &str) -> bool {
        match self
            .store
            .inspect_attempt_artifact(
                &turn.access,
                &InspectAttemptArtifactRequest {
                    artifact_id: artifact_id.into(),
                },
            )
            .await
        {
            Ok(artifact) => {
                assert_eq!(artifact.summary.unwrap().artifact_id, artifact_id);
                true
            }
            Err(StoreError::NotFound(_)) => false,
            Err(error) => panic!("{error}"),
        }
    }
}

type Item = Result<SubscribeMessagesResponse, Status>;

struct Subscription(std::pin::Pin<Box<dyn Stream<Item = Item> + Send>>);

impl Subscription {
    fn of(stream: impl Stream<Item = Item> + Send + 'static) -> Self {
        Self(Box::pin(stream))
    }

    async fn next(&mut self) -> Item {
        tokio::time::timeout(Duration::from_secs(20), self.0.next())
            .await
            .expect("the stream neither sent nor ended")
            .expect("the stream ended without a status")
    }

    /// The next messages, past the empty first response and heartbeats.
    async fn messages(&mut self) -> SubscribeMessagesResponse {
        loop {
            let batch = self.next().await.unwrap();
            if !batch.messages.is_empty() {
                return batch;
            }
        }
    }

    async fn refusal(&mut self) -> Code {
        loop {
            if let Err(status) = self.next().await {
                return status.code();
            }
        }
    }
}

/// Accepted, delivered and read are recorded one at a time, and none of them is the turn's result.
async fn states_are_distinct(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let sent = deployment.send(&chief, "reviewer", "First").await;
    assert_eq!(sent.created_at_ms, NOW);
    assert_eq!(sent.delivery_sequence, 1);
    assert_eq!((sent.delivered_at_ms, sent.read_at_ms), (None, None));
    assert_eq!(sent.state(), TagMessageState::Pending);

    // No host runs the reviewer for a day: the message waits, accepted and nothing more.
    deployment.settle().await;
    let waiting = deployment.message(&chief, &sent.message_id).await.unwrap();
    assert_eq!(waiting.delivered_at_ms, None);
    assert_eq!(deployment.queued("reviewer").await.len(), 1);

    // Its turn starts: delivered, not read, not handled.
    let inbox = deployment.claim("reviewer").await;
    assert!(inbox.prompt.contains(&sent.message_id), "{}", inbox.prompt);
    let given = deployment.message(&chief, &sent.message_id).await.unwrap();
    assert_eq!(given.delivered_at_ms, Some(NOW + DEBOUNCE_MS));
    assert_eq!(given.read_at_ms, None);
    assert_eq!(given.state(), TagMessageState::Pending);

    // A second message, whose turn fails: it was delivered and never read.
    let second = deployment.send(&chief, "reviewer", "Second").await;
    assert_eq!(second.delivery_sequence, 2);
    deployment.clock.fetch_add(1_000, Ordering::SeqCst);
    deployment.finish(&inbox, true).await;
    let read = deployment.message(&chief, &sent.message_id).await.unwrap();
    assert_eq!(read.read_at_ms, Some(NOW + DEBOUNCE_MS + 1_000));
    assert_eq!(read.state(), TagMessageState::Handled);
    deployment.settle().await;
    let failing = deployment.claim("reviewer").await;
    deployment.finish(&failing, false).await;
    let failed = deployment
        .message(&chief, &second.message_id)
        .await
        .unwrap();
    assert!(failed.delivered_at_ms.is_some());
    assert_eq!(failed.read_at_ms, None);
    assert_eq!(failed.state(), TagMessageState::Failed);
}

/// A turn of the recipient receives messages as they are accepted, resumes where it stopped, and
/// takes them from the inbox turn by acknowledging them.
async fn subscriptions_resume(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let reviewer = deployment.turn("reviewer", "review").await;
    let mut stream = deployment.subscribe(&reviewer, 0).await;
    // It opens at once with nothing waiting.
    let opened = stream.next().await.unwrap();
    assert!(opened.messages.is_empty());
    assert_eq!(opened.through_sequence, 0);
    let first = deployment.send(&chief, "reviewer", "One").await;
    let second = deployment.send(&chief, "reviewer", "Two").await;
    let mut received = Vec::new();
    while received.len() < 2 {
        received.extend(stream.messages().await.messages);
    }
    assert_eq!(
        received
            .iter()
            .map(|message| (&message.message_id, message.delivery_sequence))
            .collect::<Vec<_>>(),
        [(&first.message_id, 1), (&second.message_id, 2)]
    );
    // Sending on a stream is no receipt.
    let unreceived = deployment.message(&chief, &first.message_id).await.unwrap();
    assert_eq!(unreceived.delivered_at_ms, None);

    // The stream breaks. Resumed from its position it holds the rest; resumed without one, or by
    // the Control Plane after a restart, everything not acknowledged comes again.
    drop(stream);
    let resumed = deployment.subscribe(&reviewer, 1).await.messages().await;
    assert_eq!(resumed.messages.len(), 1);
    assert_eq!(resumed.messages[0].message_id, second.message_id);
    let again = deployment.subscribe(&reviewer, 0).await.messages().await;
    assert_eq!(again.messages.len(), 2);

    let receipts = deployment
        .acknowledge(&reviewer, &[&first.message_id], false)
        .await
        .unwrap();
    assert!(receipts[0].delivered_now && receipts[0].read_at_ms.is_none());
    let left = deployment.subscribe(&reviewer, 0).await.messages().await;
    assert_eq!(left.messages.len(), 1);
    assert_eq!(left.messages[0].message_id, second.message_id);

    // Acknowledging again changes nothing but what it adds.
    let delivered_at = receipts[0].delivered_at_ms;
    deployment.clock.fetch_add(500, Ordering::SeqCst);
    let repeated = deployment
        .acknowledge(&reviewer, &[&first.message_id, &first.message_id], true)
        .await
        .unwrap();
    assert_eq!(repeated.len(), 1);
    assert!(!repeated[0].delivered_now);
    assert_eq!(repeated[0].delivered_at_ms, delivered_at);
    assert_eq!(repeated[0].read_at_ms, Some(delivered_at + 500));

    // The second still wakes the inbox, whose turn is given only what was not taken.
    deployment.settle().await;
    assert_eq!(deployment.queued("reviewer").await.len(), 1);
    // Taken now, it leaves that queued turn nothing: the turn is withdrawn.
    deployment
        .acknowledge(&reviewer, &[&second.message_id], true)
        .await
        .unwrap();
    assert!(deployment.queued("reviewer").await.is_empty());
    deployment.settle().await;
    assert!(deployment.queued("reviewer").await.is_empty());
    // Neither receipt says the request was handled.
    let taken = deployment
        .message(&chief, &second.message_id)
        .await
        .unwrap();
    assert!(taken.read_at_ms.is_some());
    assert_eq!(taken.state(), TagMessageState::Pending);
    // A later message wakes the reviewer as ever.
    let third = deployment.send(&chief, "reviewer", "Three").await;
    deployment.finish(&reviewer, true).await;
    deployment.settle().await;
    let inbox = deployment.claim("reviewer").await;
    assert!(inbox.prompt.contains(&third.message_id));
    assert!(!inbox.prompt.contains(&second.message_id));
}

/// An inbox turn already claimed when its message is taken elsewhere starts and says so.
async fn a_claimed_inbox_turn_survives_its_message(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let reviewer = deployment.turn("reviewer", "review").await;
    let sent = deployment.send(&chief, "reviewer", "Take me").await;
    deployment.settle().await;
    let claimed = deployment
        .store
        .claim_run(&deployment.host, "claimed")
        .await
        .unwrap()
        .unwrap();
    deployment
        .acknowledge(&reviewer, &[&sent.message_id], true)
        .await
        .unwrap();
    let started = deployment
        .store
        .start_run(
            &deployment.host,
            &StartRunRequest {
                run_id: claimed.run.unwrap().run_id,
                attempt_id: claimed.attempt_id,
                lease_token: claimed.lease_token,
            },
        )
        .await
        .unwrap()
        .run
        .unwrap();
    assert!(!started.prompt.contains(&sent.message_id));
    assert!(
        started.prompt.contains("already took every message"),
        "{}",
        started.prompt
    );
}

/// The reply a turn waits for reaches that turn and no other of its Tag, and once taken does not
/// start the turn it would have.
async fn a_reply_reaches_the_turn_that_waits(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let elsewhere = deployment.turn("chief", "other-work").await;
    let question = deployment.send(&chief, "reviewer", "Safe to ship?").await;
    deployment.settle().await;
    let inbox = deployment.claim("reviewer").await;
    let mut waiting = deployment.subscribe(&chief, 0).await;
    let reply = deployment
        .try_send(&inbox, "chief", "Yes.", &question.message_id, &[])
        .await
        .unwrap();
    let received = waiting.messages().await;
    assert_eq!(received.messages[0].message_id, reply.message_id);
    assert_eq!(deployment.queued("chief").await.len(), 1);
    // Another Session of the Tag is not offered the reply, and cannot take it.
    let other = deployment
        .subscribe(&elsewhere, 0)
        .await
        .next()
        .await
        .unwrap();
    assert!(other.messages.is_empty());
    assert!(matches!(
        deployment
            .acknowledge(&elsewhere, &[&reply.message_id], false)
            .await,
        Err(StoreError::FailedPrecondition(_))
    ));
    deployment
        .acknowledge(&chief, &[&reply.message_id], true)
        .await
        .unwrap();
    assert!(deployment.queued("chief").await.is_empty());

    // One nobody takes runs as before: delivered when its turn starts, read when it succeeds.
    let next = deployment.send(&elsewhere, "reviewer", "And this?").await;
    deployment.finish(&inbox, true).await;
    deployment.settle().await;
    let inbox = deployment.claim("reviewer").await;
    let reply = deployment
        .try_send(&inbox, "chief", "No.", &next.message_id, &[])
        .await
        .unwrap();
    deployment.finish(&elsewhere, true).await;
    let returned = deployment.claim("chief").await;
    assert!(returned.prompt.contains(&reply.message_id));
    let seen = deployment.message(&inbox, &reply.message_id).await.unwrap();
    assert!(seen.delivered_at_ms.is_some() && seen.read_at_ms.is_none());
    deployment.finish(&returned, true).await;
    let seen = deployment.message(&inbox, &reply.message_id).await.unwrap();
    assert!(seen.read_at_ms.is_some());
}

/// Whoever is not the recipient learns nothing: not by guessing IDs, not by acknowledging, and not
/// from a turn that may not read the Mailbox.
async fn others_learn_nothing(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let outsider = deployment.turn("outsider", "work").await;
    let sent = deployment.send(&chief, "reviewer", "Private").await;
    let refusal = |outcome: Result<TagMessage, StoreError>| match outcome {
        Err(StoreError::NotFound(reason)) => reason,
        other => panic!("{other:?}"),
    };
    // A real ID and a guess are refused alike.
    let real = refusal(deployment.message(&outsider, &sent.message_id).await);
    let guess = refusal(
        deployment
            .message(&outsider, &Uuid::new_v4().to_string())
            .await,
    );
    assert_eq!(real, guess);
    for turn in [&outsider, &chief] {
        for id in [sent.message_id.clone(), Uuid::new_v4().to_string()] {
            assert!(matches!(
                deployment.acknowledge(turn, &[&id], true).await,
                Err(StoreError::NotFound(_))
            ));
        }
    }
    // Naming one foreign message beside an own one acknowledges neither.
    let reviewer = deployment.turn("reviewer", "review").await;
    assert!(matches!(
        deployment
            .acknowledge(&reviewer, &[&sent.message_id, "not-mine"], true)
            .await,
        Err(StoreError::NotFound(_))
    ));
    let untouched = deployment.message(&chief, &sent.message_id).await.unwrap();
    assert_eq!(untouched.delivered_at_ms, None);
    let nothing = deployment
        .subscribe(&outsider, 0)
        .await
        .next()
        .await
        .unwrap();
    assert!(nothing.messages.is_empty());

    // A Project's own turn belongs to the recipient and still may not read its Mailbox.
    deployment
        .store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "project".into(),
                project_id: "audit".into(),
                owner_tag_id: "reviewer".into(),
                outcome: "Audit".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let project = deployment.claim("reviewer").await;
    assert!(matches!(
        deployment.message(&project, &sent.message_id).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        deployment
            .acknowledge(&project, &[&sent.message_id], true)
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let refused = deployment
        .store
        .subscribe_messages(
            project.credential.clone(),
            SubscribeMessagesRequest::default(),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code(), Code::PermissionDenied);
    // A credential nobody holds opens nothing.
    let refused = deployment
        .store
        .subscribe_messages(vec![7; 32], SubscribeMessagesRequest::default())
        .await
        .err()
        .unwrap();
    assert_eq!(refused.code(), Code::Unauthenticated);
}

/// An open stream ends with the authority it was opened under, whichever way that ends.
async fn authority_ends_open_streams(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;

    // The turn finishes.
    let reviewer = deployment.turn("reviewer", "finished").await;
    let mut stream = deployment.subscribe(&reviewer, 0).await;
    stream.next().await.unwrap();
    deployment.finish(&reviewer, true).await;
    deployment.send(&chief, "reviewer", "Too late").await;
    assert_eq!(stream.refusal().await, Code::Unauthenticated);

    // Its lease lapses with nobody to renew it, as when the Control Plane is gone.
    let reviewer = deployment.turn("reviewer", "lapsed").await;
    let mut stream = deployment.subscribe(&reviewer, 1_000).await;
    stream.next().await.unwrap();
    deployment.clock.fetch_add(29_000, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    deployment.clock.fetch_add(1_000, Ordering::SeqCst);
    assert_eq!(stream.refusal().await, Code::Unauthenticated);
    assert!(
        deployment
            .acknowledge(&reviewer, &["any"], false)
            .await
            .is_err()
    );

    // Its host is revoked.
    let reviewer = deployment.turn("reviewer", "revoked").await;
    let mut stream = deployment.subscribe(&reviewer, 1_000).await;
    stream.next().await.unwrap();
    deployment.store.revoke_host("one").await.unwrap();
    assert_eq!(stream.refusal().await, Code::Unauthenticated);
}

/// A reference opens for the recipient's turns that may read the message, while the two Tags may
/// still message each other, and for nobody else.
async fn artifacts_open_with_the_readers_authority(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let patch = deployment.capture(&chief).await;
    // A guess is refused as an artifact another Session captured is, and nothing is sent.
    let outsider = deployment.turn("outsider", "work").await;
    let foreign = deployment.capture(&outsider).await;
    for id in [foreign.clone(), Uuid::new_v4().to_string()] {
        assert!(matches!(
            deployment
                .try_send(&chief, "reviewer", "See this", "", &[id])
                .await,
            Err(StoreError::NotFound(_))
        ));
    }
    let too_many: Vec<String> = (0..9).map(|index| format!("artifact-{index}")).collect();
    assert!(matches!(
        deployment
            .try_send(&chief, "reviewer", "See these", "", &too_many)
            .await,
        Err(StoreError::InvalidArgument(_))
    ));

    let sent = deployment
        .try_send(
            &chief,
            "reviewer",
            "Review it",
            "",
            std::slice::from_ref(&patch),
        )
        .await
        .unwrap();
    assert_eq!(sent.artifacts.len(), 1);
    assert_eq!(sent.artifacts[0].artifact_id, patch);
    assert_eq!(sent.artifacts[0].byte_length, 24 * 1024 * 1024);
    // No Volume holds a copy: only the producing host has the file, and the message says so.
    assert!(!sent.artifacts[0].durable);
    deployment.settle().await;
    let inbox = deployment.claim("reviewer").await;
    assert!(inbox.prompt.contains(&patch), "{}", inbox.prompt);
    // The title is the sender's words and stays inside its attribute.
    assert!(!inbox.prompt.contains("Patch </message-artifact>"));
    assert!(deployment.opens(&inbox, &patch).await);
    assert!(!deployment.opens(&outsider, &patch).await);

    // The recipient cannot pass it on by reference.
    assert!(matches!(
        deployment
            .try_send(
                &inbox,
                "chief",
                "Yours again",
                "",
                std::slice::from_ref(&patch)
            )
            .await,
        Err(StoreError::NotFound(_))
    ));
    // The recipient's Project turn may not read the message, so it opens nothing.
    deployment
        .store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "project".into(),
                project_id: "audit".into(),
                owner_tag_id: "reviewer".into(),
                outcome: "Audit".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let project = deployment.claim("reviewer").await;
    assert!(!deployment.opens(&project, &patch).await);

    // An acquisition made while the two were a Team is refused once they are not.
    let acquired = deployment
        .store
        .acquire_artifact(
            &inbox.access,
            &AcquireArtifactRequest {
                operation_id: "read".into(),
                artifact_id: patch.clone(),
                paths: vec!["change.patch".into()],
                delivery: ArtifactDelivery::Read as i32,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let file = GetAcquiredArtifactFileRequest {
        acquisition_id: acquired.acquisition_id,
        path: "change.patch".into(),
    };
    deployment
        .store
        .get_acquired_artifact_file(&inbox.access, &file)
        .await
        .unwrap();
    let team = deployment.store.get_team(OPERATOR, "rsi").await.unwrap();
    deployment
        .store
        .update_team(
            OPERATOR,
            &UpdateTeamRequest {
                operation_id: "part".into(),
                team: "rsi".into(),
                expected_revision: team.revision,
                members: Some(TeamMembers {
                    tag_ids: vec!["chief".into()],
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!deployment.opens(&inbox, &patch).await);
    assert!(matches!(
        deployment
            .store
            .get_acquired_artifact_file(&inbox.access, &file)
            .await,
        Err(StoreError::NotFound(_))
    ));
    // The message itself stays the recipient's.
    assert!(deployment.message(&inbox, &sent.message_id).await.is_ok());
}

/// A database from before deliveries were recorded keeps its messages, in order, with what is
/// known of each.
async fn upgrades_existing_messages(url: String) {
    let deployment = Fixture::open(url).await;
    let chief = deployment.turn("chief", "plan").await;
    let given = deployment.send(&chief, "reviewer", "Given").await;
    deployment.settle().await;
    let inbox = deployment.claim("reviewer").await;
    let waiting = deployment.send(&chief, "reviewer", "Waiting").await;
    deployment.finish(&inbox, true).await;
    deployment.store.close().await;
    // Take the database back to the release before: the columns and tables this migration adds.
    sqlx::any::install_default_drivers();
    let pool = sqlx::AnyPool::connect(&deployment.url).await.unwrap();
    for statement in [
        "DROP INDEX supertag_v2_environment_sessions",
        "ALTER TABLE supertag_v2_work_sessions DROP COLUMN environment_host",
        "ALTER TABLE supertag_v2_work_sessions DROP COLUMN environment",
        "DROP TABLE supertag_v2_session_routes",
        "DROP TABLE supertag_v2_session_targets",
        "ALTER TABLE supertag_v2_runs DROP COLUMN target_host",
        "DROP INDEX supertag_v2_message_addressees_delivery",
        "DROP INDEX supertag_v2_message_addressees_undelivered",
        "ALTER TABLE supertag_v2_message_addressees DROP COLUMN delivery_seq",
        "ALTER TABLE supertag_v2_message_addressees DROP COLUMN delivered_at_ms",
        "ALTER TABLE supertag_v2_message_addressees DROP COLUMN read_at_ms",
        "DROP TABLE supertag_v2_message_inboxes",
        "DROP TABLE supertag_v2_message_artifacts",
        "UPDATE supertag_v2_schema SET version=177",
    ] {
        sqlx::raw_sql(statement).execute(&pool).await.unwrap();
    }
    pool.close().await;

    let read = deployment.clock.clone();
    let store = Store::open(&deployment.url)
        .await
        .unwrap()
        .with_execution_clock(move || read.load(Ordering::SeqCst));
    let upgraded = Fixture {
        store,
        host: deployment.host.clone(),
        clock: deployment.clock.clone(),
        url: deployment.url.clone(),
    };
    let first = upgraded.message(&chief, &given.message_id).await.unwrap();
    assert_eq!(first.delivery_sequence, 1);
    assert_eq!(first.delivered_at_ms, Some(NOW + DEBOUNCE_MS));
    let second = upgraded.message(&chief, &waiting.message_id).await.unwrap();
    assert_eq!(second.delivery_sequence, 2);
    assert_eq!(second.delivered_at_ms, None);
    // The next is numbered after them, and the one that waited is still delivered.
    let third = upgraded.send(&chief, "reviewer", "New").await;
    assert_eq!(third.delivery_sequence, 3);
    upgraded.settle().await;
    let inbox = upgraded.claim("reviewer").await;
    assert!(inbox.prompt.contains(&waiting.message_id));
    assert!(inbox.prompt.contains(&third.message_id));
    assert!(!inbox.prompt.contains(&given.message_id));
}

support::contracts! {
    accepted_delivered_and_read_are_distinct => super::states_are_distinct,
    subscriptions_resume_and_acknowledge => super::subscriptions_resume,
    claimed_inbox_turn_survives_its_message => super::a_claimed_inbox_turn_survives_its_message,
    reply_reaches_the_turn_that_waits => super::a_reply_reaches_the_turn_that_waits,
    others_learn_nothing_of_a_message => super::others_learn_nothing,
    ended_authority_ends_open_streams => super::authority_ends_open_streams,
    artifact_references_open_with_the_readers_authority => super::artifacts_open_with_the_readers_authority,
    existing_messages_are_upgraded => super::upgrades_existing_messages,
}
