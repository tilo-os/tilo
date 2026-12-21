//! Who is here, as the device publishes it: every member of the workspace in front who is here
//! now, the person at this device, whom they follow and whom the bar has to tell them about.
//!
//! The roster is the session's reading of presence and the workspace's member rows, published as
//! `session:people` for a shell in another language to draw. What each person's row says: their
//! name, the colour the workspace gives them, where they are (the window they are in, or the app
//! when this shell shows no window of it), what they say they are doing (marked where their device
//! wrote it for them), how available they are,
//! the call they are in, whom they follow and when they joined, whether this person follows them
//! whether they follow this person, and their screen where they share it: where their windows stand
//! on it, for the roster kept on screen to draw. Software is a member too: an agent's or a bot's row says
//! which it is, and an agent's says the window it works in. What the row's words are is the shell's,
//! so each language says them its own way; the reading carries the facts.

use serde::{Deserialize, Serialize};

/// Who is here, as `session:people` reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
pub struct People {
    /// Everyone here in the workspace in front, people first and software after.
    pub rows: Vec<Person>,
    /// The person at this device.
    pub me: Person,
    /// Whose card the roster shows: a person's presence key, `self` for the person here, or empty
    /// for the roster itself.
    pub showing: String,
    /// Whom this person follows, by their presence key; empty for nobody.
    pub following: String,
    /// The person whose view this was: the person's own input just ended following them, and the
    /// bar says "Stopped following" while this holds. Empty otherwise.
    pub stopped: String,
    /// Who waved at this person just now: their name here, while the bar still says it.
    pub waved: String,
    /// Whom this person waved at just now, by that person's presence key, while their row still
    /// says the wave went.
    pub waved_to: String,
    /// Who arrived where this person is, by their name here, while the bar still says it.
    pub arrived: Vec<String>,
    /// The presence key of each person in [`Self::arrived`], in the same order: what finds their
    /// member and face by who they are, not by the name they arrived with.
    #[serde(default)]
    pub arrived_keys: Vec<String>,
    /// The first time in a public workspace, what its people see of the person; empty otherwise.
    pub arrived_seen: String,
    /// This person may invite someone into the workspace in front, as the loop last answered it:
    /// its owner's grant decides.
    pub may_invite: bool,
    /// The presence colours a person may wear, in the order their card offers them: the twelve
    /// hues a face is drawn in, each by the id a choice names it with and the colour it paints.
    #[serde(default)]
    pub colours: Vec<PresenceColour>,
    /// What the person's own card offers, in the order it shows them: where the person's settings
    /// are, what the host can do about them, and their other devices.
    #[serde(default)]
    pub actions: Vec<PersonAction>,
    /// The host's action that opens the picture picker, where it offers one: the id the card's
    /// face and its "Change picture" row name; empty when it has none.
    #[serde(default)]
    pub photo_change: String,
    /// The host's action that takes the person's picture away again; empty when it has none.
    #[serde(default)]
    pub photo_remove: String,
    /// Whether the desktop's control hints show, where this host offers the choice; `None` where
    /// it has none.
    #[serde(default)]
    pub control_hints: Option<bool>,
    /// How this person shares what they are doing: `automatic` (their device may write it for
    /// them), `manual` (only what they write) or `off` (nothing).
    #[serde(default)]
    pub sharing: String,
    /// What the people in the workspace in front see of them: `where` (their face, the window they
    /// are in and their pointer), `here` (their face alone) or `nothing`.
    #[serde(default)]
    pub visibility: String,
    /// The workspace in front, as its own name: what the card names in what people there see of
    /// them; empty where this session holds no workspace.
    #[serde(default)]
    pub workspace: String,
    /// Where everyone else here points, over the window of this workspace each is on, whatever
    /// the roster shows: a shell draws each over the place showing that window, and none over a
    /// window it does not show.
    #[serde(default)]
    pub pointers: Vec<PeerPointer>,
}

/// One presence colour a person may wear: the id a choice names it by (`red` … `pink`), and the
/// colour the card's swatch paints, `rrggbb`.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct PresenceColour {
    pub id: String,
    pub colour: String,
}

/// One of the host's actions about the person, as their own card offers it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct PersonAction {
    /// The action's id, which choosing it names to the host.
    pub id: String,
    /// What it is called, in the person's language.
    pub title: String,
    /// Its glyph, by the platform icon's kebab-case name.
    pub icon: String,
    /// Where the card shows it: `settings` at the card's top, `identity` among what the person is
    /// seen as, or `devices` with the person's other devices.
    pub group: String,
}

/// One of the devices a person is here on: the key a press names it by (never shown as its name),
/// what the device calls itself, whether it is the one at this desk, and how available its person
/// is there.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct PersonDevice {
    pub id: String,
    /// What the device calls itself; empty on a device that named none.
    pub label: String,
    /// This is the device the roster is drawn on.
    pub this: bool,
    /// How available their person is there: `available`, `focusing`, `away` or `idle`.
    pub availability: String,
}

/// One of someone's accounts elsewhere, as the workspace's services name it: the service they are
/// linked to it on, and the handle their profile there goes by.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct PersonLinked {
    pub service: String,
    /// The handle their profile there goes by, as the service spells it.
    pub handle: String,
    /// The service's mark, by the platform icon's kebab-case name.
    pub icon: String,
}

