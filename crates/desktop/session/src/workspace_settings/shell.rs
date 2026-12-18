//! Workspace settings on a computer: what the sheet shows of the workspace in front, and what the
//! person's choices there change.
//! The sheet shows and asks; this carries out. Every change to the workspace goes through the
//! workspace's own policy functions — the ones the shell's member commands use — so a change the
//! person may not make is refused there, whatever the sheet showed, and the tree is only written
//! when something changed.

use std::cell::{Cell, RefCell};

use tilo_action_policy::{Refusal, Role};
use tilo_capabilities::Effect;
use tilo_desktop_model::{Layout, Workspace};
use tilo_device_surfaces::workspace_settings as sheet;
use tilo_session_core::desktop::authority::WorkspaceAuthority as _;
use tilo_session_core::desktop::host::chrome::ChromeIntent;
use tilo_session_core::desktop::i18n::{t, t_args};
use tilo_session_core::desktop::people::PeopleNames;
use tilo_session_core::desktop::state::DesktopHandle;
use tilo_session_core::desktop::workspace_settings::{self as domain, agent_access};

use crate::lists::AppLists;
use crate::search::SessionSearch;
use crate::workspace_view::{Holder, WorkspaceView};
use crate::workspaces::{DeviceChoice, Personal};

use super::{Directory, agents, emoji, servers};

pub(crate) use agents::Agents as AgentsTab;
pub(crate) use emoji::Emoji as EmojiTab;

/// The workspace's own resources the sheet reads: its agents and its emoji,
/// both kept by Chat for every app of the workspace, and the servers keeping it.
pub(crate) struct WorkspaceTabs {
    pub(crate) agents: AgentsTab,
    pub(crate) emoji: EmojiTab,
    /// What the workspace last answered of its servers, and what the person changed of them.
    pub(crate) servers: servers::Servers,
}

impl WorkspaceTabs {
    /// The workspace's resources, followed through the device's daemon, waking the session's
    /// loop through `wake` when a change lands; `service_root` is where this device's service
    /// keeps what the agents tab reads of the models it runs.
    pub(crate) fn new(
        daemon: &tilo_session_client::daemon_documents::DaemonShell,
        service_root: Option<std::path::PathBuf>,
        wake: tilo_service::Wake,
    ) -> Self {
        Self {
            agents: AgentsTab::new(daemon.clone(), service_root, wake.clone()),
            emoji: EmojiTab::new(daemon.clone(), wake),
            servers: servers::Servers::default(),
        }
    }
}

/// What the sheet is fed from: the shell in front, the lists its tabs offer,
/// and the workspace's own records its tabs read.
pub(crate) struct Feeding<'a> {
    pub(crate) handle: &'a DesktopHandle,
    pub(crate) person: &'a str,
    /// This session's search: the machine's app lists, and the apps a page or a link the sheet asks
    /// for opens in.
    pub(crate) search: &'a SessionSearch,
    /// The shell's revision and the workspace state's the panes were last fed
    /// at.
    pub(crate) fed: &'a Cell<Option<(u64, u64)>>,
    /// The workspace's agents and emoji, read and changed through Chat's records.
    pub(crate) tabs: &'a WorkspaceTabs,
    /// Where the person is asked for a picture to add.
    pub(crate) asks: Option<&'a tilo_service::AskSender>,
    pub(crate) personal: Option<&'a RefCell<Personal>>,
    /// How the person's workspaces stand, as the device's daemon publishes them: what the sheet
    /// shows of the workspace's people and hosts, and where the person's changes to them go.
    pub(crate) view: Option<&'a std::sync::Arc<WorkspaceView>>,
    /// Where what the workspace answered a change is taken in, once its signature landed.
    pub(crate) landings: &'a crate::landing::Landings,
    /// Where the person hears of a change the workspace did not take, when nothing they look at
    /// shows it.
    pub(crate) notifications: &'a std::rc::Rc<RefCell<crate::notifications::SessionNotifications>>,
}

/// Open the sheet on the workspace in front: its panes as the workspace stands, and its name field
/// ready for a new name.
pub(crate) fn open(
    state: Option<&crate::workspace_settings::WorkspaceSettingsState>,
    fed: &Feeding<'_>,
) {
    let Some(state) = state else {
        return;
    };
    show(state, fed, sheet::Tab::General, None);
    state.open();
}

/// Open the sheet on the workspace `workspace` asks for, on `route`'s tab:
/// what an app naming a route asks of the person's own settings.
///
/// # Errors
/// The person is looking at another workspace — a request never switches
/// what they see — or this session shows no workspace settings.
pub(crate) fn open_route(
    state: Option<&crate::workspace_settings::WorkspaceSettingsState>,
    fed: &Feeding<'_>,
    workspace: &str,
    route: runtime_interface::tools::WorkspaceSettingsRoute,
) -> Result<(), String> {
    let state = state.ok_or("this session shows no workspace settings")?;
    let front = fed
        .handle
        .read(|tree| tree.active_workspace().map(|front| front.id().to_string()));
    if front.as_deref() != Some(workspace) {
        return Err("workspace settings opens for the workspace in front".to_owned());
    }
    show(state, fed, tab_of(route), None);
    state.open();
    Ok(())
}

/// The tab a route names, as the sheet's own tabs are keyed.
fn tab_of(route: runtime_interface::tools::WorkspaceSettingsRoute) -> sheet::Tab {
    use runtime_interface::tools::WorkspaceSettingsRoute;
    match route {
        WorkspaceSettingsRoute::General => sheet::Tab::General,
        WorkspaceSettingsRoute::Members => sheet::Tab::People,
        WorkspaceSettingsRoute::PrivacySecurity => sheet::Tab::Permissions,
        WorkspaceSettingsRoute::AppsFiles => sheet::Tab::Apps,
        WorkspaceSettingsRoute::Emoji => sheet::Tab::Emoji,
    }
}

