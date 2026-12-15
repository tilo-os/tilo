//! The shell's surfaces over the windows, its power menu, the question a risky display change
//! asks and the question an irreversible action asks, as the desktop publishes them.

use serde::Serialize;
use tilo_resource::Effect;

/// What the power menu offers: putting it up and taking it down, and the choice each of its rows
/// makes. Every row is an action of its own, so a destructive one is asked about where the person
/// presses it, as from the palette or a script.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.desktop.power-menu")]
pub enum PowerMenuEffect {
    /// Open the power menu
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "power")]
    Open,
    /// Close the power menu
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Close,
    /// Lock the screen
    #[effect(kind = "outside")]
    #[effect(own_device, label = "session-power-lock")]
    PowerLock,
    /// Log out
    #[effect(kind = "outside")]
    #[effect(own_device, destructive, label = "session-power-log-out")]
    PowerLogOut,
    /// Switch user
    #[effect(kind = "outside")]
    #[effect(own_device, label = "session-power-switch-user")]
    PowerSwitchUser,
    /// Suspend
    #[effect(kind = "outside")]
    #[effect(own_device, label = "session-power-suspend")]
    PowerSuspend,
    /// Restart
    #[effect(kind = "outside")]
    #[effect(own_device, destructive, label = "session-power-restart")]
    PowerRestart,
    /// Shut down
    #[effect(kind = "outside")]
    #[effect(own_device, destructive, label = "session-power-shut-down")]
    PowerShutDown,
}

/// The answers to the question a risky display change asks: keep it, put the previous layout
/// back, or keep it and stop asking about the tool that made it. Keeping is the person's answer:
/// whoever acts for them is asked first. Putting the previous layout back is safe for anyone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Effect)]
#[effect(operation = "so.tilo.desktop.display-confirm")]
pub enum DisplayConfirmEffect {
    /// Keep the display change
    #[effect(kind = "outside")]
    #[effect(label = "display-confirm-keep", own_device, attended)]
    Keep,
    /// Revert the display change
    #[effect(kind = "outside")]
    #[effect(label = "display-confirm-revert", own_device, idempotent)]
    Revert,
    /// Keep the display change and stop asking about its tool
    #[effect(kind = "outside")]
    #[effect(own_device, attended)]
    KeepAndTrust,
}

/// What [`display_confirm_surface`] describes of the question's reading. The words are the
/// session's, in the person's language.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplayConfirmReadingSurface {
    /// Whether a display change waits for the person: the question stands on every display.
    open: bool,
    /// What it asks, naming the tool that made the change when it is known.
    title: String,
    /// The countdown to the previous layout coming back, or that the answer is being recorded.
    status: String,
    /// What the question says to someone who cannot see the screens: what happened and which
    /// keys answer.
    description: String,
    /// The answer that keeps the change.
    keep: String,
    /// The answer that puts the previous layout back.
    revert: String,
    /// The answer that keeps the change and stops asking about its tool, for a tool that is known.
    trust: Option<String>,
    /// An answer is being recorded: the answers wait.
    answering: bool,
}

/// The answers to the question logging out or shutting down asks while an app holds work that is
/// not saved: go ahead, losing that work, or stay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Effect)]
#[effect(operation = "so.tilo.desktop.power-hold")]
pub enum PowerHoldEffect {
    /// Carry out what they asked for: log out or shut down, losing the unsaved work
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Carry,
    /// Leave the session as it is
    #[effect(kind = "read")]
    #[effect(own_device, idempotent)]
    Cancel,
}

/// What [`power_hold_surface`] describes of the question's reading. The words are the session's,
/// in the person's language.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct PowerHoldReadingSurface {
    /// Whether logging out or shutting down waits for the person.
    open: bool,
    /// What is about to happen.
    title: String,
    /// Which apps would lose work, in their own words, and what going ahead does to them.
    body: String,
    /// The answer that goes ahead.
    carry: String,
    /// The answer that stays.
    cancel: String,
}

