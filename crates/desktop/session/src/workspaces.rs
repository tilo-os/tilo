//! The workspace menu's host rows, the directory they open, the person's own
//! workspaces as all their devices list them, and what the session says when
//! a workspace is left: the parts of workspaces the session itself cannot
//! answer, because they are the session's to know.
//!
//! A workspace's content — its strips, window groups and tabs — lives in the
//! workspace's collaboration and reaches every device that takes part in it.
//! What a device additionally needs is the *list*: which workspaces are this
//! person's, so that one made on the laptop appears on the board as well.
//! That list is a resource of the person's own workspace
//! ([`WorkspaceList`]), which the session follows at the device's daemon and
//! changes only through its typed actions; it keeps no copy of it.
//!
//! Each pass compares the shell with the shell as the last pass left it: a
//! workspace made, renamed, moved or taken off here since is written to the
//! list, and so are the workspaces the daemon finds on hosts and the
//! addresses this device reaches their hosts at. The session takes no
//! workspace in itself: the daemon's follower of the list does, at the device
//! hosting each one (`tilo_workspace_service`'s list keeping). What the list
//! says is then brought onto the shell: a workspace it shows on this device
//! is shown here once the daemon holds it, one taken off the list or kept off
//! this device is let go, and the shell takes the list's order. A workspace
//! the person joins is on the list too: the daemon lists it as it joins. Nothing
//! asks the devices on a timer. A session that knows its person's key and reaches no
//! daemon has no list to write and founds none: what it is asked to make or open
//! fails, saying why. One with no identity yet keeps no list either, and the
//! workspaces it makes are its own on this shell.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use tilo_desktop_model::{Workspace, WorkspaceId};

use tilo_session_core::desktop::state::DesktopHandle;
use tilo_startup_metrics::JOIN_FLOW_TARGET;

use crate::directory;
use crate::platform::notice::Notices;
use crate::workspace_settings;

/// How long a join may wait before the person is told the device keeping the workspace is still
/// being reached: a report only, the join going on as the link answers or ends.
#[cfg(not(target_family = "wasm"))]
const JOIN_REPORT_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

/// Say the person left the workspace `name` , and what became of its windows.
pub(crate) fn left_workspace(notices: &dyn Notices, name: &str) {
    crate::directory::workspace_notice(
        notices,
        (
            "session-left-workspace",
            Some("session-left-workspace-body"),
        ),
        &tilo_session_core::desktop::names::workspace(name),
    );
}

/// One of the person's devices as a workspace's settings offer it: whether the workspace shows
/// there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeviceChoice {
    /// The device, by its key.
    pub(crate) device: [u8; 32],
    /// What the person named it, as their devices know it.
    pub(crate) label: String,
    /// Whether the workspace shows on it.
    pub(crate) shown: bool,
    /// This device.
    pub(crate) here: bool,
}

/// How a workspace came to this session, which says whether the person goes there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// The person joined it here: they land in the workspace they joined.
    Joined,
    /// Their list brought it from another of their devices, with nobody here asking for it: it
    /// stands here and the person stays in the workspace they are in, so a window they open
    /// as it arrives is a window of the workspace they opened it in.
    Listed,
}

/// The person's devices and the writes of their list this session asks the daemon for: the list
/// and the devices themselves are the daemon's, read through its view and its parts.
/// One change asked of the daemon's list: its action, and the arguments it takes.
type ListAsk = (String, serde_json::Map<String, serde_json::Value>);

pub(crate) struct Personal {
    /// This device, as the person's list names it.
    device: [u8; 32],
    /// The person this device belongs to, by their root key.
    person: [u8; 32],
    /// What this device is called, as its own certificate names it.
    label: String,
    /// The list commands sent at the view revision they answered: a later pass that would ask the
    /// same ones before the daemon answers asks nothing.
    sent: RefCell<Option<(u64, Vec<ListAsk>)>>,
    /// The view revision the open sheet was last fed at.
    seen: Cell<u64>,
    /// The workspaces whose host has not taken this device in yet that the person was told of.
    told_awaiting: BTreeSet<WorkspaceId>,
    /// How each workspace stood on this device when the person was last told, as the device's
    /// daemon says it: told once each time it moves.
    told_standing: BTreeMap<WorkspaceId, tilo_workspace_service::workspaces::sync::Status>,
    /// The workspaces the daemon's list has named: one it names no more has gone.
    listed_seen: RefCell<BTreeSet<WorkspaceId>>,
    /// The workspaces whose member list named this device: one that names it no more has left it.
    in_members: RefCell<BTreeSet<WorkspaceId>>,
}