/// Keep the sheet's panes current while it is up: the workspace changes while the sheet is open (a
/// role set, a grant given), and so does what other people do in it — the workspace's emoji among
/// them.
pub(crate) fn refresh(
    state: Option<&crate::workspace_settings::WorkspaceSettingsState>,
    fed: &Feeding<'_>,
) {
    let Some(state) = state else {
        return;
    };
    if !state.is_open() {
        return;
    }
    let shown = state.settings();
    let emoji_moved = shown.tab == sheet::Tab::Emoji
        && fed
            .handle
            .read(|tree| fed.tabs.emoji.moved(tree, fed.person));
    let agents_moved = shown.tab == sheet::Tab::Agents
        && fed
            .handle
            .read(|tree| fed.tabs.agents.moved(tree, fed.person));
    if !emoji_moved && !agents_moved && fed.fed.get() == Some(fed_revision(fed)) {
        return;
    }
    let review = shown
        .agents
        .review
        .as_ref()
        .map(|review| review.agent.clone());
    show(state, fed, shown.tab, review.as_deref());
}

/// What the sheet's panes are built from, as it stands: the shell the person
/// sees, and the workspace state every member's change moves.
fn fed_revision(fed: &Feeding<'_>) -> (u64, u64) {
    (
        fed.handle.revision(),
        fed.view.map_or(0, |view| view.revision()),
    )
}

/// Show the sheet's panes as the shell stands for the person, on `tab` .
pub(crate) fn show(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    tab: sheet::Tab,
    review: Option<&str>,
) {
    let tree = fed.handle.read(Clone::clone);
    let apps = Directory {
        actions: fed.search.apps(),
        workspace: tree
            .active_workspace()
            .map_or_else(String::new, |ws| ws.id().to_string()),
    };
    let shown = settings(
        &tree,
        fed.person,
        &apps,
        tab,
        review,
        fed.personal,
        fed.tabs,
        fed.view.map(|view| &**view),
    );
    state.show(shown);
    fed.fed.set(Some(fed_revision(fed)));
}

/// Show the workspace in front on one of the person's devices, or keep it off there: the row says
/// the choice at once, since a workspace kept off this device leaves the shell under the sheet.
fn toggle_workspace_device(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    device: &str,
) {
    if !toggle_device(
        fed.handle,
        fed.personal,
        fed.view.map(|view| &**view),
        device,
    ) {
        return;
    }
    let shown = state.settings();
    let review = shown.agents.review.as_ref().map(|row| row.agent.clone());
    show(state, fed, shown.tab, review.as_deref());
}

/// Show one agent's review, or the roster again for `None` , on the tab the sheet was on.
fn show_review(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    agent: Option<&str>,
) {
    show(state, fed, state.settings().tab, agent);
}

/// Show the tab the person picked, and keep it for the next opening.
fn show_picked_tab(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    tab: &str,
) {
    let Some(tab) = sheet::Tab::from_key(tab) else {
        return;
    };
    let shown = state.settings();
    let review = shown.agents.review.as_ref().map(|row| row.agent.clone());
    show(state, fed, tab, review.as_deref());
}

/// Carry out what the person asked for in the sheet.
pub(crate) fn follow(
    state: Option<&crate::workspace_settings::WorkspaceSettingsState>,
    fed: &Feeding<'_>,
    intents: &RefCell<Vec<ChromeIntent>>,
) {
    let Some(state) = state else {
        return;
    };
    let handle = fed.handle;
    let person = fed.person;
    // What came of the chooser and of the pictures waiting for the image tools, and what the
    // agents' record owes this device, before what the person asks now.
    handle.read(|tree| fed.tabs.emoji.settle(tree, person));
    handle.read(|tree| fed.tabs.agents.settle(tree, person));
    settle_agent_ask(state, fed);
    for effect in state.take_asked() {
        ask(state, fed, intents, effect);
    }
    // What the workspace answered of the servers since the last pass, and what it still has to
    // say of them: the tab shows it, or asks the workspace again where it moved.
    servers::refresh(state, fed);
}

/// Carry out the one ask `effect` names. Every ask the sheet can make is answered here, so an
/// effect added to the sheet is a compile error until the session says what it does with it.
fn ask(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    intents: &RefCell<Vec<ChromeIntent>>,
    effect: sheet::WorkspaceSettingsEffect,
) {
    let handle = fed.handle;
    let person = fed.person;
    match effect {
        sheet::WorkspaceSettingsEffect::ShowTab { tab } => {
            show_picked_tab(state, fed, &tab);
        }
        sheet::WorkspaceSettingsEffect::DismissNotice => dismiss_notice(state, fed),
        sheet::WorkspaceSettingsEffect::Close => state.close(),
        // The servers keeping a workspace are the workspace's own: a change reaches the device
        // keeping it through the daemon, which answers with the servers as they then stand.
        sheet::WorkspaceSettingsEffect::AddServer { host } => {
            servers::change(
                state,
                fed,
                tilo_workspace_service::workspaces::ADD_SERVER,
                serde_json::Map::from_iter([("host".to_owned(), host.into())]),
            );
        }
        sheet::WorkspaceSettingsEffect::RemoveServer { server, now } => {
            let mut arguments = serde_json::Map::from_iter([("server".to_owned(), server.into())]);
            if let Some(now) = now {
                arguments.insert("now".to_owned(), now.into());
            }
            servers::change(
                state,
                fed,
                tilo_workspace_service::workspaces::REMOVE_SERVER,
                arguments,
            );
        }
        sheet::WorkspaceSettingsEffect::AddAgent { .. }
        | sheet::WorkspaceSettingsEffect::RemoveAgent { .. }
        | sheet::WorkspaceSettingsEffect::SetAgentModel { .. }
        | sheet::WorkspaceSettingsEffect::SetAgentSpendLimit { .. } => {
            agent_ask(state, fed, &effect);
        }
        sheet::WorkspaceSettingsEffect::SetAgentAnswer { .. }
        | sheet::WorkspaceSettingsEffect::ResetAgentApp { .. } => {
            agent_answers(state, fed, &effect);
        }
        sheet::WorkspaceSettingsEffect::ToggleDevice { device } => {
            toggle_workspace_device(state, fed, &device);
        }
        sheet::WorkspaceSettingsEffect::Rename { name } => {
            intent(intents, ChromeIntent::RenameWorkspace { name });
        }
        sheet::WorkspaceSettingsEffect::Move { step } => move_workspace(handle, step),
        sheet::WorkspaceSettingsEffect::SetRole { .. }
        | sheet::WorkspaceSettingsEffect::SaveCustomRole { .. }
        | sheet::WorkspaceSettingsEffect::SetCustomRole { .. }
        | sheet::WorkspaceSettingsEffect::RemoveCustomRole { .. }
        | sheet::WorkspaceSettingsEffect::SetDocumentAccess { .. }
        | sheet::WorkspaceSettingsEffect::RemoveMember { .. }
        | sheet::WorkspaceSettingsEffect::TransferOwnership { .. }
        | sheet::WorkspaceSettingsEffect::Grant { .. }
        | sheet::WorkspaceSettingsEffect::Revoke { .. } => governance_ask(state, fed, effect),
        sheet::WorkspaceSettingsEffect::ReviewActivity => {
            intent(intents, ChromeIntent::ShowActivity);
        }
        sheet::WorkspaceSettingsEffect::Invite => intent(intents, ChromeIntent::Invite),
        sheet::WorkspaceSettingsEffect::NextWorkspaceDefault { resource } => {
            next_workspace_default(state, fed, &resource);
        }
        sheet::WorkspaceSettingsEffect::NextPersonalDefault { resource } => {
            next_personal_default(state, fed, &resource);
        }
        // The workspace leaves this device's desktop; it stays for everyone in it, on their
        // devices.
        sheet::WorkspaceSettingsEffect::Delete => intent(intents, ChromeIntent::LeaveWorkspace),
        // The person answered the sheet's own question: the shell deletes the workspace with
        // everything in it, and tells the session it went.
        sheet::WorkspaceSettingsEffect::DeleteWorkspace => {
            intent(intents, ChromeIntent::DeleteWorkspaceConfirmed);
        }
        sheet::WorkspaceSettingsEffect::AddEmoji
        | sheet::WorkspaceSettingsEffect::RemoveEmoji { .. }
        | sheet::WorkspaceSettingsEffect::DismissEmojiNotice => {
            handle.read(|tree| fed.tabs.emoji.asked(&effect, tree, person, fed.asks));
        }
        sheet::WorkspaceSettingsEffect::ReviewAgent { agent } => {
            show_review(state, fed, Some(&agent));
        }
        sheet::WorkspaceSettingsEffect::EndReview => show_review(state, fed, None),
    }
}

