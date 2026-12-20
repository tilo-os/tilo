//! The record an app's process opened, as the device's one store keeps it: a resource of a kind
//! the app's surface declares, whose content document is the record. The process merges the
//! document's changes into its own copy and hands the device the changes it makes, which keep
//! their hashes; each is judged by the verb its label names, as every write to the store is. The
//! process holds no key and signs nothing; the broker decided the caller's read already.

use automerge::{Change as AmChange, ChangeHash};
use collab_types::store::wire::Command;
#[cfg(feature = "apps")]
use collab_types::store::wire::{Bytes, Reply};
use tilo_resource_store::Stamp;

use super::super::wanted_keys::{KeyWaits, Unkept, write_with_keys};
use super::super::{HostedWorkspace, Workspaces};

/// What `held` (a record's saved content document) holds now, written afresh as one change under
/// `stamp`, when one is given: the history it had stays where it was. Nothing held writes an
/// empty document.
///
/// `founding` is the founding the record is made with in the workspace it is written into, when
/// its kind derives one there: the change every holder of that workspace makes alike. It is
/// applied before `held` is copied onto it, so the containers the content keeps its items in are
/// the ones every holder opens, rather than others made beside them, which a holder would read as
/// empty.
///
/// # Errors
/// `held` does not read as a document, its content does not copy, or the founding does not apply.
pub(super) fn written_afresh(
    held: Option<&[u8]>,
    stamp: Option<&Stamp>,
    founding: Option<Vec<AmChange>>,
) -> Result<automerge::AutoCommit, String> {
    let held = held
        .map(automerge::AutoCommit::load)
        .transpose()
        .map_err(|error| error.to_string())?;
    written_afresh_from(held.as_ref(), stamp, founding)
}

/// [`written_afresh`] of a document already read.
///
/// # Errors
/// `held`'s content does not copy, or the founding does not apply.
fn written_afresh_from(
    held: Option<&automerge::AutoCommit>,
    stamp: Option<&Stamp>,
    founding: Option<Vec<AmChange>>,
) -> Result<automerge::AutoCommit, String> {
    let mut moved = automerge::AutoCommit::new();
    if let Some(founding) = founding {
        tilo_automerge::ApplyIncoming::apply_incoming(&mut moved, founding)
            .map_err(|error| error.to_string())?;
    }
    if let Some(held) = held {
        tilo_resource::evolution::copy_into(held, &mut moved).map_err(|error| error.to_string())?;
    }
    let options = automerge::transaction::CommitOptions::default();
    moved.commit_with(match stamp {
        Some(stamp) => options.with_message(stamp.message()),
        None => options,
    });
    Ok(moved)
}

/// The kind `app`'s record `record` is in `store`: `kind` when the route named one the app
/// declares, else whichever of the app's kinds holds it. `None` for a record the store holds
/// none of, or one of another app's kinds.
pub(super) fn kind_of(
    surfaces: &collab_types::app_surface::Surfaces,
    store: &tilo_resource_store::Store,
    app: &str,
    kind: Option<&str>,
    record: &str,
) -> Option<String> {
    kind_in(surfaces, store.index(), app, kind, record)
}

/// [`kind_of`], read off `index`: a copy of the store's index its last write published reads
/// without the store's lock.
pub(super) fn kind_in(
    surfaces: &collab_types::app_surface::Surfaces,
    index: &tilo_resource_store::Index,
    app: &str,
    kind: Option<&str>,
    record: &str,
) -> Option<String> {
    surfaces
        .kinds_of(app)
        .iter()
        .filter(|declared| kind.is_none_or(|kind| kind == declared.as_str()))
        .find(|declared| index.get(declared, record).is_some())
        .cloned()
}

/// `action`, an app's write of several of its records, as the store keeps it: each part names
/// the document the record's content is written to, and the device that signs it as its author.
/// The write of `record` (of `kind`) is one of them, kept as `writes`: a record they found is
/// founded with the action, its placement held with its content. A part's record is the one the
/// store holds, else one a write held for an action founds, else one of the app's one kind that
/// a later write of the action founds.
///
/// # Errors
/// The action names another app's record, or one this store holds none of, or none of `record`.
fn stored_action(
    surfaces: &collab_types::app_surface::Surfaces,
    (store, held): (&tilo_resource_store::Store, &[String]),
    (app, record, kind): (&str, &str, &str),
    (action, writes): (
        &collab_types::WorkspaceCommit,
        &[tilo_resource_store::Written],
    ),
    device: [u8; 32],
) -> Result<collab_types::WorkspaceCommit, String> {
    if !action.covers(app, record) {
        return Err(format!(
            "the action the changes of {record} are part of names none of them"
        ));
    }
    let kinds = surfaces.kinds_of(app);
    let content_of = |id: &str| {
        let founded =
            |doc: &&str| tilo_resource_store::content_resource(doc).is_some_and(|(_, of)| of == id);
        if id == record {
            return writes
                .iter()
                .map(|write| write.doc.as_str())
                .find(founded)
                .map(str::to_owned);
        }
        kind_of(surfaces, store, app, None, id)
            .and_then(|kind| store.content_doc(&kind, id))
            .or_else(|| {
                held.iter()
                    .map(String::as_str)
                    .find(founded)
                    .map(str::to_owned)
            })
            .or_else(|| match kinds.as_slice() {
                [only] => Some(tilo_resource_store::content_id(
                    collab_types::EVERY_MEMBER,
                    only,
                    id,
                )),
                _ => None,
            })
    };
    let _ = kind;
    let mut stored = action.clone();
    stored.author.device = device;
    for part in &mut stored.parts {
        if part.app != app {
            return Err(format!(
                "an action of {app} writes no record of {}",
                part.app
            ));
        }
        part.document = content_of(&part.document).ok_or_else(|| {
            format!(
                "the action writes {}, which this workspace holds none of",
                part.document
            )
        })?;
    }
    Ok(stored)
}

/// The person who writes a record with a press they signed on the shell's window, and that press
/// ([`Workspaces::own_record_write`]).
type PressedWrite<'a> = (&'a str, &'a tilo_actions::remote::SignedCall);

/// The presses this device wrote a person's view with, within the freshness window: each is
/// taken once, so one read back from a change's history writes nothing again.
#[derive(Default)]
struct SpentPresses(std::sync::Mutex<tilo_server_protocol::invocation::InvocationReplay>);

/// The stamp a record this device founds is written under: the device's own write of it, and the
/// person it acts for, or the press that person signed, which every holder checks.
fn founding_stamp(
    parsed: &[AmChange],
    device: &super::super::MemberDevice,
    known_as: Option<[u8; 32]>,
    pressed: Option<PressedWrite<'_>>,
) -> Stamp {
    // Founded under the verb of the first change that names one: a record's derived
    // founding names none, its steps to its version are the store's own, and a record
    // opened empty is founded as created.
    let mut stamp = parsed
        .iter()
        .filter_map(Stamp::of)
        .find(|stamp| !stamp.verb.is_empty() && stamp.verb != tilo_resource_store::MIGRATE_VERB)
        .unwrap_or_else(|| Stamp {
            verb: tilo_resource_store::CREATE_VERB.to_owned(),
            ..Stamp::default()
        });
    stamp.device = hex::encode(device.device());
    stamp.device_name.clone_from(&device.cert.device_label);
    // The placement is this device's own write of the record, and names the person
    // it is for: a store's change that names no invoker is refused wherever it is
    // read. That is the person the workspace knows this device as, which can differ
    // from the one its certificate names: a device certified again for another
    // person stays in the workspaces it joined under the first.
    // A record a person founds with a press they signed is theirs, whichever device
    // writes it: its founding keeps the press, which every holder checks.
    if let Some((person, call)) = pressed {
        stamp.invoker = Stamp::by(&tilo_member_types::Acting::person(person).by);
        stamp.invocation = call.signed.statement().invocation.0.to_string();
        stamp.signed = Some(Box::new(call.clone()));
        stamp.context = parsed
            .iter()
            .find_map(|change| tilo_actions::ActionContext::from_change_message(change.message()?))
            .map(Box::new);
    } else if stamp.invoker.is_empty() {
        let person = known_as.map_or_else(|| hex::encode(device.cert.user_public_key), hex::encode);
        stamp.invoker = Stamp::by(&tilo_member_types::Acting::person(person).by);
    }
    stamp
}

