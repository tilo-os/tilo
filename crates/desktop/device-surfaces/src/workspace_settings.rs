//! Workspace settings, as the session publishes them (`desktop:workspace-settings`): the lens the
//! top bar's workspace name opens, with a tab for each part of the workspace a person looks after.
//!
//! The reading shows and the shell's view asks; neither decides. What it shows is the session's,
//! already in the person's words and already saying which controls the person may use. What the
//! person chooses comes back as one of [`WorkspaceSettingsEffect`], which the session carries out
//! on the workspace's own authenticated paths: those check again whether the person may, whatever
//! the reading showed.

use serde::{Deserialize, Serialize};
use tilo_resource::Effect;

/// What the shell asks of the session. Every change to the workspace is decided again by the
/// session, on the path that checks who may make it.
#[derive(Clone, Debug, PartialEq, Eq, Effect)]
#[effect(operation = "so.tilo.workspace-settings.change")]
pub enum WorkspaceSettingsEffect {
    /// Show a tab of workspace settings
    #[effect(own_device, kind = "read")]
    ShowTab {
        #[param("general, people, agents, permissions, apps or emoji")]
        tab: String,
    },
    /// Close workspace settings
    #[effect(own_device, kind = "read")]
    Close,
    /// Rename the workspace
    #[effect(kind = "outside")]
    Rename {
        #[param("The workspace's new name")]
        name: String,
    },
    /// Invite people to the workspace
    #[effect(own_device, kind = "read")]
    Invite,
    /// Show the workspace on one of your devices, or keep it off
    #[effect(kind = "outside")]
    #[effect(own_device)]
    ToggleDevice {
        #[param("The device, by its key in the list")]
        device: String,
    },
    /// Move the workspace one place earlier or later among yours
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Move {
        #[param("-1 for earlier, 1 for later")]
        step: i32,
    },
    /// Have another server keep the workspace as well
    #[effect(kind = "outside")]
    #[effect(attended)]
    AddServer {
        #[param("The other server's own web-host.json line, which its operator gives you")]
        host: String,
    },
    /// Have a server keep the workspace no more
    #[effect(kind = "outside")]
    #[effect(attended)]
    RemoveServer {
        #[param("The server, by its device key in the list")]
        server: String,
        /// Take it out without waiting for it to hand on what it keeps, when the removal waits.
        #[param("Take it out now, without waiting for what it keeps")]
        now: Option<bool>,
    },
    /// Take this workspace off your device's desktop, leaving it to the
    /// people in it
    #[effect(kind = "outside")]
    #[effect(destructive, attended)]
    Delete,
    /// Delete this workspace, with everything in it: it is yours, on this
    /// device only, with nobody else in it
    #[effect(kind = "outside")]
    #[effect(destructive, attended)]
    DeleteWorkspace,
    /// Give a member of the workspace another role
    #[effect(kind = "outside")]
    #[effect(attended)]
    SetRole {
        #[param("The member, by their key in the list")]
        member: String,
        #[param("viewer, commenter or editor")]
        role: String,
    },
    /// Create a role, or rename an existing role
    #[effect(kind = "outside", attended)]
    SaveCustomRole {
        #[param("The stable role key, or empty to create a role")]
        role: String,
        #[param("The role's display name")]
        name: String,
    },
    /// Add or remove a custom role from one member
    #[effect(kind = "outside", attended)]
    SetCustomRole {
        #[param("The member, by their key in the list")]
        member: String,
        #[param("The custom role, by its stable key")]
        role: String,
        #[param("Whether to assign the role")]
        assigned: bool,
    },
    /// Remove a custom role and its rules
    #[effect(kind = "outside", destructive, attended)]
    RemoveCustomRole {
        #[param("The custom role, by its stable key")]
        role: String,
    },
    /// Set who can view or edit at the workspace, app or document scope
    #[effect(kind = "outside", attended)]
    SetDocumentAccess {
        #[param("everyone, role:<key>, or member:<key>")]
        who: String,
        #[param("The app that publishes the document, or empty to set defaults")]
        app: String,
        #[param("The document key, or the app whose default to set when app is empty")]
        document: String,
        #[param("inherit, no-access, view, or edit")]
        access: String,
    },
    /// Remove a member from the workspace
    #[effect(kind = "outside")]
    #[effect(destructive, attended)]
    RemoveMember {
        #[param("The member, by their key in the list")]
        member: String,
    },
    /// Hand the workspace to a member, who becomes its owner
    #[effect(kind = "outside")]
    #[effect(destructive, attended)]
    TransferOwnership {
        #[param("The member, by their key in the list")]
        member: String,
    },
    /// Look at what was done in the workspace
    #[effect(own_device, kind = "read")]
    ReviewActivity,
    /// Make an agent called what the person named
    #[effect(own_device, kind = "outside")]
    AddAgent {
        #[param("The new agent's name, as people read it")]
        name: String,
        #[param("The model it plans with; empty for the workspace's default")]
        model: String,
    },
    /// Show what an agent may do in the workspace, app by app
    #[effect(own_device, kind = "read")]
    ReviewAgent {
        #[param("The agent, by its key in the list")]
        agent: String,
    },
    /// Back from an agent's review to the agents
    #[effect(own_device, kind = "read")]
    EndReview,
    /// Answer what an agent may do of one kind in one app
    #[effect(kind = "outside")]
    #[effect(attended)]
    SetAgentAnswer {
        #[param("The agent, by its key in the list")]
        agent: String,
        #[param("The app, by its key in the review")]
        scope: String,
        #[param("read, change or outside")]
        kind: String,
        #[param("allow, ask or deny; empty to follow the agent's admission")]
        answer: String,
    },
    /// Return an agent's answers in one app to its admission's
    #[effect(kind = "outside")]
    #[effect(attended)]
    ResetAgentApp {
        #[param("The agent, by its key in the list")]
        agent: String,
        #[param("The app, by its key in the review")]
        scope: String,
    },
    /// Choose the model an agent plans with
    #[effect(kind = "outside")]
    #[effect(own_device)]
    SetAgentModel {
        #[param("The agent, by its key in the list")]
        agent: String,
        #[param("The model, by its key in the review; empty for the default")]
        model: String,
    },
    /// Set the most an agent may spend in a day
    #[effect(kind = "outside")]
    #[effect(attended)]
    SetAgentSpendLimit {
        #[param("The agent, by its key in the list")]
        agent: String,
        #[param("What it may spend a day, in dollars; empty for no limit")]
        dollars: String,
    },
    /// Take an agent out of the workspace
    #[effect(kind = "outside")]
    #[effect(destructive, attended)]
    RemoveAgent {
        #[param("The agent, by its key in the list")]
        agent: String,
    },
    /// Give someone in the workspace a permission beyond their role
    #[effect(kind = "outside")]
    #[effect(privileged, attended)]
    Grant {
        #[param("Who: member:…, agent:… or app:…, by its key in the composer")]
        subject: String,
        #[param("What it allows, by its key in the composer")]
        permission: String,
        #[param("When it ends, in Unix milliseconds; none keeps it until it is revoked")]
        until: Option<u64>,
    },
    /// Revoke a permission the workspace gives
    #[effect(kind = "outside")]
    #[effect(destructive, attended)]
    Revoke {
        #[param("The permission, by its key in the list")]
        grant: String,
    },
    /// Have the next app open a kind of file or link for everyone here
    #[effect(kind = "outside")]
    #[effect(attended)]
    NextWorkspaceDefault {
        #[param("The kind of file or link, by its key in the list")]
        resource: String,
    },
    /// Have the next app open a kind of file or link for you here
    #[effect(kind = "outside")]
    #[effect(own_device)]
    NextPersonalDefault {
        #[param("The kind of file or link, by its key in the list")]
        resource: String,
    },
    /// Choose a picture and add it as one of the workspace's emoji
    #[effect(kind = "outside")]
    #[effect(own_device, attended)]
    AddEmoji,
    /// Remove one of the workspace's emoji
    #[effect(kind = "outside")]
    #[effect(destructive)]
    RemoveEmoji {
        #[param("The emoji's name, without colons")]
        name: String,
    },
    /// Put away the note about the last emoji not added or removed
    #[effect(own_device, kind = "read")]
    DismissEmojiNotice,
    /// Put away the note about the last change the workspace refused
    #[effect(own_device, kind = "read")]
    DismissNotice,
}