fn governance_ask(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    effect: sheet::WorkspaceSettingsEffect,
) {
    match effect {
        sheet::WorkspaceSettingsEffect::SetRole { member, role } => {
            let Some(role) = Role::parse(&role) else {
                tracing::debug!(%role, "no such role: nothing changed");
                return;
            };
            govern(state, fed, move |ws, actor| {
                domain::set_member_role(ws, actor, &member, role)
            });
        }
        sheet::WorkspaceSettingsEffect::SaveCustomRole { role, name } => {
            let id = if role.is_empty() {
                uuid::Uuid::new_v4().simple().to_string()
            } else {
                role
            };
            custom_role_change(
                state,
                fed,
                tilo_action_policy::Change::DefineRole { id, name },
            );
        }
        sheet::WorkspaceSettingsEffect::SetCustomRole {
            member,
            role,
            assigned,
        } => {
            custom_role_change(
                state,
                fed,
                tilo_action_policy::Change::SetMemberCustomRole {
                    person: member,
                    role,
                    assigned,
                },
            );
        }
        sheet::WorkspaceSettingsEffect::RemoveCustomRole { role } => {
            custom_role_change(
                state,
                fed,
                tilo_action_policy::Change::RemoveRole { id: role },
            );
        }
        sheet::WorkspaceSettingsEffect::SetDocumentAccess {
            who,
            app,
            document,
            access,
        } => set_document_access(state, fed, (who, app, document), access),
        sheet::WorkspaceSettingsEffect::RemoveMember { member } => {
            govern(state, fed, move |ws, actor| {
                domain::remove_member(ws, actor, &member)
            });
        }
        sheet::WorkspaceSettingsEffect::TransferOwnership { member } => {
            govern(state, fed, move |ws, actor| {
                domain::transfer_ownership(ws, actor, &member)
            });
        }
        sheet::WorkspaceSettingsEffect::Grant {
            subject,
            permission,
            until,
        } => govern(state, fed, move |ws, actor| {
            let now = tilo_clock::unix_now_ms();
            let Some(draft) = domain::draft_for(ws, &subject, &permission, until, now) else {
                tracing::debug!(%subject, %permission, "no such grant: nothing changed");
                return Ok(domain::PolicyEdit::default());
            };
            domain::apply_grant_draft(ws, actor, &draft)
        }),
        sheet::WorkspaceSettingsEffect::Revoke { grant } => {
            govern(state, fed, move |ws, actor| {
                domain::apply_revoke(ws, actor, &grant)
            });
        }
        _ => tracing::error!("received a non-governance workspace setting"),
    }
}

fn set_document_access(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    (who, app, document): (String, String, String),
    access: String,
) {
    govern(state, fed, move |ws, actor| {
        domain::set_document_access(ws, actor, (&who, &app, &document), &access)
    });
}

fn custom_role_change(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    change: tilo_action_policy::Change,
) {
    govern(state, fed, move |ws, actor| {
        ws.policy
            .change_all_as_at(actor, vec![change.clone()], tilo_clock::unix_now())
    });
}

/// Put the sheet's notice away and draw the tab it stands over again, review and all.
fn dismiss_notice(state: &crate::workspace_settings::WorkspaceSettingsState, fed: &Feeding<'_>) {
    state.dismiss_notice();
    let shown = state.settings();
    let review = shown.agents.review.as_ref().map(|row| row.agent.clone());
    show(state, fed, shown.tab, review.as_deref());
}

/// Say what the shell does next, for the sheet.
fn intent(intents: &RefCell<Vec<ChromeIntent>>, what: ChromeIntent) {
    intents.borrow_mut().push(what);
}

/// Say over the sheet why the workspace refused a change it answered after the pass that asked:
/// the panes stand as they were, and the note goes over them.
fn refused(state: &crate::workspace_settings::WorkspaceSettingsState, reason: &str) {
    state.refuse(crate::workspace_people::refusal(reason));
}

/// Apply `edit` to the workspace in front as `person` , and keep the tree when it changed
/// something: the policy functions refuse a change the person may not make, and a refusal changes
/// nothing.
fn edit(
    handle: &DesktopHandle,
    person: &str,
    edit: impl FnOnce(&mut Workspace, &str) -> domain::PolicyEdit,
) {
    edit_changed(handle, person, |workspace, actor| {
        !edit(workspace, actor).is_empty()
    });
}