/// The answers the dictation card takes. Each names the dictation it answers, so an answer to a
/// card that has gone cannot answer the next one. Allowing the microphone and copying what was
/// heard are the person's own answers (`attended`): whoever acts for them is asked first, and a
/// call nobody attends is never consent to listen. The rest give a dictation up or finish it, as
/// the dictation keys do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Effect)]
#[effect(operation = "so.tilo.desktop.dictation")]
pub enum DictationCardEffect {
    /// Let the microphone listen once, for the field the person was in
    #[effect(kind = "outside")]
    #[effect(own_device, attended)]
    Allow {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
    /// Refuse the microphone
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Deny {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
    /// Stop listening and put what was heard into the field
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Finish {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
    /// Stop the dictation and keep nothing of it
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Cancel {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
    /// Put the transcript the field did not take on the clipboard
    #[effect(kind = "outside")]
    #[effect(own_device, attended)]
    Copy {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
    /// Throw away the transcript the field did not take
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Discard {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
    /// Close the card and go where speech models are set up
    #[effect(kind = "outside")]
    #[effect(own_device)]
    SetUp {
        #[param("The dictation it answers, as the card's reading names it")]
        session: i64,
    },
}

/// What [`dictation_card_surface`] describes of the card's reading. The words are the session's,
/// in the person's language; what is being heard is the person's own and read by the session's
/// own programs alone.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DictationReadingSurface {
    /// Whether a dictation shows its card.
    open: bool,
    /// The dictation the card is about: what every answer names.
    session: i64,
    /// Where it stands: `asking`, `preparing`, `loading`, `listening`, `stopping-microphone`,
    /// `finishing`, `stopping`, `recovery` or `unavailable`.
    stage: String,
    /// What the card is titled.
    title: String,
    /// The state the words stand in, said over them: that the microphone is off.
    state: Option<String>,
    /// What the card says: the question, what is being heard, or what went wrong.
    body: String,
    /// The small print under it.
    caption: Option<String>,
    /// The answer the card leads with, which Enter gives.
    primary: Option<DictationAnswerSurface>,
    /// The other answer, beside it.
    secondary: Option<DictationAnswerSurface>,
    /// The answer Escape gives: no to the microphone, nothing kept, or the card closed.
    escape: String,
}

/// One answer on the dictation card.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DictationAnswerSurface {
    /// The answer: `allow`, `deny`, `finish`, `cancel`, `copy`, `discard` or `set-up`.
    answer: String,
    /// Its button's words.
    label: String,
}

/// The dictation card, as a view of another language reads it.
#[must_use]
pub fn dictation_card_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<DictationReadingSurface, DictationCardEffect>(
        "dictation_card",
        "Dictation",
    )
}

/// What the Super+P display sheet asks of the session: a layout for the desktop, a wireless
/// display to stream to and how, or to close. A layout is the session's own published display
/// action once chosen, so an agent's choice passes the same check as the person's.
#[derive(Clone, Debug, PartialEq, Eq, Effect)]
#[effect(operation = "so.tilo.display-sheet.choose")]
pub enum DisplaySheetEffect {
    /// Spread the desktop across every display
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Extend,
    /// Show the same picture on every display
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Mirror,
    /// Show the desktop on the built-in screen only
    #[effect(kind = "outside")]
    #[effect(own_device)]
    BuiltinOnly,
    /// Show the desktop on external displays only
    #[effect(kind = "outside")]
    #[effect(own_device)]
    ExternalOnly,
    /// Choose a wireless display to stream to
    #[effect(own_device, kind = "read")]
    Choose {
        #[param("The receiver, by its id in the list")]
        receiver: String,
    },
    /// Stream the desktop to a wireless display
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Connect {
        #[param("The receiver, by its id in the list")]
        receiver: String,
        #[param(secret, "The receiver's PIN or password, when it asks for one")]
        pin: Option<String>,
    },
    /// Stop streaming to the wireless display
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    Stop,
    /// Look for wireless displays again
    #[effect(own_device, kind = "read")]
    Search,
    /// Share the computer's sound with the wireless display
    #[effect(kind = "outside")]
    #[effect(own_device)]
    ShareAudio {
        #[param("Whether sound goes along")]
        on: bool,
    },
    /// Let the stream's quality follow the network
    #[effect(kind = "outside")]
    #[effect(own_device)]
    AdaptiveQuality {
        #[param("Whether quality adapts")]
        on: bool,
    },
    /// Step the stream's resolution limit to the next one
    #[effect(kind = "outside")]
    #[effect(own_device)]
    NextResolution,
    /// Set the stream's frame rate
    #[effect(kind = "outside")]
    #[effect(own_device)]
    FrameRate {
        #[param("Frames per second: 30 or 60")]
        fps: i64,
    },
    /// Move the highlight to the next layout the displays allow, as Super+P does while the sheet
    /// is up
    #[effect(own_device, kind = "read")]
    Next,
    /// Move the highlight to the layout before it, as Up does while the sheet is up
    #[effect(own_device, kind = "read")]
    Previous,
    /// Apply the highlighted layout
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Apply,
    /// Close the display sheet
    #[effect(own_device, kind = "read")]
    Close,
}

/// What [`display_sheet_surface`] describes of the sheet's reading. The words are the session's,
/// in the person's language.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplaySheetReadingSurface {
    /// Whether the sheet stands over the windows.
    open: bool,
    /// The layouts the attached displays (or the chosen receiver) allow now, in the order 1 to 4
    /// choose them; none with one display and no receiver.
    layouts: Vec<DisplayLayoutSurface>,
    /// What stands in the layouts' place while there are none.
    alone: Option<DisplayAloneSurface>,
    /// The wireless displays found, in the order they were found.
    receivers: Vec<DisplayReceiverSurface>,
    /// What the receiver list says while it lists none.
    discovery: DisplayDiscoverySurface,
    /// The chosen receiver's stream options, once one is chosen or streams.
    stream: Option<DisplayStreamSurface>,
    /// The chosen receiver may ask for a PIN or password before it streams.
    asks_pin: bool,
    /// The chosen receiver, by its id; empty when none is.
    chosen: String,
    /// What became of the last layout chosen: that it is being saved, or why it was refused.
    status: Option<String>,
    words: DisplaySheetWords,
}

/// One layout the sheet offers.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplayLayoutSurface {
    /// `extend`, `mirror`, `builtin-only` or `external-only`.
    key: String,
    title: String,
    detail: String,
    /// The key that chooses it at once: 1 to 4.
    number: String,
    /// The layout the desktop is in.
    current: bool,
    /// It can be chosen now: no display change waits for an answer.
    enabled: bool,
    /// Super+P moved the highlight here: Enter applies it.
    highlighted: bool,
}

/// What the sheet says in place of layouts.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplayAloneSurface {
    title: String,
    detail: String,
}

