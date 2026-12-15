//! Continue from a human's visible request. Never interpret a previous response
//! as an instruction or give a new Session access to the source conversation.
use super::{Command, Message, Result, Run, Uuid, mentioned_body};
use sha2::{Digest, Sha256};
use sqlx::{Any, Row, Transaction};

pub(crate) enum Home<'a> {
    Direct(&'a str, &'a Run),
    Thread(&'a Message<'a>),
}

pub(crate) enum Answer {
    Reply(String),
    Start {
        outcome: String,
        source: Option<(String, String)>,
    },
}

impl Home<'_> {
    fn scope(&self) -> Result<String> {
        let scope = match self {
            Self::Direct(actor, run) => {
                serde_json::to_string(&("direct", actor, &run.tag_id, &run.session_id))?
            }
            Self::Thread(m) => serde_json::to_string(&(
                "thread",
                m.actor,
                m.origin.tag_id,
                m.origin.connector_account_id,
                m.conversation_id,
                m.thread_id,
                m.session_id,
            ))?,
        };
        Ok(format!("{:x}", Sha256::digest(scope)))
    }

    async fn source_in(&self, tx: &mut Transaction<'_, Any>) -> Result<Option<(String, String)>> {
        // Only the prompt of a person's own turn or a verified message in this
        // exact provider thread. Skip Control Plane answers and quiet turns.
        let rows = match self {
            Self::Direct(actor, run) => {
                sqlx::query(
                    "SELECT r.run_id, r.prompt FROM supertag_v2_messages m
                 JOIN supertag_v2_runs r ON r.run_id=m.run_id
                 WHERE m.sender_kind=2 AND m.sender_id=$1 AND r.tag_id=$2 AND r.session_id=$3
                   AND r.run_id<>$4 AND r.quiet=0
                 ORDER BY r.accepted_order DESC LIMIT 16",
                )
                .bind(*actor)
                .bind(&run.tag_id)
                .bind(&run.session_id)
                .bind(&run.run_id)
                .fetch_all(&mut **tx)
                .await?
            }
            Self::Thread(m) => {
                sqlx::query(
                    "SELECT r.run_id, r.prompt FROM supertag_v2_inbound_events e
                 JOIN supertag_v2_runs r ON r.run_id=e.run_id
                 WHERE e.account_id=$1 AND e.conversation_id=$2 AND e.thread_id=$3
                   AND r.tag_id=$4 AND r.quiet=0 AND r.session_id=$5
                 ORDER BY r.accepted_order DESC LIMIT 16",
                )
                .bind(m.origin.connector_account_id)
                .bind(m.conversation_id)
                .bind(m.thread_id)
                .bind(m.origin.tag_id)
                .bind(m.session_id)
                .fetch_all(&mut **tx)
                .await?
            }
        };
        for row in rows {
            let prompt: String = row.try_get("prompt")?;
            let prompt = match self {
                Self::Thread(m) if m.actor.starts_with("slack:") => {
                    mentioned_body(&prompt).unwrap_or(&prompt)
                }
                _ => &prompt,
            }
            .trim();
            if prompt.is_empty() || super::parse(prompt).is_some() {
                continue;
            }
            // Don't re-ping people or channels when echoing a draft to a thread.
            let draft = prompt.chars().take(400).collect::<String>();
            let draft = match self {
                Self::Thread(_) => draft.replace('@', "＠").replace('<', "‹").replace('>', "›"),
                Self::Direct(..) => draft,
            };
            return Ok(Some((row.try_get("run_id")?, draft)));
        }
        Ok(None)
    }
}