/// A change to the workspace in front, made where the workspace keeps it
/// ([`crate::governance::govern`]); one it refuses leaves the shell as it was, and the sheet says why
/// in the workspace's own words.
fn govern(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    edit: impl Fn(&mut Workspace, &str) -> Result<domain::PolicyEdit, Refusal> + 'static,
) {
    let Some(workspace) = fed
        .handle
        .read(|tree| tree.active_workspace().map(Workspace::id))
    else {
        return;
    };
    let at = crate::governance::Governing {
        handle: fed.handle,
        person: fed.person,
        view: fed.view,
        landings: fed.landings,
    };
    let landed_state = state.clone();
    let landed = move |landed: Result<(), String>| match landed {
        // The change the person made is the one that stands, so a refusal they have since
        // corrected has nothing left to say.
        Ok(()) => landed_state.dismiss_notice(),
        Err(reason) => refused(&landed_state, &reason),
    };
    if let Err(refusal) = crate::governance::govern(&at, workspace, edit, landed) {
        refuse(state, fed, &refusal.to_string());
    }
}

/// Say why the workspace refused a change, over the tab the person asked on,
/// and leave the workspace as it was.
fn refuse(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    reason: &str,
) {
    state.refuse(crate::workspace_people::refusal(reason));
    let shown = state.settings();
    let review = shown.agents.review.as_ref().map(|row| row.agent.clone());
    show(state, fed, shown.tab, review.as_deref());
}

/// Apply `change` to the workspace in front as `person` , and keep the tree when it answers that
/// something changed.
fn edit_changed(
    handle: &DesktopHandle,
    person: &str,
    change: impl FnOnce(&mut Workspace, &str) -> bool,
) {
    let mut tree = handle.read(Clone::clone);
    let Some(workspace) = tree.active_workspace_mut() else {
        return;
    };
    if !change(workspace, person) {
        return;
    }
    handle.replace_tree(tree);
}

/// Move what opens a kind of file or link in the workspace on to the next app that can.
fn next_workspace_default(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    resource: &str,
) {
    let Some(resource) = desktop_policy::ResourceKind::parse(resource) else {
        tracing::debug!(%resource, "no such kind of file or link: nothing changed");
        return;
    };
    let lists = crate::app_icons::app_lists().unwrap_or_default();
    let candidates = lists.candidates.clone();
    let resolver = desktop_policy::DefaultAppResolver::new(&candidates);
    let handle = fed.handle;
    let person = fed.person;
    let mut tree = handle.read(Clone::clone);
    let Some(workspace) = tree.active_workspace_mut() else {
        return;
    };
    let next = domain::next_workspace_default(
        workspace.default_apps.policy.get(&resource),
        &resource,
        &candidates,
    );
    if workspace.default_apps.policy.get(&resource) == Some(&next) {
        return;
    }
    let changed = workspace.set_default_app_policy_as(person, resource, next, &resolver);
    match changed {
        Ok(()) => handle.replace_tree(tree),
        // The workspace turned the change down: the sheet says why where the person chose the app.
        Err(error) => refuse(state, fed, &error.to_string()),
    }
}

/// Move what opens a kind of file or link for `person` themselves on to the next app that can.
fn next_personal_default(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    resource: &str,
) {
    let Some(resource) = desktop_policy::ResourceKind::parse(resource) else {
        tracing::debug!(%resource, "no such kind of file or link: nothing changed");
        return;
    };
    let lists = crate::app_icons::app_lists().unwrap_or_default();
    let candidates = lists.candidates.clone();
    let resolver = desktop_policy::DefaultAppResolver::new(&candidates);
    let handle = fed.handle;
    let person = fed.person;
    let mut tree = handle.read(Clone::clone);
    let Some(workspace) = tree.active_workspace_mut() else {
        return;
    };
    let current = workspace
        .default_apps
        .user_choices
        .get(person)
        .and_then(|choices| choices.get(&resource));
    let next = domain::next_user_default(current, &resource, &candidates);
    if current == Some(&next) {
        return;
    }
    let changed = workspace.set_default_app_choice_as(person, person, resource, next, &resolver);
    match changed {
        Ok(()) => handle.replace_tree(tree),
        // The person's own choice is theirs to make; a change the workspace does not let them keep
        // says why on the sheet.
        Err(error) => refuse(state, fed, &error.to_string()),
    }
}

/// The workspace in front, as the record of its agents is opened against.
fn workspace_in_front(fed: &Feeding<'_>) -> Option<Workspace> {
    fed.handle.read(|tree| tree.active_workspace().cloned())
}

impl Feeding<'_> {
    /// The request that makes `name` an agent in `workspace_id`, for a caller that asks the daemon
    /// on the link and takes the answer on the pass it arrives in: making an agent must never hold
    /// the session's loop while the daemon answers.
    ///
    /// # Errors
    /// The workspace is not open here, or no name was typed.
    pub(crate) fn agent_create_request(
        &self,
        workspace_id: Option<&str>,
        name: &str,
        model: &str,
    ) -> Result<tilo_actions::remote::RemoteActionMessage, String> {
        let workspace = self.workspace(workspace_id)?;
        self.tabs
            .agents
            .create_request(&workspace, self.person, name, model)
    }

    /// The answers the workspace `workspace_id` names keeps for the person's agent `agent`, one
    /// per kind of action: what the card admitting it again says it may do now. `None` where it
    /// keeps none, and the card asks what the agent joins as instead.
    #[cfg(target_os = "linux")]
    pub(crate) fn agent_answers(
        &self,
        workspace_id: &str,
        agent: &str,
    ) -> Option<[tilo_action_policy::Answer; 3]> {
        let workspace = self.workspace(Some(workspace_id)).ok()?;
        let admission = tilo_action_policy::roles::certified_agent(
            &workspace.policy.workspace,
            (agent, self.person),
            self.person,
        );
        let held = agent_access::answers_at(&workspace, (agent, self.person), &admission);
        held.iter()
            .any(|cell| cell.explicit || cell.narrowed)
            .then(|| held.map(|cell| cell.answer))
    }

    /// Write `preset`'s answers for the person's agent `agent` into the workspace `workspace_id`
    /// names, as the person's own answer, through the workspace's governance, so every device and
    /// its host decide by them and history and undo show the change like any other answer.
    #[cfg(target_os = "linux")]
    pub(crate) fn admit_as(
        &self,
        workspace_id: &str,
        (agent, label): (&str, &str),
        preset: agent_access::Preset,
    ) {
        let notifications = std::rc::Rc::clone(self.notifications);
        let label = label.to_owned();
        // The person let the agent in on its card, which is gone now: they read why what they
        // chose for it was not kept as a notice.
        let not_kept = move |reason: &str| {
            tracing::warn!(%reason, "an admitted agent's answers were not kept");
            let notice = crate::platform::notice::Notice::new(
                label.clone(),
                1,
                crate::i18n::t_args(
                    "agent-answers-not-kept-title",
                    &[("agent", label.clone().into())],
                ),
                reason.to_owned(),
            );
            notifications.borrow().tell(&notice);
        };
        let workspace = match self.workspace(Some(workspace_id)) {
            Ok(workspace) => workspace,
            Err(reason) => return not_kept(&reason),
        };
        let at = crate::governance::Governing {
            handle: self.handle,
            person: self.person,
            view: self.view,
            landings: self.landings,
        };
        let pair = (agent.to_owned(), self.person.to_owned());
        let applied = crate::governance::govern(
            &at,
            workspace.id(),
            move |ws, actor| {
                Ok(agent_access::preset_set(
                    ws,
                    (&pair.0, &pair.1),
                    actor,
                    preset,
                ))
            },
            {
                let not_kept = not_kept.clone();
                move |landed: Result<(), String>| landed.unwrap_or_else(|reason| not_kept(&reason))
            },
        );
        if let Err(refusal) = applied {
            not_kept(&refusal.to_string());
        }
    }

    fn workspace(&self, workspace_id: Option<&str>) -> Result<Workspace, String> {
        let tree = self.handle.read(Clone::clone);
        let at = match workspace_id {
            Some(id) => tree
                .workspaces
                .iter()
                .position(|held| held.id().to_string() == id),
            None => tree
                .workspaces
                .iter()
                .position(|held| held.id() == tree.active),
        };
        at.and_then(|at| tree.workspaces.get(at))
            .cloned()
            .ok_or_else(|| t("workspace-settings-agents-unavailable"))
    }
}

