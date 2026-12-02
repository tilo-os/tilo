//! Typed resources of the person's workspace.
//!
//! The person's workspace is an ordinary workspace whose only member is the
//! person, and each of their devices holds it
//! ([`person_workspace_id`](tilo_server_protocol::servers::person_workspace_id)).
//! What is theirs alone is a resource in it: their servers
//! ([`super::servers::SERVERS`]) and whatever else follows them from device to
//! device. Each is a [`tilo_resource::Resource`], changed only through its
//! typed actions, so every change has an author and a history, and it reaches
//! the person's other devices as any workspace resource does.
//!
//! Every device that writes a resource before the workspace's copy of it
//! reached it starts from the same genesis ([`genesis`]), so two first writes
//! merge into one resource rather than competing for its root.
//!
//! The device that makes a person's root founds the workspace ([`found`]). Its
//! one member is the person, so it admits every later device their root
//! certified as every workspace admits a member's devices: the device proves
//! it is the person's where the workspace is kept, and keeps it from then on.

use tilo_resource::{Invoke, Replica, Resource};
use tilo_server_protocol::servers::person_workspace_id;

use super::Workspaces;

pub mod accessory;
pub mod connected;
pub mod device_answers;
pub mod devices;
pub mod remote_use;
pub mod speaker;
pub mod tethering;
pub mod wake;
pub mod wifi;

/// The name the person's own workspace is founded with: the name `person` goes by, as their
/// profile keeps it, else `fallback`, the name their caller knows them by. It is theirs to rename
/// like any other workspace.
#[must_use]
pub fn founded_name(workspaces: &Workspaces, person: &[u8; 32], fallback: &str) -> String {
    workspaces
        .person_name(person)
        .unwrap_or_else(|| fallback.to_owned())
}

/// Whether this device holds its person's workspace: the workspace names it
/// among its holders, whether it founded the workspace or was taken in.
pub async fn holds_person_workspace(workspaces: &Workspaces) -> bool {
    holds_person_workspace_of(workspaces, &workspaces.device_cert().user_public_key).await
}

/// Whether this device holds `person`'s workspace: the workspace names this device among its
/// holders.
pub async fn holds_person_workspace_of(workspaces: &Workspaces, person: &[u8; 32]) -> bool {
    let own = workspaces.device_cert();
    let Some(state) = workspaces.state(&person_workspace_id(person)).await else {
        return false;
    };
    state
        .governance()
        .keeping_devices()
        .iter()
        .any(|hint| hint.host.device_public_key == own.device_public_key)
}

/// How often [`when_held`] looks again while a change it did not hear of may be what admits this
/// device: a workspace's devices are read from what it holds as it is bound, which its governance
/// names no decision of.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(250);

/// Wait until this device holds its person's workspace, as a device keeping it or as a member copy
/// that caught up with one ([`linked_and_caught_up`]): `false` when these workspaces stopped
/// first. The person's devices write into it before this device is taken in, and what they write
/// lands once it is ([`apply_when_held`]).
///
/// What admits this device is read again on each of the two moves that can change it — the
/// workspace taken into this device, and a governance decision on it — and every so often besides:
/// a workspace bound here is admitted to by the devices its governance names, which can be read
/// from the workspace after it is held without a decision anyone is told of.
pub async fn when_held(workspaces: &Workspaces) -> bool {
    use tokio::sync::broadcast::error::RecvError;
    // Subscribed before the first look, so a change between the look and the wait wakes it.
    let mut governance = workspaces.governance_changes();
    let mut holds = workspaces.holds_changed();
    let mut stops = workspaces.stops_changed();
    loop {
        // The part this copy was made by has ended: the part that starts next holds the
        // workspace, and a change written here would be numbered apart from its own.
        if workspaces.stopped() || *stops.borrow() {
            return false;
        }
        if holds_person_workspace(workspaces).await || linked_and_caught_up(workspaces) {
            return true;
        }
        let stopped = tokio::select! {
            changed = governance.recv() => matches!(changed, Err(RecvError::Closed)),
            changed = holds.changed() => changed.is_err(),
            changed = stops.changed() => changed.is_err() || *stops.borrow(),
            () = tokio::time::sleep(LOOK_AGAIN) => false,
        };
        if stopped {
            return false;
        }
    }
}

/// Whether this device holds its person's workspace as a member copy whose link has caught up with
/// the device keeping it: a device the person let in with a ticket reads and writes their
/// workspace through such a copy, and is never named among its keepers. Before it caught up, the
/// copy reads what has not arrived yet as absent.
pub fn linked_and_caught_up(workspaces: &Workspaces) -> bool {
    tilo_server_protocol::WorkspaceId::parse(&workspace_id(workspaces))
        .is_some_and(|id| workspaces.member_settled(id))
}