/// A wireless display.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplayReceiverSurface {
    id: String,
    name: String,
    /// How it stands or is reached: connected, connecting, why it failed, or its protocol.
    line: String,
    /// `idle`, `connecting`, `connected` or `failed`.
    link: String,
    /// Its button's words: Connect, Wait or Stop.
    button: String,
    /// It may ask for a PIN before it streams, so it is chosen before it connects.
    asks_pin: bool,
    /// The receiver the stream options are for.
    chosen: bool,
}

/// What the receiver list says while it lists none.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplayDiscoverySurface {
    title: String,
    detail: String,
    /// The button that looks again, when looking can help.
    retry: Option<String>,
    /// Looking failed.
    failed: bool,
}

/// The chosen receiver's stream options.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplayStreamSurface {
    audio: bool,
    adaptive: bool,
    /// Auto or Fixed.
    quality: String,
    /// The resolution limit, as it is named.
    resolution: String,
    fps: i64,
    /// The frame rate, as the button says it.
    rate: String,
}

/// The sheet's own words.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DisplaySheetWords {
    title: String,
    description: String,
    heading: String,
    search_again: String,
    share_audio: String,
    stream: String,
    pin_label: String,
    pin_placeholder: String,
    pin_hint: String,
    protocols: String,
}

/// The Super+P display sheet, as a view of another language reads it.
#[must_use]
pub fn display_sheet_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<DisplaySheetReadingSurface, DisplaySheetEffect>(
        "display_sheet",
        "Display",
    )
}

/// What [`power_menu_surface`] describes of the menu's reading.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct PowerMenuReadingSurface {
    /// Whether the menu stands over the windows.
    open: bool,
    /// What it offers, in the order it shows: `lock`, `log-out`, `switch-user`, `suspend`,
    /// `restart` and `shut-down`, each only where this session offers it.
    offers: Vec<String>,
}