impl Personal {
    /// This device as a session on the person's workspaces, reading their list and devices at the
    /// device's daemon: nothing is followed here, the daemon holds both.
    pub(crate) fn open(identity: &tilo_network_actor::DeviceIdentity) -> Self {
        Self {
            device: identity.device_cert.device_public_key,
            person: identity.device_cert.user_public_key,
            label: identity.device_cert.device_label.clone(),
            sent: RefCell::default(),
            seen: Cell::new(0),
            told_awaiting: BTreeSet::new(),
            told_standing: BTreeMap::new(),
            listed_seen: RefCell::default(),
            in_members: RefCell::default(),
        }
    }

    /// The person's devices as a workspace's settings offer them, this device always among them:
    /// whether the workspace shows on each, and which one is this device.
    /// Empty for a workspace the person's list does not name.
    pub(crate) fn device_choices(
        &self,
        workspace: WorkspaceId,
        view: &crate::workspace_view::WorkspaceView,
    ) -> Vec<DeviceChoice> {
        let Some(entry) = view
            .listed()
            .into_iter()
            .find(|listed| listed.id == workspace.to_string())
        else {
            return Vec::new();
        };
        // The person's devices as their own workspace names them: an agent's or a script's key
        // shows no desktop, and a device their root took back shows nothing.
        let own = WorkspaceId::parse(&tilo_server_protocol::servers::person_workspace_id(
            &self.person,
        ));
        let mut devices: Vec<([u8; 32], String)> = own
            .and_then(|own| {
                view.part::<Vec<crate::workspace_view::DeviceChoiceReading>>(
                    own,
                    crate::workspace_view::Part::Devices,
                )
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|listed| !listed.revoked)
            .map(|listed| (listed.key, listed.label))
            .collect();
        if !devices.iter().any(|(device, _)| *device == self.device) {
            devices.push((self.device, self.label.clone()));
        }
        devices
            .into_iter()
            .map(|(device, label)| DeviceChoice {
                device,
                label: tilo_user_identity::device_name(&label)
                    .unwrap_or_default()
                    .to_owned(),
                shown: !entry.kept_off.contains(&device),
                here: device == self.device,
            })
            .collect()
    }

    /// Whether `device` is the device this session runs on.
    pub(crate) fn is_this_device(&self, device: &[u8; 32]) -> bool {
        *device == self.device
    }

    /// Whether the workspace shows on `device`, as the person's list says; `None` for a workspace
    /// it does not name.
    pub(crate) fn shown_on(
        workspace: WorkspaceId,
        device: &[u8; 32],
        view: &crate::workspace_view::WorkspaceView,
    ) -> Option<bool> {
        view.listed()
            .into_iter()
            .find(|listed| listed.id == workspace.to_string())
            .map(|listed| !listed.kept_off.contains(device))
    }

    /// Show the workspace on `device`, or keep it off there: the daemon writes the person's list.
    /// Returns whether a change was asked for.
    pub(crate) fn set_shown(
        &self,
        workspace: WorkspaceId,
        device: [u8; 32],
        shown: bool,
        view: &crate::workspace_view::WorkspaceView,
    ) -> bool {
        if !matches!(Self::shown_on(workspace, &device, view), Some(current) if current != shown) {
            return false;
        }
        self.ask(
            view,
            crate::workspace_view::SHOW,
            serde_json::Map::from_iter([
                ("workspace".to_owned(), workspace.to_string().into()),
                ("device".to_owned(), hex::encode(device).into()),
                ("shown".to_owned(), shown.into()),
            ]),
        )
    }

    /// Ask the daemon's list `action` with `arguments`, once: a pass before it answers that would
    /// ask the same asks nothing again.
    fn ask(
        &self,
        view: &crate::workspace_view::WorkspaceView,
        action: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> bool {
        let asked = (action.to_owned(), arguments.clone());
        let revision = view.revision();
        {
            let mut sent = self.sent.borrow_mut();
            match sent.as_mut() {
                Some((at, asks)) if *at == revision => {
                    if asks.contains(&asked) {
                        return true;
                    }
                    asks.push(asked);
                }
                _ => *sent = Some((revision, vec![asked])),
            }
        }
        let answer = view.ask_account(crate::workspace_view::LIST, action, arguments);
        let action = action.to_owned();
        drop(crate::landing::off_loop(async move {
            if let Err(error) = answer.await {
                tracing::warn!(%error, %action, "the person's workspace list took no change");
            }
        }));
        true
    }

    /// Whether the person is to be told `workspace` waits for its host: once, not on every pass.
    pub(crate) fn told_awaiting(&mut self, workspace: WorkspaceId) -> bool {
        self.told_awaiting.insert(workspace)
    }

    /// Whether the person is yet to hear that `workspace` stands as `status` on this device: once
    /// each time it moves.
    pub(crate) fn tell_standing(
        &mut self,
        workspace: WorkspaceId,
        status: tilo_workspace_service::workspaces::sync::Status,
    ) -> bool {
        self.told_standing.insert(workspace, status) != Some(status)
    }

    /// Keep the workspaces the daemon lists: one it lists no more has gone from this device.
    pub(crate) fn note_listed(&self, listed: &BTreeSet<WorkspaceId>) {
        self.listed_seen.borrow_mut().extend(listed.iter().copied());
    }

    /// Whether `workspace` was listed and is named no more: it is off the person's list, here or
    /// elsewhere, and this device lets it go.
    pub(crate) fn was_listed(&self, workspace: WorkspaceId) -> bool {
        self.listed_seen.borrow().contains(&workspace)
    }

    /// Whether `workspace`'s member list named this device once and names it no more: the person
    /// left it, or was taken out of it. A list that never named the device says nothing of it.
    pub(crate) fn left_members(&self, workspace: WorkspaceId, named: bool) -> bool {
        let mut members = self.in_members.borrow_mut();
        if named {
            members.insert(workspace);
            return false;
        }
        members.remove(&workspace)
    }

    /// Whether the view moved since the open sheet was last fed: what it shows of the person's
    /// devices may have too.
    pub(crate) fn moved(&self, view: &crate::workspace_view::WorkspaceView) -> bool {
        let revision = view.revision();
        let moved = revision != self.seen.get();
        self.seen.set(revision);
        moved
    }

    /// Take `workspace` off the person's list, as they leave it here.
    pub(crate) fn unlist(
        &self,
        workspace: WorkspaceId,
        view: &crate::workspace_view::WorkspaceView,
    ) -> bool {
        if workspace.is_nil() {
            return false;
        }
        self.ask(
            view,
            crate::workspace_view::UNLIST,
            serde_json::Map::from_iter([("workspace".to_owned(), workspace.to_string().into())]),
        )
    }

    /// Send what the shell shows that the daemon's list does not: a workspace renamed, and the
    /// person's order. A workspace taken off the shell is unlisted where they leave it.
    pub(crate) fn sync(&self, view: &crate::workspace_view::WorkspaceView, handle: &DesktopHandle) {
        let listed = view.listed();
        let shell = shown(handle);
        for (workspace, name) in &shell {
            let Some(entry) = listed.iter().find(|held| held.id == workspace.to_string()) else {
                continue;
            };
            if !name.trim().is_empty() && entry.name != *name {
                self.ask(
                    view,
                    crate::workspace_view::RENAME,
                    serde_json::Map::from_iter([
                        ("workspace".to_owned(), workspace.to_string().into()),
                        ("name".to_owned(), name.clone().into()),
                    ]),
                );
            }
        }
        let order: Vec<String> = listed.iter().map(|entry| entry.id.clone()).collect();
        let here: Vec<String> = shell
            .iter()
            .map(|(workspace, _)| workspace.to_string())
            .filter(|workspace| order.contains(workspace))
            .collect();
        for pair in here.windows(2) {
            let [previous, workspace] = pair else {
                continue;
            };
            let at = |which: &str| order.iter().position(|listed| listed == which);
            let (Some(after), Some(from)) = (at(previous), at(workspace)) else {
                continue;
            };
            if from != after.saturating_add(1) {
                self.ask(
                    view,
                    crate::workspace_view::PLACE,
                    serde_json::Map::from_iter([
                        ("workspace".to_owned(), workspace.clone().into()),
                        ("after".to_owned(), previous.clone().into()),
                    ]),
                );
            }
        }
    }
}

/// The shell's workspaces, by id with their names, in its order.
fn shown(handle: &DesktopHandle) -> Vec<(WorkspaceId, String)> {
    handle.read(|tree| {
        tree.workspaces
            .iter()
            .map(|workspace| (workspace.id(), workspace.name.clone()))
            .collect()
    })
}

/// Put this session's workspaces in the person's order: the workspaces the list names, in its
/// order, then the rest as they were. Whether they moved.
/// Call the workspaces on `handle`'s shell what their own governance records, each by its id with
/// its name, whether or not the person's list was read: an empty name is no name and leaves the
/// shell's own. Whether any was called otherwise.
pub(crate) fn names_from_their_workspaces(
    handle: &DesktopHandle,
    view: &crate::workspace_view::WorkspaceView,
) -> bool {
    let present: Vec<WorkspaceId> =
        handle.read(|tree| tree.workspaces.iter().map(Workspace::id).collect());
    let names: Vec<(WorkspaceId, String)> = view
        .listed()
        .into_iter()
        .filter_map(|listed| Some((WorkspaceId::parse(&listed.id)?, listed.name)))
        .filter(|(workspace, name)| present.contains(workspace) && !name.trim().is_empty())
        .collect();
    name_shown(handle, &names)
}

/// Call the workspaces on `handle`'s shell what the person's list calls them, each by its id with
/// its name: an empty name is no name and leaves the shell's own. Whether any was called
/// otherwise.
fn name_shown(handle: &DesktopHandle, names: &[(WorkspaceId, String)]) -> bool {
    let mut tree = handle.read(Clone::clone);
    let mut changed = false;
    for (workspace, name) in names {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        if let Some(held) = tree
            .workspaces
            .iter_mut()
            .find(|held| held.id() == *workspace)
            && held.name != name
        {
            name.clone_into(&mut held.name);
            changed = true;
        }
    }
    if changed {
        handle.replace_tree(tree);
    }
    changed
}

/// The person's own workspaces as this session follows them at `daemon`: nothing when this
/// computer knows no identity to follow them for.
pub(crate) fn personal_for(
    _daemon: &tilo_session_client::daemon_documents::DaemonShell,
    _wake: &tilo_service::Wake,
) -> Option<RefCell<Personal>> {
    Some(RefCell::new(Personal::open(
        &crate::sync::device_identity()?
    )))
}

impl crate::Shared {
    /// Give every workspace on the shell that is nobody's yet the owner its governance names: the
    /// person at this device for their own — the one their devices founded with their root, one
    /// made here, or one made on another device of theirs — and, for a workspace joined through
    /// its API, the owner its host's governance has, which this device learns when the workspace
    /// comes here. A workspace whose owner is not known here keeps none, and never takes this
    /// person's: a host's workspace is not theirs to claim. One naming someone else keeps that
    /// name: ownership moves through the workspace's own governance, never here.
    /// Run after every pass, so a session this device kept from before its workspaces were anyone's is
    /// claimed the first time it is shown, and a workspace made here or joined here is claimed as
    /// it arrives. A session kept from before this device had an identity is theirs all the same: one
    /// naming them as the login account at it is claimed for who they are now. A pass with nothing
    /// to claim writes nothing.
    /// Who each workspace has in it follows the same rule: what the workspace's own governance here
    /// names is what the session shows, so a change another member's device made shows on this session.
    pub(crate) fn own_workspaces(&self) {
        let mut tree = self.handle.read(Clone::clone);
        let mut changed = false;
        // The workspaces on the shell this device is founding or about to: an ask of one of them
        // waits for the founding to land and is delivered then, rather than refused for a
        // workspace this device is making ([`crate::session_services::SessionServices::hold_founding`]).
        let mut founding = BTreeSet::new();
        for workspace in &mut tree.workspaces {
            // The person's own workspace is founded once, by the device that made their root
            // (`devices#found`), and it is the one they work in first: the shell never founds it.
            let own = crate::identity::persons_workspace(&self.person) == Some(workspace.id());
            if let Some(view) = &self.view
                && !own
                && !workspace.id().is_nil()
                && !view.holds(workspace.id())
                // A founding that failed is tried again when another founding lands, not on every
                // pass: until then nothing waits on it, and an ask of it hears what the daemon
                // said.
                && !view.founding_failed(workspace.id())
            {
                founding.insert(workspace.id().to_string());
                // A workspace made on this session is a workspace from here on, not only
                // this session's: the device's daemon founds it (`account/workspaces#create`)
                // and keeps it, off the loop: the pass after it landed sees it held.
                let (view, id) = (std::sync::Arc::clone(view), workspace.id());
                // The name it is founded under is the one a person reads: a workspace nobody
                // named keeps no name of its own, and a workspace is founded under a name, so
                // the word the session reads for it stands in until one is given.
                let name = tilo_session_core::desktop::names::workspace(&workspace.name);
                let told = name.clone();
                let founded = crate::landing::off_loop(async move { view.found(id, &name).await });
                // A founding that failed is tried again when the next one ends, and the person
                // hears why the workspace is not on the service yet: never a silent sole copy on
                // this layout.
                let sync = self.sync.clone();
                self.landings.then(founded, {
                    let notifications = Rc::clone(&self.notifications);
                    move |outcome| match outcome {
                        Some(Err(error)) => notifications
                            .borrow()
                            .tell(&crate::notices::workspace_not_founded_notice(&told, &error)),
                        Some(Ok(())) => {
                            // The workspace is held here now, as one joined is: its live session
                            // opens, so this device says who is here in it and hears who else is.
                            if let Some(sync) = &sync {
                                sync.workspace_arrived();
                            }
                        }
                        None => {}
                    }
                });
            }
            if workspace
                .policy
                .owner()
                .is_some_and(|owner| !self.earlier.iter().any(|earlier| earlier == owner))
            {
                continue;
            }
            if let Some(owner) = self.owner_of(workspace.id()) {
                workspace.policy.set_owner(owner);
                changed = true;
            } else {
                tracing::debug!(
                    workspace = %workspace.id(),
                    "a workspace on the session is nobody's this pass: nothing may be done in it"
                );
            }
        }
        if changed {
            self.handle.replace_tree(tree);
        }
        self.session_services.keep_founding(founding);
        self.session_services.release_founding();
        self.project_governance();
    }

    /// Who the governance of a workspace names as its owner: its own, when this device holds it,
    /// else the person at this device for one this device is founding, which no governance has
    /// yet. A workspace founded before this device had an identity names the person by the id they
    /// went by then; it is theirs as the person they are now, which is what their own actions in it
    /// are decided as. `None` for every other workspace not held here yet — one joined through an
    /// API, or one the person's list names that this device is entering, which may be someone
    /// else's they were let in to: whose it is waits for its governance.
    fn owner_of(&self, workspace: WorkspaceId) -> Option<String> {
        if let Some(view) = &self.view
            && let Ok(owner) = view.owner_of(&workspace.to_string())
        {
            return Some(if self.earlier.contains(&owner) {
                self.person.clone()
            } else {
                owner
            });
        }
        // A workspace the daemon holds nothing of yet is one this device is founding, or a kept
        // one no device lists: the person's here.
        (!self.view.as_ref().is_some_and(|view| view.holds(workspace))).then(|| self.person.clone())
    }

    /// Open a listed workspace on this session, named `name` , through the session's own action for
    /// making one: a workspace of the person's that their other device made opens here without
    /// joining anything anew.
    pub(crate) fn add_workspace(
        &self,
        workspace: &str,
        name: &str,
        arrival: Arrival,
    ) -> Result<(), String> {
        let mut args = serde_json::Map::from_iter([
            (
                "workspace".to_owned(),
                serde_json::Value::from(workspace.to_owned()),
            ),
            ("name".to_owned(), serde_json::Value::from(name.to_owned())),
        ]);
        if arrival == Arrival::Listed {
            args.insert("background".to_owned(), serde_json::Value::from(true));
        }
        self.ask_of_shell("new-workspace", &args)
    }

    /// Give this computer the workspace a join chose, and come into it the way the join named:
    /// through its API, or with the invitation it holds. What the workspace held before this
    /// device arrived comes with it.
    /// A joined workspace the session does not already hold is admitted before it is put on the shell
    /// ([`Self::redeem_invitation`]): a host that refuses leaves the person where they were, with
    /// no empty workspace to arrive in and vanish from.
    pub(crate) fn add_joined_workspace(&self, joined: &directory::Joined) -> Result<(), String> {
        let Some(workspace) = WorkspaceId::parse(&joined.granted.workspace) else {
            return Err(tilo_session_core::desktop::i18n::t(
                "desktop-joined-workspace-unknown",
            ));
        };
        if matches!(joined.granted.way, tilo_workspace_directory::Way::Native(_)) {
            if self.view.is_none() {
                return Err("This session cannot reach the invitation's workspace holder.".into());
            }
            if self.holds(workspace) {
                return Err("This workspace is already on this device.".into());
            }
        }
        self.redeem_invitation(joined);
        Ok(())
    }

    /// Come into the workspace a join chose, off the loop, through its API or
    /// with its invitation: this device becomes a member of the workspace and
    /// takes in its state. A
    /// session that holds no workspaces, or takes no part in the collaboration
    /// peer network,
    /// shows the workspace with what this computer itself keeps in it.
    ///
    /// A workspace the session does not already hold is put on it when the
    /// host admits this device ([`Self::follow_enrollments`]), not before: a
    /// host that refuses leaves the person where they were, and no empty
    /// workspace is ever shown to arrive in and vanish from.
    fn redeem_invitation(&self, joined: &directory::Joined) {
        let Some(workspace) = WorkspaceId::parse(&joined.granted.workspace) else {
            tracing::info!(
                target: JOIN_FLOW_TARGET,
                workspace = %joined.granted.workspace,
                outcome = "not joined",
                "join: the workspace id does not parse, so no invitation can be presented"
            );
            return;
        };
        let Some(view) = &self.view else {
            // A workspace is joined at the device's daemon, which holds the device's key and keeps
            // the workspace: a session that reaches none joins nothing, and says so rather than
            // keep a workspace of its own that no one else could enter.
            tracing::info!(
                target: JOIN_FLOW_TARGET,
                workspace = %joined.granted.workspace,
                outcome = "no daemon",
                "join: this session reaches no device daemon, so the workspace is not joined"
            );
            self.directory_store
                .set_note(Some(tilo_session_core::desktop::i18n::t(
                    "desktop-workspace-not-held",
                )));
            return;
        };
        // An invitation is redeemed, and an open entry entered, by the device's daemon: the
        // process that holds the device's key signs its admission.
        let arguments = match &joined.granted.way {
            tilo_workspace_directory::Way::Invitation(invitation) => Some(
                serde_json::Map::from_iter([("invite".to_owned(), invitation.clone().into())]),
            ),
            tilo_workspace_directory::Way::Native(locator) => locator
                .to_link()
                .map(|invite| serde_json::Map::from_iter([("invite".to_owned(), invite.into())])),
            tilo_workspace_directory::Way::Entry(host) => {
                serde_json::to_value(host).ok().map(|host| {
                    serde_json::Map::from_iter([
                        (
                            "workspace".to_owned(),
                            joined.granted.workspace.clone().into(),
                        ),
                        ("host".to_owned(), host),
                    ])
                })
            }
        };
        let Some(arguments) = arguments else {
            tracing::info!(
                target: JOIN_FLOW_TARGET,
                workspace = %joined.granted.workspace,
                outcome = "not joined",
                "join: the native invitation link is malformed"
            );
            self.directory_store
                .set_note(Some("the native invitation link is malformed".to_owned()));
            return;
        };
        tracing::info!(
            target: JOIN_FLOW_TARGET,
            workspace = %joined.granted.workspace,
            "join: the join is presented to the device's daemon"
        );
        let asked = view.ask_account(
            runtime_collab::wire::shell::LIST,
            runtime_collab::wire::shell::JOIN,
            arguments,
        );
        self.directory_store
            .expect_enrollment(&joined.granted.workspace, &joined.name);
        #[cfg(not(target_family = "wasm"))]
        {
            let wake = Arc::clone(&self.wake_handle);
            drop(crate::landing::off_loop(async move {
                tokio::time::sleep(JOIN_REPORT_AFTER).await;
                wake();
            }));
        }
        let joins = Rc::clone(&self.joins);
        self.landings
            .then(crate::landing::off_loop(asked), move |outcome| {
                let result = match outcome {
                    // The daemon's answer says which way the join went and, when it gave
                    // nothing, its code: a typed answer, never a string sorted here.
                    Some(Ok(answer)) => {
                        tilo_session_client::EnrollFailure::from_join_answer(&answer)
                            .map_or(Ok(()), Err)
                    }
                    // The action did not answer: this computer's own Tilo lost it.
                    Some(Err(error)) => Err(tilo_session_client::EnrollFailure::Device(error)),
                    None => return,
                };
                joins.borrow_mut().push(tilo_session_client::Enrolled {
                    workspace_id: workspace,
                    result,
                });
            });
    }

    /// Tell the person, if the join still waits, that the device keeping the workspace is still
    /// being reached: a report only, said once, and the join goes on.
    pub(crate) fn report_still_reaching(&self) {
        let Some(name) = self.directory_store.take_still_reaching(JOIN_REPORT_AFTER) else {
            return;
        };
        crate::directory::still_reaching_notice(&*self.telling(), &name);
    }

    /// The name the workspace's governance gives it, once this device holds the workspace: the one
    /// name every device and list of it reads, which the shell shows as its own. `None` while this
    /// device holds none of it, or it names none.
    pub(crate) fn listed_name(&self, workspace: WorkspaceId) -> Option<String> {
        let name = self.view.as_ref()?.workspace_name(workspace)?;
        let name = name.trim();
        if name.is_empty() {
            None
        } else {
            Some(name.to_owned())
        }
    }

    /// Land in a workspace once the device holds it, or report why the invitation failed
    /// without disturbing workspaces already on the shell.
    #[allow(
        clippy::too_many_lines,
        reason = "one pass over every enrollment that settled since the last"
    )]
    pub(crate) fn follow_enrollments(&self) {
        let mut settled = false;
        let settling = std::mem::take(&mut *self.joins.borrow_mut());
        let mut arriving = Vec::new();
        for enrolled in settling {
            // The daemon answers the join before this session's view of it hears the workspace
            // arrive, and the shell puts on only a workspace this device holds: the landing waits
            // for the view rather than be refused for good.
            if enrolled.result.is_ok()
                && self
                    .view
                    .as_ref()
                    .is_some_and(|view| !view.holds(enrolled.workspace_id))
            {
                arriving.push(enrolled);
                continue;
            }
            let key = enrolled.workspace_id.to_string();
            let named_on_shell = self.handle.read(|tree| {
                tree.workspaces
                    .iter()
                    .find(|workspace| workspace.id() == enrolled.workspace_id)
                    .map(|workspace| workspace.name.clone())
            });
            // The name the workspace goes by: the one its own governance gives it, which this
            // device holds the moment its host admits it — every device and list of the workspace
            // reads that one name, and the shell shows it. Until then the name the site listed it
            // under says which workspace is meant: a join that is
            // refused says which workspace stayed away the same way, and one nothing has named is
            // the shell's own word for a workspace, never the id it is numbered by.
            let listed = self
                .listed_name(enrolled.workspace_id)
                .or_else(|| self.directory_store.listed_name(&key))
                .or(named_on_shell)
                .map_or_else(
                    || tilo_session_core::desktop::names::workspace(""),
                    |name| tilo_session_core::desktop::names::workspace(&name),
                );
            match &enrolled.result {
                Ok(()) => {
                    tracing::info!(
                        target: JOIN_FLOW_TARGET,
                        workspace = %key,
                        name = %listed,
                        outcome = "enrolled",
                        "join: the host admitted this device and the workspace is held here"
                    );
                    // The workspace's live session opens now, not when a key of some workspace
                    // next moves here: where this session takes part in the peer network.
                    if let Some(sync) = self.sync.as_deref() {
                        sync.workspace_arrived();
                    }
                    // The workspace is put on the shell now, once the host admitted this
                    // device: the person lands in the workspace they joined,
                    // and the session a refused join left is the session it found.
                    self.open_joined_workspace(&key, &listed, Arrival::Joined);
                    // The person is told the workspace is theirs now, where they are: the sheet
                    // closed as soon as they chose Join, and this is what became of it.
                    crate::directory::joined_notice(&*self.telling(), &listed);
                }
                // This computer could not take the workspace in: nothing was
                // refused, so the workspace it made for the join stays and
                // the join is offered again.
                Err(error) if error.is_device_failure() => {
                    tracing::warn!(
                        target: JOIN_FLOW_TARGET,
                        workspace = %key,
                        name = %listed,
                        %error,
                        outcome = "deferred",
                        "join: this computer could not take the workspace in; the join stays for the next attempt"
                    );
                }
                Err(error) => {
                    tracing::info!(
                        target: JOIN_FLOW_TARGET,
                        workspace = %key,
                        name = %listed,
                        %error,
                        outcome = "refused",
                        "join: the host refused the enrollment and the person stays where they were"
                    );
                    // An invitation adds nothing to the shell until it succeeds. The person's
                    // list may have brought the workspace here in the meantime. Leaving it
                    // would unlist it on their other devices too. `follow_personal` handles loss
                    // of the workspace or membership independently.
                    tracing::warn!(%key, %error, "a workspace was not joined");
                }
            }
            self.directory_store
                .enrolled(&key, &listed, &enrolled.result);
            settled = true;
        }
        self.joins.borrow_mut().extend(arriving);
        let Some(state) = &self.directory else {
            return;
        };
        if settled {
            // The sheet lists the directory as it now stands, a refusal included: its row says the
            // join did not happen and offers to join again, so the directory a person opens next is
            // not the one they left while the join was on its way.
            state.show(
                self.directory_store
                    .view(&crate::platform::directory::held(&self.handle)),
            );
            if !self.directory_store.settling() {
                // The person lands in the workspace they joined: the directory has nothing left to
                // say.
                state.close();
            }
        }
    }

