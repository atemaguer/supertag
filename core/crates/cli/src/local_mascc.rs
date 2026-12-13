//! What the `supertag up` supervisor does with an operator's mascc beyond telling it of each
//! landing ([`crate::local_landing`]), for local Workspaces that name one:
//!
//! - After it moves a Workspace's merge branch itself, by a merge or by catching up with the
//!   branch's remote, it has mascc check every open work against the branch as it is now
//!   ([`check`]). mascc's own git hooks do this after a merge; `git update-ref`, which is how the
//!   supervisor moves a branch, fires none.
//! - About once a minute it reads the warnings mascc holds for Sessions that are not running
//!   ([`Feeds::read`]). A warning mascc marks as a conflict, and would interrupt the agent with,
//!   is reported to the Control Plane, which records the conflict and wakes the Session once for
//!   it. mascc's own text never leaves mascc: it tells the Tag itself when the turn runs.
//!
//! Everything here is best effort. A mascc that fails, hangs, or prints something else is one log
//! line per distinct reason, and changes no Task, no merge, and no later pass.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::Result;
use supertag_protocol::v2::{SessionConflictWake, WakeSessionConflictRequest};
use supertag_workspaces::mascc::{Findings, Warning};

use crate::local_landing::LocalLanding;

/// The most warnings one repository's feed keeps for a later pass.
const MAX_PENDING: usize = 1024;

/// Has mascc check every open work of `landing`'s repository against its merge branch as it is
/// now, after the supervisor moved that branch. Nothing happens without `mascc:`.
pub(crate) async fn check(landing: &LocalLanding, log: &(impl Fn(&str) + Send + Sync)) {
    let Some(mascc) = &landing.mascc else {
        return;
    };
    if let Err(error) = supertag_workspaces::mascc::check_all(mascc, &landing.path).await {
        log(&format!(
            "mascc did not check the open work in {}: {error:#}",
            landing.path.display()
        ));
    }
}

/// A Session's key in mascc, `TAG_ID/SESSION_ID`, taken apart. A Tag's ID holds no slash.
fn session(key: &str) -> Option<(&str, &str)> {
    key.split_once('/')
        .filter(|(tag, session)| !tag.is_empty() && !session.is_empty())
}

/// One mapped repository's feed: where the last reading ended, and the conflict warnings that
/// still wait for their Session to be woken. Kept in memory alone: after a restart the feed is
/// read from its start, and the Control Plane, which wakes a Session once per warning, answers
/// for every warning it already woke.
#[derive(Default)]
struct Feed {
    cursor: Option<String>,
    /// By the work's key and the warning's ID.
    pending: BTreeMap<(String, String), Warning>,
    /// The last failure logged, so one that repeats every pass is said once.
    failure: Option<String>,
}

impl Feed {
    /// Takes one reading in: warnings that left mascc's queue are dropped, a waiting warning
    /// that came back saying something else is dropped, and each new conflict warning that would
    /// interrupt its agent waits to be reported.
    fn read(&mut self, findings: Findings) {
        self.cursor = Some(findings.cursor);
        for work in findings.works {
            let Some(task) = work.task else { continue };
            for id in work.gone {
                self.pending.remove(&(task.clone(), id));
            }
            for warning in work.warnings {
                let key = (task.clone(), warning.id.clone());
                if let Some(waiting) = self.pending.get(&key) {
                    // Told again: what it says now is for the Session's next turn to hear.
                    if waiting.severity != warning.severity
                        || waiting.other_state != warning.other_state
                    {
                        self.pending.remove(&key);
                    }
                    continue;
                }
                let wakes = warning.severity == "conflict"
                    && warning.delivery == "interrupt"
                    && session(&task).is_some()
                    && warning.other_task.as_deref().and_then(session).is_some();
                if wakes && self.pending.len() < MAX_PENDING {
                    self.pending.insert(key, warning);
                }
            }
        }
    }

    fn note(&mut self, reason: String, log: &(impl Fn(&str) + Send + Sync)) {
        if self.failure.as_ref() != Some(&reason) {
            log(&reason);
            self.failure = Some(reason);
        }
    }