/// What the surface stack offers: opening and closing a surface by name.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.desktop.overlays")]
pub enum OverlayEffect {
    /// Open a surface
    /// Named as the reading names it; the session's own surfaces only. A surface already up moves
    /// to where it is asked to stand.
    #[effect(kind = "outside")]
    #[effect(own_device, icon = "layers")]
    OpenSurface {
        /// The surface, as the reading names it.
        #[param("The surface to open, as the reading names it")]
        part: String,
        /// Where to hang it, as the reading gives it back: `at:x,y` over the thing it acts on,
        /// `beside:x0,y0,x1,y1,gap` clear of it. Its own place by default.
        #[param("Where to hang it, as \"at:x,y\" or \"beside:x0,y0,x1,y1,gap\"")]
        anchor: Option<String>,
    },
    /// Close a surface
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    CloseSurface {
        /// The surface, as the reading names it.
        #[param("The surface to close, as the reading names it")]
        part: String,
    },
    /// Show the surface `surface` over the shell's windows, or close it when it is up.
    #[effect(kind = "outside")]
    ShowSurface {
        #[param(
            "The surface: `none`, `overview`, `switcher`, `launcher`, `centre`, `quick-settings`, `workspaces`, `composer`, `conversation`, `history` or `people`"
        )]
        surface: String,
    },
    /// Set what the launcher's field holds, without opening or closing it: the field's own edits
    /// record the query here, so the reading is what the person typed wherever a view reads it.
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    SetSpotlight {
        /// What the field holds, empty for nothing typed.
        #[param("What the search asks, empty for nothing typed")]
        query: String,
    },
    /// Open the window switcher, or walk it `steps` windows on.
    /// Alt+Tab walks the workspace's windows; Alt and the grave key the ones the app in front
    /// shows.
    #[effect(kind = "outside")]
    WalkSwitcher {
        #[param("How far to walk; 1 the next window, -1 the one before")]
        steps: Option<i64>,
        #[param(
            "Which windows the walk crosses: `workspace` for every window of the workspace, `app` for the ones the app in front shows",
            choices = crate::lists::SWITCHER_SCOPES
        )]
        scope: Option<String>,
    },
    /// Choose the window the walk reached, without crossing the ones between: `at` is its place
    /// among the windows the walk crosses, `0` the first of them and `-1` the last. Home, End and a
    /// card under the pointer choose by place.
    #[effect(kind = "outside")]
    SelectSwitcher {
        #[param("The window's place among the ones the walk crosses; -1 for the last")]
        at: i64,
    },
    /// Go to the window the switcher's walk reached, and close the switcher.
    #[effect(kind = "outside")]
    CommitSwitcher,
    /// Write the picked emoji into the field the person types in, and close the picker.
    #[effect(kind = "outside")]
    #[effect(own_device)]
    PickEmoji {
        /// The emoji the person picked.
        #[param("The emoji to write into the field the person types in")]
        text: String,
    },
    /// Close the emoji picker without writing anything.
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent)]
    CloseEmoji,
    /// Answer the question waiting on the person's avatar
    #[effect(kind = "outside")]
    #[effect(label = "session-answer-ask")]
    AnswerAsk,
    /// Put the question waiting on the person's avatar off for now
    #[effect(kind = "outside")]
    #[effect(label = "session-ask-later")]
    PutOffAsk,
}

/// What [`overlays_surface`] describes of the stack's reading.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a surface of its own, read by the view it is for"
)]
struct OverlaysSurface {
    /// The surface the shell shows over the windows: `none` at rest, or `overview`, `switcher`,
    /// `launcher`, `centre`, `quick-settings`, `workspaces`, `composer`, `conversation`,
    /// `history` or `people`.
    here: String,
    /// How far the overview's windows have flown into it, `0` to `1`: the least far any pictured
    /// window has come, and `1` once they all rest. A view of the overview drives its own pose
    /// from it, so the column beside the pictures rises and settles as they arrive. `1` at rest,
    /// and at once where the person asked for less motion.
    overview_flight: f64,
    /// Whether the switcher's panel shows: a quick Alt+Tab switches windows and draws nothing.
    switcher_revealed: bool,
    /// Which windows the switcher's walk crosses: `workspace` for every window, `app` for the
    /// windows of the app in front.
    switcher_scope: String,
    /// What the person last typed in the shell's search: the launcher opens where they left it.
    spotlight: String,
    /// The app the history is narrowed to, by its id, when it was opened on one app's recents;
    /// empty for none.
    history_app: String,
    /// The type the history is narrowed to, as its app publishes it; empty for none.
    history_kind: String,
    /// The question the session puts to the person about themselves; empty when none waits.
    ask: String,
    /// What answering the question brings.
    ask_detail: String,
    /// The question's answer, as its button says it.
    ask_answer: String,
    /// Whether the question stands open on the person's avatar, rather than as its dot.
    ask_open: bool,
    /// Whether the About sheet stands over the windows: what this computer is, and which Tilo it
    /// runs.
    about: bool,
    /// Whether the emoji picker stands over the windows: the card that writes each pick into the
    /// field the person types in.
    emoji: bool,
    /// The keys a held Super reaches, while it is held: each group's title and its rows. Nothing
    /// when Super is not held.
    peek: Option<Peek>,
    /// What this computer's About sheet says: its name, the Tilo it runs, and where to read more.
    about_sheet: Option<AboutSheet>,
    /// Whether the strips list stands under the shell's bar.
    strips_open: bool,
    /// Where a surface the person opened beside a caret stands, once the stack settles its room:
    /// the line they type on, clear of it. For a sheet the shell draws over the windows, the room
    /// on the one display it stands on: the shell draws it there alone. Nothing while no surface
    /// is up, and nothing for one at its own corner, which the shell's layout places.
    place: Option<Area>,
}