    /// What the person's own records say: their workspaces as all their devices hold them, and what
    /// this device did since the last pass.
    pub(crate) fn follow_records(&self) {
        self.follow_data_usage();
        #[cfg(target_os = "linux")]
        {
            self.follow_nearby();
        }
        self.follow_personal();
    }

    /// Count what this device did since the last pass into the person's records, through the verb
    /// of the service that holds them.
    fn follow_data_usage(&self) {
        self.table.follow(
            &mut self.services.borrow_mut(),
            &self.handle,
            self.view.as_deref(),
        );
    }

    /// Answer what a Nearby Send asked of the seat's shell since the last pass: the thread that
    /// reads the files a send hands over cannot touch the shell, so it asks the loop here.
    #[cfg(target_os = "linux")]
    fn follow_nearby(&self) {
        self.nearby.answer(&self.handle, self.view.as_deref());
    }

    /// Show every workspace the daemon's published list names and holds, in the person's order:
    /// what the shell shows even before the list document says which workspaces are theirs.
    fn show_listed_workspaces(&self, view: &crate::workspace_view::WorkspaceView) -> bool {
        let present: BTreeSet<WorkspaceId> = self
            .handle
            .read(|tree| tree.workspaces.iter().map(Workspace::id).collect());
        let mut opened = false;
        // A workspace the person deleted is still listed and held by the daemon until its
        // deletion lands there: showing it again would put back what the person said to delete.
        // One the daemon refuses is shown again once it answers, as the person hears why.
        let going: BTreeSet<WorkspaceId> = self
            .deletions
            .borrow()
            .iter()
            .map(|(workspace, _, _)| *workspace)
            .collect();
        for listed in view.listed() {
            let Some(id) = WorkspaceId::parse(&listed.id) else {
                continue;
            };
            if view.holds(id) && !present.contains(&id) && !going.contains(&id) {
                self.open_joined_workspace(&listed.id, &listed.name, Arrival::Listed);
                opened = true;
            }
        }
        opened
    }