/// A tab of workspace settings.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Tab {
    #[default]
    General,
    People,
    Agents,
    Permissions,
    Apps,
    Emoji,
}

impl Tab {
    /// Every tab, in the order the strip shows them.
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::People,
        Self::Agents,
        Self::Permissions,
        Self::Apps,
        Self::Emoji,
    ];

    /// What the tab is asked for by.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::People => "people",
            Self::Agents => "agents",
            Self::Permissions => "permissions",
            Self::Apps => "apps",
            Self::Emoji => "emoji",
        }
    }

    /// The tab `key` asks for.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.key() == key)
    }
}

/// One tab's name in the strip, and the shorter one a narrow sheet uses.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct TabLabel {
    pub tab: Tab,
    /// What the tab is asked for by: [`Tab::key`].
    pub key: String,
    pub label: String,
    pub short: String,
}

/// What a list or a tab says while it holds nothing: its title and what to do about it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Empty {
    pub title: String,
    pub detail: String,
}

/// What the workspace said of a change the person asked for, in its own words, until the person
/// puts it away: why it refused one, or what became of the one it took.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Refusal {
    pub title: String,
    pub detail: Option<String>,
    /// Whether the change went through: what it says is done, rather than why it is not.
    #[serde(default)]
    pub done: bool,
}