/// What a held Super reaches, as the shell's card shows it: the groups of keys, in reading order.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct Peek {
    pub groups: Vec<PeekGroup>,
}

/// One group of the peek: its title, and the keys under it.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct PeekGroup {
    pub title: String,
    pub hints: Vec<PeekHint>,
}

/// One hint of the peek: the keys of a chord, and what pressing them does.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct PeekHint {
    pub keys: Vec<String>,
    pub label: String,
}

/// What the About sheet says, as the session reads it from the Tilo this computer runs.
#[derive(Clone, Debug, Serialize, tilo_resource::JsonSchema)]
pub struct AboutSheet {
    pub title: String,
    /// This computer's name: what the sheet leads with, when it has one.
    pub heading: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Tilo's home on the web, as the sheet links it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub home: String,
    /// The links under it, in reading order: where to read the code and where its people talk.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<AboutLink>,
}

/// One link the About sheet offers: what it is called, and the address it opens.
#[derive(Clone, Debug, Serialize, tilo_resource::JsonSchema)]
pub struct AboutLink {
    /// What the link is called, in the person's language.
    pub label: String,
    /// The address it opens.
    pub url: String,
}

/// Where a surface stands.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The power menu as a view of another language reads it.
#[must_use]
pub fn power_menu_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<PowerMenuReadingSurface, PowerMenuEffect>(
        "power_menu",
        "Power menu",
    )
}

/// The question a risky display change asks, as a view of another language reads it.
#[must_use]
pub fn display_confirm_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<DisplayConfirmReadingSurface, DisplayConfirmEffect>(
        "display_confirm",
        "Display change",
    )
}

/// The question logging out or shutting down asks while an app holds unsaved work, as a view of
/// another language reads it.
#[must_use]
pub fn power_hold_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<PowerHoldReadingSurface, PowerHoldEffect>(
        "power_hold",
        "Unsaved work",
    )
}

/// The surface stack as a view of another language reads it: the surface the shell shows over
/// the windows and the switcher's walk.
#[must_use]
pub fn overlays_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<OverlaysSurface, OverlayEffect>(
        "overlays", "Overlays",
    )
}

/// What the shortcut guide asks of the desktop: take the next chord as a shortcut's new keys, put
/// a pair back on its defaults, or close. Changing a key is the person's own settings section's
/// change, so a key the guide sets is the same one Settings, the palette and an agent set.
#[derive(Clone, Debug, PartialEq, Eq, Effect)]
#[effect(operation = "so.tilo.shortcut-guide.edit")]
pub enum GuideEffect {
    /// Change a shortcut: the next chord pressed becomes its keys
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Listen {
        #[param("The shortcut to change, by its id")]
        action: String,
    },
    /// Put a pair of shortcuts back to their default keys
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Reset {
        #[param("The first shortcut of the pair, by its id")]
        first: String,
        #[param("The second shortcut of the pair, by its id")]
        second: String,
    },
    /// Close the shortcut guide
    #[effect(label = "guide-done", own_device, kind = "read")]
    Done,
}