    /// Keep the person's own workspaces as their daemon holds them: show here what it lists and
    /// holds, take off the shell what it no longer holds, and send what the person changed here —
    /// a rename, an order — to the daemon's list.
    pub(crate) fn follow_personal(&self) {
        let Some(personal) = &self.personal else {
            return;
        };
        let Some(view) = self.view.as_deref() else {
            return;
        };
        // What a workspace on the shell is called is what its governance records, read live as
        // every workspace's name is: a rename reaches every device that shows one.
        names_from_their_workspaces(&self.handle, view);
        // The daemon's own list says what it holds, in the person's order: a workspace it names
        // and holds is shown here.
        let mut changed = self.show_listed_workspaces(view);
        let device = personal.borrow().device;
        // The daemon's list as it stands: a workspace it listed once and lists no more is off the
        // person's list here or elsewhere, and this device lets it go.
        let listed: BTreeSet<WorkspaceId> = view
            .listed()
            .into_iter()
            .filter_map(|listed| WorkspaceId::parse(&listed.id))
            .collect();
        personal.borrow().note_listed(&listed);
        for (workspace, _) in shown(&self.handle) {
            if workspace.is_nil()
                || view.holds(workspace)
                || view.is_founding(workspace)
                || self.awaited_workspace() == Some(workspace)
                || !personal.borrow().was_listed(workspace)
            {
                continue;
            }
            self.release_workspace(workspace);
            changed = true;
        }
        // A workspace whose member list named this device and names it no more: the person left it,
        // or was taken out of it.
        for workspace in view.workspaces() {
            let named = view
                .reading(workspace, |reading| {
                    reading.roster_devices.contains(&device)
                })
                .unwrap_or(false);
            if personal.borrow_mut().left_members(workspace, named) {
                self.release_workspace(workspace);
                changed = true;
            }
        }
        // A workspace the daemon lists and holds but whose host has not taken this device in yet:
        // the person is told once.
        for (workspace, name) in shown(&self.handle) {
            let Some(host) = view.awaited_host(workspace) else {
                continue;
            };
            if personal.borrow_mut().told_awaiting(workspace) {
                crate::directory::awaiting_notice(&*self.telling(), &name, &host);
                tracing::info!(
                    target: JOIN_FLOW_TARGET,
                    %workspace,
                    %host,
                    "the person is told this device waits for the workspace's host to take it in"
                );
            }
        }
        // What the person did on this shell since — a rename, an order — goes to the daemon's
        // list; a workspace they leave is unlisted where they leave it.
        personal.borrow().sync(view, &self.handle);
        if changed {
            self.keep_layout();
        }
        if personal.borrow().moved(view) {
            self.ws_settings_fed.set(None);
            workspace_settings::refresh(
                self.workspace_settings.as_ref(),
                &self.workspace_settings_feed(),
            );
        }
    }