/// [`apply`], once this device holds its person's workspace ([`when_held`]).
///
/// # Errors
/// As [`apply`], or these workspaces stopped before this device held it.
pub async fn apply_when_held<R: Resource>(
    workspaces: &Workspaces,
    resource: (&str, &str),
    action: Invoke<R>,
) -> Result<(), String> {
    if !when_held(workspaces).await {
        return Err(STOPPED.to_owned());
    }
    apply(workspaces, resource, action).await
}

/// Why a write waiting for the person's workspace was never made.
pub(crate) const STOPPED: &str = "this device stopped before it held your own workspace";

/// Why a computer that holds the person's identity but not their workspace does nothing in it:
/// only the device that made the root founded it, and a second one founded here would be another
/// workspace under the same id, which none of their other devices reads.
#[must_use]
pub fn not_held() -> String {
    "This computer has your Tilo identity but not your workspace, which only the device that \
     made your identity founds. Add this computer from a device of yours that has it: run `tilo \
     device add` there, then `tilo login <ticket>` here."
        .to_owned()
}

/// Found this device's person's workspace here, unless this device holds it
/// already, and answer its id. Only one device founds it: one whose person's
/// list says another device of theirs keeps it opens it there as a member
/// instead.
///
/// # Errors
/// Another device of the person keeps the workspace, or it could not be made.
pub async fn found(workspaces: &Workspaces, name: &str) -> Result<String, String> {
    let person = workspaces.device_cert().user_public_key;
    let id = tilo_action_policy::roles::person_workspace_id(&person);
    if holds_person_workspace_of(workspaces, &person).await {
        return Ok(id);
    }
    may_found(workspaces, &person).await?;
    let name = founded_name(workspaces, &person, name);
    workspaces.create_for(&name, Some(&id), person).await?;
    // The workspace is named after the person; so is the person in it.
    if let Err(error) = workspaces.name_person_here(&id, &name).await {
        tracing::warn!(%error, "the person was not named in their own workspace");
    }
    workspaces.list_known_for(&person).await;
    Ok(id)
}

impl Workspaces {
    /// Name this device's own person `name` in `workspace` and in every workspace this service
    /// holds, as a change the device this host signs as signs: what names the person in the
    /// workspace founded after them, whose member row otherwise reads no name while their desktop
    /// calls them by it. Naming them what they are already called writes nothing.
    ///
    /// # Errors
    /// The change could not be signed or taken in.
    pub async fn name_person_here(&self, workspace: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        let ask = super::collaboration::SignedAsk::here(self.device_cert(), rand::random());
        match self.name_self(workspace, ask, name).await {
            Ok(super::collaboration::Signing::Done(
                tilo_server_protocol::workspaces::WorkspacesReply::Named,
            )) => Ok(()),
            Ok(super::collaboration::Signing::Done(other)) => {
                Err(format!("the workspace answered no name: {other:?}"))
            }
            Ok(super::collaboration::Signing::Sign(_)) => {
                Err("the name is not this host's device's to sign".to_owned())
            }
            Err(error) => Err(error.to_string()),
        }
    }
}

/// [`found`] under the name a test fixture's person goes by: what a test that needs only the
/// workspace held calls, without naming its person. Production founds with the name the person
/// goes by, passed by its caller.
///
/// # Errors
/// As [`found`].
#[cfg(any(test, feature = "test-support"))]
pub async fn found_named_by_the_fixture(workspaces: &Workspaces) -> Result<String, String> {
    found(workspaces, "Ada").await
}

/// Whether this device may found `person`'s workspace: not when their list
/// says another of their devices keeps it, where this one opens it.
///
/// # Errors
/// Another device of the person keeps the workspace.
pub async fn may_found(workspaces: &Workspaces, person: &[u8; 32]) -> Result<(), String> {
    let id = tilo_action_policy::roles::person_workspace_id(person);
    if workspaces
        .kept_elsewhere(person)
        .await
        .iter()
        .any(|(workspace, _)| *workspace == id)
    {
        return Err(
            "your Servers workspace is kept on another of your devices; it reaches this one as \
             your other workspaces do"
                .into(),
        );
    }
    Ok(())
}

