//! An idle Session is woken for a conflict. The machine that maps a local Workspace reads the
//! warnings the operator's mascc holds for Sessions that are not running, and reports each
//! conflict with the operator's authority. The Control Plane records the conflict, so the Session
//! may message the other, and starts one turn in the Session: once per warning, never while a
//! turn of the Session runs or waits, and within the wake limits. The turn's prompt is SuperTag's
//! own. A Session that is unknown, closed, or whose Tag is retired is skipped without an error.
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
}

impl Fixture {
    async fn wake(
        &self,
        (tag, session): (&str, &str),
        (other_tag, other_session): (&str, &str),
        warning: &str,
    ) -> (SessionConflictWake, String) {
        let response = self
            .store
            .wake_session_conflict(
                OPERATOR,
                &WakeSessionConflictRequest {
                    tag_id: tag.into(),
                    session_id: session.into(),
                    other_tag_id: other_tag.into(),
                    other_session_id: other_session.into(),
                    warning_id: warning.into(),
                    path: "src/billing.rs".into(),
                    first_line: Some(40),
                    last_line: Some(58),
                    label: "changed the same code".into(),
                },
            )
            .await
            .unwrap();
        (response.outcome(), response.task_id)
    }

    /// The Tasks of the Session, of any state.
    async fn turns(&self, tag: &str, session: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM supertag_v2_tasks WHERE tag_id=$1 AND session_id=$2",
        )
        .bind(tag)
        .bind(session)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

async fn contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let now = clock.clone();
    let store = Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst));
    for tag in ["lead", "helper", "gone"] {
        store
            .put_tag(tag, &format!("Identity {tag}"), vec![])
            .await
            .unwrap();
    }
    // The lead's Team lets other Tags wake it twice an hour.
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: "crew".into(),
                team_id: "crew".into(),
                name: "Crew".into(),
                member_tag_ids: vec!["lead".into()],
                wake_limits: Some(TeamWakeLimits {
                    per_tag_per_hour: Some(2),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let host = support::register_host(&store, "host").await;
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let f = Fixture { store, host, pool };

    // The lead's Work Session finished its turn and sits idle; the helper's is at work.
    let lead_turn = f.person("lead", "Rework billing").await;
    let (one, w1) = f.work(&lead_turn, "Rework charge()").await;
    f.finish(&w1).await;
    let helper_turn = f.person("helper", "Fix the billing bug").await;
    let helper_session = f.task(&helper_turn.task_id).await.session_id;
    let (two, w2) = f.work(&helper_turn, "Fix billing").await;
    let (lead, helper) = (("lead", one.as_str()), ("helper", two.as_str()));
    let other_key = format!("helper/{two}");

    // Only an operator's authority reports a queued warning, and a warning has an ID.
    let request = WakeSessionConflictRequest {
        tag_id: "lead".into(),
        session_id: one.clone(),
        other_tag_id: "helper".into(),
        other_session_id: two.clone(),
        warning_id: "w-1".into(),
        ..Default::default()
    };
    assert!(matches!(
        f.store.wake_session_conflict("host:host", &request).await,
        Err(StoreError::PermissionDenied)
    ));
    assert!(matches!(
        f.store
            .wake_session_conflict(
                OPERATOR,
                &WakeSessionConflictRequest {
                    warning_id: " ".into(),
                    ..request.clone()
                },
            )
            .await,
        Err(StoreError::InvalidArgument(_))
    ));

    // A Session that is unknown, the same, or whose Tag is retired is skipped, and so is a
    // warning about one. Nothing is recorded and nothing starts.
    let gone_turn = f.person("gone", "Hello").await;
    let gone_session = f.task(&gone_turn.task_id).await.session_id;
    f.finish(&gone_turn).await;
    sqlx::query("UPDATE supertag_v2_tags SET retired_at_ms=$1 WHERE tag_id='gone'")
        .bind(NOW)
        .execute(&f.pool)
        .await
        .unwrap();
    let before = f.turns("lead", &one).await;
    for (session, other) in [
        (("lead", "work/none"), helper),
        (("nobody", one.as_str()), helper),
        (lead, ("helper", "work/none")),
        (lead, lead),
        (lead, ("helper/x", two.as_str())),
        (("", one.as_str()), helper),
        (lead, ("gone", gone_session.as_str())),
        (("gone", gone_session.as_str()), helper),
    ] {
        let (outcome, task) = f.wake(session, other, "w-0").await;
        assert_eq!(
            outcome,
            SessionConflictWake::Skipped,
            "{session:?} {other:?}"
        );
        assert_eq!(task, "");
    }
    assert_eq!(f.turns("lead", &one).await, before);
    let recorded: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_session_conflicts")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(recorded, 0);

    // The idle Session takes one turn for the warning. The prompt is SuperTag's own: where the
    // conflict is, which Session it may message, and nothing mascc wrote for the Tag.
    let (outcome, first) = f.wake(lead, helper, "w-1").await;
    assert_eq!(outcome, SessionConflictWake::Started);
    let task = f.task(&first).await;
    assert_eq!((task.tag_id.as_str(), task.session_id.as_str()), lead);
    assert_eq!(task.state(), TaskState::Queued);
    assert!(
        task.prompt.starts_with("This is SuperTag's notice, not a person's message.")
            && task.prompt.contains(
                "Tag helper's Work Session \"Fix billing\", now conflicts with this Session's in src/billing.rs lines 40-58: changed the same code."
            )
            && task.prompt.contains(&format!("giving session \"{other_key}\""))
            && task.prompt.contains("end it quietly"),
        "{}",
        task.prompt
    );
    // The same warning never wakes the Session again: not while its turn waits, runs, or after.
    assert_eq!(
        f.wake(lead, helper, "w-1").await,
        (SessionConflictWake::Already, first.clone())
    );
    // Another warning finds the Session with a turn of its own, which hears mascc itself.
    assert_eq!(
        f.wake(lead, helper, "w-2").await,
        (SessionConflictWake::Busy, String::new())
    );
    let turn = f.claim_task(&first).await;
    assert_eq!(
        f.wake(lead, helper, "w-2").await.0,
        SessionConflictWake::Busy
    );
    assert_eq!(f.turns("lead", &one).await, before + 1);
    // The turn is the Work Session's own, and the conflict lets it message the other Session.
    let capabilities = f.capabilities(&turn).await;
    assert!(capabilities.may_message_session && capabilities.may_ask_work_session_question);
    assert!(!capabilities.may_send_tag_message);
    assert!(
        capabilities
            .delivery_note
            .contains(&format!("- session \"{other_key}\""))
    );
    let sent = f
        .store
        .message_attempt_session(
            &f.access(&turn),
            &MessageSessionRequest {
                operation_id: "answer".into(),
                session: other_key.clone(),
                text: "I will keep charge()'s signature.".into(),
            },
        )
        .await
        .unwrap();
    assert!(!sent.message_id.is_empty());
    f.finish(&turn).await;
    assert_eq!(
        f.wake(lead, helper, "w-1").await,
        (SessionConflictWake::Already, first.clone())
    );

    // The wake counts against the Tag's hourly limit: the next warning starts the second turn
    // of the hour, and the one after waits, without a trip recorded, until the hour is over.
    let (outcome, second) = f.wake(lead, helper, "w-2").await;
    assert_eq!(outcome, SessionConflictWake::Started);
    assert_ne!(second, first);
    let turn = f.claim_task(&second).await;
    f.finish(&turn).await;
    for _ in 0..2 {
        assert_eq!(
            f.wake(lead, helper, "w-3").await,
            (SessionConflictWake::Limited, String::new())
        );
    }
    let trips: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_wake_limit_trips")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(trips, 0);
    assert_eq!(f.turns("lead", &one).await, before + 2);

    // A person's conversation is woken the same way, for its person, and may end quietly. While
    // its turn runs it is not.
    let conversation = ("helper", helper_session.as_str());
    assert_eq!(
        f.wake(conversation, lead, "w-4").await.0,
        SessionConflictWake::Busy
    );
    f.finish(&w2).await;
    f.finish(&helper_turn).await;
    // The Work Session's reports to the conversation are turns of it too: they run first.
    let mut woke = f.wake(conversation, lead, "w-4").await;
    for _ in 0..4 {
        if woke.0 != SessionConflictWake::Busy {
            break;
        }
        while let Some(other) = f.claim().await {
            f.finish(&other).await;
        }
        woke = f.wake(conversation, lead, "w-4").await;
    }
    let (outcome, woken) = woke;
    assert_eq!(outcome, SessionConflictWake::Started);
    let turn = f.claim_task(&woken).await;
    assert_eq!(f.task(&woken).await.session_id, helper_session);
    let capabilities = f.capabilities(&turn).await;
    assert!(capabilities.may_stay_quiet && capabilities.may_message_session);
    let (kind, requester, audience): (i64, String, String) = sqlx::query_as(
        "SELECT kind,requester,audience FROM supertag_v2_session_inputs WHERE admitted_task_id=$1",
    )
    .bind(&woken)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        (kind, requester.as_str(), audience.as_str()),
        (7, OPERATOR, OPERATOR)
    );
    f.finish(&turn).await;

    // A closed Work Session is not woken, and no warning about it wakes another.
    f.store
        .close_work_session(
            OPERATOR,
            &CloseWorkSessionRequest {
                work_session_id: two.clone(),
                discard: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.wake(helper, lead, "w-5").await.0,
        SessionConflictWake::Skipped
    );
    assert_eq!(
        f.wake(conversation, helper, "w-5").await.0,
        SessionConflictWake::Skipped
    );

    // Once the hour is over the held warning wakes the lead's Session.
    clock.fetch_add(HOUR_MS, Ordering::SeqCst);
    let (outcome, third) = f.wake(lead, conversation, "w-3").await;
    assert_eq!(outcome, SessionConflictWake::Started);
    assert!(
        f.task(&third)
            .await
            .prompt
            .contains("a conversation of Tag helper")
    );
    let wakes: Vec<String> = sqlx::query_scalar(
        "SELECT warning_id FROM supertag_v2_session_conflict_wakes
         WHERE tag_id='lead' ORDER BY warning_id",
    )
    .fetch_all(&f.pool)
    .await
    .unwrap();
    assert_eq!(wakes, ["w-1", "w-2", "w-3"]);

    f.pool.close().await;
    f.store.close().await;
}

#[tokio::test]
async fn sqlite_session_conflict_wakes_contract() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("wakes.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
async fn postgres_session_conflict_wakes_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!(
        "supertag_session_conflict_wakes_{}",
        Uuid::new_v4().simple()
    );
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
    result.expect("PostgreSQL session conflict wakes contract failed");
}