/// A question the sheet asks before it changes something that cannot be taken back with a press:
/// keep things as they are, look at what was done first, or go ahead.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Decision {
    pub title: String,
    pub description: String,
    pub keep: String,
    /// The way to the workspace's activity; empty where the question offers none.
    pub review: String,
    pub confirm: String,
}

/// How a tab introduces itself: what it holds, what it is for, and whether the person may change
/// it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Intro {
    pub title: String,
    pub help: String,
    /// "You manage" or "View only".
    pub authority: String,
}

/// Everything workspace settings show, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct WorkspaceSettings {
    /// Whether the settings are up.
    pub open: bool,
    /// What they are called, for the tab strip and assistive tools.
    pub title: String,
    /// The workspace's name.
    pub name: String,
    /// The person's role in it.
    pub role: String,
    /// The label of the button that closes them.
    pub close: String,
    pub tabs: Vec<TabLabel>,
    /// The tab shown.
    pub tab: Tab,
    pub general: General,
    pub people: PeoplePane,
    pub agents: AgentsPane,
    pub permissions: Permissions,
    pub apps: AppsPane,
    pub emoji: EmojiPane,
    /// Why the workspace refused the last change the person asked for, until they put it away.
    pub notice: Option<Refusal>,
}

/// One group of the General tab: its title and what it explains.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Group {
    pub title: String,
    pub description: String,
}

/// One figure of the workspace at a glance.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Stat {
    pub label: String,
    pub value: String,
}

/// One of the person's devices: its name, its toggle's label, and whether the workspace shows
/// there.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct WorkspaceDevice {
    /// What the device is asked for by.
    pub key: String,
    pub label: String,
    pub toggle: String,
    pub shown: bool,
}

/// The servers keeping the workspace, for the people who may choose them.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Servers {
    pub group: Group,
    /// What the host-line field is called for assistive tools, and says while it is empty.
    pub host_label: String,
    pub add_label: String,
    pub remove_label: String,
    /// The button that takes a server out without waiting for it to hand what it keeps on.
    pub remove_now_label: String,
    /// What that costs, said beside the button.
    pub remove_now_note: String,
    /// Why the servers cannot be chosen here, when they cannot: the workspace's own reason, shown
    /// in place of the rows rather than hiding the group.
    pub refused: Option<String>,
    pub rows: Vec<WorkspaceServer>,
}

/// One server keeping the workspace.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct WorkspaceServer {
    /// The device key the row is asked for by, and what removing it names.
    pub key: String,
    pub label: String,
    /// Whether this is the server the page is connected to, which is let go from another one, so
    /// its row offers no Remove.
    pub here: bool,
    /// What state the row is in, in the person's words: this server, connected, or waiting.
    pub note: Option<String>,
    /// Whether a removal of it waits for it to hand on what it keeps, so the row offers Delete now.
    pub removing: bool,
}