/// What [`shortcut_guide_surface`] describes of the guide's reading: the table shaped for the
/// input in the person's hands, in their words.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct GuideReadingSurface {
    /// Whether the guide stands over the desktop.
    open: bool,
    /// The input it explains: `keys` or `controller`. A machine that can be touched shows its
    /// gestures beside either.
    modality: String,
    /// The shortcut that takes the next chord pressed as its keys, by its id: Escape leaves the
    /// wait.
    listening: Option<String>,
    /// Why the last change was refused.
    refused: Option<String>,
    /// What the guide says under its title: what to press next, or why the last change was
    /// refused.
    feedback: Option<String>,
    /// The keyboard's navigation pairs, each key of which can be changed.
    pairs: Vec<GuidePair>,
    /// The keyboard's essentials, in their groups.
    groups: Vec<GuideGroup>,
    /// What else to know about the keys.
    notes: Vec<String>,
    /// The controller's rows, by the buttons' places on the pad.
    buttons: Vec<GuideButtons>,
    /// The touchscreen's gestures, on a machine that can be touched.
    touch: Option<GuideTouch>,
    /// The keys whatever hosts this session keeps for itself, and why.
    host: Option<GuideHost>,
    /// The guide's own words.
    words: GuideWords,
}

/// One navigation row: what it moves, its two shortcuts, and whether either was changed.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuidePair {
    pub label: String,
    pub previous: GuideShortcut,
    pub next: GuideShortcut,
    pub changed: bool,
}

/// One shortcut: its id, what it does and its keys by name.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideShortcut {
    pub action: String,
    pub label: String,
    pub keys: Vec<String>,
}

/// One group of essentials.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideGroup {
    pub title: String,
    pub rows: Vec<GuideRow>,
}

/// One essential: what it does, every chord that does it, and (when rebindable) its action id.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideRow {
    pub label: String,
    pub keys: Vec<GuideKeys>,
    /// The shortcut action id when this essential can be rebound (`device.listen` / `device.reset`).
    pub action: Option<String>,
    /// Whether the person changed this essential from its default chord.
    pub changed: bool,
}

/// One chord, by its keys' names.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideKeys {
    pub keys: Vec<String>,
    /// Another chord that does the same as the one before it.
    pub alternative: bool,
}

/// One controller row: what it does, its buttons, and the other way's buttons for a pair.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideButtons {
    pub label: String,
    pub first: Vec<String>,
    pub second: Option<Vec<String>>,
}

/// The touchscreen's part of the guide: how the fingers move, and each gesture.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideTouch {
    /// What three and four fingers do.
    pub intro: String,
    pub rows: Vec<GuideGesture>,
}

/// One gesture: what it does, and the gesture by name with its fingers.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideGesture {
    pub label: String,
    /// `swipe_left`, `swipe_right`, `swipe_up`, `swipe_down`, `pinch_in` or `pinch_out`.
    pub gesture: String,
    pub fingers: i64,
}

/// What hosts the session and keeps some keys from it: a browser tab, or another desktop the
/// session runs in a window of.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct GuideHost {
    /// `browser` or `desktop`.
    pub host: String,
    /// The keys it keeps, by name: `Super`, or chords such as `Ctrl+W`.
    pub keys: Vec<String>,
    /// What the guide says of them.
    pub note: String,
}

/// The guide's headings and buttons, in the person's language.
#[derive(Debug, Default, Serialize, tilo_resource::JsonSchema)]
pub struct GuideWords {
    pub title: String,
    pub done: String,
    pub reopen: String,
    pub cancel: String,
    pub navigation: String,
    pub essentials: String,
    pub pointer: String,
    pub reset: String,
    pub unassigned: String,
    pub controller_intro: String,
}

/// The shortcut guide as a view of another language reads it.
#[must_use]
pub fn shortcut_guide_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<GuideReadingSurface, GuideEffect>(
        "shortcut_guide",
        "Keyboard shortcuts",
    )
}