impl Workspaces {
    /// The page from byte `from` of the changes of `app`'s `record` (of `kind`, when the route
    /// named it) in `workspace` past the heads `after` (hex), in the clear, and the heads they
    /// bring it to: `absent` for a record the store holds nothing of. A head the record lacks is
    /// one of the app's own changes it has not handed over yet, and says nothing of what it
    /// holds besides.
    #[cfg(feature = "apps")]
    pub(in crate::workspaces) async fn opened_record_changes(
        &self,
        workspace: &str,
        (app, kind, record): (&str, Option<&str>, &str),
        device: super::DeviceReader,
        after: &[String],
        from: u64,
    ) -> Result<Reply, String> {
        let after = after
            .iter()
            .map(|head| {
                head.parse::<ChangeHash>()
                    .map_err(|_| format!("{head} names no change of a record"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let absent = || Reply::RecordChanges {
            changes: Bytes::default(),
            heads: Vec::new(),
            next: None,
            pending: false,
            absent: true,
        };
        // A workspace this device is opening is waited for rather than asked about on a clock.
        // One it does not hold at all is on its way to it, as one still opening is: the read is
        // answered as pending, and its arrival wakes it, never refused. An app's connection
        // reading a route it was given before the workspace came asks again rather than fails.
        let reading = match self.reading_now(workspace).await {
            Ok(reading) => reading,
            Err(error) => {
                if self.inner.workspaces.contains_key(workspace) {
                    return Err(error.to_string());
                }
                return Ok(Reply::RecordChanges {
                    changes: Bytes::default(),
                    heads: Vec::new(),
                    next: None,
                    pending: true,
                    absent: false,
                });
            }
        };
        let mut store = reading.store();
        let Some(kind) = kind_of(&self.inner.host.surfaces, &store, app, kind, record) else {
            return Ok(absent());
        };
        if !device.permits_record(store.index(), &kind, record) {
            return Ok(absent());
        }
        let Some(document) = store
            .content_document(&kind, record)
            .map_err(|error| error.to_string())?
        else {
            return Ok(absent());
        };
        let known: Vec<_> = after
            .into_iter()
            .filter(|head| document.get_change_meta_by_hash(head).is_some())
            .collect();
        let changes: Vec<u8> = document
            .get_changes(&known)
            .iter()
            .flat_map(|change| change.raw_bytes().iter().copied())
            .collect();
        let heads = document
            .get_heads()
            .iter()
            .map(ToString::to_string)
            .collect();
        drop(store);
        Reply::record_page(&changes, heads, from)
            .ok_or_else(|| "the page starts past the record's changes".to_owned())
    }

    /// The ids of `app`'s records `workspace`'s store holds: each resource of a kind the app
    /// declares.
    #[cfg(any(feature = "apps", feature = "agents"))]
    pub(in crate::workspaces) async fn app_records(
        &self,
        workspace: &str,
        app: &str,
        device: super::DeviceReader,
    ) -> Result<Vec<String>, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = state.lock().await;
        let store = self.store_of(&mut hosted);
        Ok(self
            .inner
            .host
            .surfaces
            .kinds_of(app)
            .iter()
            .flat_map(|kind| {
                store
                    .index()
                    .readable_ids_of(kind, |readers| device.permits(readers))
            })
            .map(str::to_owned)
            .collect())
    }

    /// The workspaces this device holds: what search reads.
    #[must_use]
    pub fn stored_workspaces(&self) -> Vec<String> {
        self.held_workspaces()
    }

    /// Every record `workspace`'s store holds of a kind an app's surface declares, by its app
    /// and search slot: a tilolang placement document or a native record id.
    ///
    /// # Errors
    /// The workspace is not held here.
    pub fn stored_records(&self, workspace: &str) -> Result<Vec<(String, String)>, String> {
        let (workspaces, workspace) = (self.clone(), workspace.to_owned());
        crate::device_documents::on_its_own(async move {
            // A record's read answers from the workspace's reading, as every read does: its store
            // one command at a time, with no lock of the workspace taken.
            let reading = workspaces
                .reading_now(&workspace)
                .await
                .map_err(|error| error.to_string())?;
            let mut records = std::collections::BTreeSet::new();
            let index = reading.store.index();
            let permits = |readers: &str| super::DeviceReader::default().permits(readers);
            for (app, kind) in workspaces.inner.host.surfaces.kinds() {
                // A tilolang publication enumerates the document holding the
                // rows, exactly as it does after a write. Native record readers
                // still ask for the resource itself. Neither sees device-only rows.
                if kind.starts_with("tl.")
                    && super::super::system_records::of(&app, &kind).is_none()
                {
                    for doc in index.readable_documents_of(&kind, &permits) {
                        records.insert((app.clone(), doc.to_owned()));
                    }
                } else {
                    records.extend(
                        index
                            .readable_ids_of(&kind, permits)
                            .map(|id| (app.clone(), id.to_owned())),
                    );
                }
            }
            Ok(records.into_iter().collect())
        })
    }

    /// The document `app`'s record `record` of `workspace` is, as the store holds it: what the
    /// app's own reader answers search about. `None` for a record the store holds nothing of.
    ///
    /// # Errors
    /// The workspace is not held here, or the record's document does not read.
    pub fn stored_record(
        &self,
        workspace: &str,
        app: &str,
        record: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let workspaces = self.clone();
        let (workspace, app, record) = (workspace.to_owned(), app.to_owned(), record.to_owned());
        crate::device_documents::on_its_own(async move {
            // As [`Self::stored_records`]: the reading answers, with no lock of the workspace
            // taken.
            let reading = workspaces
                .reading_now(&workspace)
                .await
                .map_err(|error| error.to_string())?;
            Ok(reading.record(&workspaces.inner.host.surfaces, &app, &record))
        })
    }

    /// Write `changes`, the app's own changes of its `record` (of `kind`, when the route named
    /// it) in `workspace`, concatenated, as this device's writes to the record's content: read
    /// only through the confined parser, each refused unless its label names the caller
    /// (`names_caller`), then judged and kept as every write to the store is. The record's
    /// first changes found it: a resource of the route's kind, made by the verb of the first change that names one,
    /// unless `founding_refusal` says why the caller may not found one here.
    ///
    /// `action` is the action the changes are one part of when it wrote other records of the app
    /// too, which come as writes of their own: the store takes the record's changes once every
    /// record's are here, so a refused or lost write of one leaves every record as it was.
    #[cfg(feature = "apps")]
    pub(in crate::workspaces) async fn opened_record_change(
        &self,
        workspace: &str,
        (app, kind, record): (&str, Option<&str>, &str),
        (changes, action): (&[u8], Option<&collab_types::WorkspaceCommit>),
        names_caller: &(dyn Fn(&Stamp) -> bool + Sync),
        founding_refusal: Option<&str>,
    ) -> Result<(), String> {
        let parsed: Vec<AmChange> = tilo_automerge_isolate::parse_changes(changes)
            .map_err(|error| format!("the record's changes do not read: {error}"))?;
        if parsed.is_empty() {
            return Ok(());
        }
        for change in &parsed {
            let stamp = Stamp::of(change).unwrap_or_default();
            if !names_caller(&stamp) {
                return Err(format!(
                    "a change of {record} names someone other than the caller who wrote it"
                ));
            }
            // The platform's own verbs write past any surface's write set: an app's process
            // writes under none of them, whatever action it gave the name to. A migration is
            // the store's to judge, by its derived step or by who may write the record.
            if tilo_resource_store::PLATFORM_VERBS.contains(&stamp.verb.as_str()) {
                return Err(format!(
                    "`{}` is the platform's own verb: no app writes under it",
                    stamp.verb
                ));
            }
        }
        self.keep_record_change(
            (workspace, self.member_identity()?),
            (app, kind, record),
            (parsed, action),
            (founding_refusal, None),
        )
        .await
    }

    /// Keep `parsed`, changes of `app`'s record `record` (of `kind`, which a new record names),
    /// as `device`'s write in `workspace`: founding the record when the store holds none of it,
    /// as part of `action` when they are one write of an app's action.
    ///
    /// The write is made on the runtime the service carries its writes on, never on the one that
    /// asked ([`Workspaces::carry_write`]): it holds its workspace's lock while it waits for the
    /// key service or a link, and the thread that asked may be one something else waits on — a
    /// broker's loop answering a shell, or an app runtime whose thread is sending to a process.
    /// A write left on such a thread holds the workspace's lock until that thread is free, and
    /// every write of the workspace waits behind it.
    async fn keep_record_change(
        &self,
        (workspace, device): (&str, std::sync::Arc<super::super::MemberDevice>),
        (app, kind, record): (&str, Option<&str>, &str),
        (parsed, action): (Vec<AmChange>, Option<&collab_types::WorkspaceCommit>),
        (founding_refusal, pressed): (Option<&str>, Option<PressedWrite<'_>>),
    ) -> Result<(), String> {
        let copies = self.clone();
        let (workspace, app, record) = (workspace.to_owned(), app.to_owned(), record.to_owned());
        let kind = kind.map(str::to_owned);
        let action = action.cloned();
        let founding_refusal = founding_refusal.map(str::to_owned);
        let pressed = pressed.map(|(person, call)| (person.to_owned(), call.clone()));
        // The write keeps what it reads of its caller's task (the writing it notes its items as):
        // carried on another thread, a task's values are carried with it.
        // Boxed: the write is the deepest future every record write awaits, and kept inline it
        // would make each of theirs as large.
        let kept = Box::pin(tilo_peer_state::reach::carrying(async move {
            copies
                .keep_record_change_here(
                    (&workspace, device),
                    (&app, kind.as_deref(), &record),
                    (parsed, action.as_ref()),
                    (
                        founding_refusal.as_deref(),
                        pressed
                            .as_ref()
                            .map(|(person, call)| (person.as_str(), call)),
                    ),
                )
                .await
        }));
        match self.record_writes_runtime() {
            Some(runtime) => match runtime.spawn(kept).await {
                Ok(kept) => kept,
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                Err(_) => Err(
                    "this device's workspace service stopped before the write was answered"
                        .to_owned(),
                ),
            },
            None => kept.await,
        }
    }

    /// [`Self::keep_record_change`], on the thread that asked.
    async fn keep_record_change_here(
        &self,
        (workspace, device): (&str, std::sync::Arc<super::super::MemberDevice>),
        (app, kind, record): (&str, Option<&str>, &str),
        (parsed, action): (Vec<AmChange>, Option<&collab_types::WorkspaceCommit>),
        founding: (Option<&str>, Option<PressedWrite<'_>>),
    ) -> Result<(), String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let (device, parsed) = (&device, &parsed);
        write_with_keys(&state, move |hosted| {
            self.keep_record_change_locked(
                hosted,
                (workspace, std::sync::Arc::clone(device)),
                (app, kind, record),
                (parsed.clone(), action),
                founding,
            )
        })
        .await
    }

    /// [`Self::keep_record_change`], under a hold of the workspace's copy the caller already
    /// has: what a caller that builds the change itself holds from the read the change is built
    /// on to keeping it, so two writes of one record never start from the same heads.
    #[allow(
        clippy::too_many_lines,
        reason = "keeps a record change under the workspace lock"
    )]
    async fn keep_record_change_locked(
        &self,
        mut hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        (workspace, device): (&str, std::sync::Arc<super::super::MemberDevice>),
        (app, kind, record): (&str, Option<&str>, &str),
        (parsed, action): (Vec<AmChange>, Option<&collab_types::WorkspaceCommit>),
        (founding_refusal, pressed): (Option<&str>, Option<PressedWrite<'_>>),
    ) -> Result<(), Unkept> {
        let drafting = tracing::trace_span!("records.store_draft").entered();
        let held = kind_of(
            &self.inner.host.surfaces,
            &self.store_of(&mut hosted),
            app,
            kind,
            record,
        );
        drop(drafting);
        let (kind, founding) = match (held, kind) {
            (Some(held), _) => (held, false),
            (None, None) => return Err(format!("{app} named no kind for a new record").into()),
            (None, Some(kind)) => {
                // A device that keeps the workspace for its owner admits no new record of its
                // own: the owning device does.
                if let Some(refusal) = founding_refusal
                    && !self.is_member(workspace).await?
                {
                    return Err(refusal.into());
                }
                (kind.to_owned(), true)
            }
        };
        // The person the workspace knows this device as, where it said: what a change this device
        // founds a record with names, whichever person its certificate carries now.
        let known_as = hosted.peer().person_of_device(&device.device());
        let held = hosted.held_action_documents();
        let drafting = tracing::trace_span!("records.store_draft").entered();
        let (writes, action) = {
            let mut store = self.store_of(&mut hosted);
            // A new record is founded by the writes that hold its first changes: in an action,
            // it is founded with the action, or not at all.
            #[cfg(feature = "files")]
            let stray = crate::workspaces::stray_founding(&parsed);
            let writes = if founding {
                let stamp = founding_stamp(&parsed, &device, known_as, pressed);
                // Read by whom its type names, when it names anyone; else by every member.
                let readers = if store.reads_by_rule(&kind) {
                    ""
                } else {
                    collab_types::EVERY_MEMBER
                };
                tilo_resource_store::wire::found(
                    &mut store,
                    (&kind, record),
                    readers,
                    stamp,
                    parsed,
                )
                .map_err(|refused| {
                    #[cfg(feature = "files")]
                    if Self::refuses_its_history(&refused.error) {
                        self.note_refused_for_good(
                            workspace,
                            record,
                            crate::workspaces::RefusedWrite {
                                why: refused.error.to_string(),
                                founding: stray,
                            },
                        );
                    }
                    refused.error.to_string()
                })?
            } else {
                // A change the store holds already is no write: a window that started the record
                // from the genesis every device derives sends that first change with its own, and
                // the store founded the record with it.
                #[cfg(test)]
                write_work::checked(parsed.len());
                let parsed: Vec<AmChange> = match store
                    .content_doc(&kind, record)
                    .and_then(|doc| store.document(&doc))
                {
                    Some(held) => parsed
                        .into_iter()
                        .filter(|change| !held.has_change(&change.hash()))
                        .collect(),
                    None => parsed,
                };
                if parsed.is_empty() {
                    return Ok(());
                }
                store
                    .content_writes(&kind, record, parsed)
                    .map_err(|error| {
                        #[cfg(feature = "files")]
                        if Self::refuses_its_history(&error) {
                            self.note_refused_for_good(
                                workspace,
                                record,
                                crate::workspaces::RefusedWrite {
                                    why: error.to_string(),
                                    founding: stray,
                                },
                            );
                        }
                        error.to_string()
                    })?
            };
            let action = match action.filter(|action| action.parts.len() > 1) {
                Some(action) => Some(stored_action(
                    &self.inner.host.surfaces,
                    (&store, &held),
                    (app, record, &kind),
                    (action, &writes),
                    device.device(),
                )?),
                None => None,
            };
            drop(store);
            (writes, action)
        };
        drop(drafting);
        // The changes are the caller's, so drafting them again writes them the same: a record this
        // device held already that they found a second time is refused, never drafted forever.
        match self
            .keep_record_writes(hosted, device, app, writes, action)
            .await
        {
            Err(Unkept::Behind) if !founding => Err(Unkept::Refused(format!(
                "{kind} {record} was founded here before this change of it, which founds it again"
            ))),
            kept => {
                #[cfg(feature = "files")]
                if kept.is_ok() {
                    // The record's history is one the store takes now: what it refused before
                    // no longer holds its writes back.
                    self.refused_history_is_written_again(workspace, record);
                }
                kept
            }
        }
    }

    #[cfg(any(test, feature = "files"))]
    /// Whether a store's refusal of a write says no later write of the record passes: its
    /// founding is not the one its kind and id derive. A kind the workspace has not been told of
    /// yet (`Undeclared`) may be declared later, so it is retried, never held here.
    fn refuses_its_history(error: &tilo_resource_store::StoreError) -> bool {
        matches!(
            error,
            tilo_resource_store::StoreError::Refused(tilo_resource_store::Refusal::Underived(_))
        )
    }

    /// Keep `writes`, a record's content and the placement that founds it, as `device`'s writes
    /// for `app` under `hosted`'s lock: as the parts of `action` when the changes came as one,
    /// or else in one batch, a placement and its content together.
    async fn keep_record_writes(
        &self,
        hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        device: std::sync::Arc<super::super::MemberDevice>,
        app: &str,
        writes: Vec<tilo_resource_store::Written>,
        action: Option<collab_types::WorkspaceCommit>,
    ) -> Result<(), Unkept> {
        match action {
            Some(action) => self
                .keep_writes(hosted, device, app, writes, Some(action))
                .await
                .map(drop),
            None => self.keep_founded(hosted, (device, app), writes).await,
        }
    }

    /// Keep `writes`, a record's placement (when they found it) and its content, as `device`'s
    /// writes for `app`, in one batch under one hold of the workspace's copy: the placement is
    /// the batch's first write, and every write of its content follows it in the same hold. A
    /// write of the record that comes after the founding never meets the record placed without
    /// its content, which it would found again from the heads before the content was carried.
    async fn keep_founded(
        &self,
        hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        (device, app): (std::sync::Arc<super::super::MemberDevice>, &str),
        writes: Vec<tilo_resource_store::Written>,
    ) -> Result<(), Unkept> {
        self.keep_writes(hosted, device, app, writes, None)
            .await
            .map(drop)
    }

    /// Move `app`'s record `record` out of the workspace `from` into `to`, as `caller` asks:
    /// founded in `to` as `target`, holding what it holds now, then removed from `from`, both
    /// under the move verb. Both sides are judged before either is written: whether the caller
    /// may move the record's kind there, whether this device may write it there, and whether each
    /// store admits its change. A move either side refuses writes nothing.
    ///
    /// # Errors
    /// The record is not here, or either workspace refused its side of the move.
    pub async fn move_record(
        &self,
        (from, to): (&str, &str),
        (app, record, target): (&str, &str, &str),
        caller: &tilo_actions::remote::Caller,
    ) -> Result<(), String> {
        self.carry_record((from, to), (app, record, target), caller, false)
            .await
    }

    /// Copy `app`'s record `record` of the workspace `from` into `to`, as `caller` asks: founded
    /// in `to` as `target`, holding what it holds now, and left as it is in `from`. Judged as a
    /// move is ([`Self::move_record`]), the source's side included: a copy takes no more out than
    /// a move of the same record would, so whoever could not move it out cannot copy it out.
    ///
    /// # Errors
    /// The record is not here, or either workspace refused its side.
    pub async fn copy_record(
        &self,
        (from, to): (&str, &str),
        (app, record, target): (&str, &str, &str),
        caller: &tilo_actions::remote::Caller,
    ) -> Result<(), String> {
        self.carry_record((from, to), (app, record, target), caller, true)
            .await
    }

    /// Take back the copy `record` of `app` a copy founded in `workspace`, as `caller` asks, while
    /// nobody has written it since: a copy whose window never opened goes, and one anyone changed
    /// stays theirs. Judged as the caller's removal there.
    ///
    /// # Errors
    /// The record is not here, it changed since it was copied, or the workspace refused it.
    pub async fn withdraw_copy(
        &self,
        workspace: &str,
        (app, record): (&str, &str),
        caller: &tilo_actions::remote::Caller,
    ) -> Result<(), String> {
        let device = self.member_identity()?;
        let author = device.device();
        let stamp = Stamp {
            verb: tilo_resource_store::MOVE_VERB.to_owned(),
            invoker: Stamp::by(&caller.acting().by),
            invocation: uuid::Uuid::new_v4().to_string(),
            device: hex::encode(author),
            device_name: device.cert.device_label.clone(),
            ..Stamp::default()
        };
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let (device, stamp) = (&device, &stamp);
        write_with_keys(&state, move |mut hosted| {
            let device = std::sync::Arc::clone(device);
            async move {
                let (kind, removal) =
                    self.withdrawal(&mut hosted, (workspace, app, record), stamp)?;
                self.would_keep(
                    &mut hosted,
                    (caller, author),
                    (app, kind.as_str()),
                    &removal,
                )
                .map_err(|refused| format!("{workspace} refuses the copy going: {refused}"))?;
                self.keep_writes(hosted, device, app, removal, None)
                    .await
                    .map(drop)
            }
        })
        .await
    }

    /// The removal of the copy `record` of `app` in `workspace` under `stamp`, drafted on
    /// `hosted`'s store, and the copy's kind; refused once anyone wrote the copy since.
    fn withdrawal(
        &self,
        hosted: &mut HostedWorkspace,
        (workspace, app, record): (&str, &str, &str),
        stamp: &Stamp,
    ) -> Result<(String, Vec<tilo_resource_store::Written>), String> {
        let mut store = self.store_of(hosted);
        let kind = kind_of(&self.inner.host.surfaces, &store, app, None, record)
            .ok_or_else(|| format!("{app} keeps no record {record} in {workspace}"))?;
        // A copy holds only what its founding wrote — the change every holder derives of the
        // record here, and its steps — and the move that filled it, under the move verb: any
        // other step is someone's write since, which a withdrawal never takes away.
        let founding: Vec<ChangeHash> = store
            .founding(&kind, record)
            .map_err(|error| error.to_string())?
            .unwrap_or_default()
            .iter()
            .map(automerge::Change::hash)
            .collect();
        let written = store
            .content_document(&kind, record)
            .map_err(|error| error.to_string())?
            .is_some_and(|held| {
                held.get_changes(&[])
                    .iter()
                    .filter(|change| !founding.contains(&change.hash()))
                    .any(|change| {
                        change
                            .message()
                            .and_then(Stamp::read)
                            .is_some_and(|(_, stamp)| stamp.verb != tilo_resource_store::MOVE_VERB)
                    })
            });
        if written {
            return Err(format!(
                "{record} changed in {workspace} since it was copied"
            ));
        }
        let removal = Command::Remove {
            kind: kind.clone(),
            id: record.to_owned(),
            stamp: stamp.clone(),
        };
        let removal = tilo_resource_store::wire::draft(&mut store, removal)
            .map_err(|refused| refused.error.to_string());
        drop(store);
        Ok((kind, removal?))
    }

    /// Found `app`'s record `record` of `from` in `to` as `target`, and remove it from `from`
    /// unless `keep` leaves it there as well.
    async fn carry_record(
        &self,
        (from, to): (&str, &str),
        (app, record, target): (&str, &str, &str),
        caller: &tilo_actions::remote::Caller,
        keep: bool,
    ) -> Result<(), String> {
        if from == to {
            return Err("a record moves to another workspace than its own".to_owned());
        }
        let device = self.member_identity()?;
        let author = device.device();
        let stamp = Self::move_stamp(&device, caller);
        let (kind, held) = self
            .taken_out(from, (app, record), (caller, author), &stamp)
            .await?;
        let destination = self
            .workspace(to)
            .await
            .map_err(|error| error.to_string())?;
        let founding = {
            let mut hosted = destination.lock().await;
            self.store_of(&mut hosted)
                .founding(&kind, target)
                .map_err(|error| error.to_string())?
        };
        let content = written_afresh(held.as_deref(), Some(&stamp), founding)?
            .get_changes(&[])
            .into_iter()
            .collect();

        // Both sides admit their change: keep the arrival, then the departure.
        self.found_moved(
            (destination, std::sync::Arc::clone(&device)),
            (app, to),
            (&kind, target),
            (stamp.clone(), content),
            (caller, author),
        )
        .await?;
        if keep {
            return Ok(());
        }
        self.remove_moved(from, (app, &kind, record), (caller, &device), &stamp)
            .await
    }

    /// The stamp of a move `caller` makes on this device: the move verb, them as its invoker.
    pub(super) fn move_stamp(
        device: &super::super::MemberDevice,
        caller: &tilo_actions::remote::Caller,
    ) -> Stamp {
        Stamp {
            verb: tilo_resource_store::MOVE_VERB.to_owned(),
            invoker: Stamp::by(&caller.acting().by),
            invocation: uuid::Uuid::new_v4().to_string(),
            device: hex::encode(device.device()),
            device_name: device.cert.device_label.clone(),
            ..Stamp::default()
        }
    }

    /// `app`'s record `record` of `from`, as a move takes it out: its kind and what it holds
    /// now, judged first as `caller`'s removal there under `stamp`, so whoever may not take it
    /// out of `from` reads nothing of it here.
    ///
    /// # Errors
    /// The record is not here, or `from` refuses it leaving.
    pub(super) async fn taken_out(
        &self,
        from: &str,
        (app, record): (&str, &str),
        (caller, author): (&tilo_actions::remote::Caller, [u8; 32]),
        stamp: &Stamp,
    ) -> Result<(String, Option<Vec<u8>>), String> {
        let source = self
            .workspace(from)
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = source.lock().await;
        let mut store = self.store_of(&mut hosted);
        let kind = kind_of(&self.inner.host.surfaces, &store, app, None, record)
            .ok_or_else(|| format!("{app} keeps no record {record} in {from}"))?;
        // Whoever may not read the record here may not take it out: a record their reader set
        // leaves them out of answers as one the store keeps none of, as every read of it does.
        let reader = super::person_reading(caller);
        if store
            .get(&kind, record, &tilo_resource_store::wire::reads_as(&reader))
            .is_none()
        {
            return Err(format!("{app} keeps no record {record} in {from}"));
        }
        let held = store
            .content_document(&kind, record)
            .map_err(|error| error.to_string())?
            .map(automerge::Automerge::save);
        let removal = Command::Remove {
            kind: kind.clone(),
            id: record.to_owned(),
            stamp: stamp.clone(),
        };
        let removal = tilo_resource_store::wire::draft(&mut store, removal)
            .map_err(|refused| refused.error.to_string())?;
        drop(store);
        self.would_keep(&mut hosted, (caller, author), (app, &kind), &removal)
            .map_err(|refused| format!("{from} refuses the record leaving: {refused}"))?;
        Ok((kind, held))
    }

    /// Remove `app`'s record `record` of `kind` from `from` as the departure of a move `caller`
    /// made under `stamp`, judged as their removal there, drafted under the hold that keeps it:
    /// a wait for keys lets the hold go before the removal is kept.
    ///
    /// # Errors
    /// `from` refuses the record leaving, or the removal could not be kept.
    pub(super) async fn remove_moved(
        &self,
        from: &str,
        (app, kind, record): (&str, &str, &str),
        (caller, device): (
            &tilo_actions::remote::Caller,
            &std::sync::Arc<super::super::MemberDevice>,
        ),
        stamp: &Stamp,
    ) -> Result<(), String> {
        let source = self
            .workspace(from)
            .await
            .map_err(|error| error.to_string())?;
        let author = device.device();
        write_with_keys(&source, move |mut hosted| {
            let device = std::sync::Arc::clone(device);
            let removal = Command::Remove {
                kind: kind.to_owned(),
                id: record.to_owned(),
                stamp: stamp.clone(),
            };
            async move {
                let removal =
                    tilo_resource_store::wire::draft(&mut self.store_of(&mut hosted), removal)
                        .map_err(|refused| refused.error.to_string())?;
                self.would_keep(&mut hosted, (caller, author), (app, kind), &removal)
                    .map_err(|refused| format!("{from} refuses the record leaving: {refused}"))?;
                self.keep_writes(hosted, device, app, removal, None)
                    .await
                    .map(drop)
            }
        })
        .await
    }

    /// Found `app`'s record `target` in `to`'s store as `destination` holds it, a moved record's
    /// arrival under the move verb: `stamp` and `content` as the move wrote them, kept as
    /// `device`'s write for `caller`, under `destination`'s lock.
    pub(super) async fn found_moved(
        &self,
        (destination, device): (
            std::sync::Arc<tokio::sync::Mutex<HostedWorkspace>>,
            std::sync::Arc<super::super::MemberDevice>,
        ),
        (app, to): (&str, &str),
        (kind, target): (&str, &str),
        (stamp, content): (Stamp, Vec<AmChange>),
        (caller, author): (&tilo_actions::remote::Caller, [u8; 32]),
    ) -> Result<(), String> {
        let (device, stamp, content) = (&device, &stamp, &content);
        write_with_keys(&destination, move |mut hosted| {
            let device = std::sync::Arc::clone(device);
            let (stamp, content) = (stamp.clone(), content.clone());
            async move {
                let founding = tilo_resource_store::wire::found(
                    &mut self.store_of(&mut hosted),
                    (kind, target),
                    collab_types::EVERY_MEMBER,
                    stamp,
                    content,
                )
                .map_err(|refused| refused.error.to_string())?;
                self.would_keep(&mut hosted, (caller, author), (app, kind), &founding)
                    .map_err(|refused| format!("{to} refuses the record arriving: {refused}"))?;
                self.keep_founded(hosted, (device, app), founding).await
            }
        })
        .await
    }

    /// Found `app`'s record `id` of `kind` in `workspace`'s store as this device's person moving
    /// it in, read by every member or, when `private`, by that person alone, holding what `held`
    /// holds: founded and filled as one write, under the move verb,
    /// its history left where it was. Whether it went in: a record the store holds already is
    /// left as it is.
    ///
    /// # Errors
    /// The workspace is not held here, or its store refuses the record.
    #[cfg(all(feature = "agents", not(target_arch = "wasm32")))]
    pub(in crate::workspaces) async fn found_record(
        &self,
        workspace: &str,
        (app, kind, id): (&str, &str, &str),
        (held, private): (&automerge::AutoCommit, bool),
    ) -> Result<bool, String> {
        let device = &self.signing_device();
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        // Boxed: what a record's founding holds across its waits is large, and a branch's fill
        // awaits a founding for every record it fills.
        Box::pin(write_with_keys(&state, move |mut hosted| async move {
            if kind_of(
                &self.inner.host.surfaces,
                &self.store_of(&mut hosted),
                app,
                None,
                id,
            )
            .is_some()
            {
                return Ok(false);
            }
            let person = tilo_actions::remote::Caller::authenticated(
                device.cert.user_public_key,
                device.device(),
            );
            let stamp = Stamp {
                verb: tilo_resource_store::MOVE_VERB.to_owned(),
                invoker: Stamp::by(&person.acting().by),
                invocation: uuid::Uuid::new_v4().to_string(),
                device: hex::encode(device.device()),
                device_name: device.cert.device_label.clone(),
                ..Stamp::default()
            };
            // Read by whom its type names, when it names anyone; else as the move asks.
            let readers = if self.store_of(&mut hosted).reads_by_rule(kind) {
                String::new()
            } else if private {
                collab_types::Readers::people([device.cert.user_public_key])
                    .ok_or("the person names no reader set")?
                    .text()
            } else {
                collab_types::EVERY_MEMBER.to_owned()
            };
            // Founded as every holder founds the record in this workspace, and filled on top of
            // that: a holder opening it starts from the same founding, so its containers are the
            // ones the copy wrote into rather than others beside them, which it would read as
            // empty.
            let founding = self
                .store_of(&mut hosted)
                .founding(kind, id)
                .map_err(|error| error.to_string())?;
            let mut moved = written_afresh_from(Some(held), Some(&stamp), founding)?;
            let content = moved.get_changes(&[]).into_iter().collect();
            let writes = tilo_resource_store::wire::found(
                &mut self.store_of(&mut hosted),
                (kind, id),
                &readers,
                stamp,
                content,
            )
            .map_err(|refused| refused.error.to_string())?;
            self.keep_founded(hosted, (std::sync::Arc::clone(device), app), writes)
                .await
                .map(|()| true)
        }))
        .await
    }

    /// Change `app`'s record `record` of `kind` in `workspace`'s store as this device writes it:
    /// `change` is given the record as the store holds it, or as its kind founds it where the
    /// store holds none, and what it changed is kept as this device's write, founding the record
    /// with it. Answers what `change` answered.
    ///
    /// # Errors
    /// The workspace is not held here, `change` failed (and nothing was written), or the store
    /// refuses the change.
    pub async fn author_record<R>(
        &self,
        workspace: &str,
        names: (&str, &str, &str),
        change: impl FnOnce(&mut automerge::AutoCommit) -> Result<R, String>,
    ) -> Result<R, String> {
        self.author_record_as(self.signing_device(), workspace, names, change)
            .await
    }

    /// [`Self::author_record`], written as `device`: this device's own, or a device it was
    /// placed for records of the workspace with ([`crate::workspaces::asks_placed`]), whose
    /// certificate alone decides what it may write there.
    ///
    /// # Errors
    /// As [`Self::author_record`].
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the hold is the point: it lasts until the change built on the read is kept"
    )]
    pub(crate) async fn author_record_as<R>(
        &self,
        device: std::sync::Arc<super::super::MemberDevice>,
        workspace: &str,
        (app, kind, record): (&str, &str, &str),
        change: impl FnOnce(&mut automerge::AutoCommit) -> Result<R, String>,
    ) -> Result<R, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        // Read, changed and kept in one turn of the record: a second write of the record from
        // this device waits for the first, so two changes of one record are never built on the
        // same heads and one number is never given to two changes. The workspace's copy is held
        // from the read on too, and only a wait for keys this device does not hold yet lets that
        // hold go before the changes are kept: the record's turn lasts through it, so a second
        // write never reads the record from before a first one founded it.
        let turn = record_turn(&device.cert.device_public_key, workspace, kind, record).await;
        let mut hosted = tracing::Instrument::instrument(
            std::sync::Arc::clone(&state).lock_owned(),
            tracing::trace_span!("records.lock_wait"),
        )
        .await;
        let (mut doc, heads) = self.record_copy(&mut hosted, &device, kind, record)?;
        // A device placed for a record writes it once the person's device founded it, and founds
        // none: one that is not here yet comes with the workspace's next sync.
        let placed_for = device
            .cert
            .capabilities
            .records
            .as_ref()
            .is_some_and(|records| {
                records.reaches(&neighbour_wire::app_document_group(
                    app,
                    &tilo_resource_store::content_id(collab_types::EVERY_MEMBER, kind, record),
                ))
            });
        if heads.is_empty() && placed_for {
            return Err(format!(
                "{kind} {record}, which this device was placed for, {NOT_HELD_YET}"
            ));
        }
        let result = change(&mut doc)?;
        Self::commit_authored(&device, &mut doc);
        if doc.get_heads() == heads {
            return Ok(result);
        }
        let changes = doc.get_changes(&heads);
        self.keep_authored(
            &device,
            state,
            hosted,
            turn,
            workspace,
            (app, kind, record),
            changes,
        )
        .await?;
        Ok(result)
    }