/// The first change of the resource `R` in `workspace`: made at time zero
/// under an actor derived from the resource's identity alone
/// ([`tilo_resource::genesis::actor`]), so every device makes the same change.
/// A person workspace's own record is named by its app and name, not founded
/// as a record with an id, so it stands on no chain of version steps and keeps
/// its first storage version: a type of a later one does not build here.
///
/// # Errors
/// The resource's initializer fails, which is a bug in it.
pub fn genesis<R: Resource>(workspace: &str) -> Result<automerge::AutoCommit, String> {
    const {
        assert!(
            R::VERSION == 1,
            "a person workspace's own record keeps its first storage version"
        );
    }
    let mut doc = automerge::AutoCommit::new().with_actor(tilo_resource::genesis::actor(
        "",
        R::KIND,
        workspace,
    ));
    R::initialize(&mut doc).map_err(|error| error.to_string())?;
    doc.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Genesis.change_message())
            .with_time(0),
    );
    Ok(doc)
}

/// The id of this device's person's workspace.
#[must_use]
pub fn workspace_id(workspaces: &Workspaces) -> String {
    person_workspace_id(&workspaces.device_cert().user_public_key)
}

/// The document the record `record` of `R` in `workspace` starts as where this device's store
/// holds none of it, as that store founds a record: the change every copy of the kind derives in
/// the workspace, the containers of `R`'s type in it and nothing else.
///
/// # Errors
/// The founding cannot be made, or the document refused it.
pub fn founded<R: Resource>(
    workspace: &str,
    record: &str,
) -> Result<automerge::AutoCommit, String> {
    use tilo_automerge::ApplyIncoming as _;
    let containers =
        collab_types::document::founding::of_kind(&tilo_resource::surface::surface_of::<R>());
    let scope = collab_types::document::founding::Scope {
        workspace,
        kind: R::KIND,
        id: record,
    };
    let founding = collab_types::document::founding::structure(scope, &containers)
        .map_err(|error| error.to_string())?;
    let mut doc = automerge::AutoCommit::new();
    doc.apply_incoming([founding])
        .map_err(|error| error.to_string())?;
    Ok(doc)
}

/// Apply `action` to the resource `(app, name)` of this device's person's
/// workspace, as this device.
///
/// # Errors
/// This device holds no copy of the workspace, the action was refused, or the
/// resource could not be written.
pub async fn apply<R: Resource>(
    workspaces: &Workspaces,
    resource: (&str, &str),
    action: Invoke<R>,
) -> Result<(), String> {
    apply_on(workspaces, &workspace_id(workspaces), resource, action).await
}

/// [`apply`] on `workspace`, which is this device's person's workspace.
///
/// # Errors
/// As [`apply`].
pub async fn apply_on<R: Resource>(
    workspaces: &Workspaces,
    workspace: &str,
    resource: (&str, &str),
    action: Invoke<R>,
) -> Result<(), String> {
    let cert = workspaces.device_cert().clone();
    let (app, name) = resource;
    let app = app.to_owned();
    // The record this writes, as the device addresses it: the worker that does its writes keeps
    // the record it leaves, so the next write of it starts from it rather than reading it whole.
    let keeps = format!("{workspace}/{app}/{name}");
    let record_app = app.clone();
    // Boxed: committing a write can apply a change of the person's own workspace in turn.
    Box::pin(
        workspaces.author_record_kept(workspace, (&app, R::KIND, name), move |doc| {
            invoke(doc, &cert, &record_app, action, &keeps)
        }),
    )
    .await
}