/// Everything the General tab shows, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "what the person may do on the tab: independent permissions"
)]
pub struct General {
    pub identity: Group,
    /// What the name field is called for assistive tools.
    pub name_label: String,
    /// Whether the person may rename the workspace.
    pub can_rename: bool,
    /// Why the name cannot be changed here, when it cannot.
    pub rename_note: Option<String>,
    pub invite: Group,
    pub invite_label: String,
    pub can_invite: bool,
    pub glance_title: String,
    pub stats: Vec<Stat>,
    pub devices: Group,
    pub device_rows: Vec<WorkspaceDevice>,
    /// The servers keeping the workspace: shown only to the people who may choose them.
    pub servers: Option<Servers>,
    pub move_earlier: String,
    pub move_later: String,
    pub can_move_earlier: bool,
    pub can_move_later: bool,
    /// The row that takes the workspace off this device.
    pub leave: Group,
    pub leave_label: String,
    pub leavable: bool,
    /// Why leaving is not on offer here, when it is not.
    pub leave_note: Option<String>,
    /// The row that deletes the workspace, with everything in it: shown where deleting is on
    /// offer at all.
    pub delete: Option<Group>,
    pub delete_label: String,
    /// Why it cannot be deleted here, when it cannot.
    pub delete_note: Option<String>,
    /// The question deleting asks, when it is on offer.
    pub delete_decision: Decision,
}

/// What a person's row offers the viewer.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Offers {
    /// Nothing: the owner's role is a fact of the row, not a choice.
    #[default]
    Nothing,
    /// Their role, but not Remove: no one removes themselves here.
    Role,
    RoleAndRemove,
}

/// One person of the list, in the viewer's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Member {
    /// Who they are: what their role and removal are asked for by.
    pub key: String,
    pub name: String,
    pub you: bool,
    /// Their role, as the row says it.
    pub role: String,
    /// Their role's key among [`People::roles`], where it is one of them.
    pub role_key: Option<String>,
    pub additional_roles: Vec<String>,
    /// What the row says under the name: the parts of the workspace their role is over (when it is
    /// not all of it), their custom roles and their extra permissions; empty where they have none.
    pub details: String,
    pub offers: Offers,
    /// Whether the viewer may change their role and remove them.
    pub can_manage: bool,
}

/// A role a person can be given, with what it allows.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct RoleChoice {
    pub key: String,
    pub label: String,
    pub allows: String,
}

/// One holder of the workspace: what it goes by, and what it can read of the workspace.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Holder {
    pub name: String,
    pub can_read: String,
}

/// Controls for maintaining the workspace's custom roles.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct RoleEditor {
    pub manage: bool,
    pub title: String,
    pub create: String,
    pub name: String,
    pub rename: String,
    pub save: String,
    pub remove_decision: Decision,
}

/// Everything the People tab shows, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct PeoplePane {
    pub count: String,
    /// What removing someone does.
    pub status: String,
    pub header: String,
    pub you_tag: String,
    pub remove: String,
    pub people: Vec<Member>,
    /// The roles a person's role button offers.
    pub roles: Vec<RoleChoice>,
    pub custom_roles: Vec<RoleChoice>,
    pub role_editor: RoleEditor,
    /// What an empty list says instead.
    pub empty: Empty,
    pub note: Option<String>,
    /// The question removing someone asks.
    pub remove_decision: Decision,
    /// Whether the viewer owns the workspace, and may hand it to another member.
    pub may_transfer: bool,
    /// The button that hands the workspace over, and the question it asks first.
    pub transfer: String,
    pub transfer_decision: Decision,
    /// The holders of the workspace, under their own heading.
    pub holders_header: String,
    pub holders: Vec<Holder>,
}

/// One agent, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct WorkspaceAgent {
    /// What it is asked for by.
    pub key: String,
    pub name: String,
    /// Who added it, in one plain line.
    pub status: String,
    /// What it spent of the day the workspace allows; empty where no limit is set, or it spent
    /// nothing of one yet.
    pub spend: String,
    /// The model it plans with, as the row's quiet fact; empty for a service, which has none.
    pub model: String,
}

/// One of the answers an agent may be given: Allow, Ask first or Deny.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct AgentAnswer {
    /// `allow`, `ask` or `deny`.
    pub key: String,
    pub label: String,
}