pub(crate) async fn prepare_in(
    tx: &mut Transaction<'_, Any>,
    home: Home<'_>,
    command: Command,
    now: i64,
) -> Result<Answer> {
    let prefix = match home {
        Home::Thread(_) => "@SuperTag ",
        Home::Direct(..) => "",
    };
    match command {
        Command::Create(outcome) => Ok(Answer::Start {
            outcome,
            source: None,
        }),
        Command::Propose => {
            let Some((source, outcome)) = home.source_in(tx).await? else {
                return Ok(Answer::Reply(format!(
                    "Say which outcome the Project should achieve: {prefix}/project <outcome>."
                )));
            };
            let token = Uuid::new_v4().simple().to_string()[..12].to_owned();
            let row = sqlx::query(
                "INSERT INTO supertag_v2_project_handoffs (token,scope,source_run_id,outcome,expires_at_ms)
                 VALUES ($1,$2,$3,$4,$5)
                 ON CONFLICT (source_run_id,scope) DO UPDATE SET token=excluded.token,expires_at_ms=excluded.expires_at_ms,outcome=excluded.outcome
                 RETURNING project_id")
                .bind(&token).bind(home.scope()?).bind(&source).bind(&outcome).bind(now.saturating_add(30*60*1000))
                .fetch_one(&mut **tx).await?;
            if let Some(id) = row.try_get::<Option<String>, _>("project_id")? {
                return Ok(Answer::Reply(format!(
                    "This request already started Project {id}."
                )));
            }
            let audience = match home {
                Home::Direct(..) => {
                    "People who can view Projects can see the statement. This conversation stays private."
                }
                Home::Thread(_) => {
                    "People who can view Projects can see the statement. This thread will receive updates and can steer the Project."
                }
            };
            Ok(Answer::Reply(format!(
                "Proposed Project\n{outcome}\n\n{audience} The source Run stays here.\nTo start within 30 minutes, send {prefix}/project --confirm {token}\nTo edit, append your replacement statement to that command."
            )))
        }
        Command::Confirm(token, edit) => {
            let row = sqlx::query(
                "SELECT h.source_run_id,h.outcome,h.project_id FROM supertag_v2_project_handoffs h
                 JOIN supertag_v2_runs r ON r.run_id=h.source_run_id
                 WHERE h.token=$1 AND h.scope=$2 AND h.expires_at_ms>$3 AND r.quiet=0",
            )
            .bind(&token)
            .bind(home.scope()?)
            .bind(now)
            .fetch_optional(&mut **tx)
            .await?;
            let Some(row) = row else {
                return Ok(Answer::Reply(format!(
                    "No current proposal for you here. Send {prefix}/project to propose one."
                )));
            };
            if let Some(id) = row.try_get::<Option<String>, _>("project_id")? {
                return Ok(Answer::Reply(format!(
                    "This request already started Project {id}."
                )));
            }
            Ok(Answer::Start {
                outcome: if edit.is_empty() {
                    row.try_get("outcome")?
                } else {
                    edit
                },
                source: Some((row.try_get("source_run_id")?, token)),
            })
        }
        _ => unreachable!("only Project creation commands reach the handoff"),
    }
}

pub(crate) const POLICY_CHANGED: &str = "The Tag’s permissions or context changed, or the source Run has different limits. Start a new request with the current settings before continuing.";

/// Compare the newly admitted Run, including surface limits, before committing
/// the Project. A mismatch rolls back the whole creation savepoint.
pub(crate) async fn link_in(
    tx: &mut Transaction<'_, Any>,
    source: &str,
    token: &str,
    project: &str,
) -> Result<bool> {
    let update = sqlx::query(
        "UPDATE supertag_v2_project_handoffs SET project_id=$1
         WHERE source_run_id=$2 AND project_id IS NULL AND token=$3
           AND EXISTS (SELECT 1 FROM supertag_v2_projects p
             JOIN supertag_v2_runs first_run ON first_run.run_id=p.starting_run_id
             JOIN supertag_v2_runs prior ON prior.run_id=$2
             WHERE p.project_id=$1 AND prior.allowed_actions=first_run.allowed_actions
               AND prior.policy_effective_digest=first_run.policy_effective_digest
               AND prior.approval_rules=first_run.approval_rules
               AND prior.execution_limits=first_run.execution_limits
               AND prior.output_policy IS NULL AND first_run.output_policy IS NULL)",
    )
    .bind(project)
    .bind(source)
    .bind(token)
    .execute(&mut **tx)
    .await?;
    Ok(update.rows_affected() == 1)
}
