//! A reply returns to the Session that asked. A Tag's message from its conversation with a
//! person leaves an ask; the recipient's reply that names it with `reply_to` runs as that
//! conversation's next turn, for the same person and audience, behind any turn running there, and
//! counts hops and wake limits as an inbox wake would. An ask is answered once. A reply that
//! cannot be returned wakes the inbox as an ordinary message, and a `reply_to` naming a message
//! the caller did not receive is refused.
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
/// The start of an hour window, so a test step never crosses one by accident.
const NOW: i64 = 527_778 * HOUR_MS;
const DEBOUNCE_MS: i64 = 3_000;

struct Fixture {
    store: Store,
    host: HostAuthority,
    clock: Arc<AtomicI64>,
    pool: AnyPool,
}

impl Fixture {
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
        self.claim(tag).await
    }

    async fn try_claim(&self) -> Option<Assignment> {
        self.store
            .claim_task(&self.host, &Uuid::new_v4().to_string())
            .await
            .unwrap()
    }

    /// Claims and starts the next Task, which must be the Tag's.
    async fn claim(&self, tag: &str) -> InspectAttemptRequest {
        let assignment = self.try_claim().await.expect("queued Task");
        let task = assignment.task.unwrap();
        assert_eq!(task.tag_id, tag);
        let attempt = InspectAttemptRequest {
            task_id: task.task_id,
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
        attempt
    }

    async fn task(&self, attempt: &InspectAttemptRequest) -> Task {
        self.store.get_task(&attempt.task_id).await.unwrap()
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

    async fn send(
        &self,
        attempt: &InspectAttemptRequest,
        to: &str,
        text: &str,
        reply_to: &str,
    ) -> Result<SendTagMessageResponse, StoreError> {
        self.store
            .send_attempt_tag_message(
                &AttemptAccess::new(&self.host, attempt),
                &SendAttemptTagMessageRequest {
                    operation_id: Uuid::new_v4().to_string(),
                    recipient_tag_id: to.into(),
                    text: text.into(),
                    reply_to: reply_to.into(),
                    ..Default::default()
                },
            )
            .await
    }

    /// Moves the clock and turns due wakes into inbox Tasks.
    async fn settle(&self, by: i64) {
        self.clock.fetch_add(by, Ordering::SeqCst);
        self.store.sweep_mailbox().await.unwrap();
    }

    async fn set_limits(&self, operation: &str, limits: TeamWakeLimits) {
        let team = self.store.get_team(OPERATOR, "crew").await.unwrap();
        self.store
            .update_team(
                OPERATOR,
                &UpdateTeamRequest {
                    operation_id: operation.into(),
                    team: "crew".into(),
                    expected_revision: team.revision,
                    wake_limits: Some(limits),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }

    /// The Tag's pending inbox wakes: each one's due time.
    async fn wakes(&self, tag: &str) -> Vec<Option<i64>> {
        sqlx::query_scalar(
            "SELECT not_before_ms FROM supertag_v2_session_inputs
             WHERE tag_id=$1 AND kind=4 AND task_id IS NULL ORDER BY position",
        )
        .bind(tag)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// The wakes counted against the Tag's hourly limit in the current window.
    async fn counted(&self, tag: &str) -> i64 {
        let now = self.clock.load(Ordering::SeqCst);
        let wakes: Option<i64> = sqlx::query_scalar(
            "SELECT wakes FROM supertag_v2_wake_counts
             WHERE scope=1 AND scope_id=$1 AND window_start_ms=$2",
        )
        .bind(tag)
        .bind(now - now.rem_euclid(HOUR_MS))
        .fetch_optional(&self.pool)
        .await
        .unwrap();
        wakes.unwrap_or(0)
    }

    /// The mutual wakes counted for the originating Task.
    async fn mutual(&self, origin: &str) -> i64 {
        let wakes: Option<i64> =
            sqlx::query_scalar("SELECT wakes FROM supertag_v2_wake_pairs WHERE origin_task_id=$1")
                .bind(origin)
                .fetch_optional(&self.pool)
                .await
                .unwrap();
        wakes.unwrap_or(0)
    }

    /// The Task that answered the ask, if any.
    async fn answer(&self, message_id: &str) -> Option<String> {
        sqlx::query_scalar(
            "SELECT answer_task_id FROM supertag_v2_message_asks WHERE message_id=$1",
        )
        .bind(message_id)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn mailbox(&self, tag: &str, message_id: &str) -> TagMessage {
        self.store
            .list_mailbox_messages(
                OPERATOR,
                &ListMailboxMessagesRequest {
                    tag_id: tag.into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .messages
            .into_iter()
            .find(|m| m.message_id == message_id)
            .expect("message")
    }
}

fn id(response: Result<SendTagMessageResponse, StoreError>) -> String {
    response.unwrap().message.unwrap().message_id
}

/// The reply runs in the conversation that asked, behind its running turn, for its person.
async fn returned_to_the_asking_session(f: &Fixture) {
    f.set_limits(
        "mutual",
        TeamWakeLimits {
            mutual_per_task: Some(4),
            ..Default::default()
        },
    )
    .await;
    let asking = f.person("asker", "Find out which branch ships").await;
    let session = f.task(&asking).await.session_id;
    assert!(session.starts_with("conversation/"), "{session}");
    let ask = id(f.send(&asking, "helper", "Which branch ships?", "").await);
    assert_eq!(f.answer(&ask).await, None, "the conversation asked");
    assert_eq!(f.mutual(&asking.task_id).await, 1);

    f.settle(DEBOUNCE_MS).await;
    let inbox = f.claim("helper").await;
    let prompt = f.task(&inbox).await.prompt;
    assert!(prompt.contains(&format!("id=\"{ask}\"")), "{prompt}");
    assert!(prompt.contains("replyTo"), "{prompt}");
    let sent = f.send(&inbox, "asker", "<main> ships", &ask).await.unwrap();
    assert_eq!(sent.wake_deferred, "");
    let reply = sent.message.unwrap();
    assert_eq!(reply.hops, 1, "the reply continues the asking Task's chain");
    assert_eq!(reply.state(), TagMessageState::Pending);

    // One turn in the asking Session, and no inbox wake. It counts as the wake it replaces.
    assert!(f.wakes("asker").await.is_empty());
    assert_eq!(f.counted("asker").await, 1);
    assert_eq!(f.mutual(&asking.task_id).await, 2);
    let turn_id = f.answer(&ask).await.expect("the ask is answered");
    assert_eq!(reply.task_id.as_deref(), Some(turn_id.as_str()));
    assert!(
        f.try_claim().await.is_none(),
        "the reply's turn waits behind the Session's running turn"
    );
    f.settle(DEBOUNCE_MS).await;
    assert!(f.try_claim().await.is_none(), "and no inbox turn is made");

    // A second reply to the same message is an ordinary message for the inbox.
    let second = f.send(&inbox, "asker", "And dev ships Friday", &ask).await;
    assert_eq!(second.unwrap().wake_deferred, "");
    assert_eq!(f.wakes("asker").await.len(), 1);
    assert_eq!(f.mutual(&asking.task_id).await, 3);
    assert_eq!(f.answer(&ask).await, Some(turn_id.clone()));
    f.finish(&inbox).await;

    f.finish(&asking).await;
    let turn = f.claim("asker").await;
    assert_eq!(turn.task_id, turn_id);
    let task = f.task(&turn).await;
    assert_eq!(task.session_id, session);
    assert!(
        task.prompt.contains(&format!(
            "<tag-reply from=\"helper\" id=\"{}\" to=\"{ask}\">\n&lt;main&gt; ships\n</tag-reply>",
            reply.message_id
        )),
        "{}",
        task.prompt
    );
    // It acts for the conversation's person, replies to them alone, and may stay quiet.
    let (kind, requester, audience): (i64, String, String) = sqlx::query_as(
        "SELECT kind,requester,audience FROM supertag_v2_session_inputs WHERE admitted_task_id=$1",
    )
    .bind(&turn_id)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        (kind, requester.as_str(), audience.as_str()),
        (7, OPERATOR, OPERATOR)
    );
    let owner: String =
        sqlx::query_scalar("SELECT owner FROM supertag_v2_task_audience WHERE task_id=$1")
            .bind(&turn_id)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(owner, OPERATOR);
    let capabilities = f
        .store
        .attempt_capabilities(&AttemptAccess::new(&f.host, &turn))
        .await
        .unwrap();
    assert!(capabilities.may_stay_quiet && capabilities.may_send_tag_message);

    // What the turn sends continues the chain, and its own message asks again.
    let again = f
        .send(&turn, "helper", "Which commit?", "")
        .await
        .unwrap()
        .message
        .unwrap();
    assert_eq!(again.hops, 2);
    assert_eq!(f.mutual(&asking.task_id).await, 4);
    assert_eq!(f.answer(&again.message_id).await, None);
    assert_eq!(
        f.mailbox("asker", &reply.message_id).await.state(),
        TagMessageState::Pending
    );
    f.finish(&turn).await;
    let handled = f.mailbox("asker", &reply.message_id).await;
    assert_eq!(handled.state(), TagMessageState::Handled);
    assert_eq!(handled.task_id, Some(turn_id));

    // The second reply and the helper's question reach their inboxes as usual.
    f.settle(DEBOUNCE_MS).await;
    let asker_inbox = f.claim("asker").await;
    let task = f.task(&asker_inbox).await;
    assert_eq!(task.session_id, "inbox:asker");
    assert!(task.prompt.contains("And dev ships Friday"));
    f.finish(&asker_inbox).await;
    let helper_inbox = f.claim("helper").await;
    // The pair already woke each other four times for the asking Task, the Team's limit: one
    // more wake, a reply included, is deferred to the inbox and leaves the ask open.
    let late = f
        .send(&helper_inbox, "asker", "abc123", &again.message_id)
        .await
        .unwrap();
    assert!(
        late.wake_deferred
            .ends_with("; Tag asker gets this message when the limit resets, within the hour."),
        "{}",
        late.wake_deferred
    );
    assert_eq!(f.answer(&again.message_id).await, None);
    assert_eq!(f.wakes("asker").await.len(), 1);
    f.finish(&helper_inbox).await;
    f.settle(HOUR_MS).await;
    let deferred = f.claim("asker").await;
    assert_eq!(f.task(&deferred).await.session_id, "inbox:asker");
    f.finish(&deferred).await;
}

/// Over the hourly limit of the asking Tag the reply is deferred to its inbox.
async fn hourly_limit(f: &Fixture) {
    f.set_limits(
        "hourly",
        TeamWakeLimits {
            per_tag_per_hour: Some(1),
            ..Default::default()
        },
    )
    .await;
    f.settle(HOUR_MS).await;
    let reset = f.clock.load(Ordering::SeqCst) + HOUR_MS;
    let reset = reset - reset.rem_euclid(HOUR_MS);
    let asking = f.person("asker", "Ask the helper").await;
    let ask = id(f.send(&asking, "helper", "Ready?", "").await);
    // Another Tag wakes the asker's inbox, which uses up the asker's hour.
    let other = f.person("other", "Tell the asker").await;
    f.send(&other, "asker", "Heads up", "").await.unwrap();
    f.finish(&other).await;
    f.finish(&asking).await;
    f.settle(DEBOUNCE_MS).await;
    let asker_inbox = f.claim("asker").await;
    f.finish(&asker_inbox).await;
    assert_eq!(f.counted("asker").await, 1);
    let inbox = f.claim("helper").await;
    let late = f.send(&inbox, "asker", "Ready", &ask).await.unwrap();
    assert_eq!(
        late.wake_deferred,
        "Tag asker was already woken once this hour by other Tags; Tag asker gets this message when the limit resets, within the hour."
    );
    assert_eq!(f.answer(&ask).await, None);
    assert_eq!(f.wakes("asker").await, [Some(reset)]);
    assert_eq!(f.counted("asker").await, 1);
    f.finish(&inbox).await;
    f.set_limits("default", TeamWakeLimits::default()).await;
    f.settle(HOUR_MS).await;
    let deferred = f.claim("asker").await;
    assert!(f.task(&deferred).await.prompt.contains("Ready"));
    f.finish(&deferred).await;
}

/// `reply_to` that names no ask the caller can answer: refused when the caller did not receive
/// the message, with one reason whether or not it exists; otherwise an ordinary message.
async fn refusals_and_ordinary_messages(f: &Fixture) {
    f.settle(HOUR_MS).await;
    let asking = f.person("asker", "Ask the helper").await;
    let ask = id(f
        .send(&asking, "helper", "Which test covers this?", "")
        .await);
    f.finish(&asking).await;
    f.settle(DEBOUNCE_MS).await;
    let helper = f.claim("helper").await;

    // `other` did not receive the ask.
    let other = f.person("other", "Try to answer").await;
    let reason = |sent: Result<SendTagMessageResponse, StoreError>| match sent {
        Err(StoreError::InvalidArgument(reason)) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    };
    let not_received = reason(f.send(&other, "asker", "Mine", &ask).await);
    let missing = reason(
        f.send(&other, "asker", "Mine", &Uuid::new_v4().to_string())
            .await,
    );
    assert_eq!(not_received, missing);
    assert_eq!(missing, "replyTo names no direct message this Tag received");
    assert!(f.wakes("asker").await.is_empty(), "nothing was stored");

    // A reply to the asker's message addressed to another Tag is an ordinary message.
    let elsewhere = f.send(&helper, "other", "FYI", &ask).await.unwrap();
    assert_eq!(elsewhere.wake_deferred, "");
    assert_eq!(f.wakes("other").await.len(), 1);
    assert_eq!(f.answer(&ask).await, None);

    // A message sent from an inbox turn asks nothing: a reply that names it wakes the inbox.
    let from_inbox = id(f.send(&helper, "other", "Can you confirm?", "").await);
    let asks: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM supertag_v2_message_asks WHERE message_id=$1")
            .bind(&from_inbox)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(asks, 0);
    f.send(&other, "helper", "Confirmed", &from_inbox)
        .await
        .unwrap();
    assert_eq!(f.wakes("helper").await.len(), 1);

    // A review request or verdict takes no reply_to.
    let reviewed = f
        .store
        .send_attempt_tag_message(
            &AttemptAccess::new(&f.host, &helper),
            &SendAttemptTagMessageRequest {
                operation_id: "review-reply".into(),
                recipient_tag_id: "asker".into(),
                text: "Reviewed".into(),
                reply_to: ask.clone(),
                review: Some(CommitReviewSubmission {
                    kind: Some(commit_review_submission::Kind::Commit("a".repeat(40))),
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(reviewed, Err(StoreError::InvalidArgument(_))));

    // A replayed reply returns the same message and starts no second turn.
    let request = SendAttemptTagMessageRequest {
        operation_id: "the-reply".into(),
        recipient_tag_id: "asker".into(),
        text: "test_parser covers it".into(),
        reply_to: ask.clone(),
        ..Default::default()
    };
    let access = AttemptAccess::new(&f.host, &helper);
    let first = f
        .store
        .send_attempt_tag_message(&access, &request)
        .await
        .unwrap();
    let again = f
        .store
        .send_attempt_tag_message(&access, &request)
        .await
        .unwrap();
    assert!(again.duplicate);
    assert_eq!(
        again.message.unwrap().message_id,
        first.message.unwrap().message_id
    );
    f.finish(&helper).await;
    f.finish(&other).await;
    let turn = f.claim("asker").await;
    assert_eq!(f.answer(&ask).await, Some(turn.task_id.clone()));
    assert!(f.task(&turn).await.session_id.starts_with("conversation/"));
    f.finish(&turn).await;
    assert!(f.wakes("asker").await.is_empty());
}

async fn contract(url: &str) {
    let clock = Arc::new(AtomicI64::new(NOW));
    let now = clock.clone();
    let store = Store::open(url)
        .await
        .unwrap()
        .with_execution_clock(move || now.load(Ordering::SeqCst));
    for tag in ["asker", "helper", "other"] {
        store
            .put_tag(tag, &format!("Identity {tag}"), vec![])
            .await
            .unwrap();
    }
    store
        .create_team(
            OPERATOR,
            &CreateTeamRequest {
                operation_id: "crew".into(),
                team_id: "crew".into(),
                name: "Crew".into(),
                member_tag_ids: vec!["asker".into(), "helper".into(), "other".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let host = support::register_host(&store, "host").await;
    sqlx::any::install_default_drivers();
    let pool = AnyPool::connect(url).await.unwrap();
    let f = Fixture {
        store,
        host,
        clock,
        pool,
    };
    returned_to_the_asking_session(&f).await;
    hourly_limit(&f).await;
    refusals_and_ordinary_messages(&f).await;
    f.pool.close().await;
    f.store.close().await;
}

#[tokio::test]
async fn sqlite_message_replies_contract() {
    let directory = tempfile::tempdir().unwrap();
    contract(&format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("replies.db").display()
    ))
    .await;
}

#[tokio::test]
#[ignore = "requires SUPERTAG_RUST_TEST_POSTGRES_URL_FILE for a dedicated PostgreSQL server"]
async fn postgres_message_replies_contract() {
    let path = std::env::var_os("SUPERTAG_RUST_TEST_POSTGRES_URL_FILE")
        .expect("PostgreSQL test URL file required");
    let admin_url = std::fs::read_to_string(path).unwrap();
    let name = format!("supertag_message_replies_{}", Uuid::new_v4().simple());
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
    result.expect("PostgreSQL message replies contract failed");
}