/// Carry out an ask of the Agents tab, the record's own action, and show the tab as it then stands.
/// Retiring an agent also takes back what the workspace admitted it with: it takes no new work
/// here, on any device.
fn agent_ask(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    effect: &sheet::WorkspaceSettingsEffect,
) {
    let workspace = workspace_in_front(fed);
    let Some(answered) = fed
        .tabs
        .agents
        .answer(workspace.as_ref(), fed.person, effect)
    else {
        return;
    };
    match answered {
        // The tab shows the change under way until its answer lands, on the pass this wakes.
        agents::Answered::Waiting => {
            let shown = state.settings();
            let review = shown.agents.review.as_ref().map(|row| row.agent.clone());
            show(state, fed, shown.tab, review.as_deref());
        }
        agents::Answered::Refused(reason) => refuse(state, fed, &reason),
    }
}

/// Apply what the workspace answered the tab's own changes, each on the pass it woke: the list
/// shows the change, and a retirement takes back what the workspace admitted the agent with.
fn settle_agent_ask(state: &crate::workspace_settings::WorkspaceSettingsState, fed: &Feeding<'_>) {
    for (effect, answer) in fed.tabs.agents.taken() {
        fed.tabs.agents.refreshed();
        if let Err(reason) = answer {
            refuse(state, fed, &reason);
            continue;
        }
        let shown = state.settings();
        let watching = shown.agents.review.as_ref().map(|row| row.agent.clone());
        let workspace = workspace_in_front(fed);
        let review = match &effect {
            sheet::WorkspaceSettingsEffect::RemoveAgent { agent } => {
                if let Some(member) = fed
                    .tabs
                    .agents
                    .member(workspace.as_ref(), fed.person, agent)
                {
                    edit(fed.handle, fed.person, |ws, actor| {
                        domain::remove_agent(ws, actor, &member)
                    });
                }
                // The agent retired leaves the review it was shown in; any other stays.
                watching.filter(|current| current != agent)
            }
            sheet::WorkspaceSettingsEffect::SetAgentModel { agent, .. }
            | sheet::WorkspaceSettingsEffect::SetAgentSpendLimit { agent, .. } => {
                // A review the person went back from is not reopened for its answer.
                (watching.as_deref() == Some(agent.as_str())).then(|| agent.clone())
            }
            _ => watching,
        };
        show(state, fed, shown.tab, review.as_deref());
    }
}

/// Set what an agent may do, as the Agents tab asked: one answer for a kind of action at a
/// scope, or every kind of an app back to what the agent's admission says there. The answers are
/// grants of the workspace's on the agent
/// ([`domain::agent_access::answers_set`]), written into its governance, which lets a person
/// answer for their own agent and one who may grant for any.
fn agent_answers(
    state: &crate::workspace_settings::WorkspaceSettingsState,
    fed: &Feeding<'_>,
    effect: &sheet::WorkspaceSettingsEffect,
) {
    use sheet::WorkspaceSettingsEffect as Ask;
    use tilo_action_policy::agent_answers::AnswerScope;
    let (agent, answers) = match effect {
        Ask::SetAgentAnswer {
            agent,
            scope,
            kind,
            answer,
        } => {
            let (Some(scope), Some(kind)) = (
                AnswerScope::parse(scope),
                domain::agent_access::kind_from_key(kind),
            ) else {
                tracing::debug!(%scope, %kind, "no such answer: nothing changed");
                return;
            };
            let answer = if answer.is_empty() {
                None
            } else {
                let Some(answer) = tilo_action_policy::Answer::parse(answer) else {
                    tracing::debug!(%answer, "no such answer: nothing changed");
                    return;
                };
                Some(answer)
            };
            (agent, vec![(scope, kind, answer)])
        }
        Ask::ResetAgentApp { agent, scope } => {
            let Some(scope) = AnswerScope::parse(scope) else {
                tracing::debug!(%scope, "no such app: nothing changed");
                return;
            };
            let answers = domain::agent_access::KINDS
                .into_iter()
                .map(|kind| (scope.clone(), kind, None))
                .collect();
            (agent, answers)
        }
        _ => return,
    };
    let shown = agent.clone();
    let Some((agent, of)) = fed
        .tabs
        .agents
        .member(workspace_in_front(fed).as_ref(), fed.person, agent)
        .and_then(|member| {
            let (agent, of) = member.as_agent()?;
            Some((agent.to_owned(), of.as_str().to_owned()))
        })
    else {
        tracing::debug!(%agent, "no such agent: nothing changed");
        return;
    };
    govern(state, fed, move |workspace, person| {
        Ok(domain::agent_access::answers_set(
            workspace,
            (&agent, &of),
            person,
            &answers,
        ))
    });
    show(state, fed, state.settings().tab, Some(&shown));
}