    /// [`Self::author_record`] with the change made on the worker that does `record`'s writes
    /// ([`crate::workspaces::record_workers`]): the record an action leaves is kept on that
    /// worker, so its next write starts from it instead of reading the whole record again,
    /// whichever of the device's tasks asks for it.
    ///
    /// # Errors
    /// As [`Self::author_record`].
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the hold is the point: it lasts until the change built on the read is kept"
    )]
    pub(crate) async fn author_record_kept<R: Send + 'static>(
        &self,
        workspace: &str,
        (app, kind, record): (&str, &str, &str),
        change: impl FnOnce(&mut automerge::AutoCommit) -> Result<R, String> + Send + 'static,
    ) -> Result<R, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        // The record's turn, as [`Self::author_record`] takes it: the changes it made are read by
        // the next write from the store, and this one's are kept before it lets the turn go.
        let turn = record_turn(
            &self.signing_device().cert.device_public_key,
            workspace,
            kind,
            record,
        )
        .await;
        let mut hosted = std::sync::Arc::clone(&state).lock_owned().await;
        let device = self.signing_device();
        let (doc, heads) = self.record_copy(&mut hosted, &device, kind, record)?;
        let acting = crate::workspaces::authored::own_acting(&device.cert);
        let keeps = format!("{workspace}/{app}/{record}");
        let applied = super::super::record_workers::run(
            &keeps,
            move || -> Result<(R, Vec<AmChange>), String> {
                let mut doc = doc;
                let result = change(&mut doc)?;
                if automerge::transaction::Transactable::pending_ops(&doc) != 0 {
                    let message = tilo_actions::ActionContext::whole_edit_by(&acting, &doc);
                    doc.commit_with(
                        automerge::transaction::CommitOptions::default().with_message(message),
                    );
                }
                if doc.get_heads() == heads {
                    return Ok((result, Vec::<AmChange>::new()));
                }
                let changes = doc.get_changes(&heads);
                Ok((result, changes))
            },
        )
        .await??;
        let (result, changes) = applied;
        if changes.is_empty() {
            return Ok(result);
        }
        // A test lands another write of the record here, with the workspace let go, as a write
        // that waits for keys lets it go.
        #[cfg(test)]
        let hosted =
            match crate::workspaces::test_holds::armed(&crate::workspaces::test_holds::write(
                &device.cert.device_public_key,
                workspace,
                record,
            )) {
                Some(armed) => {
                    drop(hosted);
                    armed.wait().await;
                    std::sync::Arc::clone(&state).lock_owned().await
                }
                None => hosted,
            };
        self.keep_authored(
            &device,
            state,
            hosted,
            turn,
            workspace,
            (app, kind, record),
            changes,
        )
        .await?;
        Ok(result)
    }

    /// A copy of the record `record` of `kind` as the store holds it, and the heads it stood at:
    /// what [`Self::author_record`] changes. The store keeps the document in memory, so it is
    /// copied for the change rather than written out and read back: a write costs its own bytes,
    /// not the record's encoding.
    fn record_copy(
        &self,
        hosted: &mut HostedWorkspace,
        device: &super::super::MemberDevice,
        kind: &str,
        record: &str,
    ) -> Result<(automerge::AutoCommit, Vec<ChangeHash>), String> {
        let mut store = self.store_of(hosted);
        // A record the store lists is changed from a copy of the document that holds it: founding
        // it again would number this device's change as one the store already holds. The copy
        // writes as this device, never as the store's last actor (a repair's, shared by every
        // device), and numbers on from this device's changes it holds.
        let held = match store.index().get(kind, record) {
            Some(_) => Some(
                store
                    .content_document(kind, record)
                    .map_err(|error| error.to_string())?
                    .ok_or_else(|| {
                        format!("the store lists {kind} {record}, and its content {NOT_HELD_YET}")
                    })?
                    .clone(),
            ),
            None => None,
        };
        let begun = if let Some(held) = held {
            let device = device.cert.device_public_key;
            let mut doc = automerge::AutoCommit::from(held)
                .with_actor(automerge::ActorId::from(device.as_slice()));
            let heads = doc.get_heads();
            (doc, heads)
        } else {
            // A fresh actor of its own: a first write that is still on its way to the store (its
            // keys not here yet) is not listed, and a second founding under the device's key would
            // number a second change as that first one.
            let mut doc = automerge::AutoCommit::new();
            if let Some(founding) = store
                .founding(kind, record)
                .map_err(|error| error.to_string())?
            {
                tilo_automerge::ApplyIncoming::apply_incoming(&mut doc, founding)
                    .map_err(|error| error.to_string())?;
            }
            (doc, Vec::new())
        };
        drop(store);
        Ok(begun)
    }

    /// This device's own edit of the record, naming the person it acts for.
    fn commit_authored(device: &super::super::MemberDevice, doc: &mut automerge::AutoCommit) {
        if automerge::transaction::Transactable::pending_ops(doc) != 0 {
            doc.commit_with(
                automerge::transaction::CommitOptions::default()
                    .with_message(crate::workspaces::authored::own_edit(&device.cert, &*doc)),
            );
        }
    }

    /// Keep `changes`, this device's own changes of `app`'s record `record` of `kind` in
    /// `workspace`, under `hosted`'s hold: as [`Self::author_record`] ends.
    ///
    /// Kept on the runtime the service carries record writes on, as every other record write is
    /// ([`Self::keep_record_change`]), never on the one that asked. Keeping a change can recall
    /// and replay what the workspace's members wrote, minutes of work on a device that just took
    /// a long history in: asked on the daemon's part of the person, one thread every shell's and
    /// app's call waits on, each of those calls would wait for it.
    async fn keep_authored(
        &self,
        device: &std::sync::Arc<super::super::MemberDevice>,
        state: std::sync::Arc<tokio::sync::Mutex<HostedWorkspace>>,
        hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        turn: tokio::sync::OwnedMutexGuard<()>,
        workspace: &str,
        (app, kind, record): (&str, &str, &str),
        changes: Vec<AmChange>,
    ) -> Result<(), String> {
        let copies = self.clone();
        let device = std::sync::Arc::clone(device);
        let (workspace, app, kind, record) = (
            workspace.to_owned(),
            app.to_owned(),
            kind.to_owned(),
            record.to_owned(),
        );
        // Boxed, as the record write it carries is: inline it would make every author's future
        // as large. Its steps are timed as parts of the write that asked for it, wherever it runs.
        let on_writes = tracing::trace_span!("records.on_writes");
        let kept = Box::pin(tracing::Instrument::instrument(
            tilo_peer_state::reach::carrying(async move {
                copies
                    .keep_authored_here(
                        &device,
                        state,
                        hosted,
                        turn,
                        &workspace,
                        (&app, &kind, &record),
                        changes,
                    )
                    .await
            }),
            on_writes,
        ));
        match self.record_writes_runtime() {
            Some(runtime) => match runtime.spawn(kept).await {
                Ok(kept) => kept,
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                Err(_) => Err(
                    "this device's workspace service stopped before the write was answered"
                        .to_owned(),
                ),
            },
            None => kept.await,
        }
    }

    /// [`Self::keep_authored`], on the thread that runs it.
    async fn keep_authored_here(
        &self,
        device: &std::sync::Arc<super::super::MemberDevice>,
        state: std::sync::Arc<tokio::sync::Mutex<HostedWorkspace>>,
        mut hosted: tokio::sync::OwnedMutexGuard<HostedWorkspace>,
        turn: tokio::sync::OwnedMutexGuard<()>,
        workspace: &str,
        (app, kind, record): (&str, &str, &str),
        changes: Vec<AmChange>,
    ) -> Result<(), String> {
        #[cfg(test)]
        kept_on::note();
        // Counted before it lands: a list of agents read from here on is known to be behind it
        // until it is read again.
        self.begins_write(workspace, app, record);
        // Keys the write needs and this device does not hold yet are waited for with the hold
        // let go, and the changes are kept under the next one: a change of the record that came
        // in meanwhile merges with them as another device's would.
        let mut waits = KeyWaits::default();
        while let Err(unkept) = self
            .keep_record_change_locked(
                hosted,
                (workspace, std::sync::Arc::clone(device)),
                (app, Some(kind), record),
                (changes.clone(), None),
                (None, None),
            )
            .await
        {
            waits.wait(unkept).await?;
            hosted = std::sync::Arc::clone(&state).lock_owned().await;
        }
        // Kept: the next write of the record reads it with these changes. Whoever this write
        // wakes may write the record in turn.
        drop(turn);
        // Whoever follows the record hears of it by its id, as of a member's write.
        self.wrote(workspace, app, record);
        // The keys this host refuses and the person's devices are read from two records of their
        // own workspace, and admission reads them now: this device's write is read again before
        // it answers, as the follower reads one admitted from another device.
        self.read_wrote(workspace, app, record).await;
        Ok(())
    }

    /// Keep `changes`, this device's own changes of `app`'s record `record` of `kind` in
    /// `workspace`, concatenated, as its write to the workspace's store: founding the record from
    /// them when the store holds none of it. On a copy of a workspace another device serves, the
    /// write is kept here and carried to that device once it is reached.
    ///
    /// The changes are this device's own unless `pressed` accompanies them: a press a person
    /// signed on the shell's window, for their own view of the layout. The person whose key it
    /// is writes them then, on whichever device this is, and every change keeps the press
    /// ([`tilo_desktop_model`]'s `pressed_change_message`) for each holder to check.
    ///
    /// # Errors
    /// [`WriteRefusal::Waiting`] while this device does not hold the workspace yet: the write is
    /// made again once it does. [`WriteRefusal::Refused`] when the changes do not read, the store
    /// refuses them, or `pressed` is no press of the record's person on it.
    pub async fn own_record_write(
        &self,
        workspace: &str,
        (app, kind, record): (&str, Option<&str>, &str),
        changes: &[u8],
        pressed: Option<&tilo_actions::remote::SignedCall>,
    ) -> Result<(), tilo_peer_state::owner::WriteRefusal> {
        use tilo_peer_state::owner::WriteRefusal;
        // Everything the write reads of its caller is taken here, and the decoding, sealing and
        // keeping are carried on the service's writes thread: an app's write may bring a whole
        // document, and the shell's writes come to the daemon's broker loop, which answers every
        // app's call meanwhile.
        let copies = self.clone();
        let workspace = workspace.to_owned();
        let (app, kind, record) = (app.to_owned(), kind.map(str::to_owned), record.to_owned());
        let changes = changes.to_vec();
        let pressed = pressed.cloned();
        let kept = Box::pin(async move {
            copies
                .own_record_write_here(
                    &workspace,
                    (&app, kind.as_deref(), &record),
                    &changes,
                    pressed.as_ref(),
                )
                .await
        });
        match self.record_writes_runtime() {
            Some(runtime) => match runtime.spawn(kept).await {
                Ok(kept) => kept,
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                Err(_) => Err(WriteRefusal::Waiting(
                    tilo_peer_state::MissingPrerequisite::Workspace,
                )),
            },
            None => kept.await,
        }
    }

    /// [`Self::own_record_write`] where the write runs: on the service's writes thread, never on
    /// the thread that asked.
    async fn own_record_write_here(
        &self,
        workspace: &str,
        (app, kind, record): (&str, Option<&str>, &str),
        changes: &[u8],
        pressed: Option<&tilo_actions::remote::SignedCall>,
    ) -> Result<(), tilo_peer_state::owner::WriteRefusal> {
        use tilo_peer_state::owner::WriteRefusal;
        #[cfg(test)]
        kept_on::parsed();
        if self.workspace(workspace).await.is_err() {
            return Err(WriteRefusal::Waiting(
                tilo_peer_state::MissingPrerequisite::Workspace,
            ));
        }
        let writer = match pressed {
            None => None,
            Some(call) => Some((
                self.pressed_writer(workspace, (app, kind, record), changes, call)
                    .await?,
                call,
            )),
        };
        let parsed: Vec<AmChange> =
            tilo_automerge_isolate::parse_changes(changes).map_err(|error| {
                WriteRefusal::Refused(format!("the record's changes do not read: {error}"))
            })?;
        #[cfg(test)]
        write_work::decoded(parsed.len());
        if parsed.is_empty() {
            return Ok(());
        }
        self.keep_record_change(
            (workspace, self.signing_device()),
            (app, kind, record),
            (parsed, None),
            (
                None,
                writer
                    .as_ref()
                    .map(|(person, call)| (person.as_str(), *call)),
            ),
        )
        .await
        .map_err(WriteRefusal::Refused)?;
        self.wrote(workspace, app, record);
        Ok(())
    }

    /// The person who writes `changes` of `app`'s record `record` with `call`, the press they
    /// signed: their own view, which the changes do no more to than bring the one window forward
    /// the press was for ([`tilo_desktop_model::person_view::pressed_call`]), on a fresh press
    /// this device has not taken before. A press read back from a change's history writes nothing
    /// again.
    ///
    /// # Errors
    /// [`tilo_peer_state::owner::WriteRefusal::Refused`] when any of it does not hold.
    async fn pressed_writer(
        &self,
        workspace: &str,
        (app, kind, record): (&str, Option<&str>, &str),
        changes: &[u8],
        call: &tilo_actions::remote::SignedCall,
    ) -> Result<String, tilo_peer_state::owner::WriteRefusal> {
        let refused = |error: String| {
            tilo_peer_state::owner::WriteRefusal::Refused(format!(
                "the press does not write {record}: {error}"
            ))
        };
        let before = self
            .resource_document(workspace, app, record)
            .await
            .map_err(|error| refused(error.to_string()))?;
        let carried = tilo_desktop_model::person_view::pressed_call(before.as_deref(), changes)
            .map_err(refused)?;
        let now = tilo_clock::unix_now_ns();
        let person = tilo_server_protocol::invocation::pressed_view_writer(
            call,
            workspace,
            (app, kind.unwrap_or_default(), record),
            &carried,
            now,
        )
        .map_err(|error| refused(error.to_string()))?;
        self.kept::<SpentPresses>()
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .admit_once(&call.signed, now)
            .map_err(|error| refused(error.to_string()))?;
        Ok(person)
    }

    /// Whether `writes` of a move of `app`'s record of `kind`, drafted against `hosted`'s
    /// store, would be kept there as the device `author`'s writes for `caller`, judged without
    /// keeping any of them.
    pub(super) fn would_keep(
        &self,
        hosted: &mut HostedWorkspace,
        (caller, author): (&tilo_actions::remote::Caller, [u8; 32]),
        (app, kind): (&str, &str),
        writes: &[tilo_resource_store::Written],
    ) -> Result<(), String> {
        super::caller_may(
            hosted,
            caller,
            app,
            &[(kind.to_owned(), tilo_resource_store::MOVE_VERB.to_owned())],
        )?;
        let now = tilo_clock::wall();
        for write in writes {
            hosted.may_start(author, (app, &write.doc), now)?;
        }
        self.store_of(hosted)
            .check_batch(writes, author)
            .map_err(|refusal| format!("{refusal:?}"))
    }
}

/// This device's turn to write the record `record` of `kind` in `workspace`, as `device`: one
/// write of a record at a time, from its read until its changes are kept, including any wait for
/// keys between them.
async fn record_turn(
    device: &[u8; 32],
    workspace: &str,
    kind: &str,
    record: &str,
) -> tokio::sync::OwnedMutexGuard<()> {
    type Turns = std::collections::HashMap<
        ([u8; 32], String, String, String),
        std::sync::Weak<tokio::sync::Mutex<()>>,
    >;
    static TURNS: std::sync::LazyLock<std::sync::Mutex<Turns>> =
        std::sync::LazyLock::new(Default::default);
    let turn = {
        let mut turns = tilo_lock::MutexRecover::lock_recover(&*TURNS);
        turns.retain(|_, turn| turn.strong_count() > 0);
        let key = (
            *device,
            workspace.to_owned(),
            kind.to_owned(),
            record.to_owned(),
        );
        if let Some(turn) = turns.get(&key).and_then(std::sync::Weak::upgrade) {
            turn
        } else {
            let turn = std::sync::Arc::new(tokio::sync::Mutex::new(()));
            turns.insert(key, std::sync::Arc::downgrade(&turn));
            turn
        }
    };
    turn.lock_owned().await
}

/// How a write of a record ends where the record, or its content, has not reached this device
/// yet ([`Workspaces::author_record_as`]): it comes with the workspace's next sync.
pub(crate) const NOT_HELD_YET: &str = "has not reached this device yet";

