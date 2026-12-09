//! Bringing a run back: whole, as a new workspace made from what it kept, as a branch is made
//! from a workspace ([`super::super::branch`]); or chosen records, back into the workspace it
//! kept as they stood then, in one step an undo takes back.

use crate::workspaces::resources::RecordFailure;
use std::collections::BTreeMap;
use std::sync::Arc;

use collab_types::store::wire::Command;
use tilo_lock::RwLockRecover as _;
use tilo_workspace_backup::{Entry, Repository, Run, What};

use super::{Failure, Plan, Ran, Runner, kept};
use crate::workspaces::branch::copy::Origin;

/// What a run keeps, read back.
struct Kept {
    documents: Vec<((String, String), Vec<u8>)>,
    kinds: BTreeMap<(String, String), String>,
    /// Each record's row, by its app, kind and id, as JSON.
    rows: Vec<(String, String, String, String)>,
    content: Vec<Entry>,
    files_keys: Option<key_group::ContentKeys>,
    vault_keys: Option<key_group::ContentKeys>,
    /// The policy of the workspace the run kept, and its members' names by person.
    policy: Option<tilo_action_policy::WorkspacePolicy>,
    names: BTreeMap<String, String>,
}

impl Runner {
    /// Bring back what `plan` asks to restore from `repository`.
    pub(super) async fn restore(
        &self,
        plan: &Plan,
        repository: &Arc<Repository>,
    ) -> Result<Ran, Failure> {
        let run = {
            let repository = Arc::clone(repository);
            tokio::task::spawn_blocking(move || repository.runs())
                .await
                .map_err(|error| Failure::Failed(error.to_string()))??
                .runs
                .into_iter()
                .find(|run| run.summary.run == plan.restore_run)
                .ok_or_else(|| Failure::Failed("the backup holds no such run".to_owned()))?
        };
        if plan.restore_records.is_empty() {
            self.restore_whole(repository, run, &plan.restore_name)
                .await
        } else {
            self.restore_records(repository, &run, &plan.restore_records)
                .await
        }
    }

    /// `run` made a new workspace called `name`, this device's person's own.
    async fn restore_whole(
        &self,
        repository: &Arc<Repository>,
        run: Run,
        name: &str,
    ) -> Result<Ran, Failure> {
        let kept = {
            let repository = Arc::clone(repository);
            tokio::task::spawn_blocking(move || read_kept(&repository, &run))
                .await
                .map_err(|error| Failure::Failed(error.to_string()))??
        };
        let content = self.workspaces.inner.branch_content.read_recover().clone();
        // The content goes into a store of its own first, under an id no workspace has, as the
        // source a branch is copied from: the copy seals it again under the new workspace's keys.
        let staging = uuid::Uuid::new_v4().to_string();
        if let Some(content) = &content {
            let (content, repository, staging) =
                (Arc::clone(content), Arc::clone(repository), staging.clone());
            let entries = kept.content.clone();
            tokio::task::spawn_blocking(move || stage(&*content, &repository, &staging, &entries))
                .await
                .map_err(|error| Failure::Failed(error.to_string()))??;
        }
        let workspace = uuid::Uuid::new_v4().to_string();
        let person = self.workspaces.device_cert().user_public_key;
        let rows = kept.rows;
        let made = self
            .workspaces
            .made_from(
                Origin::Backup {
                    staging: &staging,
                    files: kept.files_keys.as_ref(),
                    vault: kept.vault_keys.as_ref(),
                },
                (kept.documents, kept.kinds),
                (&workspace, name),
                person,
            )
            .await;
        if let Some(content) = content
            && let Err(error) = content.discard(&staging)
        {
            tracing::warn!(%staging, %error, "what a restore staged is not let go of yet");
        }
        let made = made.map_err(|not| Failure::Failed(format!("{}: {}", not.part, not.why)))?;
        if let Some(policy) = &kept.policy {
            self.bring_membership(&made.workspace, policy, &kept.names)
                .await?;
        }
        self.put_rows(&made.workspace, rows, repository, &kept.content)
            .await?;
        Ok(Ran::Restored(made.workspace, Vec::new()))
    }