/// Put the workspace in front one place earlier or later among this device's workspaces.
fn move_workspace(handle: &DesktopHandle, step: i32) {
    let mut tree = handle.read(Clone::clone);
    let Some(at) = tree
        .workspaces
        .iter()
        .position(|workspace| workspace.id() == tree.active)
    else {
        return;
    };
    let last = tree.workspaces.len().saturating_sub(1);
    let to = if step < 0 {
        at.saturating_sub(usize::try_from(step.unsigned_abs()).unwrap_or(usize::MAX))
    } else {
        at.saturating_add(usize::try_from(step).unwrap_or(usize::MAX))
            .min(last)
    };
    if to != at {
        tree.workspaces.swap(at, to);
        handle.replace_tree(tree);
    }
}

/// Everything the sheet shows of `tree` for `person` .
fn settings(
    tree: &Layout,
    person: &str,
    apps: &dyn domain::AppDirectory,
    tab: sheet::Tab,
    review: Option<&str>,
    personal: Option<&RefCell<Personal>>,
    records: &WorkspaceTabs,
    view: Option<&WorkspaceView>,
) -> sheet::WorkspaceSettings {
    let (agents, emoji) = (&records.agents, &records.emoji);
    let workspace = tree.active_workspace();
    let names = PeopleNames::of(tree, person, own_name().as_deref());
    // The servers keeping the workspace, as the workspace last answered of them: shown only where
    // a daemon reads the workspace at all, asked by the pass that shows this tab.
    let servers = view.and_then(|_| {
        let id = workspace.map(|workspace| workspace.id().to_string());
        records.servers.rows(id.as_deref()).map(servers::pane)
    });
    sheet::WorkspaceSettings {
        open: false,
        title: t("workspace-settings-title"),
        name: workspace.map_or_else(
            || tilo_session_core::desktop::names::workspace(""),
            |ws| tilo_session_core::desktop::names::workspace(&ws.name),
        ),
        role: crate::workspace_people::role_line(workspace.and_then(|ws| ws.role_of(person))),
        close: t("workspace-settings-close"),
        tabs: tabs(),
        tab,
        general: general(tree, person, personal, view, servers),
        people: workspace.map_or_else(sheet::PeoplePane::default, |ws| {
            let workspace = ws.id().to_string();
            people(
                ws,
                &names,
                person,
                &view.map_or_else(Vec::new, |view| view.holders(&workspace)),
            )
        }),
        permissions: workspace.map_or_else(sheet::Permissions::default, |ws| {
            permissions(
                ws,
                person,
                apps,
                view.filter(|_| tab == sheet::Tab::Permissions),
            )
        }),
        // The workspace's agents are Chat's record, opened when the tab is first shown.
        agents: if tab == sheet::Tab::Agents {
            agents.pane(tree, person, (&names, apps), review)
        } else {
            sheet::AgentsPane::default()
        },
        apps: workspace.map_or_else(sheet::AppsPane::default, |ws| {
            let lists = crate::app_icons::app_lists().unwrap_or_default();
            apps_pane(ws, person, &lists)
        }),
        // The workspace's emoji are Chat's record, opened when the tab is first shown and nowhere
        // else: no other tab reads it.
        emoji: if tab == sheet::Tab::Emoji {
            emoji.pane(tree, person, &names)
        } else {
            sheet::EmojiPane::default()
        },
        notice: None,
    }
}

/// The General tab: the workspace's name and what the person may change of it, inviting people, the
/// workspace at a glance, which of the person's devices show it and its place among theirs, and
/// leaving it.
/// A workspace that is not the person's own has no devices to show it on: it is theirs only while
/// they are in it.
fn general(
    tree: &Layout,
    person: &str,
    personal: Option<&RefCell<Personal>>,
    view: Option<&WorkspaceView>,
    servers: Option<sheet::Servers>,
) -> sheet::General {
    let workspace = tree.active_workspace();
    let manage = workspace.is_some_and(|workspace| workspace.may_administer(person));
    // Inviting is the workspace's own grant, not an administrator's part: a moderator or an editor
    // it lets invite makes a link like anyone else it allows. The invite sheet asks again when the
    // link is made.
    let invitable = workspace.is_some_and(|workspace| {
        crate::platform::invite::may_invite(view, &workspace.id().to_string(), person)
    });
    // What the workspace holds, in the three measures a person acts on: who is in it, what it gives
    // particular people or apps, and which apps it opens things with.
    let (members, grants, app_rules) = workspace.map_or((0, 0, 0), |workspace| {
        let sandbox = workspace
            .sandbox
            .iter()
            .filter(|cap| cap.effect == Effect::Grant);
        let given = workspace
            .policy
            .grants
            .iter()
            .filter(|grant| grant.grantee.role_of().is_none());
        (
            workspace.roster().len(),
            sandbox.count().saturating_add(given.count()),
            workspace.default_apps.policy.len(),
        )
    });
    let stat = |key: &str, count: usize| sheet::Stat {
        label: t_args(key, &[("count", count.into())]),
        value: count.to_string(),
    };
    let devices = match (workspace, personal, view) {
        (Some(workspace), Some(personal), Some(view)) => {
            personal.borrow().device_choices(workspace.id(), view)
        }
        _ => Vec::new(),
    };
    let at = workspace.and_then(|workspace| {
        tree.workspaces
            .iter()
            .position(|one| one.id() == workspace.id())
    });
    let last = tree.workspaces.len().saturating_sub(1);
    let going = going(tree, view);
    sheet::General {
        identity: sheet::Group {
            title: t("workspace-settings-identity-title"),
            description: t("workspace-settings-identity-description"),
        },
        name_label: t("workspace-settings-name-label"),
        can_rename: manage,
        rename_note: (!manage).then(|| t("workspace-settings-rename-admin-only")),
        invite: sheet::Group {
            title: t("workspace-settings-invite-title"),
            description: t(if invitable {
                "workspace-settings-invite-description"
            } else {
                "workspace-settings-invite-not-allowed"
            }),
        },
        invite_label: t("workspace-settings-invite-create"),
        can_invite: invitable,
        glance_title: t("workspace-settings-glance-title"),
        stats: vec![
            stat("workspace-settings-stat-members", members),
            stat("workspace-settings-stat-grants", grants),
            stat("workspace-settings-stat-app-rules", app_rules),
        ],
        devices: sheet::Group {
            title: t("workspace-settings-devices-title"),
            description: t("workspace-settings-devices-local"),
        },
        device_rows: devices.iter().map(device_row).collect(),
        servers,
        move_earlier: t("workspace-settings-move-earlier"),
        move_later: t("workspace-settings-move-later"),
        can_move_earlier: at.is_some_and(|at| at > 0),
        can_move_later: at.is_some_and(|at| at < last),
        leave: sheet::Group {
            title: t("workspace-settings-leave"),
            description: t("workspace-settings-leave-description"),
        },
        leave_label: t("workspace-settings-leave-action"),
        leavable: going.leavable,
        leave_note: going.leave_note.clone(),
        delete: (going.sole_member && workspace.is_some()).then(|| sheet::Group {
            title: t("workspace-settings-delete"),
            description: t("workspace-settings-delete-description"),
        }),
        delete_label: t("workspace-settings-delete-action"),
        delete_note: going.delete_note,
        delete_decision: going.decision,
    }
}