    /// Reads the feed once. A reading that fails is said once per reason, and what already
    /// waits is still reported.
    async fn read_feed(
        &mut self,
        mascc: &Path,
        repository: &Path,
        log: &(impl Fn(&str) + Send + Sync),
    ) {
        match supertag_workspaces::mascc::findings(mascc, repository, self.cursor.as_deref()).await
        {
            Ok(findings) => self.read(findings),
            Err(error) => self.note(
                format!(
                    "mascc's warnings for {} were not read: {error:#}",
                    repository.display()
                ),
                log,
            ),
        }
    }

    /// What to ask the Control Plane for a waiting warning; none for one that names no two
    /// Sessions, which stops waiting.
    fn request(&mut self, key: &(String, String)) -> Option<WakeSessionConflictRequest> {
        let warning = self.pending.get(key)?;
        let (Some((tag, own)), Some((other_tag, other))) = (
            session(&key.0),
            warning.other_task.as_deref().and_then(session),
        ) else {
            self.pending.remove(key);
            return None;
        };
        Some(WakeSessionConflictRequest {
            tag_id: tag.into(),
            session_id: own.into(),
            other_tag_id: other_tag.into(),
            other_session_id: other.into(),
            warning_id: warning.id.clone(),
            path: warning.path.clone(),
            first_line: warning.lines.map(|(first, _)| first),
            last_line: warning.lines.map(|(_, last)| last),
            label: warning.label.clone(),
        })
    }

    /// Takes the Control Plane's answer in: a warning stays waiting while its Session is busy
    /// or over a wake limit, and stops waiting on any other answer.
    fn settle(
        &mut self,
        key: &(String, String),
        request: &WakeSessionConflictRequest,
        outcome: SessionConflictWake,
        log: &(impl Fn(&str) + Send + Sync),
    ) {
        if matches!(
            outcome,
            SessionConflictWake::Busy | SessionConflictWake::Limited
        ) {
            return;
        }
        if outcome == SessionConflictWake::Started {
            log(&format!(
                "Session {} of Tag {} was woken for a conflict with Session {} of Tag {}{}",
                request.session_id,
                request.tag_id,
                request.other_session_id,
                request.other_tag_id,
                if request.path.is_empty() {
                    String::new()
                } else {
                    format!(" in {}", request.path)
                }
            ));
        }
        self.pending.remove(key);
    }
}

/// One waiting conflict warning to report to the Control Plane, and where its answer goes.
pub(crate) struct Waiting {
    repository: PathBuf,
    key: (String, String),
    pub(crate) request: WakeSessionConflictRequest,
}

/// The feeds of the mapped repositories that name a mascc, by repository.
#[derive(Default)]
pub(crate) struct Feeds(BTreeMap<PathBuf, Feed>);

