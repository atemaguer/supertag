//! An idle subscription contains no lease, Git credential or executable.
//! The configured mapping selects the executable even after a restart.
use super::*;
use crate::worklet::workspaces::{WorkspaceMapping, WorkspaceSource};
use std::io::Write;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Watch {
    task: String,
    run: String,
    attempt: String,
    repository: PathBuf,
    workspace: String,
    remote: String,
}

impl Watch {
    pub(super) fn new(a: &Attempt, task: &str, repository: &Path, w: &Workspace) -> Self {
        Self {
            task: task.into(),
            run: a.run_id.clone(),
            attempt: a.attempt_id.clone(),
            repository: repository.into(),
            workspace: w.workspace_id.clone(),
            remote: w.remote.clone(),
        }
    }
    fn file(&self, state: &StoreState) -> PathBuf {
        state.store.directory.join(format!(
            "watch-{:x}.json",
            Sha256::digest(self.task.as_bytes())
        ))
    }
    fn save(&self, state: &StoreState) -> Result<()> {
        let mut f = tempfile::NamedTempFile::new_in(&state.store.directory)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.persist(self.file(state))?;
        Ok(())
    }
    fn remove(&self, state: &StoreState) {
        let mut map = state.watches.lock().unwrap_or_else(|e| e.into_inner());
        if map
            .get(&self.task)
            .is_some_and(|w| w.attempt == self.attempt)
        {
            map.remove(&self.task);
            let _ = std::fs::remove_file(self.file(state));
        }
    }
}

impl MasccSync {
    pub(super) fn watch(&self, state: Arc<StoreState>, w: Watch) {
        let mut map = state.watches.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_WORKS && !map.contains_key(&w.task) {
            state.note("idle reader capacity reached", "too many Sessions");
            return;
        }
        if let Err(e) = w.save(&state) {
            state.note("could not save idle reader", &e.to_string());
        }
        map.insert(w.task.clone(), w);
        drop(map);
        self.schedule(state);
    }

    pub(crate) async fn restore(&self, mappings: &[WorkspaceMapping]) {
        let Ok(dirs) = std::fs::read_dir(&self.0.directory) else {
            return;
        };
        for dir in dirs.flatten() {
            let folder = dir.path().join("store");
            let Ok(files) = std::fs::read_dir(&folder) else {
                continue;
            };
            for file in files
                .flatten()
                .filter(|f| f.file_name().to_string_lossy().starts_with("watch-"))
                .take(MAX_WORKS)
            {
                let Ok(bytes) = std::fs::read(file.path()) else {
                    continue;
                };
                let Ok(w) = serde_json::from_slice::<Watch>(&bytes) else {
                    continue;
                };
                let Some(exe) = mappings
                    .iter()
                    .find(|m| {
                        m.workspace_id == w.workspace
                            && matches!(m.source, WorkspaceSource::ControlPlane)
                    })
                    .and_then(|m| m.mascc.as_deref())
                else {
                    continue;
                };
                let remote = Workspace {
                    workspace_id: w.workspace.clone(),
                    remote: w.remote.clone(),
                    mascc: Some(Default::default()),
                    ..Default::default()
                };
                let Some(store) = self
                    .store(exe, &remote)
                    .await
                    .filter(|s| s.directory == folder)
                else {
                    continue;
                };
                let state = self.state(exe, &store, &remote);
                if w.file(&state) == file.path() {
                    state
                        .watches
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(w.task.clone(), w);
                    self.schedule(state);
                }
            }
        }
    }

    pub(super) async fn receive_idle(&self, state: &StoreState) -> Result<()> {
        let watches: Vec<_> = state
            .watches
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        let mut candidates = Vec::new();
        for w in watches {
            if w.repository.is_dir() {
                candidates.push(w)
            } else {
                w.remove(state);
            }
        }
        let Some(first) = candidates.first() else {
            return Ok(());
        };
        let open = mascc::open_tasks(&state.executable, &state.store, &first.repository).await?;
        candidates.retain(|w| {
            if open.contains(&w.task) {
                true
            } else {
                w.remove(state);
                false
            }
        });
        for w in &candidates {
            let grant = match self.0.grants.read(&w.run, &w.attempt).await {
                Ok(grant) => grant,
                Err(s)
                    if matches!(
                        s.code(),
                        tonic::Code::PermissionDenied | tonic::Code::NotFound
                    ) =>
                {
                    w.remove(state);
                    continue;
                }
                Err(s) => return Err(s.into()),
            };
            let workspace = grant.workspace.context("idle grant lacks Workspace")?;
            ensure!(
                workspace.workspace_id == w.workspace
                    && workspace.remote == w.remote
                    && workspace.mascc.is_some(),
                "idle grant names another Workspace"
            );
            ensure!(
                grant.expires_at_ms == 0 || grant.expires_at_ms > now_ms(),
                "idle grant expired"
            );
            let store = Store {
                content: content(&workspace),
                ..state.store.clone()
            };
            let exchange = state.exchange_path();
            let repositories: Vec<_> = candidates
                .iter()
                .map(|c| c.repository.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let credential = crate::worklet::workspaces::granted_credential(grant.credential);
            let fetched = self
                .0
                .git
                .fetch_coordination(
                    &workspace,
                    credential,
                    &exchange,
                    &repositories,
                    &self.0.shutdown.child_token(),
                )
                .await;
            if let Err(e) = &fetched {
                reset_if_broken(&exchange, e);
            }
            fetched?;
            if let Synced::Done(report) =
                mascc::receive(&state.executable, &store, &w.repository, &exchange).await?
            {
                for e in report.errors {
                    state.note("idle receive failed", &e);
                }
            }
            break;
        }
        Ok(())
    }
}
