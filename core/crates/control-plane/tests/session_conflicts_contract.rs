//! A conflict lets two Sessions talk. A Work Session's turn reaches no Tag and no other Session,
//! until its Worker reports that the operator's mascc warned it of a conflict with another
//! Session: then `message_session` reaches that Session, and only it. The message runs as the
//! recipient Session's next turn, behind what runs there, whether that Session is a Work Session,
//! a person's conversation or a Project's own; the recipient may answer the sender, and only the
//! sender. A message counts against its Task's three, its chain's hops and the wake limits, and
//! passes the sender's approval rule. A closed Work Session neither sends nor receives, and a
//! conflict stops granting after a day. `send_message` stays as it was.
mod support;

use sqlx::{AnyPool, Connection, Executor};
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use supertag_control_plane::{AttemptAccess, HostAuthority, Store, StoreError};
use supertag_protocol::v2::*;
use uuid::Uuid;

const OPERATOR: &str = "operator:alice";
const HOUR_MS: i64 = 3_600_000;
/// The start of an hour window, so no step crosses one by accident.
const NOW: i64 = 527_778 * HOUR_MS;

struct Fixture {
    store: Store,
    host: HostAuthority,
    pool: AnyPool,
}

impl Fixture {
    fn access(&self, attempt: &InspectAttemptRequest) -> AttemptAccess {
        AttemptAccess::new(&self.host, attempt)
    }

    /// A person's message to the Tag, in their conversation: its Task, claimed and started.
    async fn person(&self, tag: &str, text: &str) -> InspectAttemptRequest {
        self.store
            .send_message(
                OPERATOR,
                &SendMessageRequest {
                    output_policy: None,
                    execution_limits: None,
                    tag_id: tag.into(),
                    text: text.into(),
                    operation_id: Uuid::new_v4().to_string(),
                },
            )
            .await
            .unwrap();
        // Whatever else came due first, such as a Project's notice, runs and ends.
        for _ in 0..8 {
            let attempt = self.claim().await.expect("the person's turn is queued");
            let task = self.task(&attempt.task_id).await;
            if task.tag_id == tag && task.prompt.contains(text) {
                return attempt;
            }
            self.finish(&attempt).await;
        }
        panic!("the person's turn was never claimable");
    }

    /// Claims and starts the next Task, if one may run.
    async fn claim(&self) -> Option<InspectAttemptRequest> {
        let assignment = self
            .store
            .claim_task(&self.host, &Uuid::new_v4().to_string())
            .await
            .unwrap()?;
        let attempt = InspectAttemptRequest {
            task_id: assignment.task.unwrap().task_id,
            attempt_id: assignment.attempt_id,
            lease_token: assignment.lease_token,
        };
        self.store
            .start_task(
                &self.host,
                &StartTaskRequest {
                    task_id: attempt.task_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                },
            )
            .await
            .unwrap();
        Some(attempt)
    }

    /// Claims and starts `task_id`, finishing whatever else is due before it, such as a Work
    /// Session's report or a Project's first turn.
    async fn claim_task(&self, task_id: &str) -> InspectAttemptRequest {
        for _ in 0..8 {
            let attempt = self.claim().await.expect("the Task is queued");
            if attempt.task_id == task_id {
                return attempt;
            }
            self.finish(&attempt).await;
        }
        panic!("Task {task_id} was never claimable");
    }

    async fn task(&self, task_id: &str) -> Task {
        self.store.get_task(task_id).await.unwrap()
    }