    /// Each record's row of `rows` back in `workspace` as the run kept it, and the content only
    /// a row names, which the copy of what the content documents name did not bring.
    async fn put_rows(
        &self,
        workspace: &str,
        rows: Vec<(String, String, String, String)>,
        repository: &Arc<Repository>,
        content: &[Entry],
    ) -> Result<(), Failure> {
        let reader = hex::encode(self.workspaces.device_cert().user_public_key);
        let invoker = collab_types::Stamp::by(&tilo_member_types::Actor::Member(
            tilo_member_types::MemberId::person(reader.clone()),
        ));
        let mut named = std::collections::BTreeSet::new();
        // The apps the workspace ran come back first: the new workspace declares an app's types
        // only once it runs the app, so its records are written after.
        let mut rows = rows;
        rows.sort_by_key(|(_, kind, _, _)| kind != tilo_resource_store::apps::KIND);
        for (app, kind, id, row) in rows {
            let resource: collab_types::store::Resource = serde_json::from_str(&row)
                .map_err(|error| Failure::Failed(format!("the record {id} of {app}: {error}")))?;
            named.extend(resource.fields.values().filter_map(|cell| {
                match cell {
                    collab_types::store::Cell::One(collab_types::store::Value::Text(text)) => text
                        .strip_prefix(tilo_content::BLOB_SCHEME)
                        .map(str::to_owned),
                    _ => None,
                }
            }));
            let stamp = collab_types::Stamp {
                verb: collab_types::Stamp::RESTORE_VERB.to_owned(),
                invoker: invoker.clone(),
                invocation: uuid::Uuid::new_v4().to_string(),
                moment: tilo_clock::unix_now_ns(),
                ..collab_types::Stamp::default()
            };
            self.workspaces
                .record_command_as(
                    self.signer().await?,
                    workspace,
                    &app,
                    &reader,
                    Command::Put {
                        kind,
                        id: id.clone(),
                        resource,
                        stamp,
                    },
                )
                .await
                .map_err(|failure| match failure {
                    RecordFailure::Refused(why) | RecordFailure::Failed(why) => {
                        Failure::Failed(format!("the record {id} of {app}: {why}"))
                    }
                })?;
        }
        let Some(store) = self.workspaces.inner.branch_content.read_recover().clone() else {
            return Ok(());
        };
        let wanted: Vec<Entry> = content
            .iter()
            .filter(
                |entry| matches!(&entry.what, What::Content { hash, .. } if named.contains(hash)),
            )
            .cloned()
            .collect();
        let (repository, workspace) = (Arc::clone(repository), workspace.to_owned());
        tokio::task::spawn_blocking(move || {
            for entry in &wanted {
                let What::Content { hash, .. } = &entry.what else {
                    continue;
                };
                if store.open(&workspace, hash).is_some() {
                    continue;
                }
                let bytes = repository.read_entry(entry)?;
                store.put(&workspace, &mut bytes.as_slice())?;
            }
            Ok::<_, Failure>(())
        })
        .await
        .map_err(|error| Failure::Failed(error.to_string()))?
    }

    /// The records `chosen` (`app/kind/id`) of the workspace `run` kept, back in it as they
    /// stood when it ran: one restore of each app's records, each a step an undo takes back.
    async fn restore_records(
        &self,
        repository: &Arc<Repository>,
        run: &Run,
        chosen: &[String],
    ) -> Result<Ran, Failure> {
        let workspace = run.summary.workspace.clone();
        let body = {
            let (repository, run) = (Arc::clone(repository), run.clone());
            tokio::task::spawn_blocking(move || repository.body(&run))
                .await
                .map_err(|error| Failure::Failed(error.to_string()))??
        };
        let mut steps = Vec::new();
        let mut by_app: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
        for record in chosen {
            let mut parts = record.splitn(3, '/');
            if let (Some(app), Some(kind), Some(id)) = (parts.next(), parts.next(), parts.next()) {
                by_app
                    .entry(app)
                    .or_default()
                    .push((kind.to_owned(), id.to_owned()));
            }
        }
        let person = self.workspaces.device_cert().user_public_key;
        let reader = hex::encode(person);
        let invoker = collab_types::Stamp::by(&tilo_member_types::Actor::Member(
            tilo_member_types::MemberId::person(reader.clone()),
        ));
        for (app, resources) in by_app {
            // The versions of the app's records the run read: the restore goes back to the
            // moment of the one that holds these records.
            let versions: Vec<String> = body
                .entries
                .iter()
                .filter_map(|entry| match &entry.what {
                    What::Document { app: of, heads, .. } if of == app => Some(heads.clone()),
                    _ => None,
                })
                .flatten()
                .collect();
            let mut found = None;
            for version in versions {
                let review = Command::ReviewRestore {
                    resources: resources.clone(),
                    change: version.clone(),
                };
                if self
                    .workspaces
                    .record_command(&workspace, app, &reader, review)
                    .await
                    .is_ok()
                {
                    found = Some(version);
                    break;
                }
            }
            let version = found.ok_or_else(|| {
                Failure::Failed(format!(
                    "the run holds no version of the records of {app} chosen"
                ))
            })?;
            let step = uuid::Uuid::new_v4().to_string();
            let stamp = collab_types::Stamp {
                verb: collab_types::Stamp::RESTORE_VERB.to_owned(),
                invoker: invoker.clone(),
                invocation: step.clone(),
                at: String::new(),
                moment: tilo_clock::unix_now_ns(),
                ..collab_types::Stamp::default()
            };
            self.workspaces
                .record_command_as(
                    self.signer().await?,
                    &workspace,
                    app,
                    &reader,
                    Command::Restore {
                        resources,
                        change: version,
                        only: None,
                        live: None,
                        stamp,
                    },
                )
                .await
                .map_err(|failure| match failure {
                    RecordFailure::Refused(why) | RecordFailure::Failed(why) => {
                        Failure::Failed(why)
                    }
                })?;
            steps.push(step);
        }
        Ok(Ran::Restored(workspace, steps))
    }
}