/// What one record write did, counted, so a test can say a write's work grows with the changes
/// it carries and never with the document it writes: a test's counts, never a cost of a write.
#[cfg(test)]
pub(crate) mod write_work {
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The work one measured write did.
    #[cfg(all(unix, feature = "files", feature = "test-support"))]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Work {
        /// Changes the write's bytes decoded to.
        pub(crate) decoded: usize,
        /// Changes checked against what the document already holds.
        pub(crate) checked: usize,
        /// Changes the write handed the store to apply.
        pub(crate) applied: usize,
        /// Changes the store took and handed to its admission: what it read of each change to
        /// project it, counted where the store hands the projection over.
        pub(crate) admitted: usize,
        /// Resources the store's projection named for those changes.
        pub(crate) projected_resources: usize,
        /// Changes whose step through history the store read the document for.
        pub(crate) taken_back_steps: usize,
        /// Index rows the store's commits added for the document.
        pub(crate) indexed_rows: usize,
        /// Changes of the document the workspace read back after the store took them.
        pub(crate) read_back: usize,
        /// Times the workspace asked the store whether the document holds app records.
        pub(crate) holds_checks: usize,
        /// Times that answer moved the apps the workspace runs.
        pub(crate) apps_moved: usize,
        /// Follower notices the write sent.
        pub(crate) notices: usize,
        /// Bytes of the changes encoded for the change log.
        pub(crate) encoded_bytes: usize,
        /// Times the whole document was encoded for the log, and its bytes.
        pub(crate) whole_encodes: usize,
        pub(crate) whole_bytes: usize,
        /// Bytes of changes sealed for the frames carried.
        pub(crate) sealed_bytes: usize,
        /// Frames the write was carried in.
        pub(crate) frames: usize,
        /// Bytes appended to the workspace's change log.
        pub(crate) log_bytes: usize,
        /// Changes a document load in the write walked.
        pub(crate) reloaded_changes: usize,
    }

    static DECODED: AtomicUsize = AtomicUsize::new(0);
    static CHECKED: AtomicUsize = AtomicUsize::new(0);
    static APPLIED: AtomicUsize = AtomicUsize::new(0);
    static ADMITTED: AtomicUsize = AtomicUsize::new(0);
    static PROJECTED_RESOURCES: AtomicUsize = AtomicUsize::new(0);
    static TAKEN_BACK_STEPS: AtomicUsize = AtomicUsize::new(0);
    static INDEXED_ROWS: AtomicUsize = AtomicUsize::new(0);
    static READ_BACK: AtomicUsize = AtomicUsize::new(0);
    static HOLDS_CHECKS: AtomicUsize = AtomicUsize::new(0);
    static APPS_MOVED: AtomicUsize = AtomicUsize::new(0);
    static NOTICES: AtomicUsize = AtomicUsize::new(0);
    static ENCODED_BYTES: AtomicUsize = AtomicUsize::new(0);
    static WHOLE_ENCODES: AtomicUsize = AtomicUsize::new(0);
    static WHOLE_BYTES: AtomicUsize = AtomicUsize::new(0);
    static SEALED_BYTES: AtomicUsize = AtomicUsize::new(0);
    static FRAMES: AtomicUsize = AtomicUsize::new(0);
    static LOG_BYTES: AtomicUsize = AtomicUsize::new(0);
    static RELOADED_CHANGES: AtomicUsize = AtomicUsize::new(0);

    fn add(counter: &AtomicUsize, by: usize) {
        counter.fetch_add(by, Ordering::Relaxed);
    }

    pub(crate) fn decoded(by: usize) {
        add(&DECODED, by);
    }

    pub(crate) fn checked(by: usize) {
        add(&CHECKED, by);
    }

    pub(crate) fn applied(by: usize) {
        add(&APPLIED, by);
    }

    pub(crate) fn admitted() {
        add(&ADMITTED, 1);
    }

    pub(crate) fn projected(resources: usize) {
        add(&PROJECTED_RESOURCES, resources);
    }

    pub(crate) fn taken_back() {
        add(&TAKEN_BACK_STEPS, 1);
    }

    pub(crate) fn indexed(rows: usize) {
        add(&INDEXED_ROWS, rows);
    }

    pub(crate) fn read_back(by: usize) {
        add(&READ_BACK, by);
    }

    pub(crate) fn holds_checked() {
        add(&HOLDS_CHECKS, 1);
    }

    pub(crate) fn apps_moved() {
        add(&APPS_MOVED, 1);
    }

    pub(crate) fn noticed() {
        add(&NOTICES, 1);
    }

    /// `bytes` of the document's changes were encoded for the change log.
    pub(crate) fn encoded(bytes: usize) {
        add(&ENCODED_BYTES, bytes);
    }

    /// The whole document, `bytes` of it, was encoded for the change log.
    pub(crate) fn whole(by: usize) {
        add(&WHOLE_ENCODES, 1);
        add(&WHOLE_BYTES, by);
    }

    pub(crate) fn sealed(by: usize) {
        add(&SEALED_BYTES, by);
    }

    pub(crate) fn frames(by: usize) {
        add(&FRAMES, by);
    }

    pub(crate) fn logged(by: usize) {
        add(&LOG_BYTES, by);
    }

    pub(crate) fn reloaded(by: usize) {
        add(&RELOADED_CHANGES, by);
    }

    #[cfg(all(unix, feature = "files", feature = "test-support"))]
    pub(crate) fn snapshot() -> Work {
        Work {
            decoded: DECODED.load(Ordering::Relaxed),
            checked: CHECKED.load(Ordering::Relaxed),
            applied: APPLIED.load(Ordering::Relaxed),
            admitted: ADMITTED.load(Ordering::Relaxed),
            projected_resources: PROJECTED_RESOURCES.load(Ordering::Relaxed),
            taken_back_steps: TAKEN_BACK_STEPS.load(Ordering::Relaxed),
            indexed_rows: INDEXED_ROWS.load(Ordering::Relaxed),
            read_back: READ_BACK.load(Ordering::Relaxed),
            holds_checks: HOLDS_CHECKS.load(Ordering::Relaxed),
            apps_moved: APPS_MOVED.load(Ordering::Relaxed),
            notices: NOTICES.load(Ordering::Relaxed),
            encoded_bytes: ENCODED_BYTES.load(Ordering::Relaxed),
            whole_encodes: WHOLE_ENCODES.load(Ordering::Relaxed),
            whole_bytes: WHOLE_BYTES.load(Ordering::Relaxed),
            sealed_bytes: SEALED_BYTES.load(Ordering::Relaxed),
            frames: FRAMES.load(Ordering::Relaxed),
            log_bytes: LOG_BYTES.load(Ordering::Relaxed),
            reloaded_changes: RELOADED_CHANGES.load(Ordering::Relaxed),
        }
    }

    /// Zero the counts before one measured write.
    #[cfg(all(unix, feature = "files", feature = "test-support"))]
    pub(crate) fn reset() {
        for counter in [
            &DECODED,
            &CHECKED,
            &APPLIED,
            &ADMITTED,
            &PROJECTED_RESOURCES,
            &TAKEN_BACK_STEPS,
            &INDEXED_ROWS,
            &READ_BACK,
            &HOLDS_CHECKS,
            &APPS_MOVED,
            &NOTICES,
            &ENCODED_BYTES,
            &WHOLE_ENCODES,
            &WHOLE_BYTES,
            &SEALED_BYTES,
            &FRAMES,
            &LOG_BYTES,
            &RELOADED_CHANGES,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

/// The threads this device's own record changes were kept on, so a test can say a change asked
/// on one thread was kept on another.
#[cfg(test)]
pub(crate) mod kept_on {
    use std::sync::Mutex;
    use std::thread::ThreadId;

    static THREADS: Mutex<Vec<ThreadId>> = Mutex::new(Vec::new());
    static PARSED: Mutex<Vec<ThreadId>> = Mutex::new(Vec::new());

    pub(super) fn note() {
        THREADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(std::thread::current().id());
    }

    /// The changes of a write are being decoded and sealed here.
    pub(super) fn parsed() {
        PARSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(std::thread::current().id());
    }

    /// Every thread a change was kept on so far, in this test process.
    pub(crate) fn threads() -> Vec<ThreadId> {
        THREADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Every thread a change was decoded and sealed on so far, in this test process.
    #[cfg(feature = "agents")]
    pub(crate) fn parsed_threads() -> Vec<ThreadId> {
        PARSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[cfg(all(test, feature = "agents"))]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a test failing is its assertion failing"
    )]

    use automerge::transaction::{CommitOptions, Transactable as _};
    use collab_types::store::wire::{Bytes, Command, Edit, RECORD_PAGE_BYTES, Reply};
    use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    use tilo_actions::remote::Caller;
    use tilo_actions::{Actor, MemberId};
    use tilo_resource_store::Stamp;
    use tilo_workspace_records::search::{Found, Within};
    use tilo_workspace_search::records::{RecordIndex, RecordReader, StoreReader, Unread};
    use tilo_workspace_search::{AppContentIndex, IndexSearch, deciding};

    use crate::workspaces::fixtures::{TestHost, hosting_device_with, test_host_holding};
    use crate::workspaces::{OwnWorkspaceOffer, Workspaces, resources::DeviceReader};
    use tilo_broker_core::services::ResourceRequestContext;

    #[cfg(target_os = "linux")]
    mod retained_page;

    const NOTES: &str = "tilo.notes";
    const NOTE: &str = "tilo.notes.note";
    const TAG: &str = "tilo.notes.tag";
    /// The notes app's surface: a note, whose content a window types into, keeping its items in a
    /// list, and a tag, which keeps nothing in a container.
    const SURFACE: &str = "{\"format\":2,\"resources\":[{\"fields\":[{\"path\":\"title\",\"type\":\"string\"},{\"path\":\"items\",\"type\":{\"list\":\"text\"}}],\"kind\":\"tilo.notes.note\",\"label\":\"Note\",\"verbs\":[{\"id\":\"type\",\"kind\":\"undoable\"}],\"version\":1},{\"fields\":[{\"path\":\"name\",\"type\":\"string\"}],\"kind\":\"tilo.notes.tag\",\"label\":\"Tag\",\"verbs\":[{\"id\":\"type\",\"kind\":\"undoable\"}],\"version\":1}]}";

    /// `len` characters of text that compresses poorly.
    fn noise(len: usize, seed: u64) -> String {
        const LETTERS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let Some(letter) = LETTERS.get(usize::try_from(state >> 58).unwrap()) else {
                    unreachable!("six bits name one of the sixty-four letters");
                };
                char::from(*letter)
            })
            .collect()
    }

    /// A workspace this service hosts and writes in as the person's device, as a desktop's
    /// does, with the notes app's surface known here.
    async fn kitchen(dir: &std::path::Path) -> (TestHost, String) {
        let (host, workspace, _) = kitchen_kept(dir).await;
        (host, workspace)
    }

    /// The device's key, certificate and the keys of its channels: what it starts again with.
    type Device = (
        ed25519_dalek::SigningKey,
        tilo_user_identity::DeviceCert,
        std::sync::Arc<crate::workspaces::fixtures::TestGroupKeys>,
    );

    /// [`kitchen`], with what the device starts again with ([`started`]).
    async fn kitchen_kept(dir: &std::path::Path) -> (TestHost, String, Device) {
        let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
        let device = (key, cert, std::sync::Arc::default());
        let host = started(dir, &device).await;
        host.workspaces()
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap();
        let workspace = room(host.workspaces(), "Kitchen").await;
        (host, workspace, device)
    }

    /// The service of `device`, started on what it keeps in `dir`, writing as the person's
    /// device with the notes app's surface known here.
    async fn started(dir: &std::path::Path, (key, cert, keys): &Device) -> TestHost {
        let host = test_host_holding(dir, key, cert, std::sync::Arc::clone(keys)).await;
        let workspaces = host.workspaces();
        crate::workspaces::keep_surface(&workspaces.inner.host.surfaces, NOTES, SURFACE.as_bytes())
            .unwrap();
        workspaces.set_member_device(std::sync::Arc::new(crate::workspaces::MemberDevice {
            cert: cert.clone(),
            signer: std::sync::Arc::new(key.clone()),
        }));
        host
    }

    /// A workspace this service founds as `name`, its content keys here before an app writes.
    async fn room(workspaces: &Workspaces, name: &str) -> String {
        let workspace = workspaces.create(name).await.unwrap().workspace;
        // The workspace runs the notes app, whose types its store then declares.
        crate::workspaces::fixtures::install_app(workspaces, &workspace, NOTES)
            .await
            .unwrap();
        let route = collab_types::DocumentRoute {
            app_id: NOTES.into(),
            cluster_id: workspace.clone(),
            document: String::new(),
        };
        workspaces
            .own_route_keys(&route, true)
            .await
            .unwrap()
            .unwrap();
        workspace
    }

    /// This device's own caller in `workspace`.
    fn caller_of(workspaces: &Workspaces, workspace: &str) -> tilo_actions::remote::Caller {
        let device = workspaces.member_identity().unwrap();
        tilo_actions::remote::Caller::authenticated(device.cert.user_public_key, device.device())
            .in_workspace(workspace)
    }

    /// [`write`] from the app's own process, the route an app with no window serves its record
    /// on, with the invocations `serving` the route was delivered and has answered.
    async fn write_as_app(
        workspaces: &Workspaces,
        workspace: &str,
        (kind, record): (&str, &str),
        changes: Vec<u8>,
        serving: &[(tilo_actions::InvocationId, tilo_actions::Acting)],
    ) -> Result<Reply, String> {
        let context = ResourceRequestContext::authenticated(
            NOTES,
            workspace,
            caller_of(workspaces, workspace),
        )
        .of_app_process()
        .serving(serving.to_vec())
        .on_record(record)
        .of_kind(Some(kind.to_owned()));
        workspaces
            .resource_command(tilo_broker_core::services::Decided::by_the_test_device(
                context.clone(),
                Command::RecordChange {
                    record: Some(record.to_owned()),
                    changes: Bytes(changes),
                    more: false,
                    commit: None,
                },
            ))
            .await
    }

    /// The notes app's window writing `changes` of `record` as this device's person.
    async fn write(
        workspaces: &Workspaces,
        workspace: &str,
        record: &str,
        changes: Vec<u8>,
    ) -> Result<Reply, String> {
        write_part(workspaces, workspace, record, changes, None).await
    }

    /// [`write`], as the part of `action` that writes `record`.
    async fn write_part(
        workspaces: &Workspaces,
        workspace: &str,
        record: &str,
        changes: Vec<u8>,
        action: Option<&collab_types::WorkspaceCommit>,
    ) -> Result<Reply, String> {
        write_of(workspaces, workspace, (NOTE, record), changes, action).await
    }

    /// [`write_part`], of the record `record` of `kind`.
    async fn write_of(
        workspaces: &Workspaces,
        workspace: &str,
        (kind, record): (&str, &str),
        changes: Vec<u8>,
        action: Option<&collab_types::WorkspaceCommit>,
    ) -> Result<Reply, String> {
        let context = ResourceRequestContext::authenticated(
            NOTES,
            workspace,
            caller_of(workspaces, workspace),
        )
        .on_record(record)
        .of_kind(Some(kind.to_owned()));
        workspaces
            .resource_command(tilo_broker_core::services::Decided::by_the_test_device(
                context.clone(),
                Command::RecordChange {
                    record: Some(record.to_owned()),
                    changes: Bytes(changes),
                    more: false,
                    commit: action.cloned(),
                },
            ))
            .await
    }

    /// The record's heads as the store holds it.
    async fn heads(workspaces: &Workspaces, workspace: &str, record: &str) -> Vec<String> {
        heads_of(workspaces, workspace, (NOTE, record)).await
    }

    /// [`heads`] of the record `record` of `kind`.
    async fn heads_of(
        workspaces: &Workspaces,
        workspace: &str,
        (kind, record): (&str, &str),
    ) -> Vec<String> {
        match workspaces
            .opened_record_changes(
                workspace,
                (NOTES, Some(kind), record),
                DeviceReader::default(),
                &[],
                0,
            )
            .await
            .unwrap()
        {
            Reply::RecordChanges { heads, .. } => heads,
            other => panic!("a read answers the record's changes, not {other:?}"),
        }
    }

    /// Commit what `note` holds pending under `stamp`'s label.
    fn commit(note: &mut automerge::AutoCommit, stamp: &Stamp) {
        note.commit_with(CommitOptions::default().with_message(stamp.message()));
    }

    fn typed_by(invoker: &Actor) -> Stamp {
        Stamp {
            invoked: String::new(),
            verb: Stamp::TYPE_VERB.to_owned(),
            invoker: Stamp::by(invoker),
            invocation: "typing".to_owned(),
            ..Stamp::default()
        }
    }

    /// A record's write is retained on a thread of the service's own, never on the runtime that
    /// asked for it: a caller whose runtime is not driving tasks — the daemon's layout provider
    /// asks for its writes through one, whose thread may be held by a send to an app's process —
    /// still has its write kept and answered, and the workspace's lock is let go for the next.
    #[tokio::test(flavor = "current_thread")]
    async fn a_record_write_is_kept_without_the_runtime_that_asked_driving_anything() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = Workspaces::clone(host.workspaces());
        let me = caller_of(&workspaces, &workspace).acting().by.clone();
        let mut note = note(&workspaces, &workspace, "plan", "Before", &me).await;
        let (changes, _) = retitled(&mut note, "Kept elsewhere", &me);

        // The runtime that asks: a current-thread runtime no thread drives, as a caller's is
        // while its thread is held somewhere else.
        let asking = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (answered, heard) = tokio::sync::oneshot::channel();
        let written_in = workspace.clone();
        let asking_thread = std::thread::spawn(move || {
            let _asking = asking.enter();
            let asked_on = std::thread::current().id();
            let written = futures::executor::block_on(async move {
                workspaces
                    .own_record_write(&written_in, (NOTES, None, "plan"), &changes, None)
                    .await
            });
            let _ = answered.send((asked_on, written));
        });
        let (asked_on, written) = tokio::time::timeout(std::time::Duration::from_secs(10), heard)
            .await
            .expect("the write is kept though the runtime that asked drives nothing")
            .expect("the thread that asked answers");
        written.expect("the write is taken");
        asking_thread.join().unwrap();
        // The changes are decoded there too: the broker's loop, which the shell's writes reach,
        // answers every app meanwhile, and a whole document's changes take long to read.
        let parsed_on = super::kept_on::parsed_threads();
        assert!(!parsed_on.is_empty(), "the write's changes were decoded");
        assert!(
            !parsed_on.contains(&asked_on),
            "the record's changes are not decoded on the thread that asked"
        );
        assert_eq!(
            title_in(host.workspaces(), &workspace, "plan")
                .await
                .as_deref(),
            Some("Kept elsewhere"),
            "the record holds the write the asking thread made"
        );
    }

    /// A window's typing is its caller's: the store keeps a change whose label names the caller,
    /// and refuses one that names anyone else, keeping nothing of it, whether it would found the
    /// record or change one already kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_change_naming_someone_other_than_its_caller_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let someone_else = Actor::Member(MemberId::person("someone-else"));

        let mut forged = automerge::AutoCommit::new();
        forged.put(automerge::ROOT, "title", "Not mine").unwrap();
        commit(&mut forged, &typed_by(&someone_else));
        let refused = write(workspaces, &workspace, "forged", forged.save()).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("names someone other than the caller")),
            "{refused:?}"
        );
        assert!(
            heads(workspaces, &workspace, "forged").await.is_empty(),
            "the refused record is not kept"
        );

        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Plan").unwrap();
        commit(&mut note, &typed_by(&me));
        write(workspaces, &workspace, "plan", note.save())
            .await
            .expect("the caller's own typing founds the record");
        let kept = heads(workspaces, &workspace, "plan").await;
        assert!(!kept.is_empty());

        let before = note.get_heads();
        note.put(automerge::ROOT, "title", "Plan B").unwrap();
        commit(&mut note, &typed_by(&someone_else));
        assert!(
            write(workspaces, &workspace, "plan", note.save_after(&before))
                .await
                .is_err(),
            "a kept record takes no change naming someone else either"
        );
        assert_eq!(heads(workspaces, &workspace, "plan").await, kept);
    }

    /// A save an app makes for an invocation its route was delivered and has answered is that
    /// invoker's, though nothing is pending on it any more: the app writes what it carried out
    /// as it answers. A route that was given no such invocation may not name one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_save_for_an_invocation_the_route_answered_is_the_invokers() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let person = caller_of(workspaces, &workspace)
            .acting()
            .person_id()
            .expect("the device's person")
            .to_owned();
        grant_scout(workspaces, &workspace, Answer::Allow).await;
        let agent = tilo_actions::Acting::agent("scout", person);
        let served = tilo_actions::InvocationId(uuid::Uuid::new_v4());

        let mut ran = automerge::AutoCommit::new();
        ran.put(automerge::ROOT, "title", "Ran for an agent")
            .unwrap();
        commit(
            &mut ran,
            &Stamp {
                verb: Stamp::TYPE_VERB.to_owned(),
                invoker: Stamp::by(&agent.by),
                invocation: served.0.to_string(),
                ..Stamp::default()
            },
        );
        write_as_app(
            workspaces,
            &workspace,
            (NOTE, "answered"),
            ran.save(),
            &[(served, agent.clone())],
        )
        .await
        .expect("the save names the invocation the route answered, which is its invoker's");

        let stranger = tilo_actions::InvocationId(uuid::Uuid::new_v4());
        let mut asked = automerge::AutoCommit::new();
        asked.put(automerge::ROOT, "title", "Never ran").unwrap();
        commit(
            &mut asked,
            &Stamp {
                verb: Stamp::TYPE_VERB.to_owned(),
                invoker: Stamp::by(&agent.by),
                invocation: stranger.0.to_string(),
                ..Stamp::default()
            },
        );
        let refused = write_as_app(
            workspaces,
            &workspace,
            (NOTE, "unserved"),
            asked.save(),
            &[],
        )
        .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("names someone other than the caller")),
            "{refused:?}"
        );
        assert!(
            heads(workspaces, &workspace, "unserved").await.is_empty(),
            "an invocation the route was never given names nobody"
        );
    }

    /// An app's process writes by itself, never as a person: installing the app gave it its own
    /// records, and a change it makes naming the person, with no invocation behind
    /// it, is refused, also on a record that grant does not cover.
    #[tokio::test(flavor = "current_thread")]
    async fn an_apps_process_writes_as_the_app_and_a_change_naming_a_person_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let person = caller_of(workspaces, &workspace).acting().by.clone();
        // Installing the app gave it its own records: what its own writes are decided by.
        crate::workspaces::fixtures::install_app(workspaces, &workspace, NOTES)
            .await
            .expect("the person installs the app");

        let app = tilo_actions::Acting::by_app(NOTES);
        let mut ours = automerge::AutoCommit::new();
        ours.put(automerge::ROOT, "title", "The app's own").unwrap();
        commit(
            &mut ours,
            &Stamp {
                verb: Stamp::TYPE_VERB.to_owned(),
                invoker: Stamp::by(&app.by),
                ..Stamp::default()
            },
        );
        write_as_app(workspaces, &workspace, (NOTE, "app-own"), ours.save(), &[])
            .await
            .expect("the app's own record takes the app's change under its grant");

        // Naming the person buys nothing, with no invocation behind it: not on its own records,
        // and not on another app's, which installing it gave it no reach of.
        let mut named = automerge::AutoCommit::new();
        named
            .put(automerge::ROOT, "title", "As its person")
            .unwrap();
        commit(&mut named, &typed_by(&person));
        let refused = write_as_app(
            workspaces,
            &workspace,
            (NOTE, "app-named"),
            named.save(),
            &[],
        )
        .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("names someone other than the caller")),
            "{refused:?}"
        );
        assert!(
            heads(workspaces, &workspace, "app-named").await.is_empty(),
            "an app's process writes as the app, never as its person"
        );

        let mut elsewhere = automerge::AutoCommit::new();
        elsewhere
            .put(automerge::ROOT, "body", "Not the app's")
            .unwrap();
        commit(&mut elsewhere, &typed_by(&person));
        let refused = write_as_app(
            workspaces,
            &workspace,
            ("so.tilo.chat.message", "chat-1"),
            elsewhere.save(),
            &[],
        )
        .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("names someone other than the caller")),
            "{refused:?}"
        );
        assert!(
            heads_of(workspaces, &workspace, ("so.tilo.chat.message", "chat-1"))
                .await
                .is_empty(),
            "the app's grant covers its own records, and no write of it names a person"
        );
    }

    /// A record's change is judged by the verb its label names: one the app's surface does not
    /// declare for the kind is refused, and nothing of the record is kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_change_naming_an_undeclared_verb_keeps_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Plan").unwrap();
        commit(
            &mut note,
            &Stamp {
                verb: "publish".to_owned(),
                ..typed_by(&me)
            },
        );
        assert!(
            write(workspaces, &workspace, "plan", note.save())
                .await
                .is_err()
        );
        assert!(heads(workspaces, &workspace, "plan").await.is_empty());
    }

    /// A write of several changes of a record is kept whole or not at all: one whose last change
    /// the store refuses keeps none of the changes before it, and the record reads as it stood;
    /// the same changes without the refused one are all kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_write_with_a_refused_change_keeps_none_of_its_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let mut note = note(workspaces, &workspace, "plan", "Before", &me).await;
        let founded = heads(workspaces, &workspace, "plan").await;
        let before = note.get_heads();
        for title in ["First", "Second"] {
            note.put(automerge::ROOT, "title", title).unwrap();
            commit(&mut note, &typed_by(&me));
        }
        let kept = note.get_heads();
        note.put(automerge::ROOT, "title", "Published").unwrap();
        commit(
            &mut note,
            &Stamp {
                verb: "publish".to_owned(),
                ..typed_by(&me)
            },
        );

        let refused = write(workspaces, &workspace, "plan", note.save_after(&before)).await;
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(
            heads(workspaces, &workspace, "plan").await,
            founded,
            "none of the write's changes is kept"
        );
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Before")
        );

        let mut good = automerge::AutoCommit::load(&note.save()).unwrap();
        let good = good.fork_at(&kept).unwrap().save_after(&before);
        write(workspaces, &workspace, "plan", good)
            .await
            .expect("the changes the store admits are kept");
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Second")
        );
        assert_ne!(heads(workspaces, &workspace, "plan").await, founded);

        // A write that founds its record is judged whole as well: its placement and admitted
        // first change are not kept when a later change of it is refused.
        let mut fresh = automerge::AutoCommit::new();
        fresh.put(automerge::ROOT, "title", "Draft").unwrap();
        commit(&mut fresh, &typed_by(&me));
        fresh.put(automerge::ROOT, "title", "Published").unwrap();
        commit(
            &mut fresh,
            &Stamp {
                verb: "publish".to_owned(),
                ..typed_by(&me)
            },
        );
        let refused = write(workspaces, &workspace, "fresh", fresh.save()).await;
        assert!(refused.is_err(), "{refused:?}");
        assert!(heads(workspaces, &workspace, "fresh").await.is_empty());
        assert_eq!(title_in(workspaces, &workspace, "fresh").await, None);
    }

    /// One change larger than a frame is written and read back whole: it is kept as segments,
    /// and the store takes it once all of them are here.
    #[tokio::test(flavor = "current_thread")]
    async fn a_change_larger_than_a_frame_is_written_and_read_back_whole() {
        use automerge::ReadDoc as _;
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();

        let text = noise(4_500_000, 3);
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", text.as_str()).unwrap();
        commit(&mut note, &typed_by(&me));
        let change = note.save();
        assert!(change.len() > collab_types::MAX_DOCUMENT_MUTATION_BYTES);
        write(workspaces, &workspace, "long", change)
            .await
            .expect("the store keeps a change larger than a frame");
        assert_eq!(
            title_in(workspaces, &workspace, "long").await.as_deref(),
            Some(text.as_str()),
            "the store holds all of it"
        );

        let mut joined = Vec::new();
        let mut from = Some(0);
        while let Some(at) = from {
            let Ok(Reply::RecordChanges { changes, next, .. }) = workspaces
                .opened_record_changes(
                    &workspace,
                    (NOTES, Some(NOTE), "long"),
                    DeviceReader::default(),
                    &[],
                    at,
                )
                .await
            else {
                panic!("the record's changes");
            };
            joined.extend(changes.0);
            from = next;
        }
        let mut read = automerge::Automerge::new();
        read.load_incremental(&joined)
            .expect("the pages join into the record's changes");
        assert_eq!(
            read.get(automerge::ROOT, "title")
                .unwrap()
                .and_then(|(value, _)| value.into_string().ok())
                .as_deref(),
            Some(text.as_str()),
            "it reads back whole"
        );
    }

    /// A record larger than one frame is written in two changes, the first founding it, and read
    /// back page by page into a copy that holds all of it.
    #[tokio::test(flavor = "current_thread")]
    async fn a_record_larger_than_a_frame_is_written_and_read_in_pages() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();

        let mut note = automerge::AutoCommit::new();
        let mut changes = Vec::new();
        for (field, len, seed) in [("draft", 1_400_000, 1), ("revision", 4_500_000, 2)] {
            let heads = note.get_heads();
            note.put(automerge::ROOT, field, noise(len, seed)).unwrap();
            commit(&mut note, &typed_by(&me));
            changes.push(note.save_after(&heads));
        }
        for change in &changes {
            write(workspaces, &workspace, "plan", change.clone())
                .await
                .expect("the store keeps the app's change");
        }

        let page = |after: Vec<String>, from: u64| {
            let (workspace, workspaces) = (workspace.clone(), &workspaces);
            async move {
                match workspaces
                    .opened_record_changes(
                        &workspace,
                        (NOTES, Some(NOTE), "plan"),
                        DeviceReader::default(),
                        &after,
                        from,
                    )
                    .await
                {
                    Ok(Reply::RecordChanges {
                        changes,
                        heads,
                        next,
                        ..
                    }) => (changes.0, heads, next),
                    other => panic!("a page of the record's changes, not {other:?}"),
                }
            }
        };
        assert!(
            changes[1].len() > collab_types::MAX_DOCUMENT_MUTATION_BYTES,
            "the second change is larger than one frame"
        );
        let (mut joined, heads, mut next) = page(Vec::new(), 0).await;
        let mut pages = 1;
        while let Some(from) = next {
            assert_eq!(
                u64::try_from(joined.len()).unwrap(),
                from,
                "each page is full but the last, and the next starts where it ends"
            );
            let (more, more_heads, after) = page(Vec::new(), from).await;
            assert!(!more.is_empty());
            assert_eq!(
                more_heads, heads,
                "every page names the whole answer's heads"
            );
            joined.extend(more);
            next = after;
            pages += 1;
        }
        assert_eq!(pages, joined.len().div_ceil(RECORD_PAGE_BYTES));
        assert!(pages >= 3, "{pages} pages");

        let mut copy = automerge::Automerge::new();
        copy.load_incremental(&joined)
            .expect("the pages join into the record's changes");
        let source: Vec<String> = note.get_heads().iter().map(ToString::to_string).collect();
        assert_eq!(heads, source, "the record holds what the app wrote");
        assert_eq!(
            copy.get_heads()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            source,
            "the copy holds all of it"
        );

        assert_eq!(
            page(heads.clone(), 0).await,
            (Vec::new(), heads.clone(), None),
            "nothing past what the asker holds"
        );
        assert!(
            workspaces
                .opened_record_changes(
                    &workspace,
                    (NOTES, Some(NOTE), "plan"),
                    DeviceReader::default(),
                    &[],
                    u64::MAX
                )
                .await
                .is_err(),
            "a page past the end is refused"
        );
    }

    /// A note `record` founded in `workspace`, titled `title` by `by`: the window's copy of it.
    async fn note(
        workspaces: &Workspaces,
        workspace: &str,
        record: &str,
        title: &str,
        by: &Actor,
    ) -> automerge::AutoCommit {
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", title).unwrap();
        commit(&mut note, &typed_by(by));
        Box::pin(write(workspaces, workspace, record, note.save()))
            .await
            .expect("the note is founded");
        note
    }

    /// `note` titled `title` by `by`: the change, and the heads it leaves the note at.
    fn retitled(
        note: &mut automerge::AutoCommit,
        title: &str,
        by: &Actor,
    ) -> (Vec<u8>, Vec<[u8; 32]>) {
        let before = note.get_heads();
        note.put(automerge::ROOT, "title", title).unwrap();
        commit(note, &typed_by(by));
        let heads = note.get_heads().iter().map(|head| head.0).collect();
        (note.save_after(&before), heads)
    }

    /// One action of the notes app in `workspace` that wrote each record at its heads, as the
    /// app's window commits to it.
    fn action(workspace: &str, parts: [(&str, Vec<[u8; 32]>); 2]) -> collab_types::WorkspaceCommit {
        collab_types::WorkspaceCommit::new(
            uuid::Uuid::parse_str(workspace).unwrap(),
            collab_types::CommitAuthor {
                actor: None,
                device: [0; 32],
            },
            1,
            None,
            None,
            parts
                .into_iter()
                .map(|(record, heads)| collab_types::CommitPart {
                    app: NOTES.to_owned(),
                    document: record.to_owned(),
                    heads,
                })
                .collect(),
        )
    }

    /// An action that retitles two notes changes both once both are here, and neither before:
    /// the first note's change waits for the second's.
    #[tokio::test(flavor = "current_thread")]
    async fn an_action_across_two_records_changes_both_once_both_are_here() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let mut plan = note(workspaces, &workspace, "plan", "Plan", &me).await;
        let mut list = note(workspaces, &workspace, "list", "List", &me).await;
        let (plan_b, plan_heads) = retitled(&mut plan, "Plan B", &me);
        let (list_b, list_heads) = retitled(&mut list, "List B", &me);
        let both = action(&workspace, [("plan", plan_heads), ("list", list_heads)]);

        write_part(workspaces, &workspace, "plan", plan_b, Some(&both))
            .await
            .expect("the store keeps the first record's part");
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan"),
            "the first record waits for the action's other record"
        );
        write_part(workspaces, &workspace, "list", list_b, Some(&both))
            .await
            .expect("the store keeps the second record's part");
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan B")
        );
        assert_eq!(
            title_in(workspaces, &workspace, "list").await.as_deref(),
            Some("List B")
        );

        // A change of one record alone after it, an action of one part: kept and read as any,
        // where the note was founded as one action with where its store places it.
        let (list_c, _) = retitled(&mut list, "List C", &me);
        write_part(workspaces, &workspace, "list", list_c, None)
            .await
            .expect("the store keeps a change of one record");
        assert_eq!(
            title_in(workspaces, &workspace, "list").await.as_deref(),
            Some("List C")
        );
    }

    /// An action whose write of one record is refused changes neither record: the other
    /// record's change, kept first, never reaches the store.
    #[tokio::test(flavor = "current_thread")]
    async fn an_action_across_two_records_one_refused_changes_neither() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let someone_else = Actor::Member(MemberId::person("someone-else"));
        let mut plan = note(workspaces, &workspace, "plan", "Plan", &me).await;
        let mut list = note(workspaces, &workspace, "list", "List", &me).await;
        let (plan_heads, list_heads) = (
            heads(workspaces, &workspace, "plan").await,
            heads(workspaces, &workspace, "list").await,
        );
        let (plan_b, plan_at) = retitled(&mut plan, "Plan B", &me);
        // Named as someone else's: the store refuses it.
        let (list_b, list_at) = retitled(&mut list, "List B", &someone_else);
        let both = action(&workspace, [("plan", plan_at), ("list", list_at)]);

        write_part(workspaces, &workspace, "plan", plan_b, Some(&both))
            .await
            .expect("the store keeps the first record's part");
        let refused = write_part(workspaces, &workspace, "list", list_b, Some(&both)).await;
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(heads(workspaces, &workspace, "plan").await, plan_heads);
        assert_eq!(heads(workspaces, &workspace, "list").await, list_heads);
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan")
        );
        assert_eq!(
            title_in(workspaces, &workspace, "list").await.as_deref(),
            Some("List")
        );
    }

    /// A record an action founds is part of the action: one whose other record is refused leaves
    /// no such record, and one whose other record is kept founds it with that change.
    #[tokio::test(flavor = "current_thread")]
    async fn a_record_an_action_founds_is_founded_with_the_rest_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let someone_else = Actor::Member(MemberId::person("someone-else"));
        let mut plan = note(workspaces, &workspace, "plan", "Plan", &me).await;
        let founded = |title: &str| {
            let mut fresh = automerge::AutoCommit::new();
            fresh.put(automerge::ROOT, "title", title).unwrap();
            commit(&mut fresh, &typed_by(&me));
            let heads = fresh.get_heads().iter().map(|head| head.0).collect();
            (fresh.save(), heads)
        };

        // Founding one record while retitling another, which is refused.
        let (fresh, fresh_at) = founded("Fresh");
        let (plan_b, plan_at) = retitled(&mut plan.clone(), "Plan B", &someone_else);
        let refused = action(&workspace, [("fresh", fresh_at), ("plan", plan_at)]);
        write_part(workspaces, &workspace, "fresh", fresh, Some(&refused))
            .await
            .expect("the store keeps the founding part");
        assert!(
            write_part(workspaces, &workspace, "plan", plan_b, Some(&refused))
                .await
                .is_err()
        );
        assert_eq!(title_in(workspaces, &workspace, "fresh").await, None);
        assert!(heads(workspaces, &workspace, "fresh").await.is_empty());
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan")
        );

        // Founding one while retitling another, both kept.
        let (later, later_at) = founded("Later");
        let (plan_b, plan_at) = retitled(&mut plan, "Plan B", &me);
        let whole = action(&workspace, [("later", later_at), ("plan", plan_at)]);
        write_part(workspaces, &workspace, "later", later, Some(&whole))
            .await
            .expect("the store keeps the founding part");
        assert_eq!(
            title_in(workspaces, &workspace, "later").await,
            None,
            "the founded record waits for the action's other record"
        );
        write_part(workspaces, &workspace, "plan", plan_b, Some(&whole))
            .await
            .expect("the store keeps the other part");
        assert_eq!(
            title_in(workspaces, &workspace, "later").await.as_deref(),
            Some("Later")
        );
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan B")
        );

        // A plain write after it, to the record the action did not found: the action is whole
        // where the founded record's first write is all it wrote there.
        let (plan_c, _) = retitled(&mut plan, "Plan C", &me);
        write_part(workspaces, &workspace, "plan", plan_c, None)
            .await
            .expect("a write after a whole action is kept");
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan C")
        );
    }

    /// A device that stops between an action's two writes holds neither when it starts again,
    /// and one that stops after both holds both: the first write it kept waits for the second
    /// again as the device replays what it kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_stop_between_an_actions_two_records_leaves_neither_and_after_both_leaves_both() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace, device) = kitchen_kept(dir.path()).await;
        let workspaces = host.workspaces().clone();
        let me = caller_of(&workspaces, &workspace).acting().by.clone();
        let mut plan = note(&workspaces, &workspace, "plan", "Plan", &me).await;
        let mut list = note(&workspaces, &workspace, "list", "List", &me).await;
        let mut shop = note(&workspaces, &workspace, "shop", "Shop", &me).await;
        let mut chores = note(&workspaces, &workspace, "chores", "Chores", &me).await;

        // One action stops after its first write.
        let (plan_b, plan_at) = retitled(&mut plan, "Plan B", &me);
        let (_, list_at) = retitled(&mut list, "List B", &me);
        let cut = action(&workspace, [("plan", plan_at), ("list", list_at)]);
        write_part(&workspaces, &workspace, "plan", plan_b, Some(&cut))
            .await
            .unwrap();
        // Another makes both.
        let (shop_b, shop_at) = retitled(&mut shop, "Shop B", &me);
        let (chores_b, chores_at) = retitled(&mut chores, "Chores B", &me);
        let whole = action(&workspace, [("shop", shop_at), ("chores", chores_at)]);
        write_part(&workspaces, &workspace, "shop", shop_b, Some(&whole))
            .await
            .unwrap();
        write_part(&workspaces, &workspace, "chores", chores_b, Some(&whole))
            .await
            .unwrap();
        drop(workspaces);
        host.shutdown().await;

        let host = started(dir.path(), &device).await;
        let workspaces = host.workspaces();
        for (record, title) in [
            ("plan", "Plan"),
            ("list", "List"),
            ("shop", "Shop B"),
            ("chores", "Chores B"),
        ] {
            assert_eq!(
                title_in(workspaces, &workspace, record).await.as_deref(),
                Some(title),
                "{record} after the device started again"
            );
        }
    }

    /// What `record` of the notes app is titled in `workspace`'s store; `None` when the store
    /// keeps no such record.
    async fn title_in(workspaces: &Workspaces, workspace: &str, record: &str) -> Option<String> {
        use automerge::ReadDoc as _;
        let state = workspaces.workspace(workspace).await.unwrap();
        let mut hosted = state.lock().await;
        let mut store = workspaces.store_of(&mut hosted);
        store.index().get(NOTE, record)?;
        let doc = store.content_document(NOTE, record).unwrap()?;
        let title = doc
            .get(automerge::ROOT, "title")
            .unwrap()
            .and_then(|(value, _)| value.into_string().ok());
        drop(store);
        title
    }

    /// The person's agent `scout`, as it calls from `workspace`: its certificate chain says
    /// whose agent it is.
    fn scout(workspaces: &Workspaces, workspace: &str) -> Caller {
        let person = workspaces.member_identity().unwrap().cert.user_public_key;
        Caller::delegated_agent("scout", person, [7; 32])
            .in_workspace(workspace)
            .on_roster(1, person)
    }

    /// `workspace` answers what the scout does there with `answer`, as its person granted.
    async fn grant_scout(workspaces: &Workspaces, workspace: &str, answer: Answer) {
        let person = hex::encode(workspaces.member_identity().unwrap().cert.user_public_key);
        crate::workspaces::fixtures::record_grants(
            workspaces,
            workspace,
            &[Grant::new(
                "scout",
                Grantee::agent("scout", person.as_str()),
                TreePath::workspace(workspace),
                KindSet::READ_UNDOABLE,
                answer,
                Grantee::person(person),
            )],
        )
        .await;
    }

    /// Kitchen, holding a note titled "Plan", and Garage, both this device's.
    async fn two_rooms(dir: &std::path::Path) -> (TestHost, String, String) {
        let (host, kitchen_id) = kitchen(dir).await;
        let workspaces = host.workspaces();
        let garage = room(workspaces, "Garage").await;
        let me = caller_of(workspaces, &kitchen_id).acting().by.clone();
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Plan").unwrap();
        commit(&mut note, &typed_by(&me));
        write(workspaces, &kitchen_id, "plan", note.save())
            .await
            .expect("the caller's own typing founds the record");
        (host, kitchen_id, garage)
    }

    /// Narrow the note `record` of `workspace` to the reader set `readers`: a write of its
    /// placement under that set, as the store takes one, leaving what it holds as it is.
    async fn read_only_by(workspaces: &Workspaces, workspace: &str, record: &str, readers: &str) {
        let stamp = typed_by(&caller_of(workspaces, workspace).acting().by);
        crate::workspaces::fixtures::write_store(
            workspaces,
            workspace,
            NOTES,
            Command::Put {
                kind: NOTE.to_owned(),
                id: record.to_owned(),
                resource: collab_types::store::Resource {
                    readers: readers.to_owned(),
                    ..collab_types::store::Resource::default()
                },
                stamp,
            },
        )
        .await
        .expect("the note's readers narrow to the people it names");
    }

    /// A caller the note's readers leave out cannot copy it out: the call is refused as a record
    /// the store keeps none of for them, and nothing of the note arrives where they could read it.
    #[tokio::test(flavor = "current_thread")]
    async fn a_copy_its_readers_leave_out_takes_nothing_out() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);
        let (_, other) = crate::workspaces::fixtures::guest_device();
        let other = hex::encode(other.user_public_key);
        read_only_by(workspaces, &kitchen_id, "plan", &other).await;

        let refused = workspaces
            .copy_record((&kitchen_id, &garage), (NOTES, "plan", "copy-1"), &me)
            .await;
        assert_eq!(
            refused,
            Err(format!("{NOTES} keeps no record plan in {kitchen_id}")),
            "a caller the note's readers leave out is refused its copy as a record the store \
             keeps none of for them"
        );
        assert_eq!(
            title_in(workspaces, &garage, "copy-1").await,
            None,
            "nothing of the note reaches a place the caller reads"
        );
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan"),
            "the note stays where its readers read it"
        );
        host.shutdown().await;
    }

    /// A caller the note's readers leave out cannot move it out either: the call is refused as a
    /// record the store keeps none of for them, and the note stays in the workspace it was in.
    #[tokio::test(flavor = "current_thread")]
    async fn a_move_its_readers_leave_out_takes_nothing_out() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);
        let (_, other) = crate::workspaces::fixtures::guest_device();
        let other = hex::encode(other.user_public_key);
        read_only_by(workspaces, &kitchen_id, "plan", &other).await;

        let refused = workspaces
            .move_record((&kitchen_id, &garage), (NOTES, "plan", "plan"), &me)
            .await;
        assert_eq!(
            refused,
            Err(format!("{NOTES} keeps no record plan in {kitchen_id}")),
            "a caller the note's readers leave out is refused its move as a record the store \
             keeps none of for them"
        );
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan"),
            "a move that is not the caller's to make leaves the note where it was"
        );
        assert_eq!(
            title_in(workspaces, &garage, "plan").await,
            None,
            "nothing of the note reaches a place the caller reads"
        );
        host.shutdown().await;
    }

    /// A caller the note's readers leave out cannot offer it to another workspace: the ask is
    /// refused as a record the store keeps none of for them, and none is kept.
    #[tokio::test(flavor = "current_thread")]
    async fn an_offer_its_readers_leave_out_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);
        let (_, other) = crate::workspaces::fixtures::guest_device();
        let other = hex::encode(other.user_public_key);
        read_only_by(workspaces, &kitchen_id, "plan", &other).await;

        let refused = workspaces
            .offer_record(
                (&kitchen_id, &garage),
                (NOTES, "plan"),
                ("ask-1", false),
                ("Plan", "Kitchen"),
                &me,
            )
            .await;
        assert_eq!(
            refused,
            Err(format!("{NOTES} keeps no record plan in {kitchen_id}")),
            "a caller the note's readers leave out is refused its ask as a record the store \
             keeps none of for them"
        );
        assert!(
            ask_in(workspaces, &garage, "ask-1").await.is_none(),
            "no ask for the note is kept"
        );
        host.shutdown().await;
    }

    /// A caller the note's readers name can copy it out: moving or copying a record is judged by
    /// what the caller could do with it, and a reader may copy one.
    #[tokio::test(flavor = "current_thread")]
    async fn a_copy_its_readers_name_takes_the_note_out() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);
        let me_person = hex::encode(workspaces.member_identity().unwrap().cert.user_public_key);
        read_only_by(workspaces, &kitchen_id, "plan", &me_person).await;

        workspaces
            .copy_record((&kitchen_id, &garage), (NOTES, "plan", "copy-1"), &me)
            .await
            .expect("a reader copies the note out");
        assert_eq!(
            title_in(workspaces, &garage, "copy-1").await.as_deref(),
            Some("Plan"),
            "the reader's copy arrives whole"
        );
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan"),
            "the original stays where it was"
        );
        host.shutdown().await;
    }

    /// A person moving a note between their workspaces: it arrives holding what it held, and
    /// leaves the workspace it was in.
    #[tokio::test(flavor = "current_thread")]
    async fn a_moved_record_arrives_whole_and_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);

        workspaces
            .move_record((&kitchen_id, &garage), (NOTES, "plan", "plan"), &me)
            .await
            .expect("the move is made");
        assert_eq!(
            title_in(workspaces, &garage, "plan").await.as_deref(),
            Some("Plan")
        );
        assert_eq!(title_in(workspaces, &kitchen_id, "plan").await, None);
    }

    /// A move the workspace it arrives in refuses (the person's agent may not move notes there)
    /// writes nothing in either.
    #[tokio::test(flavor = "current_thread")]
    async fn a_move_its_destination_refuses_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let scout = scout(workspaces, &kitchen_id);
        grant_scout(workspaces, &kitchen_id, Answer::Allow).await;
        grant_scout(workspaces, &garage, Answer::Deny).await;

        let refused = workspaces
            .move_record((&kitchen_id, &garage), (NOTES, "plan", "plan"), &scout)
            .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("refuses the record arriving")),
            "{refused:?}"
        );
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan")
        );
        assert_eq!(title_in(workspaces, &garage, "plan").await, None);
    }

    /// A move the workspace it leaves refuses (the person's agent may not move notes out of it)
    /// writes nothing in either.
    #[tokio::test(flavor = "current_thread")]
    async fn a_move_its_source_refuses_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let scout = scout(workspaces, &kitchen_id);
        grant_scout(workspaces, &kitchen_id, Answer::Deny).await;
        grant_scout(workspaces, &garage, Answer::Allow).await;

        let refused = workspaces
            .move_record((&kitchen_id, &garage), (NOTES, "plan", "plan"), &scout)
            .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("refuses the record leaving")),
            "{refused:?}"
        );
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan")
        );
        assert_eq!(title_in(workspaces, &garage, "plan").await, None);
    }

    /// A copy of a note arrives holding what it held and leaves the original where it was; an
    /// untouched copy can be taken back, and once anyone writes it, it is theirs and stays.
    #[tokio::test(flavor = "current_thread")]
    async fn a_copied_record_arrives_whole_stays_and_is_withdrawn_only_untouched() {
        use automerge::ReadDoc as _;
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);

        workspaces
            .copy_record((&kitchen_id, &garage), (NOTES, "plan", "copy-1"), &me)
            .await
            .expect("the copy is made");
        assert_eq!(
            title_in(workspaces, &garage, "copy-1").await.as_deref(),
            Some("Plan")
        );
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan"),
            "the original stays where it was"
        );

        workspaces
            .withdraw_copy(&garage, (NOTES, "copy-1"), &me)
            .await
            .expect("an untouched copy is taken back");
        assert_eq!(title_in(workspaces, &garage, "copy-1").await, None);
        assert_eq!(
            title_in(workspaces, &kitchen_id, "plan").await.as_deref(),
            Some("Plan")
        );

        workspaces
            .copy_record((&kitchen_id, &garage), (NOTES, "plan", "copy-2"), &me)
            .await
            .expect("a second copy is made");
        let held = {
            let state = workspaces.workspace(&garage).await.unwrap();
            let mut hosted = state.lock().await;
            let mut store = workspaces.store_of(&mut hosted);
            store
                .content_document(NOTE, "copy-2")
                .unwrap()
                .unwrap()
                .save()
        };
        let mut edited = automerge::AutoCommit::load(&held).unwrap();
        edited.put(automerge::ROOT, "title", "Plan B").unwrap();
        commit(&mut edited, &typed_by(&me.acting().by));
        write(workspaces, &garage, "copy-2", edited.save())
            .await
            .expect("the person writes the copy");
        let refused = workspaces
            .withdraw_copy(&garage, (NOTES, "copy-2"), &me)
            .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("since it was copied")),
            "{refused:?}"
        );
        let state = workspaces.workspace(&garage).await.unwrap();
        let mut hosted = state.lock().await;
        let title = workspaces
            .store_of(&mut hosted)
            .content_document(NOTE, "copy-2")
            .unwrap()
            .and_then(|doc| {
                doc.get(automerge::ROOT, "title")
                    .unwrap()
                    .and_then(|(value, _)| value.into_string().ok())
            });
        assert_eq!(title.as_deref(), Some("Plan B"), "a written copy stays");
    }

    /// A copied record starts from the founding every holder derives of it in the workspace it
    /// goes to: the change every device makes for the record there is part of the copy's content,
    /// and the list it keeps its items in is the one every holder opens. A copy founded without
    /// it holds two lists side by side at the same field, and a member opening it reads the one
    /// its own founding made: the copy looks empty to them.
    #[tokio::test(flavor = "current_thread")]
    async fn a_copied_record_starts_from_the_founding_every_holder_derives_there() {
        use automerge::ReadDoc as _;
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &kitchen_id);
        write(
            workspaces,
            &kitchen_id,
            "groceries",
            first_item(
                (&kitchen_id, "groceries"),
                "laptop",
                "Milk",
                &me.acting().by,
            ),
        )
        .await
        .expect("the note is founded on the list every holder derives");

        workspaces
            .copy_record((&kitchen_id, &garage), (NOTES, "groceries", "copy-1"), &me)
            .await
            .expect("the copy is made");

        let (founding, held) = {
            let state = workspaces.workspace(&garage).await.unwrap();
            let mut hosted = state.lock().await;
            let mut store = workspaces.store_of(&mut hosted);
            let founding = store
                .founding(NOTE, "copy-1")
                .expect("the note's founding derives")
                .expect("the notes app declares the note's type");
            let held = store
                .content_document(NOTE, "copy-1")
                .expect("the copy reads here")
                .expect("the copy is held")
                .clone();
            drop(store);
            (founding, held)
        };
        assert!(!founding.is_empty(), "the note's kind founds with a change");
        for change in founding {
            assert!(
                held.get_change_by_hash(&change.hash()).is_some(),
                "the copy starts from the founding every holder derives in Garage"
            );
        }
        assert_eq!(
            items_in(workspaces, &garage, "copy-1").await,
            ["Milk"],
            "the copy keeps what the note held"
        );
    }

    /// A copy the workspace it leaves refuses (the person's agent may not move notes out of it)
    /// writes nothing: a copy takes out no more than a move would.
    #[tokio::test(flavor = "current_thread")]
    async fn a_copy_its_source_refuses_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (host, kitchen_id, garage) = Box::pin(two_rooms(dir.path())).await;
        let workspaces = host.workspaces();
        let scout = scout(workspaces, &kitchen_id);
        grant_scout(workspaces, &kitchen_id, Answer::Deny).await;
        grant_scout(workspaces, &garage, Answer::Allow).await;

        let refused = workspaces
            .copy_record((&kitchen_id, &garage), (NOTES, "plan", "plan"), &scout)
            .await;
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(title_in(workspaces, &garage, "plan").await, None);
    }

    /// The owner's device holding Kitchen, with the note "plan" in it, and Garage; and the
    /// device of Bo, who edits Kitchen and may only read Garage, holding both. Each device writes
    /// as its own person, as every device does.
    async fn bo_and_two_rooms(
        dirs: (&std::path::Path, &std::path::Path),
    ) -> (TestHost, TestHost, String, String) {
        use crate::workspaces::fixtures::{group_keys, invitation_as, laptop, member_service};
        use tilo_server_protocol::workspaces::Role;
        let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
        let owner = started(dirs.0, &(key, cert.clone(), group_keys())).await;
        let workspaces = owner.workspaces();
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap();
        let kitchen = room(workspaces, "Kitchen").await;
        let garage = room(workspaces, "Garage").await;
        let me = caller_of(workspaces, &kitchen).acting().by.clone();
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Plan").unwrap();
        commit(&mut note, &typed_by(&me));
        write(workspaces, &kitchen, "plan", note.save())
            .await
            .expect("the owner writes the note");
        crate::resource_actions::register(workspaces);

        let device = laptop(61);
        let invitations = [
            invitation_as(&owner, &cert, &kitchen, 61, &device.1, Role::Editor).await,
            invitation_as(&owner, &cert, &garage, 62, &device.1, Role::Viewer).await,
        ];
        let bo = member_service(dirs.1, device).await;
        crate::workspaces::keep_surface(
            &bo.workspaces().inner.host.surfaces,
            NOTES,
            SURFACE.as_bytes(),
        )
        .unwrap();
        crate::resource_actions::register(bo.workspaces());
        for invitation in invitations {
            let joined = bo
                .workspaces()
                .join_member(&invitation)
                .await
                .expect("Bo takes the workspace in");
            let mut caught_up = bo
                .workspaces()
                .member_caught_up(joined)
                .expect("the copy is linked to the owner's device");
            tilo_test_env::within("Bo's copy catches up", async {
                caught_up
                    .wait_for(|caught_up| *caught_up)
                    .await
                    .expect("the copy's link stays open");
            })
            .await;
        }
        reaches(bo.workspaces(), "Bo's device holds the note", |held| {
            let kitchen = kitchen.clone();
            async move { title_in(&held, &kitchen, "plan").await.is_some() }
        })
        .await;
        (owner, bo, kitchen, garage)
    }

    /// Wait until `done` says `workspaces` reads what it waits for.
    async fn reaches<F, D>(workspaces: &Workspaces, what: &str, done: D)
    where
        D: Fn(Workspaces) -> F + Send + Sync,
        F: std::future::Future<Output = bool> + Send,
    {
        tilo_test_env::within(what, async {
            while !done(workspaces.clone()).await {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;
    }

    /// The ask `offer` in `workspace`'s record of asks, as `workspaces` holds it.
    async fn ask_in(
        workspaces: &Workspaces,
        workspace: &str,
        offer: &str,
    ) -> Option<crate::workspaces::record_offers::RecordOffer> {
        use crate::workspaces::record_offers::{APP, RecordOffers, record};
        crate::workspaces::person_workspace::read_on::<RecordOffers>(
            workspaces,
            workspace,
            (APP, &record()),
        )
        .await
        .ok()?
        .offers
        .get(offer)
        .cloned()
    }

    /// Wait until `workspaces` reads the ask `offer` of `workspace` as `done` says.
    async fn ask_reaches(
        workspaces: &Workspaces,
        (workspace, offer): (&str, &str),
        what: &str,
        done: fn(Option<&crate::workspaces::record_offers::RecordOffer>) -> bool,
    ) {
        reaches(workspaces, what, |held| {
            let (workspace, offer) = (workspace.to_owned(), offer.to_owned());
            async move { done(ask_in(&held, &workspace, &offer).await.as_ref()) }
        })
        .await;
    }

    /// How the device's own person's call of the record of asks' action `action` with
    /// `arguments` ended in `workspace`.
    async fn on_asks(
        workspaces: &Workspaces,
        workspace: &str,
        action: &str,
        arguments: &serde_json::Value,
    ) -> tilo_actions::remote::ReceiptStatus {
        use crate::workspaces::record_offers::{APP, KIND};
        let request = tilo_actions::remote::InvokeRequest::plain(
            tilo_actions::remote::RemoteActionTarget {
                provider: APP.to_owned(),
                address: tilo_actions::ActionAddress::new(KIND, action),
            },
            arguments.as_object().cloned().unwrap(),
        );
        workspaces
            .providers()
            .invoke(&caller_of(workspaces, workspace), request)
            .expect("the device applies the record of asks' actions")
            .await
            .expect("the action answers")
            .expect("the action was taken")
            .status
    }

    /// Bo may only read Garage, so a move of Kitchen's note there is refused him; he asks
    /// instead, from his own device. He cannot take his own ask in; the owner does, on theirs, as
    /// their own write, and the note leaves Kitchen once Bo's device holds what was taken in and
    /// he takes the answered ask out.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[expect(
        clippy::too_many_lines,
        reason = "one ask's whole way, across both devices"
    )]
    async fn an_ask_a_reader_makes_is_taken_in_by_a_writer_and_the_move_leaves_once_settled() {
        use crate::workspaces::record_offers::{ACCEPTED, ASKED};
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (owner, bo, kitchen, garage) =
            Box::pin(bo_and_two_rooms((dirs.0.path(), dirs.1.path()))).await;
        let (mine, his) = (owner.workspaces(), bo.workspaces());

        let refused = his
            .move_record(
                (&kitchen, &garage),
                (NOTES, "plan", "plan"),
                &caller_of(his, &kitchen),
            )
            .await;
        assert!(refused.is_err(), "a reader moves nothing in: {refused:?}");
        his.offer_record(
            (&kitchen, &garage),
            (NOTES, "plan"),
            ("ask-1", false),
            ("Plan", "Kitchen"),
            &caller_of(his, &kitchen),
        )
        .await
        .expect("a reader asks");
        ask_reaches(
            mine,
            (&garage, "ask-1"),
            "the ask reaches the owner",
            |ask| ask.is_some(),
        )
        .await;
        let asked = ask_in(mine, &garage, "ask-1").await.unwrap();
        assert_eq!(
            (asked.state.0.as_str(), asked.title.0.as_str(), asked.keep),
            (ASKED, "Plan", false)
        );

        let own = his
            .accept_offer(&garage, "ask-1", &caller_of(his, &garage))
            .await;
        assert!(
            own.as_ref()
                .is_err_and(|error| error.contains("does not let you answer")),
            "a reader takes nothing in: {own:?}"
        );
        assert!(ask_in(his, &garage, "ask-1").await.unwrap().waits());

        let founded = mine
            .accept_offer(&garage, "ask-1", &caller_of(mine, &garage))
            .await
            .expect("the owner takes it in");
        assert_eq!(
            title_in(mine, &garage, &founded).await.as_deref(),
            Some("Plan"),
            "the note arrives whole"
        );
        let answered = ask_in(mine, &garage, "ask-1").await.unwrap();
        assert_eq!(
            (answered.state.0.as_str(), answered.founded.0.as_str()),
            (ACCEPTED, founded.as_str())
        );
        assert!(answered.content.0.is_empty(), "the answer keeps no copy");
        assert_eq!(
            title_in(mine, &kitchen, "plan").await.as_deref(),
            Some("Plan"),
            "it leaves Kitchen only once Bo takes the answer"
        );

        let theirs = mine
            .settle_offer(&garage, "ask-1", &caller_of(mine, &garage))
            .await;
        assert!(theirs.is_err(), "only Bo takes his ask out: {theirs:?}");
        ask_reaches(his, (&garage, "ask-1"), "Bo reads the answer", |ask| {
            ask.is_some_and(|ask| ask.state.0 == ACCEPTED)
        })
        .await;
        let settled =
            tilo_test_env::within("Bo takes the answer once the note reached him", async {
                loop {
                    match his
                        .settle_offer(&garage, "ask-1", &caller_of(his, &garage))
                        .await
                    {
                        Ok(()) => return,
                        Err(error) if error.contains("has not reached this device") => {
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                        Err(error) => panic!("Bo takes the answered ask out: {error}"),
                    }
                }
            });
        settled.await;
        assert_eq!(title_in(his, &kitchen, "plan").await, None);
        reaches(mine, "the note leaves Kitchen", |held| {
            let kitchen = kitchen.clone();
            async move { title_in(&held, &kitchen, "plan").await.is_none() }
        })
        .await;
        assert_eq!(
            title_in(mine, &garage, &founded).await.as_deref(),
            Some("Plan")
        );
        ask_reaches(mine, (&garage, "ask-1"), "the ask is taken out", |ask| {
            ask.is_none()
        })
        .await;
    }

    /// An ask the owner turns down says why to whoever made it and leaves the note where it was;
    /// one taken back is taken back by its asker alone, and nobody takes it in after.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_ask_turned_down_says_why_and_one_taken_back_is_taken_in_by_nobody() {
        use crate::workspaces::record_offers::{DECLINED, WITHDRAWN};
        use tilo_actions::remote::ReceiptStatus;
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (owner, bo, kitchen, garage) =
            Box::pin(bo_and_two_rooms((dirs.0.path(), dirs.1.path()))).await;
        let (mine, his) = (owner.workspaces(), bo.workspaces());
        let ask = |offer: &'static str| {
            let (kitchen, garage) = (kitchen.clone(), garage.clone());
            async move {
                his.offer_record(
                    (&kitchen, &garage),
                    (NOTES, "plan"),
                    (offer, true),
                    ("Plan", "Kitchen"),
                    &caller_of(his, &kitchen),
                )
                .await
                .expect("a reader asks");
                ask_reaches(mine, (&garage, offer), "the ask reaches the owner", |ask| {
                    ask.is_some()
                })
                .await;
            }
        };

        ask("ask-2").await;
        let declined = on_asks(
            mine,
            &garage,
            "answer-offer",
            &serde_json::json!({"id": "ask-2", "accepted": false, "founded": "", "reason": "Not here"}),
        )
        .await;
        assert!(
            matches!(declined, ReceiptStatus::Completed { .. }),
            "{declined:?}"
        );
        ask_reaches(his, (&garage, "ask-2"), "Bo reads the answer", |ask| {
            ask.is_some_and(|ask| ask.state.0 == DECLINED && ask.reason.0 == "Not here")
        })
        .await;
        his.settle_offer(&garage, "ask-2", &caller_of(his, &garage))
            .await
            .expect("Bo takes the answer");
        assert!(ask_in(his, &garage, "ask-2").await.is_none());
        assert_eq!(
            title_in(his, &kitchen, "plan").await.as_deref(),
            Some("Plan"),
            "a note turned down stays where it was"
        );

        ask("ask-3").await;
        let theirs = on_asks(
            mine,
            &garage,
            "withdraw-offer",
            &serde_json::json!({"id": "ask-3"}),
        )
        .await;
        assert!(
            !matches!(theirs, ReceiptStatus::Completed { .. }),
            "only Bo takes his ask back: {theirs:?}"
        );
        let withdrawn = on_asks(
            his,
            &garage,
            "withdraw-offer",
            &serde_json::json!({"id": "ask-3"}),
        )
        .await;
        assert!(
            matches!(withdrawn, ReceiptStatus::Completed { .. }),
            "{withdrawn:?}"
        );
        ask_reaches(
            mine,
            (&garage, "ask-3"),
            "the owner reads it taken back",
            |ask| ask.is_some_and(|ask| ask.state.0 == WITHDRAWN),
        )
        .await;
        let late = mine
            .accept_offer(&garage, "ask-3", &caller_of(mine, &garage))
            .await;
        assert!(
            late.as_ref()
                .is_err_and(|error| error.contains("taken back")),
            "{late:?}"
        );
    }

    /// The items `record` of the notes app keeps in `workspace`'s store, in order.
    async fn items_in(workspaces: &Workspaces, workspace: &str, record: &str) -> Vec<String> {
        use automerge::ReadDoc as _;
        let state = workspaces.workspace(workspace).await.unwrap();
        let mut hosted = state.lock().await;
        let mut store = workspaces.store_of(&mut hosted);
        let Some(doc) = store.content_document(NOTE, record).unwrap() else {
            return Vec::new();
        };
        let Some((_, items)) = doc.get(automerge::ROOT, "items").unwrap() else {
            return Vec::new();
        };
        let kept = (0..doc.length(&items))
            .filter_map(|at| doc.get(&items, at).unwrap())
            .filter_map(|(value, _)| value.into_string().ok())
            .collect();
        drop(store);
        kept
    }

    /// The founding every holder derives of the note `record` in `workspace`: its `items` list.
    fn derived(workspace: &str, record: &str) -> automerge::Change {
        tilo_resource::founding::structure(
            tilo_resource::founding::Scope {
                workspace,
                kind: NOTE,
                id: record,
            },
            &[("items".to_owned(), automerge::ObjType::List)],
        )
        .expect("a note founds with its list")
    }

    /// A device's first item of `record` in `workspace`, written on the derived founding as
    /// `writer` types it.
    fn first_item(
        (workspace, record): (&str, &str),
        writer: &str,
        item: &str,
        by: &Actor,
    ) -> Vec<u8> {
        use automerge::ReadDoc as _;
        use tilo_automerge::ApplyIncoming as _;
        let mut note =
            automerge::AutoCommit::new().with_actor(automerge::ActorId::from(writer.as_bytes()));
        note.apply_incoming([derived(workspace, record)]).unwrap();
        let (_, items) = note.get(automerge::ROOT, "items").unwrap().unwrap();
        note.insert(&items, 0, item).unwrap();
        commit(&mut note, &typed_by(by));
        note.save()
    }

    /// Two devices making the same note before they sync each found it on the one derived
    /// founding, so the first item each adds lands in the same list and both are kept.
    #[tokio::test(flavor = "current_thread")]
    async fn two_devices_founding_one_record_at_once_both_keep_their_first_items() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();

        let laptop = first_item((&workspace, "groceries"), "laptop", "Milk", &me);
        let phone = first_item((&workspace, "groceries"), "phone", "Bread", &me);
        write(workspaces, &workspace, "groceries", laptop)
            .await
            .expect("the laptop founds the note");
        write(workspaces, &workspace, "groceries", phone)
            .await
            .expect("the phone's founding is the one already kept");

        let mut items = items_in(workspaces, &workspace, "groceries").await;
        items.sort();
        assert_eq!(items, ["Bread", "Milk"]);
    }

    /// A record of a kind that keeps nothing in a container is founded all the same, by a change
    /// that holds nothing: every device derives the one change, the store keeps it and reads the
    /// record back at it, and a second device founding the record at once adds nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_record_keeping_no_container_is_founded_kept_and_read_back_alike() {
        use tilo_automerge::ApplyIncoming as _;
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let founded_on = |writer: &str| {
            let mut tag = automerge::AutoCommit::new()
                .with_actor(automerge::ActorId::from(writer.as_bytes()));
            let scope = tilo_resource::founding::Scope {
                workspace: &workspace,
                kind: TAG,
                id: "errands",
            };
            tag.apply_incoming([tilo_resource::founding::structure(scope, &[]).unwrap()])
                .unwrap();
            tag
        };
        let (mut laptop, mut phone) = (founded_on("laptop"), founded_on("phone"));
        let founding = laptop.get_heads();
        assert_eq!(founding.len(), 1, "the record is founded with one change");
        assert_eq!(
            phone.get_heads(),
            founding,
            "both devices derive the one founding"
        );

        write_of(
            workspaces,
            &workspace,
            (TAG, "errands"),
            laptop.save(),
            None,
        )
        .await
        .expect("the laptop founds the tag");
        write_of(workspaces, &workspace, (TAG, "errands"), phone.save(), None)
            .await
            .expect("the phone's founding is the one already kept");
        assert_eq!(
            heads_of(workspaces, &workspace, (TAG, "errands")).await,
            [founding[0].to_string()],
            "the store reads the record back at its founding"
        );
    }

    /// A founding under the derived actor that holds more than its kind's containers is not the
    /// one every holder makes: the store refuses it and keeps nothing of the record.
    #[tokio::test(flavor = "current_thread")]
    async fn a_forged_founding_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();

        let mut forged = automerge::AutoCommit::new().with_actor(
            tilo_resource::founding::Scope {
                workspace: &workspace,
                kind: NOTE,
                id: "forged",
            }
            .founding_actor(),
        );
        forged
            .put_object(automerge::ROOT, "items", automerge::ObjType::List)
            .unwrap();
        forged.put(automerge::ROOT, "title", "Planted").unwrap();
        forged.commit_with(
            CommitOptions::default()
                .with_message(tilo_actions::FrameworkChange::Genesis.change_message())
                .with_time(0),
        );
        // The window's own typing follows it, as a real founding's does.
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let mut typed = forged
            .fork()
            .with_actor(automerge::ActorId::from(b"window".as_slice()));
        typed.put(automerge::ROOT, "title", "Mine").unwrap();
        commit(&mut typed, &typed_by(&me));
        let refused = write(workspaces, &workspace, "forged", typed.save()).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("not the one its kind derives")),
            "{refused:?}"
        );
        assert!(heads(workspaces, &workspace, "forged").await.is_empty());
    }
    /// The notes app's own reader: what its binary answers search about a note, a title it
    /// computes from what the note holds.
    struct NoteReader;

    impl RecordReader for NoteReader {
        fn entries(
            &self,
            _: &str,
            _: &str,
            doc: &[u8],
        ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, Unread> {
            use automerge::ReadDoc as _;
            let doc = automerge::AutoCommit::load(doc)
                .map_err(|error| Unread::Refused(error.to_string()))?;
            let title = doc
                .get(automerge::ROOT, "title")
                .ok()
                .flatten()
                .and_then(|(value, _)| value.into_string().ok())
                .unwrap_or_default();
            Ok(vec![tilo_resource::search_index::IndexEntry {
                key: "note".to_owned(),
                resource: "note".to_owned(),
                title: format!("Note: {title}"),
                ..tilo_resource::search_index::IndexEntry::default()
            }])
        }
    }

    /// The workspaces' stores as the device's search reads them: every app's records, the
    /// system's own kinds included, through the one read path the daemon uses
    /// (`InstalledPackages`).
    struct Stores(Workspaces);

    impl StoreReader for Stores {
        fn workspaces(&self) -> Vec<String> {
            self.0.stored_workspaces()
        }

        fn records(&self, workspace: &str) -> Result<Vec<(String, String)>, String> {
            self.0.stored_records(workspace)
        }

        fn record(
            &self,
            workspace: &str,
            app: &str,
            record: &str,
        ) -> Result<Option<Vec<u8>>, String> {
            self.0.stored_record(workspace, app, record)
        }

        /// The system's own kinds are read here, in the store; an app's own are its binary's to
        /// read, and no test app answers as one.
        fn reads(&self, app: &str) -> bool {
            self.0.reads_record_here(app)
        }

        fn entries(
            &self,
            workspace: &str,
            app: &str,
            record: &str,
        ) -> Result<Vec<tilo_resource::search_index::IndexEntry>, String> {
            let person = hex::encode(self.0.device_cert().user_public_key);
            self.0
                .record_entries_of(workspace, app, record, None, &person)
        }
    }

    /// What a person searching for `query` finds, once the index answers `expected`.
    async fn found_once(search: &IndexSearch, query: &str, expected: &[&str]) -> Vec<String> {
        let started = std::time::Instant::now();
        loop {
            let found: Vec<String> = search
                .found(&Caller::local_person("ada"), query, &Within::default())
                .into_iter()
                .map(|found| found.label)
                .collect();
            if found == expected || started.elapsed() > std::time::Duration::from_secs(20) {
                return found;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// Contacts keeps the workspace's directory, a record the system reads for search, beside its
    /// own people: a document of its people is no system record, and is left to Contacts' own
    /// reader rather than refused, so they are found.
    #[tokio::test(flavor = "current_thread")]
    async fn an_apps_own_document_beside_a_system_record_is_read_as_the_apps() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let contacts = tilo_app_id::apps::CONTACTS;
        assert!(
            crate::workspaces::system_records::keeps(contacts),
            "the workspace's directory is a system record Contacts keeps"
        );
        let read = host.workspaces().system_record_entries(
            &workspace,
            contacts,
            "*/tl.so.tilo.contacts.People#0",
        );
        assert!(
            matches!(read, Ok(None)),
            "Contacts' people are Contacts' to read: {read:?}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_first_read_ends_when_the_copy_is_withdrawn() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        // Hold back only publication. The actual workspace and its store remain resident.
        workspaces.inner.readings.forget(&workspace);
        let first = workspaces.reading_now(&workspace);
        tokio::pin!(first);
        tokio::select! {
            biased;
            _ = &mut first => panic!("a pending reading answered before publication"),
            () = std::future::ready(()) => {}
        }
        workspaces.release(&workspace).await.unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(2), first)
                .await
                .expect("withdrawal must wake the pending reader")
                .is_err()
        );
    }

    // The test pauses only the reading registry. Wait until the index worker
    // has subscribed, without assuming when it will be scheduled.
    async fn waiting_reader(workspaces: &Workspaces, before: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while workspaces.stops_watched() <= before {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("reader subscribed before publication");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_withdrawn_copy_does_not_block_another_workspaces_search() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let other = room(workspaces, "Garden").await;
        let caller = caller_of(workspaces, &other);
        workspaces.inner.readings.forget(&workspace);
        let before = workspaces.stops_watched();
        let (records, search) = indexed(workspaces);
        records.changed(&workspace, NOTES, "note");
        waiting_reader(workspaces, before).await;
        workspaces.release(&workspace).await.unwrap();

        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Cilantro").unwrap();
        commit(&mut note, &typed_by(&caller.acting().by));
        write(workspaces, &other, "note", note.save())
            .await
            .unwrap();
        records.changed(&other, NOTES, "note");
        let hit = only(found(&search, &caller, "cilantro").await);
        assert_eq!(hit.label, "Note: Cilantro");
        assert!(records.failed_reads() > 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_first_sweep_waits_for_the_reading_or_stop() {
        use tilo_lock::MutexRecover as _;

        let dir = tempfile::tempdir().unwrap();
        let (host, _) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let (done, installed) = tokio::sync::oneshot::channel();
        *workspaces.inner.creating.founding_done.lock_recover() = Some(done);
        let workspace = room(workspaces, "Pantry").await;
        tilo_test_env::within("the founding install finishes", installed)
            .await
            .unwrap();
        let state = workspaces.workspace(&workspace).await.unwrap();
        // This workspace has no notes, but founding can create system rows.
        let mut baseline = workspaces.stored_records(&workspace).unwrap();
        baseline.sort();
        assert!(!baseline.iter().any(|(app, _)| app == NOTES));
        for stop in [false, true] {
            workspaces.inner.readings.forget(&workspace);
            let before = workspaces.stops_watched();
            let copies = workspaces.clone();
            let name = workspace.clone();
            let sweep = tokio::task::spawn_blocking(move || copies.stored_records(&name));
            waiting_reader(workspaces, before).await;
            assert!(!sweep.is_finished());
            if stop {
                workspaces.stop();
            } else {
                workspaces.keep_reading(&state).await;
            }
            let answer = tokio::time::timeout(std::time::Duration::from_secs(2), sweep)
                .await
                .expect("the sweep terminates")
                .unwrap();
            if stop {
                assert!(answer.is_err());
            } else {
                let mut records = answer.unwrap();
                records.sort();
                assert_eq!(records, baseline);
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_pending_lookup_does_not_follow_a_reopened_copy() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let person = hex::encode(workspaces.member_identity().unwrap().cert.user_public_key);
        let record = workspaces.record_to_read(&workspace, "so.tilo.notes", &person);
        let held = || tilo_resource_store::Port::held(&record, "*/root-book#0");
        assert!(workspaces.policy_now(&workspace).is_some());
        assert_eq!(held(), Some(Vec::new()));
        let mounted = workspaces.search_copies();
        assert!(mounted.contains_key(&workspace));
        workspaces.inner.readings.forget(&workspace);
        assert!(held().is_none());
        assert!(!workspaces.search_copies().contains_key(&workspace));
        let first = workspaces.reading_now(&workspace);
        tokio::pin!(first);
        tokio::select! {
            biased;
            _ = &mut first => panic!("a pending reading answered before publication"),
            () = std::future::ready(()) => {}
        }
        workspaces.release(&workspace).await.unwrap();
        let path = workspaces.inner.dir.join(format!("{workspace}.workspace"));
        let reopened =
            crate::workspaces::HostedWorkspace::open(path, workspaces.device_keys().as_ref())
                .unwrap();
        Box::pin(crate::workspaces::servers::keeping::serve_released(
            workspaces, &workspace, reopened,
        ))
        .await
        .unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(2), first)
                .await
                .unwrap()
                .is_err()
        );
        assert!(workspaces.reading_now(&workspace).await.is_ok());
        assert_eq!(held(), Some(Vec::new()));
        let next = workspaces.search_copies();
        assert!(next.contains_key(&workspace) && next.get(&workspace) != mounted.get(&workspace));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_retained_row_resolves_on_the_first_reading() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Basil").unwrap();
        commit(&mut note, &typed_by(&me));
        write(workspaces, &workspace, "plan", note.save())
            .await
            .unwrap();
        let content = workspaces
            .reading_now(&workspace)
            .await
            .unwrap()
            .store()
            .content_doc(NOTE, "plan")
            .unwrap();
        let row = held_in(workspaces, &workspace, NOTE, "plan").await.unwrap();
        let state = workspaces.workspace(&workspace).await.unwrap();
        workspaces.inner.readings.forget(&workspace);
        let before = workspaces.stops_watched();
        let copies = workspaces.clone();
        let name = workspace.clone();
        let owner = tokio::task::spawn_blocking(move || {
            copies.search_content_owner(&name, NOTES, &content)
        });
        waiting_reader(workspaces, before).await;
        assert!(!owner.is_finished());
        workspaces.keep_reading(&state).await;
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), owner)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap(), Some(row));
    }

    /// A Rust app's record is found by the title its own reader computes from what the store
    /// holds, once a window's write lands; renamed, it is found by its new title alone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_record_is_found_by_its_computed_title_after_a_write_and_a_rename() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let me = caller_of(workspaces, &workspace).acting().by.clone();
        let content = std::sync::Arc::new(AppContentIndex::in_memory());
        let records = RecordIndex::start(
            std::sync::Arc::new(NoteReader),
            std::sync::Arc::new(Stores(workspaces.clone())),
            std::sync::Arc::clone(&content),
        );
        let search = IndexSearch::new(content, deciding(|_, _| true));
        let mut writes = workspaces.document_writes();
        // Search is told of every document a write lands in, as the device's daemon tells it.
        let mut follow = || {
            let mut told = 0;
            while let Ok(write) = writes.try_recv() {
                records.changed(&write.workspace, &write.app, &write.record);
                told += 1;
            }
            assert!(told > 0, "the write is told to search");
        };

        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Groceries").unwrap();
        commit(&mut note, &typed_by(&me));
        write(workspaces, &workspace, "plan", note.save())
            .await
            .expect("the window's typing founds the note");
        follow();
        assert_eq!(
            found_once(&search, "groceries", &["Note: Groceries"]).await,
            ["Note: Groceries"]
        );

        // The content notification must refresh the same slot as the row write.
        let reading = workspaces.reading_now(&workspace).await.unwrap();
        let content = reading.store().content_doc(NOTE, "plan").unwrap();
        let row = held_in(workspaces, &workspace, NOTE, "plan").await.unwrap();
        assert_eq!(
            workspaces
                .search_content_owner(&workspace, NOTES, &content)
                .unwrap(),
            Some(row)
        );
        assert!(
            workspaces
                .search_content_owner("missing", NOTES, &content)
                .is_err()
        );
        assert!(
            workspaces
                .search_content_owner(&workspace, "so.tilo.tasks", &content)
                .unwrap()
                .is_none()
        );
        let other = format!("other/{}", content.split_once('/').unwrap().1);
        assert!(
            workspaces
                .search_content_owner(&workspace, NOTES, &other)
                .unwrap()
                .is_none()
        );

        let before = note.get_heads();
        note.put(automerge::ROOT, "title", "Hardware").unwrap();
        commit(&mut note, &typed_by(&me));
        write(workspaces, &workspace, "plan", note.save_after(&before))
            .await
            .expect("the rename is kept");
        follow();
        assert_eq!(
            found_once(&search, "hardware", &["Note: Hardware"]).await,
            ["Note: Hardware"]
        );
        assert!(
            found_once(&search, "groceries", &[]).await.is_empty(),
            "the old title is gone from search"
        );
    }

    /// The platform's record of a person's own state of an app: a kind only its author reads, as
    /// every app's package ships it.
    const PERSONAL: &str = "tilolang.personal";
    const PERSONAL_SURFACE: &str = "{\"format\":2,\"resources\":[{\"fields\":[],\"kind\":\"tilolang.personal\",\"label\":\"Your place in the app\",\"readers\":{\"author\":{}},\"verbs\":[{\"id\":\"view-state\",\"kind\":\"undoable\",\"label\":\"Keep a view's state\",\"params\":[]},{\"id\":\"seen\",\"kind\":\"undoable\",\"label\":\"Keep what is seen\",\"params\":[]},{\"id\":\"seen-runs\",\"kind\":\"undoable\",\"label\":\"Keep reviewed runs\",\"params\":[]}],\"version\":1}]}";

    /// The stamp of a write `app`'s own process makes for `person`, as the runtime writes one:
    /// the app is the invoker, and the person the one it acted for. `of` is the person it names,
    /// which may be someone else.
    fn app_for(app: &str, of: &str) -> Stamp {
        Stamp {
            invoked: String::new(),
            verb: "view-state".to_owned(),
            invoker: Stamp::by(&Actor::App(app.into())),
            acted_for: Some(of.to_owned()),
            invocation: uuid::Uuid::new_v4().to_string(),
            ..Stamp::default()
        }
    }

    /// `person`'s own state of `app` as the app's process keeps it: the record made, readable by
    /// them alone, and one place kept in its content, both the app's writes for them.
    fn personal_kept(app: &str, person: &str) -> Command {
        let id = format!("{app}@{}", person.to_ascii_lowercase());
        let stamp = app_for(app, person);
        Command::Batch(vec![
            Command::Put {
                kind: PERSONAL.to_owned(),
                id: id.clone(),
                // Its readers are its author's alone, as its kind says.
                resource: collab_types::store::Resource::default(),
                stamp: stamp.clone(),
            },
            Command::Edit {
                kind: PERSONAL.to_owned(),
                id,
                edits: vec![Edit::MapPut {
                    field: "views".to_owned(),
                    key: "[\"1/tasks\",\"place\"]".to_owned(),
                    value: serde_json::json!("today"),
                }],
                stamp,
            },
        ])
    }

    /// The app whose own process writes, and one whose kind it does not declare.
    const APP: &str = "so.tilo.tube";
    const OTHER_APP: &str = "so.tilo.chat";
    const OTHER_SURFACE: &str = "{\"format\":2,\"resources\":[{\"fields\":[{\"path\":\"body\",\"type\":\"text\"}],\"kind\":\"test.chat.message\",\"label\":\"Message\",\"readers\":{\"author\":{}},\"verbs\":[{\"id\":\"type\",\"kind\":\"undoable\"}],\"version\":1}]}";

    /// `command`, written by `app`'s own process in `workspace`.
    async fn write_as_app_process(
        workspaces: &Workspaces,
        workspace: &str,
        app: &str,
        command: Command,
    ) -> Result<Reply, String> {
        let context =
            ResourceRequestContext::authenticated(app, workspace, caller_of(workspaces, workspace))
                .of_app_process();
        workspaces
            .resource_command(tilo_broker_core::services::Decided::by_the_test_device(
                context.clone(),
                command,
            ))
            .await
    }

    /// The app's own process writes a person's state of it as itself, for them: the app is the
    /// record's invoker and the person the one it acted for. It reads back as it was kept.
    #[tokio::test(flavor = "current_thread")]
    async fn a_persons_own_state_written_by_the_apps_process_is_the_apps_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            APP,
            PERSONAL_SURFACE.as_bytes(),
        )
        .unwrap();
        let person = caller_of(workspaces, &workspace)
            .acting()
            .person_id()
            .expect("the route is a person's")
            .to_owned();
        // Installing the app gave it its own records: what its own writes are decided by.
        crate::workspaces::fixtures::install_app(workspaces, &workspace, APP)
            .await
            .expect("the person installs the app");
        let written =
            write_as_app_process(workspaces, &workspace, APP, personal_kept(APP, &person)).await;
        assert!(matches!(written, Ok(Reply::Written)), "{written:?}");

        let id = format!("{APP}@{}", person.to_ascii_lowercase());
        let kept = write_as_app_process(
            workspaces,
            &workspace,
            APP,
            Command::Content {
                kind: PERSONAL.to_owned(),
                id: id.clone(),
            },
        )
        .await
        .expect("their state reads");
        let Reply::Content(Some(serde_json::Value::Object(kept_content))) = kept else {
            panic!("the kept state reads as an object of places, not {kept:?}");
        };
        assert_eq!(
            kept_content
                .get("views")
                .and_then(|views| views.get("[\"1/tasks\",\"place\"]")),
            Some(&serde_json::json!("today")),
            "the place they picked is kept"
        );

        // What the record says made it: the app, for the person, never the person themselves.
        let versions = write_as_app_process(
            workspaces,
            &workspace,
            APP,
            Command::Versions {
                kind: PERSONAL.to_owned(),
                id,
            },
        )
        .await
        .expect("its versions read");
        let Reply::Versions(versions) = versions else {
            panic!("a read answers the record's versions, not {versions:?}");
        };
        let first = versions.first().and_then(|version| version.stamp.as_ref());
        assert_eq!(
            first.and_then(Stamp::invoked_by),
            Some(Actor::App(APP.into())),
            "the app wrote it"
        );
        assert_eq!(
            first.and_then(|stamp| stamp.acted_for.as_deref()),
            Some(person.as_str()),
            "for the person whose state it is"
        );
    }

    /// An app's own process writes for the person whose session it runs in: naming anyone else is
    /// refused, and nothing is kept.
    #[tokio::test(flavor = "current_thread")]
    async fn an_apps_own_process_naming_another_person_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            APP,
            PERSONAL_SURFACE.as_bytes(),
        )
        .unwrap();
        let someone_else = hex::encode([7_u8; 32]);
        let refused = write_as_app_process(
            workspaces,
            &workspace,
            APP,
            personal_kept(APP, &someone_else),
        )
        .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("may not")),
            "{refused:?}"
        );
    }

    /// An app's own process writes for the person on a kind its own surface declares, and one
    /// only its author reads: another app's author-only kind is refused.
    #[tokio::test(flavor = "current_thread")]
    async fn an_apps_own_process_writing_another_apps_author_only_kind_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            APP,
            PERSONAL_SURFACE.as_bytes(),
        )
        .unwrap();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            OTHER_APP,
            OTHER_SURFACE.as_bytes(),
        )
        .unwrap();
        let person = caller_of(workspaces, &workspace)
            .acting()
            .person_id()
            .expect("the route is a person's")
            .to_owned();
        let refused = write_as_app_process(
            workspaces,
            &workspace,
            APP,
            Command::Put {
                kind: "test.chat.message".to_owned(),
                id: "chat-1".to_owned(),
                resource: collab_types::store::Resource::default(),
                stamp: app_for(APP, &person),
            },
        )
        .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| error.contains("may not")),
            "{refused:?}"
        );
    }

    /// The app's kind of a private window: a page that stays on the device it was opened on
    /// (`author here`).
    const HERE_SURFACE: &str = "{\"format\":2,\"resources\":[{\"fields\":[{\"path\":\"url\",\"type\":\"text\"}],\"kind\":\"tl.so.tilo.tube.Private\",\"label\":\"Private page\",\"readers\":{\"author\":{\"here\":true}},\"verbs\":[{\"id\":\"open\",\"kind\":\"undoable\"}],\"version\":1}]}";
    const PRIVATE: &str = "tl.so.tilo.tube.Private";
    const SECRET_URL: &str = "https://example.org/what-a-private-window-read";

    /// The app's process opens `id` of `kind` at `url` for `person`.
    fn opened(kind: &str, id: &str, url: &str, person: &str) -> Command {
        Command::Put {
            kind: kind.to_owned(),
            id: id.to_owned(),
            resource: collab_types::store::Resource {
                fields: std::collections::BTreeMap::from([(
                    "url".to_owned(),
                    collab_types::store::Cell::One(collab_types::store::Value::from(url)),
                )]),
                ..collab_types::store::Resource::default()
            },
            stamp: Stamp {
                verb: "open".to_owned(),
                ..app_for(APP, person)
            },
        }
    }

    /// Whether the store of `workspace` holds `id` of `kind`, and the document it is in.
    async fn held_in(
        workspaces: &Workspaces,
        workspace: &str,
        kind: &str,
        id: &str,
    ) -> Option<String> {
        let state = workspaces.workspace(workspace).await.unwrap();
        let doc = state
            .lock()
            .await
            .resources
            .store_mut()
            .index()
            .get(kind, id)
            .map(|held| held.doc.clone());
        drop(state);
        doc
    }

    /// A read of the store can name an app's root and ask for records below it.
    /// The caller's grant to that root alone cannot decide which rows to return.
    async fn store_read(
        workspaces: &Workspaces,
        workspace: &str,
        caller: &Caller,
        command: Command,
    ) -> Reply {
        let context = ResourceRequestContext::authenticated(APP, workspace, caller.clone());
        workspaces
            .resource_command(context.decide(command).await.unwrap())
            .await
            .unwrap()
    }

    /// Even an agent granted the whole workspace and a second device of the same
    /// person cannot read a page kept in this device's memory.
    #[tokio::test(flavor = "current_thread")]
    async fn only_the_local_person_reads_a_private_page_through_the_store() {
        use tilo_actions::remote::{ResourceAddress, ResourceCopy, ResourceReads as _};

        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            APP,
            HERE_SURFACE.as_bytes(),
        )
        .unwrap();
        crate::workspaces::fixtures::install_app(workspaces, &workspace, APP)
            .await
            .unwrap();
        let here = caller_of(workspaces, &workspace);
        let person = here.acting().person_id().unwrap();
        let cert = workspaces.device_cert();
        let (_, laptop) =
            crate::workspaces::fixtures::member_device(workspaces, &workspace, cert, 8).await;
        grant_scout(workspaces, &workspace, Answer::Allow).await;
        let _note = note(workspaces, &workspace, "plan", "Plan", &here.acting().by).await;
        write_as_app_process(
            workspaces,
            &workspace,
            APP,
            opened(PRIVATE, "page", SECRET_URL, person),
        )
        .await
        .unwrap();
        let reads = workspaces.resource_reads();
        let at = |app: &str, record: &str| ResourceAddress {
            workspace: workspace.clone(),
            app: app.to_owned(),
            record: record.to_owned(),
        };
        let page = at(APP, "page");
        let holder = at(
            APP,
            &held_in(workspaces, &workspace, PRIVATE, "page")
                .await
                .unwrap(),
        );
        assert!(
            matches!(reads.read(&here, &page).await, Ok(ResourceCopy::Read(fields)) if fields["url"] == SECRET_URL)
        );
        assert!(matches!(
            reads.read(&here, &holder).await,
            Ok(ResourceCopy::Document(_))
        ));
        assert!(
            reads
                .list(&here, &workspace, APP)
                .await
                .unwrap()
                .iter()
                .any(|item| item.address == page)
        );
        assert!(
            !workspaces
                .stored_records(&workspace)
                .unwrap()
                .contains(&(APP.to_owned(), "page".to_owned()))
        );
        let get = Command::Get {
            kind: PRIVATE.to_owned(),
            id: "page".to_owned(),
        };
        assert!(matches!(
            store_read(workspaces, &workspace, &here, get).await,
            Reply::Resource(Some(_))
        ));
        for caller in [
            Caller::local_agent("scout", person)
                .in_workspace(&workspace)
                .in_new_execution(),
            Caller::authenticated(laptop.user_public_key, laptop.device_public_key)
                .in_workspace(&workspace),
            here.clone().from_another_device(),
        ] {
            // A successful read of a real record guards against a blanket refusal.
            assert!(matches!(
                reads.read(&caller, &at(NOTES, "plan")).await,
                Ok(ResourceCopy::Document(_))
            ));
            for hidden in [&page, &holder] {
                assert!(reads.may_read(&caller, hidden).await.is_err());
                assert!(reads.read(&caller, hidden).await.is_err());
            }
            assert!(
                !reads
                    .list(&caller, &workspace, "")
                    .await
                    .unwrap()
                    .iter()
                    .any(|item| item.address == page)
            );
            check_hidden_store_reads(workspaces, &workspace, &here, caller).await;
        }
    }

    async fn check_hidden_store_reads(
        workspaces: &Workspaces,
        workspace: &str,
        here: &Caller,
        caller: Caller,
    ) {
        use collab_types::store::Query;
        let get = Command::Get {
            kind: PRIVATE.to_owned(),
            id: "page".to_owned(),
        };
        assert!(matches!(
            store_read(workspaces, workspace, &caller, get).await,
            Reply::Resource(None)
        ));
        let listed = store_read(workspaces, workspace, &caller, Command::Records).await;
        assert!(matches!(listed, Reply::Ids(ids) if !ids.iter().any(|id| id == "page")));
        let versions = Command::Versions {
            kind: PRIVATE.to_owned(),
            id: "page".to_owned(),
        };
        let history = store_read(workspaces, workspace, &caller, versions).await;
        assert!(matches!(history, Reply::Versions(versions) if versions.is_empty()));
        let query = Query::of(PRIVATE, 10);
        let view = ResourceRequestContext::authenticated(APP, workspace, here.clone())
            .of_app_process()
            .opened_for(Some(caller));
        let mut live = workspaces.open_resources(&view, query).await.unwrap();
        assert!(live.recv().await.unwrap().resources.is_empty());
    }

    /// What `workspace` answers a peer that offers it `doc` back, as the device holds it.
    async fn offered_back(
        workspaces: &Workspaces,
        workspace: &str,
        doc: &str,
    ) -> Result<Vec<(automerge::ChangeHash, tilo_resource_store::Refusal)>, String> {
        let state = workspaces.workspace(workspace).await.unwrap();
        let mut hosted = state.lock().await;
        let readers = hosted.resources.readers(doc).expect("its readers");
        let change = hosted
            .resources
            .store_mut()
            .document(doc)
            .and_then(|held| {
                held.get_changes(&[])
                    .first()
                    .map(|change| (*change).clone())
            })
            .expect("the document holds its change");
        let offered = hosted.resources.receive(
            doc,
            &readers,
            (
                vec![tilo_resource_store::Received {
                    change,
                    author: [9; 32],
                    claimed: None,
                }],
                false,
            ),
            &|_: &tilo_resource_store::Proposal<'_>| true,
        );
        drop(hosted);
        offered
    }

    /// Every file under `dir`, read whole.
    fn files_under(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                files.extend(files_under(&path));
            } else if let Ok(bytes) = std::fs::read(&path) {
                files.push((path, bytes));
            }
        }
        files
    }

    /// Whether any file under `dir` holds `needle`, or keeps a document that stays on its device.
    fn kept_on_disk(dir: &std::path::Path, needle: &[u8]) -> Vec<std::path::PathBuf> {
        files_under(dir)
            .into_iter()
            .filter(|(path, bytes)| {
                bytes.windows(needle.len()).any(|window| window == needle)
                    || path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(super::super::doc_of)
                        .is_some_and(|doc| collab_types::stays_on_device(&doc))
            })
            .map(|(path, _)| path)
            .collect()
    }

    async fn private_page_document(workspaces: &Workspaces, workspace: &str) -> String {
        let doc = held_in(workspaces, workspace, PRIVATE, "page-1")
            .await
            .expect("the device holds the private page while it runs");
        assert!(collab_types::stays_on_device(&doc), "{doc}");
        let reading = workspaces.reading_now(workspace).await.unwrap();
        let content = reading.store().content_doc(PRIVATE, "page-1").unwrap();
        assert!(
            workspaces
                .search_content_owner(workspace, APP, &content)
                .unwrap()
                .is_none()
        );
        doc
    }

    /// A private window's page stays on the device it was opened on: it is held in memory, read
    /// back while the device runs, and never written to disk, put in the replica the workspace's
    /// other devices are served from, or taken from a peer that offers it. The device is killed
    /// with the page open and starts again: nothing of it is left, while a note written beside
    /// it is still there.
    #[tokio::test(flavor = "current_thread")]
    async fn a_private_page_stays_on_its_device_and_nothing_of_it_survives_a_kill() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace, device) = kitchen_kept(dir.path()).await;
        let workspaces = host.workspaces().clone();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            APP,
            HERE_SURFACE.as_bytes(),
        )
        .unwrap();
        let person = caller_of(&workspaces, &workspace)
            .acting()
            .person_id()
            .expect("the route is a person's")
            .to_owned();
        crate::workspaces::fixtures::install_app(&workspaces, &workspace, APP)
            .await
            .expect("the person installs the app");
        let me = caller_of(&workspaces, &workspace).acting().by.clone();
        let _plan = note(&workspaces, &workspace, "plan", "Plan", &me).await;
        let state = workspaces.workspace(&workspace).await.unwrap();
        let workspace_id = state.lock().await.workspace_id();
        let served_before = host
            .workspace_documents()
            .retained(workspace_id)
            .await
            .unwrap()
            .len();

        let written = write_as_app_process(
            &workspaces,
            &workspace,
            APP,
            opened(PRIVATE, "page-1", SECRET_URL, &person),
        )
        .await;
        assert!(matches!(written, Ok(Reply::Written)), "{written:?}");
        let doc = private_page_document(&workspaces, &workspace).await;
        let read = write_as_app_process(
            &workspaces,
            &workspace,
            APP,
            Command::Get {
                kind: PRIVATE.to_owned(),
                id: "page-1".to_owned(),
            },
        )
        .await;
        assert!(
            matches!(read, Ok(Reply::Resource(Some(_)))),
            "its person reads it here: {read:?}"
        );

        // Nothing of it went where another device or a peer reads: what the workspace serves,
        // the disk.
        let served = host
            .workspace_documents()
            .retained(workspace_id)
            .await
            .unwrap()
            .len();
        assert_eq!(
            served, served_before,
            "nothing of it is served to the workspace's other devices"
        );
        assert_eq!(
            kept_on_disk(dir.path(), SECRET_URL.as_bytes()),
            Vec::<std::path::PathBuf>::new()
        );

        // A peer that offers the document is refused.
        let offered = offered_back(&workspaces, &workspace, &doc).await;
        assert!(
            offered
                .as_ref()
                .is_err_and(|error| error.contains("stays on the device")),
            "{offered:?}"
        );

        // The device is killed with the page open: no stop, nothing saved on the way out.
        drop(state);
        drop(workspaces);
        drop(host);
        let host = started(dir.path(), &device).await;
        let workspaces = host.workspaces();
        crate::workspaces::keep_surface(
            &workspaces.inner.host.surfaces,
            APP,
            HERE_SURFACE.as_bytes(),
        )
        .unwrap();
        assert_eq!(
            held_in(workspaces, &workspace, PRIVATE, "page-1").await,
            None,
            "nothing of the private page is left after the device starts again"
        );
        assert_eq!(
            title_in(workspaces, &workspace, "plan").await.as_deref(),
            Some("Plan"),
            "the note written beside it is"
        );
        assert_eq!(
            kept_on_disk(dir.path(), SECRET_URL.as_bytes()),
            Vec::<std::path::PathBuf>::new()
        );
    }

    /// A host lacking an app's surface refuses its writes; the surface of the version the workspace
    /// runs, sent by a member, lets one through; any other surface a member sends declares nothing.
    #[tokio::test(flavor = "current_thread")]
    async fn a_surface_that_arrives_is_declared_before_the_write_it_was_asked_for_is_judged() {
        if !tilo_test_env::in_own_process_here(
            module_path!(),
            "a_surface_that_arrives_is_declared_before_the_write_it_was_asked_for_is_judged",
        ) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        // Nothing in this process has named the notes app's surface yet.
        let (key, cert) = hosting_device_with(tilo_user_identity::DeviceCapabilities::member());
        let host = test_host_holding(dir.path(), &key, &cert, std::sync::Arc::default()).await;
        let workspaces = host.workspaces().clone();
        workspaces
            .offer_own_workspaces(OwnWorkspaceOffer::free("tilo.test"))
            .unwrap();
        workspaces.set_member_device(std::sync::Arc::new(crate::workspaces::MemberDevice {
            cert: cert.clone(),
            signer: std::sync::Arc::new(key),
        }));
        let workspace = room(&workspaces, "Kitchen").await;
        let hash = blake3::hash(SURFACE.as_bytes());
        // The workspace runs the version of notes whose surface is `SURFACE`.
        let surface = hash.to_hex();
        let release = serde_json::json!({"app": NOTES, "version": "1", "package": "",
            "publisher": "", "surface": surface.as_str()});
        let installed =
            serde_json::json!({"installed_by": "", "installed_at_ns": 1, "release": release});
        let installed = serde_json::from_value(installed).unwrap();
        workspaces
            .write_app_records(&workspace, vec![(NOTES.to_owned(), Some(installed))], false)
            .await
            .unwrap();
        let mut note = automerge::AutoCommit::new();
        note.put(automerge::ROOT, "title", "Before").unwrap();
        commit(
            &mut note,
            &typed_by(&caller_of(&workspaces, &workspace).acting().by.clone()),
        );
        let changes = note.save();
        assert!(
            write(&workspaces, &workspace, "plan", changes.clone())
                .await
                .is_err(),
            "the holder admits no write of an app whose types it lacks"
        );
        // A member sends a surface of its own making, which the workspace never ran.
        let loose = SURFACE.replace("\"version\":1}]", "\"version\":2}]");
        let other = blake3::hash(loose.as_bytes());
        assert!(crate::surfaces::keep(&other.to_hex(), loose.as_bytes()));
        let state = workspaces.workspace(&workspace).await.unwrap();
        state.lock().await.ensure_surface(
            &workspaces.inner.host.surfaces,
            NOTES,
            Some(other.as_bytes()),
        );
        assert!(
            write(&workspaces, &workspace, "plan", changes.clone())
                .await
                .is_err(),
            "a surface the workspace does not run declares nothing"
        );
        // The member that has the app answers with the surface the workspace's version names.
        assert!(crate::surfaces::keep(&hash.to_hex(), SURFACE.as_bytes()));
        state.lock().await.ensure_surface(
            &workspaces.inner.host.surfaces,
            NOTES,
            Some(hash.as_bytes()),
        );
        assert!(
            matches!(
                write(&workspaces, &workspace, "plan", changes).await,
                Ok(Reply::Written)
            ),
            "the app's write is admitted now"
        );
    }
    /// A device, an account and a person of the workspace's records, as this device writes them:
    /// what search reads with no app of theirs installed.
    async fn system_records_held(workspaces: &Workspaces, workspace: &str) {
        use crate::workspaces::person_workspace::{self, devices};
        let cert = workspaces.member_identity().unwrap().cert.clone();
        let key = hex::encode(cert.device_public_key);
        let machine = hex::encode(postcard::to_allocvec(&cert).unwrap());
        let kept = devices::Devices::KEEP_DEVICE.with((key.clone(), machine));
        person_workspace::apply_on(workspaces, workspace, devices::DEVICES, kept)
            .await
            .expect("the person's devices record takes the write");
        let named = devices::Devices::NAME_DEVICE.with((key, "Ada's laptop".to_owned()));
        person_workspace::apply_on(workspaces, workspace, devices::DEVICES, named)
            .await
            .expect("the person's devices record takes the name");
        let mut account = accounts::Account::new("ada-at-fastmail", "email");
        "Work — Fastmail".clone_into(&mut account.display_name);
        let accounts_record = collab_types::workspace_document_id("tilo.accounts");
        person_workspace::apply_on(
            workspaces,
            workspace,
            (tilo_app_id::apps::SETTINGS, accounts_record.as_str()),
            accounts::person::AccountList::saving(&account),
        )
        .await
        .expect("the workspace takes the account");
        let directory = collab_types::workspace_document_id("tilo.contacts.identities");
        person_workspace::apply_on(
            workspaces,
            workspace,
            (tilo_app_id::apps::CONTACTS, directory.as_str()),
            tilo_contact_directory::ContactDirectory::PROJECT_CONTACT.with((
                tilo_resource::Id::from_raw(ARIA.to_owned()),
                "Aria".to_owned(),
            )),
        )
        .await
        .expect("the workspace takes the person");
    }

    /// A person of the workspace's directory, as the directory keeps them.
    const ARIA: &str = "8d1a4f2c-2b3e-4a5d-9c6f-1a2b3c4d5e6f";
    /// A surface an app ships that redeclares the accounts kind, which the system keeps.
    const OLD_ACCOUNTS: &str =
        "{\"resources\":[{\"kind\":\"tilo.accounts\",\"label\":\"Accounts\",\"version\":1}]}";

    /// The index over `workspaces`' records, which the caller keeps alive, and the search of it:
    /// each record by the workspace's own read decision, as the daemon serves it.
    fn indexed(workspaces: &Workspaces) -> (std::sync::Arc<RecordIndex>, IndexSearch) {
        let content = std::sync::Arc::new(AppContentIndex::in_memory());
        let records = RecordIndex::start(
            std::sync::Arc::new(NoteReader),
            std::sync::Arc::new(Stores(workspaces.clone())),
            std::sync::Arc::clone(&content),
        );
        let reads = crate::workspaces::RecordReads::of_device(Some(workspaces.downgrade()), None);
        let search = IndexSearch::new(
            content,
            tilo_workspace_search::reading_records(std::sync::Arc::new(reads)),
        );
        (records, search)
    }

    /// Every document of `workspace`'s store that holds a record the system keeps, by the app
    /// that keeps it: what a write of one names where it lands.
    async fn system_documents(workspaces: &Workspaces, workspace: &str) -> Vec<(String, String)> {
        let reading = workspaces.reading_now(workspace).await.unwrap();
        let store = reading.store();
        let mut documents = Vec::new();
        for declared in crate::workspaces::system_records::records() {
            let kind = (declared.kind)().kind();
            for id in store.ids_of(kind) {
                if let Some(held) = store.index().get(kind, id) {
                    documents.push((declared.app.to_owned(), held.doc.clone()));
                }
            }
        }
        documents.sort();
        documents.dedup();
        documents
    }

    /// What `caller` finds for `query`, once the index has read the workspace's records.
    async fn found(search: &IndexSearch, caller: &Caller, query: &str) -> Vec<Found> {
        let started = std::time::Instant::now();
        loop {
            let found = search.found(caller, query, &Within::default());
            if !found.is_empty() || started.elapsed() > std::time::Duration::from_secs(20) {
                return found;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// The one result `found` is.
    fn only(found: Vec<Found>) -> Found {
        assert_eq!(found.len(), 1, "{found:?}");
        found.into_iter().next().unwrap()
    }

    /// A device, an account and a person of the workspace are found by name with no app
    /// installed, each opening where it is shown; one who may not read the records finds none of
    /// them; and an app that redeclares a kind the system keeps does not own it.
    #[tokio::test(flavor = "current_thread")]
    async fn the_systems_records_are_found_with_no_app_installed() {
        use tilo_resource::search_index::IndexKind;
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        system_records_held(workspaces, &workspace).await;
        let (_records, search) = indexed(workspaces);
        let caller = caller_of(workspaces, &workspace);
        let laptop = only(found(&search, &caller, "laptop").await);
        assert_eq!(
            (laptop.label.as_str(), laptop.about),
            ("Ada's laptop", Some(IndexKind::Device))
        );
        assert_eq!(laptop.opener.as_deref(), Some("so.tilo.settings"));
        assert_eq!(
            laptop.arguments.get("page").and_then(|page| page.as_str()),
            Some("devices_access")
        );
        let account = only(found(&search, &caller, "fastmail").await);
        assert_eq!(account.about, Some(IndexKind::Account));
        assert_eq!(
            account.arguments.get("page").and_then(|page| page.as_str()),
            Some("external_accounts")
        );
        let aria = only(found(&search, &caller, "aria").await);
        assert_eq!(
            (aria.label.as_str(), aria.open.as_deref()),
            ("Aria", Some("open"))
        );
        assert_eq!(
            aria.resource,
            format!("tl:so.tilo.contacts:tilo.contacts.identities/people/{ARIA}")
        );

        // One who is no member of the workspace reads none of them: the same record decision the
        // daemon serves app records by is the one that answers a system record's rows.
        let outsider = Caller::local_person("mallory").in_workspace(workspace);
        for query in ["laptop", "fastmail", "aria"] {
            assert!(
                search
                    .found(&outsider, query, &Within::default())
                    .is_empty(),
                "{query}"
            );
        }

        // An app that redeclares the accounts kind does not own it: its surface loses the kind,
        // and the account is still found through the system's declaration.
        workspaces.declare_package_surface("test.old-accounts", OLD_ACCOUNTS.as_bytes());
        let surfaces = &workspaces.inner.host.surfaces;
        let kinds = surfaces.resources_of("test.old-accounts");
        assert!(
            !kinds.iter().any(|surface| surface.kind == "tilo.accounts"),
            "the system declares the kind, so the app's copy of it is no declaration"
        );
        assert_eq!(
            only(found(&search, &caller, "fastmail").await).about,
            Some(IndexKind::Account)
        );
    }
    /// A busy workspace takes many writes to the system's records, each naming the store
    /// document it landed in, as a peer's write of it or an app's own store write does: every
    /// record those documents hold is found, and no read of the store fails.
    #[tokio::test(flavor = "current_thread")]
    async fn the_systems_records_are_indexed_from_the_documents_a_write_names() {
        use tilo_resource::search_index::IndexKind;
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let (records, search) = indexed(workspaces);
        let caller = caller_of(workspaces, &workspace);
        system_records_held(workspaces, &workspace).await;
        let documents = system_documents(workspaces, &workspace).await;
        assert!(
            documents.len() >= 3,
            "the writes place their records in documents: {documents:?}"
        );
        for (app, document) in &documents {
            records.changed(&workspace, app, document);
        }
        // A document no app here reads holds no record the index reads: it is no index work,
        // and no read of the store fails for it.
        records.changed(&workspace, "tilo.workspace", "*/workspace.apps#0");
        assert_eq!(
            only(found(&search, &caller, "laptop").await).about,
            Some(IndexKind::Device)
        );
        assert_eq!(
            only(found(&search, &caller, "fastmail").await).about,
            Some(IndexKind::Account)
        );
        assert_eq!(
            only(found(&search, &caller, "aria").await).about,
            Some(IndexKind::Person)
        );
        assert_eq!(records.failed_reads(), 0, "no read of the store fails");
    }
    /// A workspace's file is found by its name and opens in Files at its path: the tree's own
    /// record lists its chunks, a file lives in a chunk, and the system reads them as one tree.
    #[cfg(feature = "files")]
    #[tokio::test(flavor = "current_thread")]
    async fn a_workspace_file_is_found_by_name_and_opens_in_files_at_its_path() {
        use tilo_automerge::ApplyIncoming as _;
        use tilo_resource::search_index::IndexKind;
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let record = fs_protocol::tree::document_id();
        let chunk = fs_protocol::tree::chunk_document_id(fs_protocol::files::FIRST_TREE_CHUNK);
        let person = hex::encode(workspaces.member_identity().unwrap().cert.user_public_key);
        let acting = tilo_actions::MemberId::person(person);
        let hash = "0".repeat(64);
        let mut index = automerge::AutoCommit::new();
        index
            .apply_incoming([fs_protocol::tree::founding(&workspace, &record).unwrap()])
            .unwrap();
        let mut nodes = automerge::AutoCommit::new();
        nodes
            .apply_incoming([fs_protocol::tree::founding(&workspace, &chunk).unwrap()])
            .unwrap();
        let mut tree = fs_protocol::tree::Tree::default();
        let (made, _) = fs_protocol::tree::placement(
            fs_protocol::files::FIRST_TREE_CHUNK,
            &mut tree,
            fs_protocol::tree::ROOT_ID,
            "plan.md",
            fs_protocol::tree::Placing::File {
                hash: &hash,
                size: 12,
            },
            (0, "ada"),
        )
        .unwrap();
        made.write(&mut nodes).unwrap();
        // Each change is this device's person's whole edit, as the mount's writes are.
        for (doc, id) in [(&mut index, &record), (&mut nodes, &chunk)] {
            doc.commit_with(
                automerge::transaction::CommitOptions::default().with_message(
                    tilo_actions::ActionContext::whole_edit_by(
                        &tilo_actions::Acting::member(acting.clone()),
                        doc,
                    ),
                ),
            );
            workspaces
                .own_record_write(
                    &workspace,
                    (
                        fs_protocol::tree::FILES_APP,
                        Some(fs_protocol::tree::TREE_KIND),
                        id,
                    ),
                    &doc.save(),
                    None,
                )
                .await
                .expect("the workspace keeps its tree");
        }
        let (_records, search) = indexed(workspaces);
        let caller = caller_of(workspaces, &workspace);
        let plan = only(found(&search, &caller, "plan").await);
        assert_eq!(
            (plan.label.as_str(), plan.about),
            ("plan.md", Some(IndexKind::File))
        );
        assert_eq!(plan.open.as_deref(), Some("show"));
        assert_eq!(
            plan.arguments.get("path").and_then(|path| path.as_str()),
            Some("plan.md")
        );
    }

    /// A person let into `workspace` as an editor by this device's person, and a browser of
    /// theirs: its key and certificate, certified by their root `[seed; 32]`.
    async fn member_browser(
        workspaces: &Workspaces,
        workspace: &str,
        seed: u8,
    ) -> (ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert) {
        let root = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let owner = workspaces.member_identity().unwrap().cert.clone();
        workspaces
            .add_member(
                workspace,
                &owner,
                crate::workspaces::AddMemberRequest {
                    request_id: [seed; 32],
                    user_public_key: root.verifying_key().to_bytes(),
                    place: crate::workspaces::MemberPlace::Role(tilo_workspace_join::Role::Editor),
                    name: None,
                },
            )
            .await
            .unwrap();
        crate::workspaces::fixtures::device_cert(
            &root,
            "browser",
            tilo_user_identity::DeviceCapabilities::member(),
        )
    }

    /// A press the person `browser` certifies signs on the shell's window of `workspace` at
    /// `at_ns`, as a desktop page signs one: the act, and the call the dock tile it pressed runs,
    /// which brings the window `tab` forward.
    fn shell_press_at(
        workspace: &str,
        (key, cert): &(ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert),
        tab: u64,
        at_ns: u64,
    ) -> tilo_actions::remote::SignedCall {
        let call = tilo_desktop_model::person_view::activate_call(tab);
        let act = serde_json::json!({"id": 4, "target": null, "action": "activate", "call": call});
        tilo_server_protocol::invocation::sign_act_now(
            (workspace, "so.tilo.shell"),
            act.as_object().unwrap().clone(),
            cert,
            key,
            at_ns,
        )
        .unwrap()
    }

    /// [`shell_press_at`] now.
    fn shell_press(
        workspace: &str,
        browser: &(ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert),
        tab: u64,
    ) -> tilo_actions::remote::SignedCall {
        shell_press_at(workspace, browser, tab, tilo_clock::unix_now_ns())
    }

    /// `person`'s view with the window `tab` brought forward, alone on its strip and in its
    /// group (both numbered as it is), written on `doc` as their change: kept with `press` where
    /// they pressed for it.
    fn bring(
        doc: &mut automerge::AutoCommit,
        person: &str,
        tab: u64,
        press: Option<&tilo_actions::remote::SignedCall>,
    ) -> Vec<u8> {
        let mut view = tilo_desktop_model::person_view::PersonView::read(doc);
        view.front_strip = Some(tilo_desktop_model::ids::StripId(tab));
        view.front_group
            .insert(tilo_desktop_model::ids::StripId(tab), tab);
        view.front_tab.insert(tab, tab);
        commit_view(doc, person, &view, press)
    }

    /// `view` written on `doc` as `person`'s change, kept with `press` where they pressed for it.
    fn commit_view(
        doc: &mut automerge::AutoCommit,
        person: &str,
        view: &tilo_desktop_model::person_view::PersonView,
        press: Option<&tilo_actions::remote::SignedCall>,
    ) -> Vec<u8> {
        let heads = doc.get_heads();
        view.write(doc).unwrap();
        let message = match press {
            Some(press) => {
                tilo_desktop_model::person_view::pressed_change_message(person, press, &*doc)
            }
            None => tilo_desktop_model::person_view::change_message(person, &*doc),
        };
        doc.commit_with(CommitOptions::default().with_message(message));
        doc.save_after(&heads)
    }

    /// The window in front in `view`.
    fn in_front(view: &tilo_desktop_model::person_view::PersonView) -> Option<u64> {
        let strip = view.front_strip?;
        let group = view.front_group.get(&strip)?;
        view.front_tab.get(group).copied()
    }

    /// A member of `workspaces`' kitchen workspace on a browser of theirs, the record their view
    /// is kept in, and where it is written.
    async fn her_view(
        workspaces: &Workspaces,
        workspace: &str,
    ) -> (
        (ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert),
        String,
        String,
    ) {
        let browser = member_browser(workspaces, workspace, 7).await;
        let person = hex::encode(browser.1.user_public_key);
        let record = tilo_desktop_model::person_view::resource_of(&person);
        (browser, person, record)
    }

    /// Where `record`, a person's view, is written.
    fn view_at(record: &str) -> (&'static str, Option<&'static str>, &str) {
        (
            tilo_desktop_model::ownership::DESKTOP_APP,
            Some(tilo_desktop_model::person_view::PERSON_VIEW_KIND),
            record,
        )
    }

    /// The person's view as `workspaces` keeps it, and the history entry of each change of it.
    async fn kept_view(
        workspaces: &Workspaces,
        workspace: &str,
        person: &str,
    ) -> (
        tilo_desktop_model::person_view::PersonView,
        Vec<tilo_actions::ActionContext>,
    ) {
        let record = tilo_desktop_model::person_view::resource_of(person);
        let kind = tilo_desktop_model::person_view::PERSON_VIEW_KIND;
        let app = tilo_desktop_model::ownership::DESKTOP_APP;
        let Reply::RecordChanges { changes, .. } = workspaces
            .opened_record_changes(
                workspace,
                (app, Some(kind), &record),
                DeviceReader::default(),
                &[],
                0,
            )
            .await
            .unwrap()
        else {
            panic!("a read answers the record's changes");
        };
        let mut doc = automerge::AutoCommit::load(&changes.0).unwrap_or_default();
        let entries = doc
            .get_changes(&[])
            .iter()
            .filter_map(|change| {
                let message = change.message()?;
                tilo_actions::ActionContext::from_change_message(message).or_else(|| {
                    collab_types::Stamp::of_message(message).map(|stamp| stamp.action_context())
                })
            })
            .collect();
        (
            tilo_desktop_model::person_view::PersonView::read(&doc),
            entries,
        )
    }

    /// A member presses on the desktop page another person's device serves them: their own view
    /// of the layout changes there as theirs, its founding and every change after it naming them
    /// and keeping the press they signed, which every holder checks.
    #[tokio::test]
    async fn a_press_signed_on_the_shell_writes_the_signers_own_view_as_theirs() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let browser = member_browser(workspaces, &workspace, 7).await;
        let person = hex::encode(browser.1.user_public_key);
        assert_ne!(
            person,
            hex::encode(workspaces.signing_device().cert.user_public_key),
            "the device writing is not the person's own"
        );
        let record = tilo_desktop_model::person_view::resource_of(&person);
        let at = (
            tilo_desktop_model::ownership::DESKTOP_APP,
            Some(tilo_desktop_model::person_view::PERSON_VIEW_KIND),
            record.as_str(),
        );
        let mut view = automerge::AutoCommit::new();
        for strip in [3, 4] {
            let press = shell_press(&workspace, &browser, strip);
            let changes = bring(&mut view, &person, strip, Some(&press));
            workspaces
                .own_record_write(&workspace, at, &changes, Some(&press))
                .await
                .expect("the press writes its signer's view");
        }
        let (kept, entries) = kept_view(workspaces, &workspace, &person).await;
        assert_eq!(
            kept.front_strip,
            Some(tilo_desktop_model::ids::StripId(4)),
            "the view holds the last press"
        );
        assert!(!entries.is_empty(), "the view's changes keep their entries");
        for entry in &entries {
            let invoker = entry
                .invoker
                .as_ref()
                .expect("each entry names who made it");
            assert_eq!(
                invoker.acting.person_id(),
                Some(person.as_str()),
                "the person made it: {entry:?}"
            );
            let signed = entry.signed.as_deref().expect("each entry keeps the press");
            assert_eq!(
                signed.signed.statement().signer,
                browser.1.device_public_key,
                "signed on their browser"
            );
        }
    }

    /// A write of a person's view that no press of theirs accompanies, or that another member's
    /// press does, is refused, and the view stays as it was.
    #[tokio::test]
    async fn a_view_write_with_no_press_or_another_members_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let ada = member_browser(workspaces, &workspace, 7).await;
        let bea = member_browser(workspaces, &workspace, 8).await;
        let person = hex::encode(ada.1.user_public_key);
        let record = tilo_desktop_model::person_view::resource_of(&person);
        let at = (
            tilo_desktop_model::ownership::DESKTOP_APP,
            Some(tilo_desktop_model::person_view::PERSON_VIEW_KIND),
            record.as_str(),
        );
        let mut view = automerge::AutoCommit::new();
        let press = shell_press(&workspace, &ada, 3);
        let changes = bring(&mut view, &person, 3, Some(&press));
        workspaces
            .own_record_write(&workspace, at, &changes, Some(&press))
            .await
            .expect("her own press writes her view");

        // Her change, sent as this device's own: no press of hers, so not hers.
        let mut unsigned = view.clone();
        let changes = bring(&mut unsigned, &person, 5, None);
        assert!(
            workspaces
                .own_record_write(&workspace, at, &changes, None)
                .await
                .is_err(),
            "a change naming her with no press of hers is refused"
        );
        // Another member's press, put on a change of her view.
        let theirs = shell_press(&workspace, &bea, 6);
        let mut reordered = view.clone();
        let changes = bring(&mut reordered, &person, 6, Some(&theirs));
        assert!(
            workspaces
                .own_record_write(&workspace, at, &changes, Some(&theirs))
                .await
                .is_err(),
            "another member's page reorders nothing of hers"
        );
        // Her press, put on a change that names her but keeps another call.
        let mine = shell_press(&workspace, &ada, 7);
        let mut mismatched = view.clone();
        let changes = bring(&mut mismatched, &person, 7, Some(&theirs));
        assert!(
            workspaces
                .own_record_write(&workspace, at, &changes, Some(&mine))
                .await
                .is_err(),
            "a change keeping another press than the one that came with it is refused"
        );
        assert_eq!(
            kept_view(workspaces, &workspace, &person)
                .await
                .0
                .front_strip,
            Some(tilo_desktop_model::ids::StripId(3)),
            "her view is as her own press left it"
        );
    }

    /// A press read back from the view's history, put on a change again, writes nothing: each
    /// press is taken once, so her front window stays where her newest press put it.
    #[tokio::test]
    async fn a_press_taken_once_writes_her_view_no_second_time() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let (ada, person, record) = her_view(workspaces, &workspace).await;
        let at = view_at(&record);
        let mut view = automerge::AutoCommit::new();
        let first = shell_press(&workspace, &ada, 3);
        let changes = bring(&mut view, &person, 3, Some(&first));
        workspaces
            .own_record_write(&workspace, at, &changes, Some(&first))
            .await
            .expect("her press writes her view");
        let next = shell_press(&workspace, &ada, 4);
        let changes = bring(&mut view, &person, 4, Some(&next));
        workspaces
            .own_record_write(&workspace, at, &changes, Some(&next))
            .await
            .expect("her next press writes her view");

        // The first press, as anyone reading the history has it, on a change that does just what
        // it signed.
        let kept = kept_view(workspaces, &workspace, &person).await.1;
        let copied = kept
            .iter()
            .find_map(|entry| {
                entry
                    .signed
                    .as_deref()
                    .filter(|signed| {
                        signed.signed.statement().invocation == first.signed.statement().invocation
                    })
                    .cloned()
            })
            .expect("the history keeps her first press");
        let mut replayed = view.clone();
        let changes = bring(&mut replayed, &person, 3, Some(&copied));
        let refusal = workspaces
            .own_record_write(&workspace, at, &changes, Some(&copied))
            .await
            .expect_err("a press taken once writes nothing again");
        assert!(
            format!("{refusal:?}").contains("already used"),
            "refused as a press taken before: {refusal:?}"
        );
        assert_eq!(
            in_front(&kept_view(workspaces, &workspace, &person).await.0),
            Some(4),
            "her view is as her newest press left it"
        );
    }

    /// A press signed longer ago than a signed call stays fresh writes nothing of her view.
    #[tokio::test]
    async fn a_stale_press_writes_nothing_of_her_view() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let (ada, person, record) = her_view(workspaces, &workspace).await;
        let at = view_at(&record);
        let long_ago = tilo_clock::unix_now_ns()
            - 2 * tilo_actions::remote::signed_invocation::INVOCATION_SIGNATURE_TOLERANCE_NS;
        let stale = shell_press_at(&workspace, &ada, 3, long_ago);
        let mut view = automerge::AutoCommit::new();
        let changes = bring(&mut view, &person, 3, Some(&stale));
        let refusal = workspaces
            .own_record_write(&workspace, at, &changes, Some(&stale))
            .await
            .expect_err("a stale press writes nothing");
        assert!(
            format!("{refusal:?}").contains("freshness"),
            "refused as stale: {refusal:?}"
        );
        assert_eq!(
            in_front(&kept_view(workspaces, &workspace, &person).await.0),
            None,
            "her view is untouched"
        );
    }

    /// A press for one window, put on a change that brings another forward or does more to her
    /// view than bring its window forward, writes nothing.
    #[tokio::test]
    async fn a_press_writes_only_the_window_it_was_for() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let (ada, person, record) = her_view(workspaces, &workspace).await;
        let at = view_at(&record);
        let mut view = automerge::AutoCommit::new();

        // A press for window 3, on a change bringing window 5 forward.
        let for_three = shell_press(&workspace, &ada, 3);
        let mut other = view.clone();
        let changes = bring(&mut other, &person, 5, Some(&for_three));
        assert!(
            workspaces
                .own_record_write(&workspace, at, &changes, Some(&for_three))
                .await
                .is_err(),
            "a press for window 3 brings window 5 nowhere"
        );
        // A press for window 3, on a change that brings it forward and maximizes it too.
        let mut more = view.clone();
        let mut maximized = tilo_desktop_model::person_view::PersonView::read(&more);
        maximized.front_strip = Some(tilo_desktop_model::ids::StripId(3));
        maximized
            .front_group
            .insert(tilo_desktop_model::ids::StripId(3), 3);
        maximized.front_tab.insert(3, 3);
        maximized.maximized.insert(3);
        let changes = commit_view(&mut more, &person, &maximized, Some(&for_three));
        assert!(
            workspaces
                .own_record_write(&workspace, at, &changes, Some(&for_three))
                .await
                .is_err(),
            "a press for bringing window 3 forward changes nothing else of her view"
        );
        assert_eq!(
            in_front(&kept_view(workspaces, &workspace, &person).await.0),
            None,
            "her view is untouched"
        );
        // The same press, on the change it was for, is taken: the refusals spent none of it.
        let changes = bring(&mut view, &person, 3, Some(&for_three));
        workspaces
            .own_record_write(&workspace, at, &changes, Some(&for_three))
            .await
            .expect("the press writes the window it was for");
        assert_eq!(
            in_front(&kept_view(workspaces, &workspace, &person).await.0),
            Some(3)
        );
    }

    /// A reader that lets nobody read or change anything, saying why in its own words: the
    /// device's one reader where an app holds no grant.
    struct NoGrant;

    impl tilo_actions::remote::ResourceReads for NoGrant {
        fn may_read<'a>(
            &'a self,
            _: &'a Caller,
            address: &'a tilo_actions::remote::ResourceAddress,
        ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
            Box::pin(std::future::ready(Err(refusal(address))))
        }

        fn may_write<'a>(
            &'a self,
            _: &'a Caller,
            address: &'a tilo_actions::remote::ResourceAddress,
        ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
            Box::pin(std::future::ready(Err(refusal(address))))
        }

        fn answer_read(
            self: std::sync::Arc<Self>,
            _: &Caller,
            _: u64,
            _: tilo_actions::remote::ResourceReadRequest,
        ) -> tilo_actions::remote::ReadingAnswer {
            Box::pin(std::future::pending())
        }
    }

    fn refusal(
        address: &tilo_actions::remote::ResourceAddress,
    ) -> tilo_actions::remote::ActionCallError {
        tilo_actions::remote::ActionCallError::refused(format!(
            "{} holds no grant in this workspace",
            address.app
        ))
    }

    /// An app the workspace gave no grant is refused the same way, in the same words, whether its
    /// own process asks over its connection or its channel asks over the broker: both are decided
    /// by their request, before any store is asked, never by the transport. A request no reader
    /// decides is refused both too.
    #[tokio::test(flavor = "current_thread")]
    async fn an_app_without_the_grant_is_refused_whichever_way_it_calls() {
        let dir = tempfile::tempdir().unwrap();
        let (host, workspace) = kitchen(dir.path()).await;
        let workspaces = host.workspaces();
        let caller = caller_of(workspaces, &workspace);
        let deciding = caller.clone().through_app(NOTES);
        let change = |record: &str| Command::RecordChange {
            record: Some(record.to_owned()),
            changes: Bytes(b"not a change of any document".to_vec()),
            more: false,
            commit: None,
        };
        let read = |record: &str| Command::RecordChanges {
            record: Some(record.to_owned()),
            after: Vec::new(),
            from: 0,
        };
        let mut refused_by = Vec::new();
        // The app's own process, over its connection, and its channel, over the broker.
        for as_process in [true, false] {
            let mut context =
                ResourceRequestContext::authenticated(NOTES, &workspace, caller.clone())
                    .deciding_with(std::sync::Arc::new(NoGrant), deciding.clone())
                    .on_record("note");
            if as_process {
                context = context.of_app_process();
            }
            let Err(changed) = context
                .clone()
                .decide(change("note"))
                .await
                .map_err(|e| e.to_string())
            else {
                panic!("an app without the grant changed a record");
            };
            assert!(
                changed.contains("tilo.notes may not change this record")
                    && changed.contains("holds no grant"),
                "the refusal says what the grant does not allow: {changed}"
            );
            let Err(read_back) = context
                .clone()
                .decide(read("note"))
                .await
                .map_err(|e| e.to_string())
            else {
                panic!("an app without the grant read a record");
            };
            assert!(
                read_back.contains("tilo.notes may not read its record `note`")
                    && read_back.contains("holds no grant"),
                "the read is refused in words too: {read_back}"
            );
            refused_by.push((changed, read_back));
        }
        assert_eq!(
            refused_by.first(),
            refused_by.last(),
            "both ways of calling are refused in the same words"
        );
        let undecided = ResourceRequestContext::authenticated(NOTES, &workspace, caller.clone())
            .of_app_process()
            .on_record("note");
        assert!(
            matches!(
                undecided.clone().decide(change("note")).await,
                Err(tilo_actions::remote::ActionCallError::Unavailable { .. })
            ),
            "a change nobody decided is not made"
        );
        assert!(
            undecided.decide(read("note")).await.is_err(),
            "nor a read nobody decided"
        );
    }
}

#[cfg(test)]
mod refusal_tests {
    use tilo_resource_store::{Refusal as StoreRefusal, StoreError};

    use super::Workspaces;

    /// A store that refuses a record's own history refuses every later write of it, so what it
    /// says is held and the folder answers at once; a kind the store has not been told of yet is
    /// waited for, which is what the words of the two refusals do not tell apart.
    #[test]
    fn only_a_refused_founding_is_held_back() {
        let underived = StoreError::Refused(StoreRefusal::Underived(
            "a founding of `files.tree` that is not the one its kind derives".to_owned(),
        ));
        assert!(Workspaces::refuses_its_history(&underived));
        let undeclared = StoreError::Refused(StoreRefusal::Undeclared(
            "a founding of `files.tree`, whose kind `files.tree` no type here declares".to_owned(),
        ));
        assert!(
            !Workspaces::refuses_its_history(&undeclared),
            "a kind the workspace may declare is waited for"
        );
    }
}