/// What "Join a workspace…" does: join a workspace a site lists, open one this computer holds, look
/// a site up or take a link or an invitation code, read the directories again, put the note away,
/// or close.
#[derive(Clone, Debug, PartialEq, Eq, Effect)]
#[effect(operation = "so.tilo.workspace-directory.join")]
pub enum DirectoryEffect {
    /// Join a listed workspace: another person's host keeps it, so it is joined with an
    /// invitation, which this says to ask for
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Join {
        #[param("The workspace, by its key in the list")]
        key: String,
    },
    /// Open a workspace this computer holds
    #[effect(own_device, kind = "outside")]
    Open {
        #[param("The workspace, by its key in the list")]
        key: String,
    },
    /// Look a site up, or join with a link or an invitation code
    #[effect(own_device, kind = "outside")]
    Look {
        #[param("A site, a link or an invitation code")]
        text: String,
    },
    /// Join with a link or an invitation code
    #[effect(own_device, kind = "outside")]
    LinkOrCode {
        #[param("The link or code typed so far")]
        text: String,
    },
    /// Read the directories again
    #[effect(own_device, kind = "read")]
    Refresh,
    /// Put the note saying what went wrong away
    #[effect(own_device, kind = "read")]
    ClearNote,
    /// Close the sheet
    #[effect(own_device, kind = "read")]
    Done,
}

/// What [`workspace_directory_surface`] describes of the directory's reading: the public
/// workspaces the sites this computer knows list, in the person's words.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct DirectoryReadingSurface {
    /// Whether the sheet stands over the desktop.
    open: bool,
    /// Where the list stands: `loading`, `listed` or `failed`.
    status: String,
    /// Why no directory answered, while the list `failed`.
    failed: Option<String>,
    /// What became of the last join or read, when it went wrong.
    note: Option<String>,
    /// The workspaces a person may join or open, the site's own community workspace first.
    listings: Vec<DirectoryListing>,
    /// The sheet's own words.
    words: DirectoryWords,
}

/// One public workspace, as the directory lists it.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct DirectoryListing {
    /// What it is joined and found again by.
    pub key: String,
    pub name: String,
    /// What it is, or the host listing it when it says nothing.
    pub about: String,
    /// The host listing it, which the search matches too.
    pub host: String,
    /// Whose own workspace it is, for a site's community workspace.
    pub tag: Option<String>,
    /// How lively it is, or why the last join failed.
    pub activity: String,
    /// How many belong, when it says.
    pub members: Option<String>,
    /// The role people who join get.
    pub joins_as: String,
    /// The faces of who is in it now, as many as the row shows.
    pub here: Vec<DirectoryFace>,
    /// How many more are here than the faces show: "+3".
    pub more: Option<String>,
    /// Its button's words, and its name for assistive technology.
    pub button: String,
    pub button_named: String,
    /// Its button opens a workspace this computer holds, rather than joining one.
    pub opens: bool,
    /// Its button is the row's main one: Join, rather than Open.
    pub primary: bool,
    /// Its button takes a press now: no join is on its way.
    pub enabled: bool,
}

/// Someone in a listed workspace now: their name and the key their colour comes from.
#[derive(Debug, Serialize, tilo_resource::JsonSchema)]
pub struct DirectoryFace {
    pub name: String,
    pub identity: String,
}

/// The directory's headings and sentences, in the person's language.
#[derive(Debug, Default, Serialize, tilo_resource::JsonSchema)]
pub struct DirectoryWords {
    pub title: String,
    pub search: String,
    pub link_or_code: String,
    pub loading: String,
    pub failed_title: String,
    pub try_again: String,
    pub empty_title: String,
    pub empty: String,
    /// "Nothing matches “{query}”", the query filled in by the view.
    pub no_match_title: String,
    pub no_match: String,
}

/// "Join a workspace…" as a view of another language reads it.
#[must_use]
pub fn workspace_directory_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<DirectoryReadingSurface, DirectoryEffect>(
        "workspace_directory",
        "Join a workspace",
    )
}

/// What "Invite people" does: pick the part a link brings someone in at and whose device alone
/// redeems it, make the link, take one back, put it on the clipboard, put the note away, or close.
#[derive(Clone, Debug, PartialEq, Eq, Effect)]
#[effect(operation = "so.tilo.invite.link")]
pub enum InviteSheetEffect {
    /// Choose the part the next link brings someone in at
    #[effect(own_device, kind = "read")]
    PickRole {
        #[param("The part, by its key in the sheet")]
        role: String,
    },
    /// Choose whose device alone may redeem the next link
    #[effect(own_device, kind = "read")]
    PickFor {
        #[param("The person, by their key; anyone holding the link when empty")]
        recipient: String,
    },
    /// Make an invitation
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Create {
        #[param("The part it brings someone in at, as the sheet lists it")]
        role: String,
        #[param(
            "The person whose device alone may redeem it, by their key; anyone holding it when empty"
        )]
        recipient: String,
    },
    /// Take an invitation back: its link admits nobody from now on
    #[effect(kind = "outside")]
    #[effect(own_device)]
    Revoke {
        #[param("The invitation, by the id the sheet lists it under")]
        invite: String,
    },
    /// Put the link on the clipboard
    #[effect(own_device, kind = "outside")]
    Copy {
        #[param("The link, as the sheet shows it")]
        link: String,
    },
    /// Put the note saying what became of the last ask away
    #[effect(own_device, kind = "read")]
    ClearNote,
    /// Close the sheet
    #[effect(own_device, kind = "read")]
    Done,
}