/// What leaving and deleting offer here, and why not when they do not: deleting is for the person's
/// own workspace alone, one nobody else is in and no other device of theirs holds, so taking it off
/// here takes it everywhere. Nobody else in it also makes leaving say nothing — there is nobody it
/// could stay for — so the two trade places.
struct Going {
    sole_member: bool,
    leavable: bool,
    leave_note: Option<String>,
    delete_note: Option<String>,
    decision: sheet::Decision,
}

fn going(tree: &Layout, view: Option<&WorkspaceView>) -> Going {
    let workspace = tree.active_workspace();
    let sole_member = workspace.is_some_and(|workspace| workspace.roster().len() <= 1);
    let delete_note = workspace.filter(|_| sole_member).and_then(|workspace| {
        view.map_or_else(
            || Some(t("workspace-settings-delete-not-held")),
            |view| view.not_deletable(workspace.id()).map(not_deletable),
        )
    });
    let leavable = tree.workspaces.len() > 1 && !sole_member;
    let name = workspace.map_or_else(
        || tilo_session_core::desktop::names::workspace(""),
        |workspace| tilo_session_core::desktop::names::workspace(&workspace.name),
    );
    let decision = sheet::Decision {
        title: crate::i18n::words("workspace-delete-title", &[("name", name.as_str())]),
        description: crate::i18n::t("workspace-delete-body"),
        keep: crate::i18n::t("workspace-delete-keep"),
        review: String::new(),
        confirm: crate::i18n::t("workspace-delete-confirm"),
    };
    Going {
        sole_member,
        leavable,
        leave_note: (!leavable).then(|| {
            if sole_member {
                t("workspace-settings-leave-sole-member")
            } else {
                // The shell keeps the person one workspace, so the last one is not theirs to leave.
                t("workspace-settings-leave-last")
            }
        }),
        delete_note,
        decision,
    }
}

/// Why a workspace is not the person's to delete here, in their words.
fn not_deletable(reason: crate::workspace_view::NotDeletable) -> String {
    use crate::workspace_view::NotDeletable;
    match reason {
        NotDeletable::PersonsWorkspace => t("workspace-settings-delete-own"),
        NotDeletable::NotHeld => t("workspace-settings-delete-not-held"),
        NotDeletable::OthersInIt => t("workspace-settings-delete-others"),
        NotDeletable::OtherDevice => t("workspace-settings-delete-elsewhere"),
        NotDeletable::NotOwner => t("workspace-settings-delete-not-owner"),
    }
}

/// One of the person's devices as the General tab lists it: named as its own label names it, the
/// one this session runs on saying so.
fn device_row(choice: &DeviceChoice) -> sheet::WorkspaceDevice {
    let named = choice.label.trim();
    let label = match (named.is_empty(), choice.here) {
        (true, true) => t("workspace-settings-device-this"),
        (true, false) => t("workspace-settings-device-unnamed"),
        (false, true) => t_args(
            "workspace-settings-device-here",
            &[("device", named.into())],
        ),
        (false, false) => named.to_owned(),
    };
    sheet::WorkspaceDevice {
        key: hex::encode(choice.device),
        label,
        toggle: t(if choice.shown {
            "workspace-settings-device-shown"
        } else {
            "workspace-settings-device-hidden"
        }),
        shown: choice.shown,
    }
}

/// Show the workspace in front on one of the person's devices, or keep it off there: the choice is
/// written to the person's own list, which their devices keep in step, and this device honours it
/// at once.
fn toggle_device(
    handle: &DesktopHandle,
    personal: Option<&RefCell<Personal>>,
    view: Option<&WorkspaceView>,
    device: &str,
) -> bool {
    let (Some(personal), Some(view)) = (personal, view) else {
        return false;
    };
    let Some(device) = device_key(device) else {
        tracing::debug!(%device, "not a device key: nothing changed");
        return false;
    };
    let Some(workspace_id) = handle.read(|tree| tree.active_workspace().map(Workspace::id)) else {
        return false;
    };
    let personal = personal.borrow();
    let Some(shown) = Personal::shown_on(workspace_id, &device, view) else {
        return false;
    };
    if !shown {
        return personal.set_shown(workspace_id, device, true, view);
    }
    // The shell keeps the person one workspace: keeping this device's last one off it would leave
    // them with none, and the workspace would stay whatever the choice said.
    if personal.is_this_device(&device) && handle.read(|tree| tree.workspaces.len()) <= 1 {
        return false;
    }
    personal.set_shown(workspace_id, device, false, view)
}

/// The device `key` names, as the sheet hands it back.
fn device_key(key: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(key).ok()?;
    <[u8; 32]>::try_from(bytes).ok()
}

/// The sheet's tabs, each by the name the strip shows and the shorter one a narrow sheet uses.
fn tabs() -> Vec<sheet::TabLabel> {
    sheet::Tab::ALL
        .into_iter()
        .map(crate::workspace_people::tab_label)
        .collect()
}

/// What the person here is called on their own row.
fn own_name() -> Option<String> {
    ::collaboration::local_identity::load().map(|identity| identity.display_name)
}