/// What an agent's answer for one kind of action is, at one app.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct KindLine {
    /// read, change or outside.
    pub kind: String,
    pub label: String,
    /// The answer, by its key.
    pub answer: String,
    /// The answers it may be given, in segment order: an outside effect is never allowed unasked,
    /// so its line offers no Allow.
    pub choices: Vec<AgentAnswer>,
    /// What its actions are, where its name alone does not say.
    pub caption: Option<String>,
}

/// One app an agent's answers are given for.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct AccessApp {
    /// The mark it wears, by the platform icon's kebab-case name: an app's own, or the person's
    /// account's.
    pub icon: String,
    /// What its answers are asked for by.
    pub scope: String,
    pub label: String,
    /// Whether any of its answers was set here, which Reset takes back.
    pub customised: bool,
    pub kinds: Vec<KindLine>,
}

/// A model an agent may plan with.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct ModelChoice {
    /// What it is chosen by; empty for the default.
    pub key: String,
    pub label: String,
    pub in_use: bool,
}

/// The models the person may choose for the agent, from their Settings.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Models {
    pub title: String,
    /// What it plans with now.
    pub summary: String,
    pub choices: Vec<ModelChoice>,
    /// Whether the person may choose: whoever the workspace's grants let change its agents.
    pub can_choose: bool,
    /// Who chooses, where it is not the person here.
    pub note: Option<String>,
}

/// What an agent may spend a day, as its review shows it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Limit {
    pub title: String,
    /// What it may spend a day now: `$5 a day`, or none.
    pub summary: String,
    /// What it spent of it today: `$0.42 today`.
    pub today: String,
    /// What the limit is for, and who sets it.
    pub note: String,
    /// What the field says while it is empty.
    pub placeholder: String,
    pub set: String,
    /// Whether the person here sets it.
    pub can_choose: bool,
}

/// An action the person always allows the agent, without asking first.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Exception {
    pub scope: String,
    pub kind: String,
    pub label: String,
}

/// What one agent may do, as its review shows it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct AgentReview {
    pub agent: String,
    pub name: String,
    /// What it may do, in one plain line.
    pub status: String,
    pub tag: Option<String>,
    pub back: String,
    pub note: String,
    /// Whether the person may change its answers.
    pub editable: bool,
    /// Whether the person may retire it here.
    pub can_retire: bool,
    pub retire: String,
    pub reset: String,
    /// What an app's answers say as one tag, once any was set here.
    pub custom: String,
    pub apps: Vec<AccessApp>,
    /// The model it plans with, for an agent the workspace keeps a record of.
    pub models: Option<Models>,
    /// What it may spend a day, for an agent the workspace keeps a record of.
    pub limit: Option<Limit>,
    pub use_model: String,
    pub in_use: String,
    pub exceptions_title: String,
    pub exceptions: Vec<Exception>,
    pub stop: String,
}

/// Everything the Agents tab shows, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct AgentsPane {
    pub intro: Intro,
    /// What the button opening a new agent's form says, and the form's title.
    pub add: String,
    /// The form's two answers: make it, or put it away.
    pub create: String,
    pub cancel: String,
    /// The form's name field: what it is called, and says while it is empty.
    pub name: String,
    /// The form's model row.
    pub model: String,
    /// What the model row says while no model is chosen.
    pub model_default: String,
    /// The models a new agent may plan with, from the person's Settings.
    pub models: Vec<ModelChoice>,
    /// Whether the person may make, review the controls of, and retire agents.
    pub manage: bool,
    pub header: String,
    pub agents: Vec<WorkspaceAgent>,
    pub review_label: String,
    pub retire_label: String,
    /// What the tab says with no agents.
    pub empty: Empty,
    /// Why the controls do not take input, for someone who may not use them.
    pub footnote: Option<String>,
    /// The change the workspace has not answered yet, in the person's words: the tab shows it
    /// under way until its answer lands.
    pub working: Option<String>,
    /// The agent being reviewed, shown in the roster's place.
    pub review: Option<AgentReview>,
}

/// One thing a list offers to choose, by what it is asked for by.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Choice {
    pub key: String,
    pub label: String,
}