    /// Take a workspace off this session through the session's own action, which refuses to leave the
    /// person with none.
    pub(crate) fn release_workspace(&self, workspace: WorkspaceId) {
        let Some((name, strips)) = self.handle.read(|tree| {
            tree.workspaces
                .iter()
                .find(|held| held.id() == workspace)
                .map(|held| (held.name.clone(), held.strips.len()))
        }) else {
            tracing::info!(
                target: JOIN_FLOW_TARGET,
                %workspace,
                outcome = "gone",
                "join: the workspace is not on this session to take away"
            );
            return;
        };
        let args = serde_json::Map::from_iter([(
            "workspace".to_owned(),
            serde_json::Value::from(workspace.to_string()),
        )]);
        match self.ask_of_shell("leave-workspace", &args) {
            Ok(()) => tracing::info!(
                target: JOIN_FLOW_TARGET,
                %workspace,
                name = %name,
                strips,
                "join: the workspace is taken off this session"
            ),
            Err(error) => {
                // The session keeps its one workspace: the person is never left with none, and the
                // list brings it back on the next pass.
                tracing::debug!(%error, %workspace, "a workspace not shown here was not taken off the session");
                tracing::info!(
                    target: JOIN_FLOW_TARGET,
                    %workspace,
                    name = %name,
                    %error,
                    outcome = "kept",
                    "join: the session would not take the workspace away"
                );
            }
        }
    }

    /// Whether `workspace` is on this session.
    fn holds(&self, workspace: WorkspaceId) -> bool {
        self.handle
            .read(|tree| tree.workspaces.iter().any(|held| held.id() == workspace))
    }

    /// Open the workspace `workspace_id` on this session under `name` , through the session's own action
    /// for making one: the person lands in the workspace they joined ([`Arrival::Joined`]), one
    /// their list brought stands on the shell behind where they are ([`Arrival::Listed`]), and the
    /// session keeps it from then on.
    fn open_joined_workspace(&self, workspace_id: &str, name: &str, arrival: Arrival) {
        if let Err(error) = self.add_workspace(workspace_id, name, arrival) {
            tracing::warn!(%error, %workspace_id, "a joined workspace was not opened");
            tracing::info!(
                target: JOIN_FLOW_TARGET,
                workspace = %workspace_id,
                name = %name,
                %error,
                outcome = "not made",
                "join: the host admitted this device but the session would not make the workspace"
            );
            self.directory_store.set_note(Some(error));
        }
    }
}
