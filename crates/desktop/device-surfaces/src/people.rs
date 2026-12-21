//! The device's actions on the roster shared with the browser shell.

use tilo_resource::Effect;
pub use tilo_runtime::people::*;

/// What the roster and a person's card ask of the session.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.people")]
pub enum PeopleEffect {
    /// Open who is here, or close it when it is up
    #[effect(screen, idempotent, label = "people-show")]
    Show,
    /// Close who is here
    #[effect(screen, idempotent, label = "people-close")]
    Close,
    /// Show a person's card in the roster: their devices, what they are doing and the actions they
    /// offer. An empty key comes back from a card to the roster
    #[effect(screen, label = "people-show-person")]
    ShowPerson {
        /// The person, by their presence key
        #[param("The person, as the roster names them")]
        person: String,
    },
    /// Follow a person: the bar keeps their view in front, and says whose view it is
    #[effect(kind = "outside", label = "people-follow")]
    Follow {
        /// The person, by their presence key
        #[param("The person, as the roster names them")]
        person: String,
    },
    /// Stop following whoever this person follows
    #[effect(kind = "outside", label = "people-unfollow")]
    Unfollow,
    /// Wave at a person: their bar says so for a moment
    #[effect(kind = "outside", label = "people-wave")]
    Wave {
        /// The person, by their presence key
        #[param("The person, as the roster names them")]
        person: String,
    },
    /// Open this person's conversation with someone in Chat
    #[effect(kind = "outside", label = "people-message")]
    Message {
        /// The person, by their presence key
        #[param("The person, as the roster names them")]
        person: String,
    },
    /// Go to where a person works: their window of this workspace, or their app
    #[effect(kind = "outside", label = "people-go-to")]
    GoTo {
        /// The person, by their presence key
        #[param("The person, as the roster names them")]
        person: String,
    },
    /// Join the call a person is in, in the app that holds it
    #[effect(kind = "outside", label = "people-join-call")]
    JoinCall {
        /// The person, by their presence key
        #[param("The person, as the roster names them")]
        person: String,
        /// The call's channel, as the app that holds it names it
        #[param("The call to join")]
        channel: String,
    },
    /// Give this person's own card the name everyone here sees
    #[effect(kind = "undoable", label = "people-name")]
    SetName {
        /// The name
        #[param("The name everyone here sees")]
        name: String,
    },
    /// Say what this person is doing, in their own words; empty stops saying it
    #[effect(kind = "undoable", label = "people-doing")]
    SetDoing {
        /// What they are doing
        #[param("What they are doing, in their own words")]
        text: String,
    },
    /// Give this person the picture a file they chose holds, kept in their identity record
    /// where every device and every app that shows them reads it; empty goes back to their
    /// initials
    #[effect(kind = "undoable", label = "people-picture")]
    SetPhoto {
        /// The picture's address in the content store (`tilo-blob://…`)
        #[param("The picture's address, or empty for none")]
        picture: String,
    },
    /// Say how available this person is: `available`, `focusing`, `away` or `idle`
    #[effect(kind = "undoable", label = "people-availability")]
    SetAvailability {
        /// How available they are
        #[param("How available they are: `available`, `focusing`, `away` or `idle`")]
        availability: String,
    },
    /// Add another of this person's devices: the link its camera reads, as the session's own sheet
    /// shows it
    #[effect(screen, label = "people-pair-device")]
    PairDevice,
    /// Ask this of an agent through the card it keeps in Console: stop it, undo its run, pick up
    /// where it was, take back what let it in, or open its card
    #[effect(kind = "outside", label = "people-agent")]
    Agent {
        /// The agent, by their presence key
        #[param("The agent, as the roster names them")]
        person: String,
        /// The client it is, by the name its card in Console is addressed by
        #[param("The agent's client, as its card in Console is addressed")]
        client: String,
        /// What is asked of it: `stop`, `undo-run`, `take-over`, `revoke`, or `card` for the card
        /// itself
        #[param("What is asked of the agent: `stop`, `undo-run`, `take-over`, `revoke` or `card`")]
        ask: String,
    },
    /// Wear this presence colour: the one the reading's `colours` lists at this place
    #[effect(kind = "undoable", label = "people-colour")]
    Colour {
        /// The colour's place among the reading's `colours`, counted from 0
        #[param("The colour's place among the colours the card offers, counted from 0")]
        slot: u32,
    },
    /// Do one of the host's own actions about this person, by id, as their own card offers them
    #[effect(kind = "outside", label = "people-host-action")]
    HostAction {
        /// The action's id, as the card's actions carry it
        #[param("The action, as the card's actions name it")]
        id: String,
    },
    /// Show the desktop's control hints, or not: the person's own record, which every device of
    /// theirs reads
    #[effect(kind = "undoable", label = "people-control-hints")]
    ControlHints {
        /// Whether the hints show
        #[param("Whether the hints show")]
        on: bool,
    },
    /// Share what you are doing this way from now on: their device may write it for them, only
    /// their own words, or nothing. The person's own record, which every device of theirs reads
    #[effect(kind = "undoable", label = "people-sharing")]
    SetSharing {
        /// `automatic`, `manual` or `off`
        #[param("How what you are doing is shared: `automatic`, `manual` or `off`")]
        sharing: String,
    },
    /// Let the people in the workspace in front see this much of you: where you are, that you are
    /// here, or nothing. Kept for that workspace, so it reaches everyone in it
    #[effect(kind = "undoable", label = "people-visibility")]
    SetVisibility {
        /// `where`, `here` or `nothing`
        #[param("What they see: `where`, `here` or `nothing`")]
        visibility: String,
    },
    /// Keep what the person typed in their own card once they pause, at the same place Enter and
    /// closing the card keep it: each change the field sends is kept once typing stops, so nothing
    /// typed is lost for want of a Save
    #[effect(screen, label = "people-draft")]
    Draft {
        /// What was typed into: `name` or `doing`
        #[param("The field that was typed into: `name` or `doing`")]
        field: String,
        /// What the field holds now
        #[param("What the field holds now")]
        text: String,
    },
    /// Open a page of this person's own settings: their accounts, their devices and what they share
    #[effect(screen, label = "people-settings")]
    OpenSettings {
        /// The settings page, as a settings link (`settings://devices_access`); the person's own
        /// page when empty
        #[param("The settings page, as `settings://devices_access`; the person's own when empty")]
        link: Option<String>,
    },
}

/// The people resource as a view of another language reads it (`device.people`).
#[must_use]
pub fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<People, PeopleEffect>("people", "People")
}