    async fn finish(&self, attempt: &InspectAttemptRequest) {
        self.store
            .finish_task(
                &self.host,
                &FinishTaskRequest {
                    task_id: attempt.task_id.clone(),
                    attempt_id: attempt.attempt_id.clone(),
                    lease_token: attempt.lease_token.clone(),
                    succeeded: true,
                    result: "Done".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    /// Starts a Work Session from `parent` and claims its first turn.
    async fn work(
        &self,
        parent: &InspectAttemptRequest,
        title: &str,
    ) -> (String, InspectAttemptRequest) {
        let session = self
            .store
            .start_work_session(
                &self.access(parent),
                &StartWorkSessionRequest {
                    operation_id: Uuid::new_v4().to_string(),
                    title: title.into(),
                    instruction: "Change the billing code".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let attempt = self.claim().await.expect("the Work Session's turn");
        assert_eq!(attempt.task_id, session.latest_task_id);
        (session.work_session_id, attempt)
    }

    async fn capabilities(&self, attempt: &InspectAttemptRequest) -> AttemptCapabilities {
        self.store
            .attempt_capabilities(&self.access(attempt))
            .await
            .unwrap()
    }

    async fn report(
        &self,
        attempt: &InspectAttemptRequest,
        (tag, session): (&str, &str),
        warning: &str,
    ) -> ReportSessionConflictResponse {
        self.store
            .report_session_conflict(
                &self.access(attempt),
                &ReportSessionConflictRequest {
                    other_tag_id: tag.into(),
                    other_session_id: session.into(),
                    warning_id: warning.into(),
                    path: "src/billing.rs".into(),
                    first_line: Some(40),
                    last_line: Some(58),
                    label: "both changed the same lines".into(),
                },
            )
            .await
            .unwrap()
    }

    async fn message(
        &self,
        attempt: &InspectAttemptRequest,
        session: &str,
        text: &str,
    ) -> Result<MessageSessionResponse, StoreError> {
        self.store
            .message_attempt_session(
                &self.access(attempt),
                &MessageSessionRequest {
                    operation_id: Uuid::new_v4().to_string(),
                    session: session.into(),
                    text: text.into(),
                },
            )
            .await
    }

    /// The messages the Task has stored, of any kind.
    async fn sent(&self, attempt: &InspectAttemptRequest) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_messages WHERE source_task_id=$1")
            .bind(&attempt.task_id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn hops(&self, message_id: &str) -> i64 {
        sqlx::query_scalar("SELECT hops FROM supertag_v2_messages WHERE message_id=$1")
            .bind(message_id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn refusal(result: Result<MessageSessionResponse, StoreError>) -> String {
    match result {
        Err(StoreError::FailedPrecondition(reason)) => reason,
        other => panic!("expected a refusal with a reason, got {other:?}"),
    }
}

async fn contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let now = clock.clone();
    let store = Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst));
    // The Tags share no Team and no Mailbox grant: a conflict is the only way between them.
    for tag in ["lead", "helper"] {
        store
            .put_tag(tag, &format!("Identity {tag}"), vec!["mailbox:send".into()])
            .await
            .unwrap();
    }
    store
        .put_tag_spec(PutTagRequest {
            tag_id: "guarded".into(),
            instructions: "Sends with approval".into(),
            allowed_actions: vec!["mailbox:send".into()],
            approval_rules: vec![ApprovalRule {
                action: "mailbox:send".into(),
                operator_ids: vec!["alice".into()],
            }],
            ..Default::default()
        })
        .await
        .unwrap();
    let host = support::register_host(&store, "host").await;
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let f = Fixture { store, host, pool };

    // Two Work Sessions of one Tag and one of another, each at work in its own checkout.
    let lead_turn = f.person("lead", "Rework billing").await;
    let (one, w1) = f.work(&lead_turn, "Rework charge()").await;
    let (three, w3) = f.work(&lead_turn, "Rework fees").await;
    let helper_turn = f.person("helper", "Fix the billing bug").await;
    let helper_session = f.task(&helper_turn.task_id).await.session_id;
    let (two, w2) = f.work(&helper_turn, "Fix billing").await;
    let key = |tag: &str, session: &str| format!("{tag}/{session}");
    let (to_one, to_two, to_three) = (key("lead", &one), key("helper", &two), key("lead", &three));

    // No conflict: a Work Session's turn has no tool that reaches a Tag or a Session, and both
    // calls refuse it. `send_message` names the generic refusal; `message_session` names its rule.
    let capabilities = f.capabilities(&w1).await;
    assert!(!capabilities.may_message_session);
    assert!(!capabilities.may_send_tag_message && !capabilities.may_read_mailbox);
    assert!(!capabilities.delivery_note.contains("message_session"));
    assert!(matches!(
        f.store
            .send_attempt_tag_message(
                &f.access(&w1),
                &SendAttemptTagMessageRequest {
                    operation_id: "plain".into(),
                    recipient_tag_id: "helper".into(),
                    text: "Stop changing charge()".into(),
                    ..Default::default()
                },
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let reason = refusal(f.message(&w1, &to_two, "Stop changing charge()").await);
    assert!(
        reason.contains("only a Session that a conflict warning named") && reason.contains(&to_two),
        "{reason}"
    );
    assert!(matches!(
        f.message(&w1, "helper", "No Session named").await,
        Err(StoreError::InvalidArgument(_))
    ));
    assert_eq!(f.sent(&w1).await, 0);

    // The Worker reports mascc's conflict warning. A warning that names no Session this Control
    // Plane knows, or the Attempt's own, is ignored and fails nothing.
    for (tag, session) in [
        ("helper", "work/none"),
        ("nobody", two.as_str()),
        ("lead", one.as_str()),
        ("", two.as_str()),
        ("helper", ""),
        ("helper/x", two.as_str()),
        ("helper", "bad\nsession"),
    ] {
        let ignored = f.report(&w1, (tag, session), "w-0").await;
        assert_eq!(
            ignored,
            ReportSessionConflictResponse::default(),
            "{tag}/{session}"
        );
    }
    assert!(!f.capabilities(&w1).await.may_message_session);
    let recorded = f.report(&w1, ("helper", &two), "w-1").await;
    assert!(recorded.recorded);
    assert_eq!(recorded.session, to_two);
    assert_eq!(
        recorded.description,
        "Tag helper's Work Session \"Fix billing\""
    );
    // A repeat renews the same conflict, and a second warning joins it.
    assert_eq!(f.report(&w1, ("helper", &two), "w-1").await, recorded);
    assert_eq!(f.report(&w1, ("helper", &two), "w-2").await, recorded);
    let (rows, warnings): (i64, String) = sqlx::query_as(
        "SELECT COUNT(*),MAX(warning_ids) FROM supertag_v2_session_conflicts WHERE tag_id='lead'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!((rows, warnings.as_str()), (1, "[\"w-1\",\"w-2\"]"));

    // The warned turn's Session has the tool and is told which Session it reaches. The other
    // Session was warned of nothing, and the Work Session still reaches no Tag.
    let capabilities = f.capabilities(&w1).await;
    assert!(capabilities.may_message_session);
    assert!(!capabilities.may_send_tag_message && !capabilities.may_read_mailbox);
    assert!(
        capabilities.delivery_note.contains(&format!(
            "- session \"{to_two}\": Tag helper's Work Session \"Fix billing\" (src/billing.rs lines 40-58: both changed the same lines)"
        )),
        "{}",
        capabilities.delivery_note
    );
    assert!(!f.capabilities(&w2).await.may_message_session);
    assert!(!f.capabilities(&w3).await.may_message_session);

    // It messages that Session, and only that Session: not the Tag's other Sessions, not its
    // own Tag's, and never a Tag.
    for other in [
        key("helper", &helper_session),
        key("helper", "inbox:helper"),
        to_three.clone(),
        key("lead", &f.task(&lead_turn.task_id).await.session_id),
    ] {
        let reason = refusal(f.message(&w1, &other, "Hello").await);
        assert!(reason.contains("conflict warning"), "{reason}");
    }
    assert!(matches!(
        f.message(&w1, &to_one, "To myself").await,
        Err(StoreError::FailedPrecondition(_))
    ));
    let request = MessageSessionRequest {
        operation_id: "first".into(),
        session: to_two.clone(),
        text: "I am changing <charge()> in src/billing.rs; keep its signature.".into(),
    };
    let first = f
        .store
        .message_attempt_session(&f.access(&w1), &request)
        .await
        .unwrap();
    assert!(!first.duplicate && first.approval.is_none());
    let replay = f
        .store
        .message_attempt_session(&f.access(&w1), &request)
        .await
        .unwrap();
    assert!(replay.duplicate);
    assert_eq!(
        (&replay.message_id, &replay.task_id),
        (&first.message_id, &first.task_id)
    );
    assert!(matches!(
        f.store
            .message_attempt_session(
                &f.access(&w1),
                &MessageSessionRequest {
                    text: "Something else".into(),
                    ..request.clone()
                },
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(f.sent(&w1).await, 1);
    assert_eq!(f.hops(&first.message_id).await, 0);
    // It reached no inbox and no Mailbox: the conflict names a Session, not its Tag.
    let wakes: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_session_inputs WHERE kind=4")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(wakes, 0);
    let mailbox = f
        .store
        .list_mailbox_messages(
            OPERATOR,
            &ListMailboxMessagesRequest {
                tag_id: "helper".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(mailbox.messages.is_empty());

    // The message is the recipient Session's next turn, behind the one running there.
    assert!(
        f.claim().await.is_none(),
        "the turn waits behind the running one"
    );
    f.finish(&w2).await;
    let turn = f.claim_task(&first.task_id).await;
    let task = f.task(&turn.task_id).await;
    assert_eq!(
        (task.tag_id.as_str(), task.session_id.as_str()),
        ("helper", two.as_str())
    );
    assert!(
        task.prompt.contains(&format!(
            "<session-message from=\"{to_one}\" id=\"{}\" conflict=\"src/billing.rs lines 40-58: both changed the same lines\">\nI am changing &lt;charge()&gt; in src/billing.rs; keep its signature.\n</session-message>",
            first.message_id
        )),
        "{}",
        task.prompt
    );
    assert!(
        task.prompt
            .contains("Tag lead's Work Session \"Rework charge()\""),
        "{}",
        task.prompt
    );
    // It is told to answer only with something the sender needs, and not to acknowledge.
    assert!(
        task.prompt.contains(
            "only when that Session needs something from this one: a decision, a fact, or a question. With nothing to add, end the turn without a message; do not acknowledge."
        ),
        "{}",
        task.prompt
    );
    // The turn is the Work Session's own: it still reaches no Tag, and it may answer the sender.
    let capabilities = f.capabilities(&turn).await;
    assert!(capabilities.may_message_session && capabilities.may_ask_work_session_question);
    assert!(!capabilities.may_send_tag_message);
    assert!(
        capabilities
            .delivery_note
            .contains(&format!("- session \"{to_one}\""))
    );
    assert!(
        capabilities.delivery_note.contains(
            "Use it for a question, a decision, or a fact that Session needs, not to acknowledge:"
        ),
        "{}",
        capabilities.delivery_note
    );
    assert!(matches!(
        f.store
            .send_attempt_tag_message(
                &f.access(&turn),
                &SendAttemptTagMessageRequest {
                    operation_id: "plain".into(),
                    recipient_tag_id: "lead".into(),
                    text: "Understood".into(),
                    ..Default::default()
                },
            )
            .await,
        Err(StoreError::PermissionDenied)
    ));
    let reason = refusal(f.message(&turn, &to_three, "Hello").await);
    assert!(reason.contains("conflict warning"), "{reason}");
    let answer = f
        .message(&turn, &to_one, "Understood; I only touch its body.")
        .await
        .unwrap();
    assert_eq!(
        f.hops(&answer.message_id).await,
        1,
        "the answer continues the chain"
    );
    let answered = f.task(&answer.task_id).await;
    assert_eq!(
        (answered.tag_id.as_str(), answered.session_id.as_str()),
        ("lead", one.as_str())
    );
    assert_eq!(answered.state(), TaskState::Queued);

    // The wake limits hold: the two Tags woke each other three times for the first Task, so the
    // next message is refused with the reason and nothing is stored.
    f.message(&w1, &to_two, "One more thing: fees.rs too.")
        .await
        .unwrap();
    let reason = refusal(f.message(&w1, &to_two, "And taxes.rs.").await);
    assert!(
        reason.contains("already woke each other 3 times") && reason.contains("was not sent"),
        "{reason}"
    );
    assert_eq!(f.sent(&w1).await, 2);

    // Two Sessions of one Tag conflict too. A Task sends three messages, of either kind.
    assert!(f.report(&w1, ("lead", &three), "w-3").await.recorded);
    let third = f
        .message(&w1, &to_three, "I own charge(); you own fees.")
        .await
        .unwrap();
    assert_eq!(f.sent(&w1).await, 3);
    let reason = refusal(f.message(&w1, &to_three, "A fourth message").await);
    assert_eq!(reason, "this Task already sent three messages");

    // Any Session a conflict names takes the message as its next turn: a person's conversation
    // keeps its person and audience, and a Project's Session takes a Project turn.
    assert!(
        f.report(&w3, ("helper", &helper_session), "w-4")
            .await
            .recorded
    );
    let to_conversation = f
        .message(
            &w3,
            &key("helper", &helper_session),
            "Your Work Session and mine overlap.",
        )
        .await
        .unwrap();
    let project = f
        .store
        .create_project(
            OPERATOR,
            &CreateProjectRequest {
                operation_id: "goal".into(),
                project_id: "goal".into(),
                owner_tag_id: "helper".into(),
                outcome: "Ship the exporter".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let described = f.report(&w3, ("helper", &project.session_id), "w-5").await;
    assert_eq!(described.description, "Tag helper's Project goal");
    let to_project = f
        .message(
            &w3,
            &described.session,
            "The exporter and my fees change overlap.",
        )
        .await
        .unwrap();
    f.finish(&helper_turn).await;
    let conversation_turn = f.claim_task(&to_conversation.task_id).await;
    let task = f.task(&conversation_turn.task_id).await;
    assert_eq!(task.session_id, helper_session);
    assert!(task.prompt.contains("Your Work Session and mine overlap."));
    let (kind, requester, audience): (i64, String, String) = sqlx::query_as(
        "SELECT kind,requester,audience FROM supertag_v2_session_inputs WHERE admitted_task_id=$1",
    )
    .bind(&conversation_turn.task_id)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        (kind, requester.as_str(), audience.as_str()),
        (7, OPERATOR, OPERATOR)
    );
    // A conversation keeps its reach to Tags, and gains the one Session.
    let capabilities = f.capabilities(&conversation_turn).await;
    assert!(capabilities.may_send_tag_message && capabilities.may_message_session);
    assert!(capabilities.may_stay_quiet, "nobody waits on the turn");
    f.finish(&conversation_turn).await;
    let project_turn = f.claim_task(&to_project.task_id).await;
    let task = f.task(&project_turn.task_id).await;
    assert_eq!(task.session_id, project.session_id);
    assert!(
        task.prompt
            .contains("The exporter and my fees change overlap.")
    );
    let capabilities = f.capabilities(&project_turn).await;
    assert!(capabilities.may_message_session && capabilities.may_ask_tag);
    assert!(!capabilities.may_send_tag_message);
    f.finish(&project_turn).await;

    // A sender whose Tag needs approval for Mailbox sends waits for it; nothing is delivered.
    let guarded = f.person("guarded", "Change billing too").await;
    assert!(f.report(&guarded, ("helper", &two), "w-6").await.recorded);
    let pending = f
        .message(&guarded, &to_two, "May I change charge()?")
        .await
        .unwrap();
    let approval = pending.approval.expect("an approval is pending");
    assert_eq!(
        (approval.action.as_str(), approval.resource.as_str()),
        ("mailbox:send", "helper")
    );
    assert_eq!(approval.state(), ApprovalState::Pending);
    assert!(pending.message_id.is_empty() && pending.task_id.is_empty());
    assert_eq!(f.sent(&guarded).await, 0);

    // A closed Work Session takes no message and sends none: the conflict no longer grants it,
    // its queued turn never runs, and a new warning about it records nothing.
    f.store
        .close_work_session(
            OPERATOR,
            &CloseWorkSessionRequest {
                work_session_id: three.clone(),
                discard: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(f.task(&third.task_id).await.state(), TaskState::Cancelled);
    let note = f.capabilities(&w1).await.delivery_note;
    assert!(
        note.contains(&to_two) && !note.contains(&to_three),
        "{note}"
    );
    let reason = refusal(f.message(&w1, &to_three, "Are you there?").await);
    assert!(reason.contains("while both are open"), "{reason}");
    assert!(!f.report(&w1, ("lead", &three), "w-7").await.recorded);

    // A conflict grants for a day after its last warning.
    assert!(f.capabilities(&turn).await.may_message_session);
    sqlx::query("UPDATE supertag_v2_session_conflicts SET reported_at_ms=reported_at_ms-$1")
        .bind(24 * HOUR_MS)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(!f.capabilities(&turn).await.may_message_session);
    let reason = refusal(f.message(&turn, &to_one, "Too late").await);
    assert!(reason.contains("under a day old"), "{reason}");
    // A new warning renews it.
    assert!(f.report(&turn, ("lead", &one), "w-8").await.recorded);
    assert!(f.capabilities(&turn).await.may_message_session);

    f.pool.close().await;
    f.store.close().await;
}

#[tokio::test]
async fn sqlite_session_conflicts_contract() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("conflicts.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
async fn postgres_session_conflicts_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_session_conflicts_{}", Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(admin_url.trim()).await.unwrap();
    admin
        .execute(format!("CREATE DATABASE {name}").as_str())
        .await
        .unwrap();
    let mut url = url::Url::parse(admin_url.trim()).unwrap();
    url.set_path(&name);
    let result = tokio::task::LocalSet::new()
        .run_until(async move {
            tokio::task::spawn_local(async move { contract(url.as_str()).await }).await
        })
        .await;
    admin
        .execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str())
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.expect("PostgreSQL session conflicts contract failed");
}