impl Feeds {
    /// Reads the feed of every mapped repository with `mascc:`, each once however many
    /// Workspaces map it, and returns the conflict warnings that wait to be reported. Without a
    /// `mascc:`, nothing runs and nothing waits.
    pub(crate) async fn read<'a>(
        &mut self,
        landings: impl IntoIterator<Item = &'a LocalLanding>,
        log: &(impl Fn(&str) + Send + Sync),
    ) -> Vec<Waiting> {
        let mut waiting = Vec::new();
        let mut read: Vec<PathBuf> = Vec::new();
        for landing in landings {
            let Some(mascc) = &landing.mascc else {
                continue;
            };
            if read.contains(&landing.path) {
                continue;
            }
            read.push(landing.path.clone());
            let feed = self.0.entry(landing.path.clone()).or_default();
            feed.read_feed(mascc, &landing.path, log).await;
            let keys: Vec<(String, String)> = feed.pending.keys().cloned().collect();
            for key in keys {
                if let Some(request) = feed.request(&key) {
                    waiting.push(Waiting {
                        repository: landing.path.clone(),
                        key,
                        request,
                    });
                }
            }
        }
        waiting
    }

    /// Takes in the Control Plane's answer for one waiting warning. A report that failed is
    /// said once per reason and leaves the warning waiting; returns whether to go on asking in
    /// this pass.
    pub(crate) fn settle(
        &mut self,
        waiting: &Waiting,
        answer: Result<SessionConflictWake>,
        log: &(impl Fn(&str) + Send + Sync),
    ) -> bool {
        let Some(feed) = self.0.get_mut(&waiting.repository) else {
            return true;
        };
        match answer {
            Ok(outcome) => {
                feed.settle(&waiting.key, &waiting.request, outcome, log);
                if feed
                    .failure
                    .as_ref()
                    .is_some_and(|said| said.starts_with("The Control Plane"))
                {
                    feed.failure = None;
                }
                true
            }
            Err(error) => {
                feed.note(
                    format!(
                        "The Control Plane was not told of a conflict mascc found in {}: {error:#}",
                        waiting.repository.display()
                    ),
                    log,
                );
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt as _,
        sync::{Arc, Mutex},
    };

    use super::*;

    /// A stand-in mascc: logs its arguments, and for `findings` prints the file `feed` beside
    /// it, or fails when there is none.
    fn stub(root: &Path) -> PathBuf {
        let executable = root.join("mascc");
        std::fs::write(
            &executable,
            format!(
                "#!/bin/sh\nprintf '%s|%s\\n' \"$PWD\" \"$*\" >> '{log}'\ncase \"$1\" in findings) cat '{feed}' || exit 1 ;; esac\n",
                log = root.join("log").display(),
                feed = root.join("feed").display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        executable
    }

    /// One pass as the supervisor makes it: read every feed, then ask `wake` about each
    /// waiting warning until one report fails.
    async fn pass<'a>(
        feeds: &mut Feeds,
        landings: impl IntoIterator<Item = &'a LocalLanding>,
        wake: &mut impl FnMut(WakeSessionConflictRequest) -> Result<SessionConflictWake>,
        log: &(impl Fn(&str) + Send + Sync),
    ) {
        for waiting in feeds.read(landings, log).await {
            let answer = wake(waiting.request.clone());
            if !feeds.settle(&waiting, answer, log) {
                break;
            }
        }
    }

    fn landing(root: &Path, mascc: Option<&Path>) -> LocalLanding {
        LocalLanding {
            mascc: mascc.map(Path::to_owned),
            ..LocalLanding::new(root.to_owned())
        }
    }

    fn warning(id: &str, severity: &str, delivery: &str, other: &str, state: &str) -> String {
        format!(
            r#"{{"id": "{id}", "severity": "{severity}", "delivery": "{delivery}", "kind": "ww",
                "label": "changed the same code", "path": "src/billing.rs", "lines": [40, 58],
                "other": {{"task": {other}, "state": "{state}"}}, "text": "MASCC'S OWN WORDS"}}"#
        )
    }

    fn feed(root: &Path, cursor: &str, works: &[(&str, &[String], &[&str])]) {
        let works: Vec<String> = works
            .iter()
            .map(|(task, warnings, gone)| {
                format!(
                    r#"{{"task": {task}, "txn_id": 1, "warnings": [{}], "gone": [{}]}}"#,
                    warnings.join(","),
                    gone.iter()
                        .map(|id| format!(r#"{{"id": "{id}", "why": "delivered"}}"#))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect();
        std::fs::write(
            root.join("feed"),
            format!(
                r#"{{"works": [{}], "cursor": "{cursor}"}}"#,
                works.join(",")
            ),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn the_feed_reports_each_waiting_conflict_until_its_session_is_woken() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let mascc = stub(&root);
        let logged = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = {
            let logged = logged.clone();
            move |line: &str| logged.lock().unwrap().push(line.to_owned())
        };
        // The Control Plane, as a test chooses its answers: by warning ID.
        let asked = Arc::new(Mutex::new(Vec::<WakeSessionConflictRequest>::new()));
        let answers = Arc::new(Mutex::new(BTreeMap::<String, SessionConflictWake>::new()));
        let mut wake = {
            let (asked, answers) = (asked.clone(), answers.clone());
            move |request: WakeSessionConflictRequest| {
                asked.lock().unwrap().push(request.clone());
                match answers.lock().unwrap().get(&request.warning_id) {
                    Some(outcome) => Ok(*outcome),
                    None => anyhow::bail!("the Control Plane is away"),
                }
            }
        };
        let ids = |asked: &Arc<Mutex<Vec<WakeSessionConflictRequest>>>| -> Vec<String> {
            asked
                .lock()
                .unwrap()
                .drain(..)
                .map(|request| request.warning_id)
                .collect()
        };
        let calls = |root: &Path| -> Vec<String> {
            std::fs::read_to_string(root.join("log"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        };

        // No `mascc:`: nothing runs and nobody is asked.
        let mut feeds = Feeds::default();
        pass(&mut feeds, [&landing(&root, None)], &mut wake, &log).await;
        check(&landing(&root, None), &log).await;
        assert!(calls(&root).is_empty() && ids(&asked).is_empty());

        // A reading that fails, or is no findings object, is logged once and the loop goes on.
        let mapped = [landing(&root, Some(&mascc)), landing(&root, Some(&mascc))];
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        std::fs::write(root.join("feed"), "not json").unwrap();
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        {
            let logged = logged.lock().unwrap();
            assert_eq!(logged.len(), 2, "{logged:?}");
            assert!(logged[0].contains("were not read: mascc ended with exit status: 1"));
            assert!(logged[1].contains("did not print a JSON object"));
        }
        // Two Workspaces that map one repository read its feed once a pass, from the start.
        let repository = root.display();
        assert_eq!(
            calls(&root),
            vec![format!("{repository}|findings --all --attached --repo {repository} --json"); 4]
        );
        assert!(ids(&asked).is_empty());

        // Only a conflict that would interrupt its agent, between two Sessions, is reported:
        // with where it is and nothing mascc wrote for the Tag.
        let other = r#""reviewer/work/2""#;
        feed(
            &root,
            "c1",
            &[
                (
                    r#""builder/work/1""#,
                    &[
                        warning("w-1", "conflict", "interrupt", other, "uncommitted"),
                        warning("w-2", "awareness", "interrupt", other, "uncommitted"),
                        warning("w-3", "conflict", "digest", other, "uncommitted"),
                        warning("w-4", "conflict", "interrupt", "null", "landed"),
                        warning(
                            "w-5",
                            "conflict",
                            "interrupt",
                            r#""no-session""#,
                            "uncommitted",
                        ),
                        warning("w-6", "conflict", "interrupt", other, "uncommitted"),
                    ],
                    &[],
                ),
                (
                    "null",
                    &[warning(
                        "w-7",
                        "conflict",
                        "interrupt",
                        other,
                        "uncommitted",
                    )],
                    &[],
                ),
                (
                    r#""not-a-session""#,
                    &[warning(
                        "w-8",
                        "conflict",
                        "interrupt",
                        other,
                        "uncommitted",
                    )],
                    &[],
                ),
            ],
        );
        answers
            .lock()
            .unwrap()
            .extend([("w-1".to_owned(), SessionConflictWake::Busy)]);
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        {
            let asked = asked.lock().unwrap();
            assert_eq!(
                asked[0],
                WakeSessionConflictRequest {
                    tag_id: "builder".into(),
                    session_id: "work/1".into(),
                    other_tag_id: "reviewer".into(),
                    other_session_id: "work/2".into(),
                    warning_id: "w-1".into(),
                    path: "src/billing.rs".into(),
                    first_line: Some(40),
                    last_line: Some(58),
                    label: "changed the same code".into(),
                }
            );
            assert!(!format!("{asked:?}").contains("MASCC"));
        }
        // The Control Plane was away for w-6: said once, and asked again on the next pass.
        assert_eq!(ids(&asked), ["w-1", "w-6"]);
        assert!(logged.lock().unwrap()[2].contains("was not told of a conflict"));

        // Nothing new in the feed: the reading continues from the cursor, and a Session that
        // was busy, or over its wake limit, is asked about again each pass until it is woken.
        feed(&root, "c2", &[]);
        answers
            .lock()
            .unwrap()
            .extend([("w-6".to_owned(), SessionConflictWake::Limited)]);
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        assert_eq!(ids(&asked), ["w-1", "w-6"]);
        assert_eq!(
            calls(&root).last().unwrap(),
            &format!(
                "{repository}|findings --all --attached --since c1 --repo {repository} --json"
            )
        );
        answers.lock().unwrap().extend([
            ("w-1".to_owned(), SessionConflictWake::Started),
            ("w-6".to_owned(), SessionConflictWake::Already),
        ]);
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        assert_eq!(ids(&asked), ["w-1", "w-6"]);
        assert_eq!(
            logged.lock().unwrap().last().unwrap(),
            "Session work/1 of Tag builder was woken for a conflict with Session work/2 of Tag reviewer in src/billing.rs"
        );
        // Woken, or already woken: never asked about again, however many passes follow.
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        assert!(ids(&asked).is_empty());
        assert_eq!(logged.lock().unwrap().len(), 4);

        // A waiting warning is dropped when mascc says it is gone, and when it comes back with
        // another severity or the other work in another state.
        answers.lock().unwrap().clear();
        answers.lock().unwrap().extend(
            ["w-10", "w-11", "w-12", "w-13"].map(|id| (id.to_owned(), SessionConflictWake::Busy)),
        );
        let key = r#""builder/work/1""#;
        feed(
            &root,
            "c3",
            &[(
                key,
                &[
                    warning("w-10", "conflict", "interrupt", other, "uncommitted"),
                    warning("w-11", "conflict", "interrupt", other, "uncommitted"),
                    warning("w-12", "conflict", "interrupt", other, "uncommitted"),
                    warning("w-13", "conflict", "interrupt", other, "uncommitted"),
                ],
                &[],
            )],
        );
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        assert_eq!(ids(&asked), ["w-10", "w-11", "w-12", "w-13"]);
        feed(
            &root,
            "c4",
            &[(
                key,
                &[
                    warning("w-11", "awareness", "interrupt", other, "uncommitted"),
                    warning("w-12", "conflict", "interrupt", other, "landed"),
                    // Told again as it was: it still waits.
                    warning("w-13", "conflict", "interrupt", other, "uncommitted"),
                ],
                &["w-10", "w-99"],
            )],
        );
        pass(&mut feeds, &mapped, &mut wake, &log).await;
        assert_eq!(ids(&asked), ["w-13"]);

        // After a restart the feed is read from its start, and the Control Plane answers for
        // what it already woke: nothing is kept on this side to be lost.
        let mut restarted = Feeds::default();
        answers
            .lock()
            .unwrap()
            .extend([("w-13".to_owned(), SessionConflictWake::Already)]);
        feed(
            &root,
            "c5",
            &[(
                key,
                &[warning(
                    "w-13",
                    "conflict",
                    "interrupt",
                    other,
                    "uncommitted",
                )],
                &[],
            )],
        );
        pass(&mut restarted, &mapped, &mut wake, &log).await;
        assert_eq!(ids(&asked), ["w-13"]);
        assert_eq!(
            calls(&root).last().unwrap(),
            &format!("{repository}|findings --all --attached --repo {repository} --json")
        );
        feed(&root, "c6", &[]);
        pass(&mut restarted, &mapped, &mut wake, &log).await;
        assert!(ids(&asked).is_empty());

        // The branch moved: mascc checks the open work, in the repository; its failure is said.
        check(&mapped[0], &log).await;
        assert_eq!(
            calls(&root).last().unwrap(),
            &format!("{repository}|check --all --warn --quiet --coalesce")
        );
        let failing = root.join("failing");
        std::fs::write(&failing, "#!/bin/sh\necho 'not set up' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&failing, std::fs::Permissions::from_mode(0o755)).unwrap();
        check(&landing(&root, Some(&failing)), &log).await;
        assert!(
            logged
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains("mascc did not check the open work")
        );
    }
}