/// [`apply_on`] of several actions in one write of this device: the changes follow one another in
/// one document, so a record they found is founded once, at one author's first number. `optional`
/// names an action whose refusal keeps the others' write all the same, answered once that write
/// is kept.
///
/// # Errors
/// As [`apply`], and the refusal of the action `optional` names.
pub async fn apply_actions_on<R: Resource>(
    workspaces: &Workspaces,
    workspace: &str,
    resource: (&str, &str),
    actions: Vec<Invoke<R>>,
    optional: Option<usize>,
) -> Result<(), String> {
    let cert = workspaces.device_cert().clone();
    let (app, name) = resource;
    let app = app.to_owned();
    // The record this writes, as the device addresses it: the worker that does its writes keeps
    // the record it leaves, so the next write of it starts from it rather than reading it whole.
    let keeps = format!("{workspace}/{app}/{name}");
    let record_app = app.clone();
    let mut refused =
        Box::pin(
            workspaces.author_record_kept(workspace, (&app, R::KIND, name), move |doc| {
                let replica = Replica::<R>::from_doc(std::mem::take(doc))
                    .as_invoker(&hex::encode(cert.user_public_key))
                    .at_record(keeps);
                let mut replica = replica.in_app(&record_app, &app_label::<R>(&record_app));
                replica
                    .doc_mut()
                    .set_actor(automerge::ActorId::from(cert.device_public_key.to_vec()));
                let mut refused = None;
                for (at, action) in actions.into_iter().enumerate() {
                    if let Err(error) = replica
                        .apply(action)
                        .map(drop)
                        .map_err(|error| error.to_string())
                    {
                        if Some(at) == optional {
                            refused = Some(error);
                            continue;
                        }
                        std::mem::swap(doc, replica.doc_mut());
                        return Err(error);
                    }
                }
                std::mem::swap(doc, replica.doc_mut());
                Ok(refused)
            }),
        )
        .await?;
    match refused.take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The record kinds the system keeps, declared where the service starts: the person's own
/// records, what a workspace's owner alone keeps of it, and the workspace records kept for apps,
/// each from its type ([`super::system_records`]). Beside them, the records whose types live in
/// surfaces this crate keeps as bytes: the content a host refused, the calls that wait for their
/// person's yes, a workspace's shared desktop and the workspace's own record of its agents.
///
/// # Errors
/// A surface of a record the system keeps does not write as the file that record is judged by.
pub(crate) fn declare_kinds(surfaces: &collab_types::app_surface::Surfaces) -> Result<(), String> {
    super::system_records::declare(surfaces)?;
    // The workspace records the system keeps for apps, whether or not the app is installed here.
    #[cfg(not(target_arch = "wasm32"))]
    {
        // The content a host stopped keeping past a limit, kept in each workspace's store.
        super::keep_surface(
            surfaces,
            super::refused::APP,
            super::refused::surface().as_bytes(),
        )?;
        // The calls that wait for their person's yes, kept in each workspace's store.
        super::keep_surface(
            surfaces,
            tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
            super::asked_kept::surface().as_bytes(),
        )?;
        // A workspace's shared desktop, each person's view of it, and each window's view.
        surfaces.declare_system(
            tilo_desktop_model::ownership::DESKTOP_APP,
            tilo_desktop_model::record::layout(),
        );
        surfaces.declare_system(
            tilo_desktop_model::ownership::DESKTOP_APP,
            tilo_desktop_model::record::person_view(),
        );
        surfaces.declare_system(
            tilo_desktop_model::ownership::DESKTOP_APP,
            tilo_desktop_model::record::window_view(),
        );
    }
    // The workspace's own records of its agents and emoji: their kinds and verbs, kept as an
    // installed package's surface is, so this device decides the changes that name them. Those
    // kinds themselves are the system's, declared from their types above, and are left out of
    // this file's kinds.
    #[cfg(feature = "agents")]
    super::keep_surface(
        surfaces,
        tilo_workspace_agent::OWNER,
        include_bytes!("../../workspace-surface.json"),
    )?;
    Ok(())
}

/// Apply `action` to `doc`, a resource `R` of the app `app`, as `cert`'s person on
/// `cert`'s device.
///
/// # Errors
/// The action was refused.
pub(super) fn invoke<R: Resource>(
    doc: &mut automerge::AutoCommit,
    cert: &tilo_user_identity::DeviceCert,
    app: &str,
    action: Invoke<R>,
    keeps: &str,
) -> Result<(), String> {
    let person = tilo_actions::Acting::person(hex::encode(cert.user_public_key).as_str());
    invoke_acting(doc, (cert, person), app, action, keeps)
}

/// [`invoke`], as `acting` invokes it on `cert`'s device: what this device writes for whoever
/// asked it, which every holder decides as that invoker.
///
/// # Errors
/// The action was refused.
pub(super) fn invoke_acting<R: Resource>(
    doc: &mut automerge::AutoCommit,
    (cert, acting): (&tilo_user_identity::DeviceCert, tilo_actions::Acting),
    app: &str,
    action: Invoke<R>,
    keeps: &str,
) -> Result<(), String> {
    let replica = Replica::<R>::from_doc(std::mem::take(doc))
        .as_invoker_acting(acting)
        .at_record(keeps);
    // The record is the app's: every device decides the change against that app's surface, and
    // a change naming no app has one guessed from the kind's id, which the record's app does
    // not publish. This device's own actor is the genesis' already, and two devices continuing
    // it under that actor would make one sequence with two different changes.
    let mut replica = replica.in_app(app, &app_label::<R>(app));
    replica
        .doc_mut()
        .set_actor(automerge::ActorId::from(cert.device_public_key.to_vec()));
    let applied = replica
        .apply(action)
        .map(drop)
        .map_err(|error| error.to_string());
    std::mem::swap(doc, replica.doc_mut());
    applied
}

/// The name the app `app` shows in a record's history: the title `R`'s kind declares for it,
/// else the last segment of its id as a name.
fn app_label<R: Resource>(app: &str) -> String {
    if let Some(title) = tilo_resource::ResourceKind::of::<R>().app_title() {
        return title.to_owned();
    }
    let last = app.rsplit('.').next().unwrap_or(app);
    let mut chars = last.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

/// The resource `(app, name)` of this device's person's workspace as this
/// device reads it: its initial state while the workspace has none.
///
/// # Errors
/// The resource could not be read.
pub async fn read<R: Resource>(
    workspaces: &Workspaces,
    resource: (&str, &str),
) -> Result<R::State, String> {
    read_waiting_on::<R>(workspaces, &workspace_id(workspaces), resource).await
}

/// [`read`] of `workspace`, waiting for a record on its way: a reader that must not act on a
/// record half arrived, such as a device reading what another kept before its copy caught up.
///
/// # Errors
/// As [`read`].
pub async fn read_waiting_on<R: Resource>(
    workspaces: &Workspaces,
    workspace: &str,
    (app, name): (&str, &str),
) -> Result<R::State, String> {
    let state = read_prepared::<R>(workspaces, workspace, (app, name), true).await?;
    Ok(seen::<R>(state, &workspaces.revocations()))
}

/// [`read`] of `workspace`.
///
/// # Errors
/// As [`read`].
pub async fn read_on<R: Resource>(
    workspaces: &Workspaces,
    workspace: &str,
    (app, name): (&str, &str),
) -> Result<R::State, String> {
    let state = read_prepared::<R>(workspaces, workspace, (app, name), false).await?;
    Ok(seen::<R>(state, &workspaces.revocations()))
}

/// [`read_on`] as the record's own fields hold it, without what this host saw revoked: for the
/// one reader that compares the two, which writes back into the record what a raw write took out
/// of it ([`Workspaces::refresh_blocked`]). Every other read is [`read_on`].
pub(super) async fn read_as_written<R: Resource>(
    workspaces: &Workspaces,
    workspace: &str,
    resource: (&str, &str),
) -> Result<R::State, String> {
    read_prepared::<R>(workspaces, workspace, resource, false).await
}

/// The record as its fields hold it, for a record that `waiting` asks for once it is here, rather
/// than answering that it is still arriving: [`read_on`] and its kin hold what this host saw
/// revoked in it ([`seen`]).
async fn read_prepared<R: Resource>(
    workspaces: &Workspaces,
    workspace: &str,
    (app, name): (&str, &str),
    waiting: bool,
) -> Result<R::State, String> {
    let document = if waiting {
        workspaces
            .resource_document_waiting(workspace, app, name)
            .await
    } else {
        workspaces.resource_document(workspace, app, name).await
    };
    let replica = match document.map_err(|error| error.to_string())? {
        Some(bytes) => Replica::<R>::load(&bytes).map_err(|error| error.to_string())?,
        None => Replica::<R>::from_doc(genesis::<R>(workspace)?),
    };
    replica.state().map_err(|error| error.to_string())
}

/// `state` as this host reads a resource `R`: the person's devices record with every revocation
/// the host saw held in it ([`devices::Devices::seen`]), so a revocation a raw write took out of
/// the record since still counts; any other resource as it is. Every typed read of a record here
/// goes through this.
pub(crate) fn seen<R: Resource>(
    state: R::State,
    revocations: &tilo_user_identity::RevocationList,
) -> R::State {
    let mut state = state;
    if let Some(record) = (&mut state as &mut dyn std::any::Any).downcast_mut::<devices::Devices>()
    {
        *record = std::mem::take(record).seen(revocations.iter());
    }
    state
}

/// The document `(app, name)` of this device's person's workspace, saved: `None`
/// while the workspace holds none of it yet.
///
/// A caller that keeps its own Automerge structure under a resource address
/// reads and edits it here rather than as a typed [`Resource`]: the workspace
/// still carries it to the person's other devices as any resource, and each
/// device's write has an author and a history.
///
/// # Errors
/// This device holds no copy of the workspace, or the document could not be read.
pub async fn document(
    workspaces: &Workspaces,
    resource: (&str, &str),
) -> Result<Option<Vec<u8>>, String> {
    document_on(workspaces, &workspace_id(workspaces), resource).await
}

/// [`document`] of `workspace`.
///
/// # Errors
/// As [`document`].
pub async fn document_on(
    workspaces: &Workspaces,
    workspace: &str,
    (app, name): (&str, &str),
) -> Result<Option<Vec<u8>>, String> {
    workspaces
        .resource_document(workspace, app, name)
        .await
        .map_err(|error| error.to_string())
}