/// Someone's pointer over a window of the workspace in front.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
pub struct PeerPointer {
    /// Whose it is, by their presence key, as their row in the roster names them.
    pub person: String,
    /// The window it is over, as the shell names a place: the tab's id.
    pub tab: String,
    /// Where across that window, in its own logical pixels from its top left corner.
    pub x: f64,
    /// Where down that window, in its own logical pixels from its top left corner.
    pub y: f64,
    /// The name it carries: the one the roster gives them, or what their presence says.
    pub name: String,
    /// Their colour, `rrggbb`.
    pub colour: String,
    /// It is software's pointer.
    pub agent: bool,
    /// What they say beside it, in their own words: empty while they say nothing.
    pub said: String,
    /// What they say is still being typed: it stays until they send it.
    pub typing: bool,
    /// The emoji they reacted with last, floating up from it a moment; empty for none.
    pub reaction: String,
    /// Which of their reactions that is: a new one plays when this moves.
    pub reaction_seq: i64,
}

/// Someone's screen, as their presence describes it: its shape and their windows on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
pub struct PersonScreen {
    /// How wide it is, logical pixels.
    pub width: f64,
    /// How tall it is, logical pixels.
    pub height: f64,
    /// Their windows on it, in the order they paint: empty when nothing stands open there.
    pub windows: Vec<PersonWindow>,
}

/// One window on someone's screen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
pub struct PersonWindow {
    /// The app it shows, by its id: what its mark is drawn from.
    pub app: String,
    /// What it is called here: what it shows where this device holds that record, else the app's
    /// name.
    pub name: String,
    /// Its left edge, as a share of the screen's width.
    pub left: f64,
    /// Its top edge, as a share of the screen's height.
    pub top: f64,
    /// Its right edge, as a share of the screen's width.
    pub right: f64,
    /// Its bottom edge, as a share of the screen's height.
    pub bottom: f64,
    /// They work in it.
    pub focused: bool,
}

/// Someone here in the workspace in front, a person or a piece of software.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one fact presence says of someone, read apart by a view"
)]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, tilo_resource::JsonSchema)]
pub struct Person {
    /// Their presence key, hex: what a follow, a wave or a card is asked for.
    pub key: String,
    /// Their name here; empty for someone nobody named yet.
    pub name: String,
    /// The colour the workspace gives them, `rrggbb`.
    pub colour: String,
    /// Their picture, as a `data:` URL a view draws; empty for someone who chose none.
    #[serde(default)]
    pub photo: String,
    /// They are software: an agent or one of the workspace's bots.
    pub agent: bool,
    /// They are one of the workspace's bots: software with an installation of its own, where an
    /// agent is a run under someone here.
    pub bot: bool,
    /// This is the person at this device.
    pub me: bool,
    /// How available they say they are: `available`, `focusing`, `away` or `idle`.
    pub availability: String,
    /// What they say they are doing, in their own words: empty when they say nothing.
    pub doing: String,
    /// Their device read `doing` off the steps they took, rather than anyone saying it: theirs to
    /// see, never theirs to edit in their card's own field. A view marks such words as software's,
    /// never showing them as if they had said them.
    #[serde(default)]
    pub automatic: bool,
    /// The window of this workspace they are in, as this shell names it: empty when they are in
    /// none it shows.
    pub activity: String,
    /// The app of that window, or the app they are in when this shell shows no window of it.
    pub in_app: String,
    /// The name voice gives them where they are: their voice channel, empty when none.
    pub call: String,
    /// The call's channel as the app that holds it names it, the id a join names: present when
    /// they are in a call, absent when none. A row a peer wrote before this field reads as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_channel: Option<String>,
    /// Whom they follow, by that person's presence key, `self` for the person at this device; empty
    /// when they follow nobody here.
    pub follows: String,
    /// The clock they joined the workspace by, in the person's own time format, to the second (with
    /// milliseconds where another unnamed person joined in the same second): the one fact that
    /// tells someone nobody named apart. Empty for someone with a name.
    pub joined: String,
    /// This person follows them.
    pub following: bool,
    /// They follow this person.
    pub follower: bool,
    /// A conversation with them can be opened: Chat is on this device and the key a conversation
    /// is kept on is known here.
    #[serde(default)]
    pub can_message: bool,
    /// The name they gave themselves; empty while they gave none, so a card asks for one rather
    /// than holding the words said in place of it. Meaningful for the person at this device.
    #[serde(default)]
    pub given: String,
    /// The presence colour they chose, by its id (`violet`); empty while they wear the one their
    /// identity derives.
    #[serde(default)]
    pub colour_id: String,
    /// Which of [`People::colours`] their face is drawn in now, counted from 0: the colour they
    /// chose, else the one their identity derives.
    #[serde(default)]
    pub colour_slot: Option<u32>,
    /// The devices they are here on, each with how available they are there.
    #[serde(default)]
    pub devices: Vec<PersonDevice>,
    /// Their accounts at the services this workspace is connected to.
    #[serde(default)]
    pub linked: Vec<PersonLinked>,
    /// An agent's client, by the name its card in Console is addressed by; empty for a person.
    #[serde(default)]
    pub agent_client: String,
    /// The root key they are here by, in hex, once the host heard it: what a card shows short and
    /// copies whole, and what names the record a conversation with them is kept on.
    #[serde(default)]
    pub user_key: String,
    /// Their screen, as they share where they are: `None` while they keep it to themselves, and
    /// for software, which has no screen.
    #[serde(default)]
    pub screen: Option<PersonScreen>,
}