/// What [`invite_sheet_surface`] describes of the invitation sheet's reading.
#[derive(tilo_resource::JsonSchema)]
#[allow(dead_code, reason = "read by the schema it describes, never in Rust")]
struct InviteSheetReadingSurface {
    /// Whether the sheet stands over the desktop.
    open: bool,
    /// Whether this person may make a link here; `words.refusal` says why not.
    may_invite: bool,
    /// The parts on offer, least first, and the one the next link brings someone in at.
    roles: Vec<InviteRole>,
    role: String,
    /// The chosen part's place among `roles`, counted from 0, and what it lets them do.
    role_at: i64,
    brings: Option<String>,
    /// Whether the sheet asks whom the link is for: it opened with people to choose from.
    asks_whose: bool,
    /// The people a link can be made for, and whose device alone redeems the next one (empty:
    /// anyone holding it).
    people: Vec<InvitePerson>,
    recipient: String,
    /// Whose the next link is as the chooser stands: 0 for anyone holding it, then the people.
    whose_at: i64,
    /// The link made at the choices as they stand, while they stand there.
    shown: Option<InviteLink>,
    /// Who joined since the sheet opened, said plainly.
    joined: Option<String>,
    /// The links that still work, the one shown among them.
    pending: Vec<InvitePending>,
    /// What became of the last ask.
    note: Option<InviteNote>,
    /// The sheet's own words.
    words: InviteWords,
}

/// One part a link may bring someone in at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, tilo_resource::JsonSchema)]
pub struct InviteRole {
    /// What the sheet is asked for it by.
    pub key: String,
    /// What it is called, and what it lets them do.
    pub label: String,
    pub brings: String,
}

/// A person the workspace knows, whose device alone may redeem a link made for them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, tilo_resource::JsonSchema)]
pub struct InvitePerson {
    /// Their key, as the invitation names them.
    pub key: String,
    pub name: String,
}

/// The link the sheet made, as it stands shown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, tilo_resource::JsonSchema)]
pub struct InviteLink {
    /// The invitation's id, as taking it back names it.
    pub invite: String,
    /// The link that names it where its workspace keeps it, which the code to scan carries too.
    pub link: String,
    /// What the link is called, how long it works, and the buttons beside it.
    pub link_label: String,
    pub lasts: String,
    pub copy: String,
    pub revoke: String,
    /// The same link as a code to scan, for the person reading it.
    pub alt: String,
}

/// An invitation that still works.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, tilo_resource::JsonSchema)]
pub struct InvitePending {
    /// The invitation's id, as taking it back names it.
    pub key: String,
    /// The part it brings someone in at, whom it is for, and how long it works.
    pub title: String,
    pub whose: String,
    pub lasts: String,
    pub revoke: String,
    /// It is the link shown above, with its own buttons.
    pub shown: bool,
}

/// What became of the last ask: what went wrong, or what was done.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, tilo_resource::JsonSchema)]
pub struct InviteNote {
    pub text: String,
    /// It went wrong, rather than went as asked.
    pub bad: bool,
}

/// The invitation sheet's headings and buttons, in the person's language.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, tilo_resource::JsonSchema)]
pub struct InviteWords {
    pub title: String,
    pub description: String,
    pub close: String,
    pub refusal: String,
    pub role_label: String,
    pub for_label: String,
    pub anyone: String,
    pub create: String,
    pub create_another: String,
    pub pending_title: String,
}

/// "Invite people" as a view of another language reads it.
#[must_use]
pub fn invite_sheet_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<InviteSheetReadingSurface, InviteSheetEffect>(
        "invite_sheet",
        "Invite people",
    )
}