/// The composer giving one more permission: who, what it allows, and for how long.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Composer {
    pub header: String,
    /// What the choice of who is called.
    pub who: String,
    /// What the choice of who is called while it names an agent.
    pub who_agent: String,
    /// Who the permission may be for: the people, agents and apps, by keys `member:…`,
    /// `agent:…` and `app:…`.
    pub subjects: Vec<Choice>,
    /// What the composer says when there is no one to give it to.
    pub nobody: String,
    pub what: String,
    pub permissions: Vec<Choice>,
    pub how_long: String,
    /// How long it may last: `always`, and `until`, which asks for the day and time it ends. The
    /// first is what a new permission starts with.
    pub expiries: Vec<Choice>,
    /// The day and the time of day an `until` permission ends, as their fields are called.
    pub until_day: String,
    pub until_time: String,
    pub grant: String,
}

/// One permission the workspace gives.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Permission {
    /// What it is revoked by.
    pub key: String,
    /// Who holds it.
    pub holder: String,
    /// What it allows, and who gave it.
    pub detail: String,
    /// How long it lasts.
    pub expiry: String,
}

/// The permissions one kind of holder holds.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Holders {
    pub title: String,
    pub permissions: Vec<Permission>,
}

/// A document whose access can be set, by the app that publishes it and its key.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Document {
    pub app: String,
    pub document: String,
    pub label: String,
    /// What each recipient may do with it now, where a rule says.
    pub rules: Vec<Rule>,
}

/// What one recipient may do with a document.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Rule {
    /// `everyone`, `role:<key>` or `member:<key>`.
    pub who: String,
    /// `inherit`, `no-access`, `view` or `edit`.
    pub access: String,
}

/// Who may view or change the workspace's documents, at the workspace, an app or one document.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct DocumentAccess {
    pub title: String,
    pub documents: Vec<Document>,
    pub recipients: Vec<Choice>,
    pub levels: Vec<Choice>,
    pub document_label: String,
    pub access_label: String,
    pub empty: String,
}

/// Everything the Privacy & Security tab shows, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Permissions {
    pub intro: Intro,
    /// Whether the person may give and revoke permissions.
    pub manage: bool,
    pub composer: Composer,
    pub documents: Option<DocumentAccess>,
    pub sections: Vec<Holders>,
    pub revoke: String,
    /// What the tab says while nothing is given.
    pub empty: Empty,
    /// Why the controls do not take input, for someone who may not use them.
    pub footnote: Option<String>,
    /// The question revoking a permission asks.
    pub revoke_decision: Decision,
}

/// One kind of file or link, with both choices for it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct AppRow {
    /// What the kind is asked for by.
    pub resource: String,
    pub label: String,
    /// The workspace's choice, as the person reads it.
    pub workspace: String,
    /// The person's own choice.
    pub yours: String,
}

/// Everything the Apps & Files tab shows, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct AppsPane {
    pub intro: Intro,
    pub header: String,
    /// What the workspace's and the person's choices are called.
    pub workspace_choice: String,
    pub your_choice: String,
    pub rows: Vec<AppRow>,
    /// Whether the person may make the workspace's choices.
    pub manage: bool,
    /// What the tab says when no app opens anything.
    pub empty: Empty,
    pub footnote: Option<String>,
}

/// One of the workspace's emoji.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Emoji {
    /// Its name, without colons.
    pub name: String,
    /// Who added it, as the person reads it.
    pub added_by: String,
    /// Its picture, as a `data:` address.
    pub picture: Option<String>,
    /// Remove's name ("Remove :wave:"), where the person may remove it.
    pub remove: Option<String>,
}

/// Everything the Emoji tab shows, in the person's words.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct EmojiPane {
    pub count: String,
    pub help: String,
    pub add: String,
    /// Whether Add emoji takes a press: the person may add one, and no chooser is open already.
    pub can_add: bool,
    pub notice: Option<Refusal>,
    pub emoji: Vec<Emoji>,
    /// What the tab says with no emoji.
    pub empty: Empty,
    /// Who may add emoji, for someone who may not.
    pub footnote: Option<String>,
}

/// Workspace settings, as a view of another language reads them.
#[must_use]
pub fn workspace_settings_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<WorkspaceSettings, WorkspaceSettingsEffect>(
        "workspace_settings",
        "Workspace settings",
    )
}