/// The People tab: who shares the workspace, their roles, the holders of
/// the workspace with what each can read.
fn people(
    ws: &Workspace,
    names: &PeopleNames,
    person: &str,
    holders: &[Holder],
) -> sheet::PeoplePane {
    let kept: Vec<domain::people::MemberHolder> = holders
        .iter()
        .map(|holder| domain::people::MemberHolder {
            device: holder.device.clone(),
            name: holder.label.clone(),
            reads: holder.reads,
            cloud: holder.cloud,
        })
        .collect();
    crate::workspace_people::tab(domain::people::content(
        ws,
        names,
        person,
        ws.policy.is_owner(person),
        &kept,
    ))
}

/// The Privacy & Security tab: the permissions the workspace gives, who holds each, and the
/// composer giving one more.
fn permissions(
    ws: &Workspace,
    person: &str,
    apps: &dyn domain::AppDirectory,
    view: Option<&WorkspaceView>,
) -> sheet::Permissions {
    let listed = domain::listed_permissions(ws, apps, person);
    let manage = ws.may_administer(person);
    let mut sections: Vec<sheet::Holders> = Vec::new();
    for entry in &listed {
        let permission = sheet::Permission {
            key: entry.id.clone(),
            holder: entry.holder.clone(),
            detail: match &entry.granted_by {
                Some(by) => t_args(
                    "workspace-settings-permission-detail",
                    &[
                        ("allows", entry.allows.as_str().into()),
                        ("grantor", by.as_str().into()),
                    ],
                ),
                None => entry.allows.clone(),
            },
            expiry: entry.expiry.clone(),
        };
        match sections
            .iter_mut()
            .find(|section| section.title == entry.section)
        {
            Some(section) => section.permissions.push(permission),
            None => sections.push(sheet::Holders {
                title: entry.section.clone(),
                permissions: vec![permission],
            }),
        }
    }
    sheet::Permissions {
        intro: sheet::Intro {
            title: t("workspace-settings-permissions-intro-title"),
            help: t("workspace-settings-permissions-intro-detail"),
            authority: if manage {
                t_args(
                    "workspace-settings-active-grants",
                    &[("count", listed.len().into())],
                )
            } else {
                t("workspace-settings-view-only")
            },
        },
        manage,
        composer: sheet::Composer {
            header: t("workspace-settings-grant-header"),
            who: t("workspace-settings-who"),
            who_agent: t("workspace-settings-who-agent"),
            subjects: domain::grant_recipients(ws)
                .iter()
                .filter_map(|subject| {
                    domain::grant_recipient_key(subject).map(|key| sheet::Choice {
                        key,
                        label: subject.display(ws, person, apps),
                    })
                })
                .collect(),
            nobody: t("workspace-settings-nobody-to-grant"),
            what: t("workspace-settings-what-it-allows"),
            permissions: domain::grant_choices()
                .into_iter()
                .map(|(key, label)| sheet::Choice {
                    key: key.to_owned(),
                    label,
                })
                .collect(),
            how_long: t("workspace-settings-expiry-caption"),
            expiries: domain::lifetime_choices()
                .into_iter()
                .map(|(key, label)| sheet::Choice {
                    key: key.to_owned(),
                    label,
                })
                .collect(),
            until_day: t("workspace-settings-until-day"),
            until_time: t("workspace-settings-until-time"),
            grant: t("workspace-settings-grant"),
        },
        documents: manage.then(|| document_access(ws, person, apps, view)),
        sections,
        revoke: t("workspace-settings-revoke"),
        empty: sheet::Empty {
            title: t("workspace-settings-permissions-empty-title"),
            detail: t("workspace-settings-permissions-empty-detail"),
        },
        footnote: (!manage).then(|| t("workspace-settings-owner-only")),
        revoke_decision: sheet::Decision {
            title: t("workspace-settings-revoke-sheet-title"),
            description: t("workspace-settings-revoke-sheet-description"),
            keep: t("workspace-settings-keep-permission"),
            review: t("workspace-settings-review-activity"),
            confirm: t("workspace-settings-revoke-permission"),
        },
    }
}

fn document_access(
    ws: &Workspace,
    person: &str,
    apps: &dyn domain::AppDirectory,
    view: Option<&WorkspaceView>,
) -> sheet::DocumentAccess {
    // The workspace's records the device's daemon holds that this device reads, not its own
    // documents.
    let documents = view.map_or_else(Vec::new, |view| {
        let mut documents = view.readable(ws.id());
        documents.retain(|(app, document_id)| {
            collab_types::workspace_document(app, document_id).is_none()
        });
        documents
    });
    let mut recipients: Vec<_> = ws
        .policy
        .custom_roles
        .iter()
        .map(|(id, name)| sheet::Choice {
            key: format!("role:{id}"),
            label: name.clone(),
        })
        .collect();
    recipients.extend(
        domain::grant_recipients(ws)
            .into_iter()
            .filter_map(|recipient| {
                let key = domain::grant_recipient_key(&recipient)?;
                key.starts_with("member:").then(|| sheet::Choice {
                    key,
                    label: recipient.display(ws, person, apps),
                })
            }),
    );
    let targets =
        collab_types::document_access_scopes(&ws.policy, &documents, apps.installed_apps());
    let rules = collab_types::document_access_rules(&ws.policy, &targets);
    super::document_access_pane(targets, rules, recipients)
}

/// The Apps & Files tab: which app opens each kind of file and link here,
/// the workspace's choice and the person's own.
fn apps_pane(ws: &Workspace, person: &str, lists: &AppLists) -> sheet::AppsPane {
    let manage = ws.may_administer(person);
    sheet::AppsPane {
        intro: sheet::Intro {
            title: t("workspace-settings-apps-intro-title"),
            help: t("workspace-settings-apps-intro-detail"),
            authority: domain::default_apps_status(ws, &lists.candidates),
        },
        header: t("workspace-settings-apps-header"),
        workspace_choice: t("workspace-settings-workspace-choice"),
        your_choice: t("workspace-settings-your-choice"),
        rows: domain::default_app_choices(ws, person, &lists.candidates)
            .into_iter()
            .map(|choice| sheet::AppRow {
                resource: choice.resource.as_str().to_owned(),
                label: choice.label,
                workspace: choice.workspace,
                yours: choice.yours,
            })
            .collect(),
        manage,
        empty: sheet::Empty {
            title: t("workspace-settings-apps-empty-title"),
            detail: t("workspace-settings-apps-empty-detail"),
        },
        footnote: (!manage).then(|| t("workspace-settings-owner-only")),
    }
}