/// The governance record `entry` keeps, read back from `repository`.
fn governance<T: serde::de::DeserializeOwned>(
    repository: &Repository,
    entry: &Entry,
) -> tilo_workspace_backup::Result<T> {
    serde_json::from_slice(&repository.read_entry(entry)?).map_err(|error| {
        tilo_workspace_backup::Error::Format(format!("the governance the run kept: {error}"))
    })
}

/// Every document, content entry and key `run` keeps, read back from `repository`.
fn read_kept(repository: &Repository, run: &Run) -> tilo_workspace_backup::Result<Kept> {
    let body = repository.body(run)?;
    let mut kept = Kept {
        documents: Vec::new(),
        kinds: BTreeMap::new(),
        rows: Vec::new(),
        content: Vec::new(),
        files_keys: None,
        vault_keys: None,
        policy: None,
        names: BTreeMap::new(),
    };
    let keys = |entry: &Entry| -> tilo_workspace_backup::Result<Option<key_group::ContentKeys>> {
        let bytes = repository.read_entry(entry)?;
        key_group::ContentKeys::from_bytes(&bytes)
            .map(Some)
            .map_err(|error| {
                tilo_workspace_backup::Error::Format(format!("the keys the run kept: {error}"))
            })
    };
    for entry in body.entries {
        match &entry.what {
            // The backup plans keep the workspace the run kept: a workspace made from it keeps
            // none of them, or it would back up into its source's backup.
            What::Document { app, .. } if app == super::PLANS.0 => {}
            What::Document {
                app,
                kind,
                record,
                row,
                ..
            } => {
                let bytes = repository.read_entry(&entry)?;
                if !row.is_empty() {
                    kept.rows
                        .push((app.clone(), kind.clone(), record.clone(), row.clone()));
                }
                if !bytes.is_empty() {
                    kept.kinds
                        .insert((app.clone(), record.clone()), kind.clone());
                    kept.documents.push(((app.clone(), record.clone()), bytes));
                }
            }
            What::Content { .. } => kept.content.push(entry),
            What::Governance { name } if name == kept::FILES_KEYS => {
                kept.files_keys = keys(&entry)?;
            }
            What::Governance { name } if name == kept::VAULT_KEYS => {
                kept.vault_keys = keys(&entry)?;
            }
            What::Governance { name } if name == kept::POLICY => {
                kept.policy = Some(governance(repository, &entry)?);
            }
            What::Governance { name } if name == kept::MEMBERS => {
                let members: Vec<collab_types::Member> = governance(repository, &entry)?;
                kept.names = members
                    .into_iter()
                    .filter_map(|member| Some((member.id.person_id()?.to_owned(), member.name)))
                    .collect();
            }
            What::Governance { .. } => {}
        }
    }
    Ok(kept)
}

/// Put the content `entries` hold into the store of `staging`, each under the address it was
/// kept under.
fn stage(
    content: &dyn crate::workspaces::BranchContent,
    repository: &Repository,
    staging: &str,
    entries: &[Entry],
) -> Result<(), Failure> {
    for entry in entries {
        let What::Content { hash, .. } = &entry.what else {
            continue;
        };
        let bytes = repository.read_entry(entry)?;
        let stored = content.put(staging, &mut bytes.as_slice())?;
        if &stored != hash {
            return Err(Failure::Failed(format!(
                "{hash}: the backup holds other bytes under it ({stored})"
            )));
        }
    }
    Ok(())
}
