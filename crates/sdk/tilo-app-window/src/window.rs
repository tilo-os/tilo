//! One app window as the app window holds it. The window keeps a copy of each of its app's two views
//! (the root, and the view of the resource `open(r)` or a row went to), as the app sends them over
//! the patch protocol, and shows them as the columns of one shell ([`crate::shell`]): the root's
//! sidebar and overview beside the content and header of the view after it. On a narrow screen the
//! columns become push navigation with Back, by the shell's rules. Everything in the shell is the
//! views' own, built through the one adapter: the window adds no frame, header or list. What holds
//! for every window is the platform's: the overview's selection is the view shown after it, a
//! notice of a destructive action offers Undo, and the Ask bar is trusted chrome the app cannot
//! draw. What the person does is sent back as it happens, at most one batch a frame: a component's
//! event by its key, an edit through a binding as a splice of what the control showed (the
//! toolkit's field shows the typing at once), and the rows a list shows now.

use std::cell::RefCell;
mod departure;
mod keys;
mod page;
mod page_calls;
mod page_recovery;
pub use page_recovery::PageRecovery;
#[cfg(target_os = "linux")]
mod page_clipboard;
use keys::{
    Press, edits_text, field_after_enter, field_press, focus_field, level_of, node_at, rect_of,
    shortcut_action_where, shortcut_declared, takes_typing,
};
#[cfg(target_os = "linux")]
pub use page_clipboard::PageClipboard;
mod moved;
pub(crate) mod rebind;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use page::{chosen_item, content_nodes, node_of_key};
use tilo_render_protocol::patch::validate::{PatchLimits, Validator};
use tilo_render_protocol::patch::{
    self as wire, Answer, InvokedBy, Level, ToApp, ToUi, Transport, Words,
};
use tilo_ui_base::{tokens::MotionSource, tokens::Rhythm};
use tilo_ui_base::{widget::Element, widget::PictureInPictureAsk, widget::Widget};
use tilo_ui_choosers::{PermissionPrompt, PromptChoice};
use tilo_ui_nav::{NavPane, NavShell, SidebarPlacement};
use ui::floating_surface::{
    FloatingRole, FloatingSource, FloatingSurfaceHostMessage, FloatingSurfacePresentation,
    FloatingSurfaceRequest, protocol_rect,
};
use ui::widget::Absent;
use ui::widget::arrange::{Fit, Part, Stack};
use ui::widget::toast::ToastKind;

use crate::i18n::{t, t_args};
use crate::pane::Pane;
use crate::reconcile::{EventSink, Reconciler, UiEvent};
use crate::rows::{BoundValues, RemoteRows};
use crate::shell::{DETAIL, NOTHING_LISTED};
use tilo_ui_media_widgets::{CallSource, call_slot};
use ui::call_pictures::CallPictures;

use crate::{ResourceRef, UiNode, Value};

/// The tile's own name for a picture's source, as the protocol carries it.
fn tile_source(source: wire::CallPictureSource) -> CallSource {
    match source {
        wire::CallPictureSource::Camera => CallSource::Camera,
        wire::CallPictureSource::Screen => CallSource::Screen,
    }
}

/// Every virtual list of the window's views, by the key of its node in the window's tree.
pub type Registry = Rc<RefCell<HashMap<String, Rc<RefCell<RemoteRows>>>>>;

/// A list whose rows the window keeps: its key in the window's tree, the level and prefix of the
/// view it is in, the kind of component a row is, and the words of the heading over its rows where
/// one heads them.
struct Rows {
    key: String,
    level: Level,
    prefix: &'static str,
    list: String,
    item: String,
    heading: Option<String>,
}

impl Rows {
    fn new(
        prefix: &'static str,
        level: Level,
        list: &str,
        item: String,
        heading: Option<String>,
    ) -> Self {
        Self {
            key: format!("{prefix}{list}"),
            level,
            prefix,
            list: list.to_owned(),
            item,
            heading,
        }
    }
}

/// A press on a control that answered nothing while the window had no catalogue yet: the app
/// publishes its actions a moment after its first frame, and the control the press stood on is
/// built again when they land. The press waits that short while and is then delivered to the
/// control's own view event; one the catalogue never makes answerable is refused where it stood.
struct HeldAnswer {
    /// The key of the control the press stood on.
    control: String,
    /// The words the control answers to, for the refusal said at it.
    words: String,
    /// Where it stood, for a refusal said there.
    rect: ui::kurbo::Rect,
    /// The event the press made, delivered when the actions land.
    event: String,
    /// The serial of the press, which the call it makes names when it is delivered.
    press: Option<u32>,
}

/// One of the window's two views, as the app last sent it.
struct View {
    target: ResourceRef,
    /// Its tree, without the rows of its virtual lists.
    tree: UiNode,
    /// The view declares `protect capture`: a capture or a stream leaves it out.
    capture_protected: bool,
}

/// What a bound control holds, as the person's typing left it: the text it showed when they began
/// and now, or the rich text. Every bound control that takes typing reports in one of these, so
/// what the person types while a press runs waits for it whichever kind of control the keyboard is
/// in.
#[derive(Clone, Debug)]
enum Held {
    Text {
        base: String,
        now: String,
    },
    Rich {
        base: wire::rich::RichText,
        now: wire::rich::RichText,
        /// Whether the document records the change the gesture makes.
        record: bool,
        /// Whether the values are the text as its markup leaves it, which the runtime maps back
        /// onto the text's recorded changes.
        accepted: bool,
    },
}

impl Held {
    /// The text it reads as: a rich text's paragraphs, a line each.
    fn texts(&self) -> (String, String) {
        match self {
            Self::Text { base, now } => (base.clone(), now.clone()),
            Self::Rich { base, now, .. } => (rich_text_of(base), rich_text_of(now)),
        }
    }
}

fn rich_text_of(rich: &wire::rich::RichText) -> String {
    rich.blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `rich` with `delete` bytes at byte `at` of its text replaced by `insert` (paragraphs a line
/// each, as [`rich_text_of`] reads them): the change lands in the paragraph the caret is in, and
/// every mark around it moves with the text it marks. Typing is characters, never a paragraph
/// break: Enter's key text is a control character, which is never held.
fn rich_spliced_at(
    rich: &wire::rich::RichText,
    at: usize,
    delete: usize,
    insert: &str,
) -> wire::rich::RichText {
    let mut rich = rich.clone();
    if rich.blocks.is_empty() {
        rich.blocks.push(wire::rich::Block {
            kind: "paragraph".to_owned(),
            ..wire::rich::Block::default()
        });
    }
    // The paragraph the caret is in, and the byte in it.
    let mut start = 0usize;
    let mut index = rich.blocks.len().saturating_sub(1);
    for (i, block) in rich.blocks.iter().enumerate() {
        if at <= start.saturating_add(block.text.len()) {
            index = i;
            break;
        }
        start = start.saturating_add(block.text.len()).saturating_add(1);
    }
    let Some(block) = rich.blocks.get_mut(index) else {
        return rich;
    };
    let mut local = at.saturating_sub(start).min(block.text.len());
    while !block.text.is_char_boundary(local) {
        local = local.saturating_sub(1);
    }
    let mut end = local.saturating_add(delete).min(block.text.len());
    while !block.text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    // The marks count characters: the range they replace, and what it gives way to.
    let first = block
        .text
        .get(..local)
        .map_or(0, |head| head.chars().count());
    let removed = block
        .text
        .get(local..end)
        .map_or(0, |gone| gone.chars().count());
    let added = insert.chars().count();
    let last = first.saturating_add(removed);
    for mark in &mut block.marks {
        let moved = |chars: usize| -> usize {
            if chars <= first {
                chars
            } else if chars >= last {
                chars.saturating_sub(removed).saturating_add(added)
            } else {
                first.saturating_add(added)
            }
        };
        mark.start = moved(mark.start);
        mark.end = moved(mark.end);
    }
    block.marks.retain(|mark| mark.start < mark.end);
    block.text.replace_range(local..end, insert);
    rich
}

fn splice_text(text: &str, (at, end): (usize, usize), insert: &str) -> String {
    let mut out = text.to_owned();
    out.replace_range(at..end, insert);
    out
}

/// What the person typed into a window's fields that it had not sent its app when its instance
/// moved to another process ([`AppWindow::hand_on_typing`]).
pub struct UnsentTyping(std::collections::VecDeque<Typed>);

/// What the person typed after a press the app has not run yet: held, not sent, until it did. It
/// goes where the keyboard would have been had the press run at once: typed where the keyboard was
/// when they pressed, or with no field focused, it follows the press into the field of what it
/// opened; typed into a field they put the keyboard in since, it is that field's, of the resource
/// it showed.
struct Typed {
    /// How many presses the window had sent when the person typed it: it waits until the app ran
    /// them.
    after: u64,
    /// The field, by key in the composed tree: none while no field had the keyboard (the press took
    /// it).
    key: Option<String>,
    /// The resource the field's view showed when the person typed into it: none while no field had
    /// the keyboard.
    target: Option<ResourceRef>,
    /// The field had the keyboard before the press: the person typed after the press where the
    /// keyboard was, not where they put it since.
    follows: bool,
    /// It followed the press into the field the press opened: it goes at that field's end, after
    /// whatever went there before it.
    moved: bool,
    /// It is typed into the field a press opened while the window's request for the keyboard to go
    /// there was still on its way ([`AppWindow::hold_for_landing`]): it goes once the app took that
    /// request.
    waits_focus: bool,
    held: Held,
    /// What the app sent for the field since (it showed something else meanwhile, such as the note
    /// the press opened).
    sent: Option<Value>,
    /// The serial of the person's key press that typed it, for letters no field took: they are
    /// typed later as that press, never as the input they are typed before.
    press: Option<u32>,
}

fn part(element: Element, fit: Fit) -> Part {
    let mut part = Part::new(element);
    part.fit = fit;
    part
}

/// What brings a column to the front: a click or a tap slides it in; a key, an agent's action or
/// nothing the person just did moves it without.
/// Whether `message` builds what the window shows of its app's views: what the window leaves
/// aside while it holds no view it can trust ([`AppWindow::fail`]).
fn shows_a_view(message: &ToUi) -> bool {
    match message {
        ToUi::Loading
        | ToUi::History(_)
        | ToUi::CallPictures { .. }
        | ToUi::Open { .. }
        | ToUi::Close
        | ToUi::Front { .. }
        | ToUi::Patch { .. }
        | ToUi::Bound { .. }
        | ToUi::Rows { .. }
        | ToUi::RowsChanged { .. }
        | ToUi::Spaces { .. }
        | ToUi::Ask(_)
        | ToUi::Form(_)
        | ToUi::Focus { .. }
        | ToUi::ResumePage { .. }
        | ToUi::PageItem { .. }
        | ToUi::Page { .. }
        | ToUi::PageFor { .. } => true,
        ToUi::Activate
        | ToUi::ShowRun { .. }
        | ToUi::Desktop { .. }
        | ToUi::Speak(_)
        | ToUi::Save(_)
        | ToUi::Heard(_)
        | ToUi::Notice { .. }
        | ToUi::Opened { .. }
        | ToUi::Actions(_)
        | ToUi::Terminal { .. }
        | ToUi::Outputs(_)
        | ToUi::Took { .. }
        | ToUi::Undoable { .. }
        | ToUi::NotStarted(_)
        | ToUi::Emoji { .. }
        | ToUi::EmojiAdded(_)
        | ToUi::CloseWindow => false,
    }
}

fn by_input() -> MotionSource {
    tilo_ui_base::motion::recent_input(tilo_process_services::time::now())
        .unwrap_or(MotionSource::Action)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Window,
    /// A part of a shell ([`AppWindow::part`]): the root view as it is.
    Part,
}

/// The floating window the shell placed for the picture a window floats: its window and the
/// content inside it, on the shell.
#[derive(Clone, Copy, Debug)]
struct PipWindow {
    rect: ui::kurbo::Rect,
    content_rect: ui::kurbo::Rect,
}

/// Where the person's keys stand in a window, between its rebuilds.
#[derive(Clone, Copy, Debug, Default)]
struct Keys {
    /// A key, a press or a touch arrived since the window last looked where the keyboard focus is.
    input: bool,
    /// The keyboard is asked to leave the field it is in, at the next rebuild.
    blur_request: bool,
    /// Whether an input method composes in the focused control, as last sent.
    composing: bool,
}

/// Whether the app's end of the window still answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Connection {
    Live,
    Ended,
}

/// What the error state's Try again does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Retry {
    /// Ask the app for its views whole.
    Resend,
    /// Build the last view the app sent again: the tree, not what it sent, could not settle.
    Rebuild,
}

/// Whether a page the window opened has been drawn: until it has, the banners it comes with
/// stand at rest in the frame it is first built in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PageArrival {
    /// The page has been drawn: its banners come and go as changes do.
    #[default]
    Settled,
    /// The page opened and waits for its first frame.
    Arriving,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is one independent state of one window — whether its content arrived, its \
              first view stood, a focus is on its way — and each has its own doc comment; \
              grouping them would ripple through every read and write in this file for no gain"
)]
pub struct AppWindow {
    transport: Box<dyn Transport>,
    limits: PatchLimits,
    root: Option<View>,
    detail: Option<View>,
    /// The resource of the view shown after the overview whose row the window chose last: while
    /// it shows none, the overview's list keeps the choice its own view gives it.
    chose_shown: Option<String>,
    /// Builds the composed shell and reconciles it, reporting what its controls do.
    reconciler: Rc<RefCell<Reconciler>>,
    events: EventSink,
    /// The offsets the person's wheel or fingers asked of a scroll bound to a host's pan: the host
    /// takes them as its own to present ([`Self::take_pan_asks`]).
    pan_asks: Vec<f64>,
    /// Empty states and tree headers offering the primary action, by key, with
    /// the key of the bar's control they press ([`crate::shell::offer_primary`]).
    offered_presses: HashMap<String, String>,
    /// The one-column copy of a start state and its original key.
    mirrored_state: Option<(String, String)>,
    built: Option<UiNode>,
    /// Whether the pane holds its shell with what the app drew beside it: a redraw reconciles the
    /// shell alone, so such a window composes whole.
    wrapped: bool,
    /// What the app drew beside [`Self::built`] when the pane took it: the pane holds the two
    /// together, so the next reconcile starts from both, and a sheet the app stops drawing
    /// leaves the pane.
    built_beside: Vec<UiNode>,
    /// The keys of the nodes of what the window built last: those that leave it are forgotten
    /// ([`crate::adapter::Adapter::forget`]).
    built_keys: HashSet<String>,
    /// Where the root's view changed since [`Self::built`] was drawn of it, by path (keys from its
    /// root's children down): only its patches changed it. `None` when anything else did, and the
    /// next composition draws the whole tree anew.
    patched: Option<Vec<Vec<String>>>,
    rows: Registry,
    /// What each bound control shows, as the app last sent it, by key in the composed tree.
    bound: BoundValues,
    /// The text of each bound text control as the app has it, splices sent included: what the next
    /// splice is against.
    texts: HashMap<String, String>,
    /// The text fields whose first change made the record they edit (`on begin`): what the person
    /// types into one is that record's text as a whole, never a splice against text the app has
    /// not sent back.
    began: HashSet<String>,
    /// Entries that lost focus after creating an item. Keep their local text until
    /// the app has taken the blur and confirmed the save.
    ended_entries: HashSet<String>,
    /// The resource each level last showed: an unbound field's draft (a task's "Add a subtask")
    /// is what the person typed for it, and a level that opens another resource starts its fields
    /// empty, while one that opens the same resource again keeps them.
    drafted_for: HashMap<Level, ResourceRef>,
    /// The words the last `begin` made its record with, the level they were typed at, and where
    /// the person's pointer last was: what the window joined to typing that went on in the field
    /// the app drew again for that record, under a new key.
    begun: Option<(Level, String, Option<u64>)>,
    /// The edits of each bound control sent, by key in the composed tree, as the app counts what
    /// it took: a splice and a rich text's value are counted alike.
    seqs: HashMap<String, u64>,
    /// Visible fields whose latest splice or rich edit the app has not taken.
    /// Its last Saved only covers the value it acknowledged.
    awaiting_edits: HashSet<String>,
    departure: Option<departure::Departure>,
    // A Bound receipt may precede the store's final answer.
    persisting: HashSet<String>,
    saving: bool,
    announced_target: Option<wire::ResourceRef>,
    received_before_leave: bool,
    app_saved: bool,
    /// The value each rich-text field was left at by the last gesture the window sent the app of
    /// it, by the level, the resource and the field it was sent for: the app holds the same, so a
    /// gesture that goes on from it goes as the words it spliced ([`ToApp::SpliceRich`]).
    rich_sent: HashMap<(Level, ResourceRef, String), wire::rich::RichText>,
    body: Element,
    answers: Rc<RefCell<Vec<Answer>>>,
    ask: Option<wire::Ask>,
    /// The form shown, if one is: an action waiting for its arguments.
    form: Option<crate::form::Shown>,
    out: Vec<ToApp>,
    structure_dirty: bool,
    /// Why the window shows the platform's error state: something its app sent that it refused.
    /// It takes no view until the app sends its root whole again.
    failed: Option<String>,
    /// Whether the app's connection still answers: ended, nothing comes from it and nothing
    /// sent reaches it, and the error state is shown once rather than rebuilt on every frame
    /// this window reads.
    connection: Connection,
    /// What Try again does under the error state: the app sends its views whole, or the host
    /// builds the last view it took again (the tree could not settle).
    retry: Retry,
    /// The window asked its app to send its views whole again ([`ToApp::Resend`]) and has not
    /// taken them yet: a refusal while it waits shows the error state without asking again.
    resend_asked: bool,
    /// The person pressed the error state's Try again: the window asks its app for its views
    /// with its next batch.
    try_again: Rc<std::cell::Cell<bool>>,
    /// Where the person's keys stand: input since the last look, a blur asked, a composition.
    keys: Keys,
    /// The bound control the keyboard focus was in, as last sent, by key in the composed tree.
    focus: Option<String>,
    /// The record and field the control holding the keyboard edits, by the control's key in the
    /// composed tree, as last seen: when the same editor edits another record (a deck's next
    /// slide), the person has left the field they were typing in.
    focus_binding: Option<(String, (String, String))>,
    /// The modifier keys held now, as the last window event said.
    held: wire::Held,
    /// The modifier keys held, as last sent with a press.
    held_sent: wire::Held,
    /// The serial of the person's press, as last sent with one.
    press_sent: Option<u32>,
    /// How often the app asked for the window to come forward since the window last did.
    activations: u32,
    /// The page this window shows, the same one its views read their events from: the app's
    /// page calls are asked here and answered on the next frame.
    page: crate::page_runner::Page,
    /// The local person and document this engine opened for, and any replacement
    /// instance waiting to prove the same binding.
    page_binding: page_recovery::Binding,
    /// The app's page request each page action waits for the answer of, by the action.
    page_asks: page_calls::Calls,
    /// The person's picker, which answers a page's file input: the host's chooser is the one
    /// place a person chooses a file, and a window the host gave none answers no chooser.
    page_picker: Option<std::sync::Arc<dyn PagePicker>>,
    #[cfg(target_os = "linux")]
    page_clipboard: Option<PageClipboard>,
    /// What signs each press of the person at the window as theirs ([`Self::sign_presses`]).
    signs_presses: Option<Box<PressSigner>>,
    /// What opens the person's website accounts on profiles of their own: the host's, which
    /// keeps those profiles. A window the host gave none opens no account.
    page_accounts: Option<std::sync::Arc<dyn crate::page_runner::AccountProfiles>>,
    /// The task runs a change mark asked to show ([`ToUi::ShowRun`]), until the window takes
    /// them ([`Self::take_shown_runs`]).
    shown_runs: Vec<String>,
    /// The desktop this window is shown on, when a device shows it on one.
    desktop: ShownDesktop,
    /// How many presses the window sent the app (`ToApp::Fire`, `ToApp::Invoke`), and how many of
    /// them the app said it ran (`ToUi::Took`).
    fired: u64,
    took: u64,
    /// When the app last answered every press the window sent: letters the person typed for what
    /// those presses opened, which no field took, go to the field the keyboard reaches next.
    answered_at: Option<tilo_process_services::time::Instant>,
    /// The serial of the newest press the app answered: the focus request that answers it is the
    /// one kept letters typed after it may land in, never a keyboard move of the app's own later.
    answer_for: Option<u64>,
    /// The serial of the newest press of the person's (or one the window sent for them): what a
    /// kept letter was typed after. A desktop hand-over has a serial of its own and opens nothing.
    person_press: Option<u64>,
    /// The serial of the press the desktop hand-over made: it is no person's press, so it holds
    /// no typing and drops no kept letters.
    desk_press: Option<u64>,
    /// When the letters kept for the field the keyboard reaches next began to wait: they are let
    /// go [`tilo_ui_base::interaction::HELD_INPUT_CEILING`] from then, whatever press answered
    /// since.
    kept_since: Option<tilo_process_services::time::Instant>,
    /// The window's view has placed the keyboard once: a focus request after that is no first
    /// view's. A view that stands without a field has placed none.
    first_view_over: bool,
    /// The first page and field, while the shell hands over queued launch keys.
    launch: LaunchTyping,
    typed: std::collections::VecDeque<Typed>,
    /// The field the window asked the keyboard into: what waits for the window's answer waits
    /// until the keyboard stands there, while the field does.
    focus_asked: Option<String>,
    /// How many presses the window had sent when the person last pointed (a click, a touch): what
    /// they type after a press they pointed after goes where they put the keyboard, not where it
    /// was at the press.
    pointed_after: Option<u64>,
    /// The control to take the keyboard once the window's tree is laid out, by key in the composed
    /// tree ([`Widget::take_focus_request`]).
    focus_request: Option<String>,
    /// The field a press opened, the window asked the keyboard for and has not heard back of: what
    /// the person types meanwhile is that field's, not the one the keyboard is leaving
    /// ([`Self::hold_for_landing`]). In the composed tree.
    landing: Option<String>,
    /// Where the pointer was and whether what stands under it changed since it moved: a control
    /// the app drew again under a pointer that did not move has not seen the pointer over it, and
    /// the press that follows is the person's. The same piece the shell's own windows keep
    /// ([`ui::pointer_replay::PointerReplay`]).
    pointer_replay: ui::pointer_replay::PointerReplay,
    /// The item the window's own view shows in place (a tree beside what it shows): what the fields
    /// of its content belong to.
    shown_in_place: Option<ResourceRef>,
    /// What the row of the item the window's own view shows as its page names it: what the window
    /// is named by while it shows one ([`Self::title`]).
    page_title: Option<String>,
    /// The field of the page the window draws for the item a press showed, until the keyboard is in
    /// it: the page is built again when the item changes, and the keyboard goes with it.
    page_focus: Option<String>,
    /// How many times the window asked for it, so a field that never takes the keyboard does not
    /// have the page built again on every frame.
    page_focus_tries: u8,
    /// Whether a page the window opened has yet to be drawn: the banners it comes with stand at
    /// rest in the frame it is first built in, rather than opening into place and moving what
    /// stands under the person's pointer as the page appears.
    page_arrival: PageArrival,
    /// What the app last said each bound control holds, by key: what the window shows again when
    /// the person's typing goes elsewhere.
    app_bound: HashMap<String, Value>,
    /// The item each press showed the window's own view (by the press's count): what the person
    /// typed after that press belongs to it, even once a later press showed another.
    shows_by_press: BTreeMap<u64, ResourceRef>,
    /// How many presses the window had sent when the app last opened a view for the person's input,
    /// until the app says it ran them (`ToUi::Took`).
    opened: Option<u64>,
    /// One `rem` in logical pixels under the theme the window was last laid out in.
    rem: f32,
    /// The space last told the app each level's view has, in rem. The level's own root is the key
    /// `""`; the view calls that read their space are the keys the app declared (`ToUi::Spaces`).
    root_space: HashMap<String, (f32, f32, f32)>,
    detail_space: HashMap<String, (f32, f32, f32)>,
    /// The layout node of each keyed widget of the body, as its last build or remount made them,
    /// and the body's own node: what the room each view call is offered is read from
    /// ([`tilo_ui_base::widget::offered_room`]).
    laid_nodes: Option<(ui::taffy::NodeId, HashMap<String, ui::taffy::NodeId>)>,
    /// The view calls of each level that read the space layout gives them, by key in that level's
    /// tree, as the app declared them: what the window measures after every layout.
    root_readers: Vec<String>,
    detail_readers: Vec<String>,
    /// The column a narrow window keeps in front: what a person's tap or the app's open brought
    /// forward, held while the shell is built anew. A shell built from the views starts on the
    /// screen a new window opens on; the window remembers where the person is, so a patch that
    /// changes the views' keys does not send them back.
    front: Option<NavPane>,
    /// The column a one-column window owes the front while its body holds nothing: the list the
    /// person chooses from (the overview beside the body, else the sidebar). It is taken once a
    /// layout says the window shows one column at a time, so a person who looks at the empty body
    /// anyway keeps it.
    front_chooser: Option<NavPane>,
    /// Where the shell stood its sidebar at its last layout: a screen of its own when the window
    /// shows one column at a time, and no bar control of the body's there.
    standing: SidebarPlacement,
    /// The window owes its body built again for the `SidebarPlacement` it now stands at: what an
    /// empty state offers follows the width ([`Self::standing`]).
    compose_at: Option<SidebarPlacement>,
    /// The floating window the shell stood for the picture this window floats, where it stands:
    /// what the picture is drawn into while it floats, and what the surface is clipped to.
    pip_window: Option<PipWindow>,
    /// The source region the shell was last told the floating picture stands at: it moves one
    /// message at a time, and a picture that did not move is not told again.
    pip_region_told: Option<ui::kurbo::Rect>,
    /// A part of a shell rather than a window ([`Self::part`]): the root view as it is, with no
    /// window shell around it.
    shape: Shape,
    /// What the app said a part has no window to show, until its embedder takes it.
    notices: Vec<(wire::NoticeKind, String)>,
    /// What the notice on screen offers to show, when it says the app opened something without
    /// moving the window ([`ToUi::Opened`]): its button sends [`ToApp::Open`] of it, not Undo.
    offers_to_show: Option<wire::ResourceRef>,
    /// The actions the app offers the person at this window, as their command palette lists them
    /// ([`ToUi::Actions`]), with the surface its resources publish.
    pub(crate) offered: crate::catalogue::Offered,
    /// The app whose window this is, as its package names it (`so.tilo.video`): what a floating
    /// surface it asks for names as the app it mirrors.
    app_id: String,
    /// The app's commands the person moved to other keys, as the window answers their presses.
    moved: moved::MovedCommands,
    /// The moved commands' keys as the window's controls were last drawn with them.
    drawn: moved::Relabels,
    /// The places a playback plays, as the app sent them ([`ToUi::Outputs`]): the window process
    /// hands them to the host that plays them.
    outputs: Option<Vec<u8>>,
    /// How many rows the frame's list showed before the search typed anything: what the search's
    /// counter counts them of.
    search_total: Option<usize>,
    /// The frame to clear when Find ends, even if a result just opened over it.
    search_owner: Option<(Level, String)>,
    /// Whether the person's changes are saved, as the window's bar says it ([`ToUi::Save`]).
    save: ui::SaveStatusSurface,
    /// Whether Undo and Redo at this window would take back or bring back a step of the person's,
    /// as the app last said ([`ToUi::Undoable`]): `None` until it says.
    undoable: Option<(bool, bool)>,
    /// Where this page's save status goes when another app's window presents it — the window
    /// this page stands in, whose bar says one save. `None` for a window that says its own.
    save_report: Option<Rc<dyn Fn(ui::SaveState)>>,
    /// What the app's connection heard of the people at the app ([`ToUi::Heard`]), until the
    /// window's toolkit takes it ([`Self::take_heard`]).
    heard: Vec<ui::component_lifecycle::Heard>,
    /// Whether the window shows the history of what it shows, as the app last said
    /// ([`ToUi::History`]): the window bar's History control stands open while it does.
    history: ui::history_api::HistoryControl,
    /// The system's call pictures this window shows, decoded where it draws
    /// ([`ToUi::CallPictures`]): each kept at the address its tile reads
    /// ([`ui::live_pictures`]).
    call_pictures: CallPictures,
    /// The call tiles this window shows now, by live slot: a slot that leaves is forgotten, so
    /// a tile whose person stopped showing draws their face again.
    call_shown: std::collections::BTreeSet<String>,
    /// Counts the frames published for the call's slots: a frame newer than the one a tile kept
    /// is decoded afresh.
    call_generation: u64,
    /// The press a control answered nothing to while the window had no catalogue: delivered when
    /// the app's actions land, or refused if they never make it answerable ([`HeldAnswer`]).
    held_answer: Option<HeldAnswer>,
    /// The workspace's emoji as the app sent them ([`ToUi::Emoji`]), which the window's views
    /// draw `:name:` with: none until the app sends them, as an app that reads no workspace
    /// sends none.
    emoji: Option<Rc<ui::sent_emoji::SentEmoji>>,
}

/// What signs one press of the person at a window: handed what was pressed ([`press_of`]), the
/// call signed for it as JSON and the member it names, or `None` where none was signed.
pub type PressSigner =
    dyn FnMut(&serde_json::Map<String, serde_json::Value>) -> Option<(Vec<u8>, String)>;

/// What `message` presses, as the call signed for it names it: the control and its event, or the
/// field and the resource it edits, the form submitted, the resource opened. `None` for what the
/// window tells of itself, which writes nothing of the person's, and for an action of the
/// window's bar, which its instance runs on its next frame.
#[must_use]
pub fn press_of(message: &ToApp) -> Option<serde_json::Map<String, serde_json::Value>> {
    let press = match message {
        ToApp::Fire { key, event, .. } => serde_json::json!({"key": key, "event": event}),
        ToApp::Toggle { target, key, .. }
        | ToApp::Splice { target, key, .. }
        | ToApp::Edit { target, key, .. }
        | ToApp::EditRich { target, key, .. }
        | ToApp::SpliceRich { target, key, .. } => {
            serde_json::json!({"key": key, "edits": target.id})
        }
        ToApp::FormSubmit { form } => serde_json::json!({"form": form}),
        ToApp::Open { resource } => serde_json::json!({"open": resource.id}),
        ToApp::OpenReference { reference } => serde_json::json!({"reference": reference}),
        // An action the bar or the palette runs, and the window's undo and redo, are the
        // person's as much as a press of a control. One run while the window handled no press of
        // the person's is no press: nothing is signed for it.
        ToApp::Invoke {
            address,
            by: InvokedBy::Pressed(_),
            ..
        } => serde_json::json!({"invoke": address}),
        ToApp::Undo => serde_json::json!({"step": "undo"}),
        ToApp::Redo => serde_json::json!({"step": "redo"}),
        _ => return None,
    };
    match press {
        serde_json::Value::Object(press) => Some(press),
        _ => None,
    }
}

/// What a press signs of the call it makes, as the person saw it: the call
/// ([`tilo_actions::remote::press_arguments::PressArguments`]) and the text each of its fields
/// showed, by key.
type Pressed = (
    serde_json::Value,
    std::collections::BTreeMap<String, String>,
);

/// `messages` with each press in them served under the call `sign` signs for it: the instance
/// serves it while it carries the press out, and serves none right after. A press names the call
/// it makes, as `pressed` reads it from what the window drew: the act signed for it admits that
/// call and no other.
fn signed_presses(
    messages: Vec<ToApp>,
    sign: &mut PressSigner,
    pressed: &dyn Fn(&ToApp) -> Option<Pressed>,
) -> Vec<ToApp> {
    use tilo_actions::remote::signed_invocation::{PRESS_TEMPLATE, PRESS_TEXTS};
    let mut signed = Vec::with_capacity(messages.len());
    for message in messages {
        let press = press_of(&message).map(|mut press| {
            if let Some((call, texts)) = pressed(&message) {
                press.insert(PRESS_TEMPLATE.to_owned(), call);
                press.insert(
                    PRESS_TEXTS.to_owned(),
                    serde_json::Value::Object(
                        texts
                            .into_iter()
                            .map(|(key, text)| (key, serde_json::Value::String(text)))
                            .collect(),
                    ),
                );
            }
            press
        });
        let Some((call, invoker)) = press.and_then(|press| sign(&press)) else {
            signed.push(message);
            continue;
        };
        signed.push(ToApp::Serving {
            call,
            invoker: Some(invoker),
        });
        signed.push(message);
        signed.push(ToApp::Serving {
            call: Vec::new(),
            invoker: None,
        });
    }
    signed
}

/// The call the press `message` makes, as the window drew it: a control's, as the view laid it
/// out; a form's submit, with the text its fields show; a command the window's bar or palette
/// runs, with the arguments it was given there. `None` for a press that makes no call a press is
/// signed for.
fn pressed_call(
    message: &ToApp,
    reconciler: &crate::reconcile::Reconciler,
    form: Option<&crate::form::Shown>,
) -> Option<Pressed> {
    use tilo_actions::remote::InvokeArgument;
    use tilo_actions::remote::press_arguments::PressArguments;
    match message {
        ToApp::Fire {
            level, key, event, ..
        } => {
            let press = reconciler
                .adapter()
                .pressed(&composed_key(*level, key), event)?;
            Some((
                serde_json::from_str(&press).ok()?,
                std::collections::BTreeMap::new(),
            ))
        }
        ToApp::FormSubmit { form: id } => form.filter(|form| form.id == *id)?.signed(reconciler),
        ToApp::Invoke {
            address, argument, ..
        } => {
            let press = PressArguments::given(
                address.clone(),
                &InvokeArgument::from_slot(argument.as_deref()),
            )?;
            Some((
                serde_json::to_value(press).ok()?,
                std::collections::BTreeMap::new(),
            ))
        }
        _ => None,
    }
}

impl AppWindow {
    /// A part of a shell (its top bar, a dock) receiving its views over `transport`: the root
    /// view's tree as it is, over the whole area the part is given, with no window shell, header or
    /// background. The view fills the area, so what it places at the area's edges (a dock at the
    /// foot) is there however little it shows between them; what it does not draw stays clear, so
    /// what lies under the part shows through, and what the view opens (a menu) has room.
    #[must_use]
    pub fn part(transport: Box<dyn Transport>) -> Self {
        let mut window = Self::new(transport, Vec::new());
        window.shape = Shape::Part;
        window.body = Box::new(
            Stack::stack()
                .fill_width()
                .fill_height()
                .push_part(part(
                    Box::new(Pane::new(Box::new(Absent::new()))),
                    Fit::fill(1.0),
                ))
                .push_part(part(Box::new(Absent::new()), Fit::hug()))
                .push_part(part(Box::new(Absent::new()), Fit::hug())),
        );
        window
    }

    /// A window receiving its app's views over `transport`, showing `beside` after its shell and
    /// Ask bar (an embedder's endpoints, which take no room).
    #[must_use]
    #[allow(
        clippy::too_many_lines,
        reason = "one field per part of the window's state"
    )]
    pub fn new(transport: Box<dyn Transport>, beside: Vec<Element>) -> Self {
        let mut body = Stack::stack()
            .fill_width()
            .fill_height()
            .gap(Rhythm::Tight)
            .push_part(part(
                Box::new(Pane::new(Box::new(NavShell::new()))),
                Fit::fill(1.0),
            ))
            .push_part(part(Box::new(Absent::new()), Fit::hug()))
            // The form of an action waiting for its arguments: out of flow, over the window.
            .push_part(part(Box::new(Absent::new()), Fit::hug()));
        for element in beside {
            body = body.push_part(part(element, Fit::hug()));
        }
        let events: EventSink = Rc::default();
        let rows: Registry = Rc::default();
        let reconciler = {
            // Weakly: the rows' own readers share this reconciler, and a strong hold would keep the
            // rows alive after the window closes.
            let registry = Rc::downgrade(&rows);
            let rows_of: crate::adapter::RowsOf = Rc::new(move |key: &str| {
                registry
                    .upgrade()?
                    .borrow()
                    .get(key)
                    .map(|rows| Rc::clone(rows) as tilo_ui_base::component::SharedRows)
            });
            Reconciler::new(Rc::clone(&events)).with_rows(rows_of)
        };
        let reconciler = Rc::new(RefCell::new(reconciler));
        let page = reconciler.borrow().page_handle();
        Self {
            transport,
            limits: PatchLimits::default(),
            root: None,
            detail: None,
            chose_shown: None,
            reconciler,
            page,
            page_binding: page_recovery::Binding::default(),
            pip_window: None,
            pip_region_told: None,
            page_asks: page_calls::Calls::default(),
            page_picker: None,
            #[cfg(target_os = "linux")]
            page_clipboard: None,
            signs_presses: None,
            page_accounts: None,
            events,
            pan_asks: Vec::new(),
            offered_presses: HashMap::new(),
            mirrored_state: None,
            built: None,
            built_beside: Vec::new(),
            built_keys: HashSet::new(),
            wrapped: false,
            patched: None,
            rows,
            bound: Rc::default(),
            texts: HashMap::new(),
            began: HashSet::new(),
            ended_entries: HashSet::new(),
            drafted_for: HashMap::new(),
            begun: None,
            seqs: HashMap::new(),
            awaiting_edits: HashSet::new(),
            departure: None,
            persisting: HashSet::new(),
            saving: false,
            announced_target: None,
            received_before_leave: false,
            app_saved: false,
            rich_sent: HashMap::new(),
            body: Box::new(body),
            answers: Rc::default(),
            ask: None,
            form: None,
            out: Vec::new(),
            structure_dirty: true,
            failed: None,
            connection: Connection::Live,
            retry: Retry::Resend,
            resend_asked: false,
            try_again: Rc::default(),
            keys: Keys::default(),
            focus: None,
            focus_binding: None,
            held: wire::Held::default(),
            held_sent: wire::Held::default(),
            press_sent: None,
            activations: 0,
            shown_runs: Vec::new(),
            desktop: ShownDesktop::default(),
            fired: 0,
            took: 0,
            answered_at: None,
            answer_for: None,
            person_press: None,
            desk_press: None,
            kept_since: None,
            first_view_over: false,
            launch: LaunchTyping::Inactive,
            typed: std::collections::VecDeque::new(),
            focus_asked: None,
            pointed_after: None,
            focus_request: None,
            landing: None,
            pointer_replay: ui::pointer_replay::PointerReplay::default(),
            shown_in_place: None,
            page_title: None,
            page_focus: None,
            page_focus_tries: 0,
            page_arrival: PageArrival::Settled,
            app_bound: HashMap::new(),
            shows_by_press: BTreeMap::new(),
            opened: None,
            rem: 16.0,
            root_space: HashMap::new(),
            detail_space: HashMap::new(),
            laid_nodes: None,
            root_readers: Vec::new(),
            detail_readers: Vec::new(),
            front: None,
            front_chooser: None,
            standing: SidebarPlacement::None,
            compose_at: None,
            shape: Shape::Window,
            notices: Vec::new(),
            offers_to_show: None,
            offered: crate::catalogue::Offered::default(),
            app_id: String::new(),
            moved: moved::MovedCommands::default(),
            drawn: Vec::new(),
            outputs: None,
            search_total: None,
            search_owner: None,
            save: ui::SaveStatusSurface::new(),
            undoable: None,
            save_report: None,
            heard: Vec::new(),
            history: ui::history_api::HistoryControl::Closed,
            call_pictures: CallPictures::detached(),
            call_shown: std::collections::BTreeSet::new(),
            call_generation: 0,
            held_answer: None,
            emoji: None,
        }
    }

    pub fn take_notices(&mut self) -> Vec<(wire::NoticeKind, String)> {
        std::mem::take(&mut self.notices)
    }

    /// Whether the app says Undo and Redo at this window would take back or bring back a step of
    /// the person's ([`ToUi::Undoable`]), as `(undo, redo)`: `None` until the app says.
    #[must_use]
    pub fn undoable(&self) -> Option<(bool, bool)> {
        self.undoable
    }

    /// The actions the app offers the person at this window, as its command palette lists them
    /// ([`ToUi::Actions`]): labels, keys, icons and what they act on, for the window to offer them
    /// the way it offers its own.
    #[must_use]
    pub fn actions(&self) -> Vec<tilo_actions::ActionDescriptor> {
        tilo_actions::api::survey(self.catalogue())
    }

    /// The app whose window this is, as its package names it: a picture-in-picture surface the
    /// window asks for mirrors that app's player.
    pub fn set_app_id(&mut self, app_id: impl Into<String>) {
        let app_id = app_id.into();
        if !self.app_id.is_empty() && self.app_id != app_id {
            self.cancel_launch();
        }
        self.app_id = app_id;
    }

    /// Report this page's save status to `report` instead of saying it in this window's bar: a
    /// page another app's window presents leaves the bar to that window, which then says the
    /// app's save as its own (one window says one save).
    pub fn report_saves_to(&mut self, report: Rc<dyn Fn(ui::SaveState)>) {
        self.save_report = Some(report);
    }

    /// Ask the app to submit the change its save refused once more, as the bar's Try again does.
    pub fn save_again(&mut self) {
        self.out.push(ToApp::SaveAgain);
    }

    /// Answer the app's commands as moved to `moved` (each action's id, and the keys it is on
    /// now or none), instead of as the person's table moves them: a host that reads the table
    /// itself, and a test.
    pub fn set_moved_commands(&mut self, moved: Vec<(String, Option<String>)>) {
        self.moved.give(moved);
        if self.moves_undrawn() {
            self.compose();
        }
    }

    /// Whether the person moved a command since the window's controls were drawn.
    fn moves_undrawn(&self) -> bool {
        self.built.is_some()
            && self
                .moved
                .relabels(&self.app_id, |action| self.declared_keys(action))
                != self.drawn
    }

    /// The keys the window answers the command `action` on: the ones the person moved it to,
    /// or the ones the app declared.
    #[must_use]
    pub fn command_keys(&self, action: &str) -> Option<String> {
        let declared = self.declared_keys(action);
        self.moved.keys(&self.app_id, action, declared.as_deref())
    }

    /// Have the window's page browse as a visitor: the window was opened for whoever works its
    /// record (an agent), not for the person ([`crate::page_runner::browse_as_visitor`]).
    pub fn browse_as_visitor(&mut self) {
        self.refuse_previous_page_requests();
        crate::page_runner::browse_as_visitor(&self.page);
    }

    /// Have `sign` sign each press of the person at the window, which its instance serves the call
    /// for ([`ToApp::Serving`]) while it carries the press out: the writes a press makes are the
    /// person's, where any other write of an instance a shared process runs is its app's own.
    /// `sign` is handed what was pressed ([`press_of`]) and answers the call as JSON with the
    /// member it names, or nothing, which leaves the press to the app.
    pub fn sign_presses(&mut self, sign: Box<PressSigner>) {
        self.events
            .retire_navigation(self.built.as_ref().map(|tree| tree.key.as_str()));
        self.retire_navigation();
        self.signs_presses = Some(sign);
    }

    /// Give the window the person's picker: a page's file input is answered with the paths they
    /// choose there, and a window given none answers a chooser with nothing.
    pub fn set_page_picker(&mut self, picker: std::sync::Arc<dyn PagePicker>) {
        self.page_picker = Some(picker);
    }

    /// Give the window what opens the person's website accounts on profiles of their own: a page
    /// that asks for one opens it signed in as it, and a window given none opens none.
    pub fn set_page_accounts(
        &mut self,
        accounts: std::sync::Arc<dyn crate::page_runner::AccountProfiles>,
    ) {
        self.page_accounts = Some(accounts);
    }

    /// The system's call pictures reached this window: decode them where it draws, and keep each
    /// newest frame at the address its tile reads ([`tilo_ui_media_widgets::call_slot`]). A picture whose
    /// person or source stopped showing is forgotten, so its tile shows their face again. Whether
    /// the window changed.
    fn call_pictures_arrived(
        &mut self,
        shown: &[wire::CallShown],
        pictures: Vec<wire::CallPicture>,
    ) -> bool {
        let kept: std::collections::BTreeSet<String> = shown
            .iter()
            .map(|shown| call_slot(&shown.person, tile_source(shown.source)))
            .collect();
        let mut changed = false;
        for slot in self.call_shown.difference(&kept) {
            ui::live_pictures::forget(slot);
            changed = true;
        }
        self.call_shown = kept;
        let coded: Vec<ui::native_media::Picture> = pictures
            .into_iter()
            .map(|picture| ui::native_media::Picture {
                person: picture.person,
                stream: picture.stream,
                source: tile_source(picture.source).of_call(),
                object: picture.object,
            })
            .collect();
        if !self.call_pictures.decode_now(coded) {
            return changed;
        }
        for (person, source, image) in self.call_pictures.pictures() {
            let slot = call_slot(&person, CallSource::of_picture(source));
            if !self.call_shown.contains(&slot) {
                continue;
            }
            self.call_generation = self.call_generation.saturating_add(1);
            let pixels = std::sync::Arc::new(image.data.data().to_vec());
            ui::live_pictures::publish(
                &slot,
                self.call_generation,
                image.width,
                image.height,
                pixels,
            );
            changed = true;
        }
        changed
    }

    /// Take terminal frames from this window's instance over the patch
    /// connection, even if a different instance has an engine in this process.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn use_hosted_terminals(&mut self) {
        self.reconciler.borrow_mut().terminals.hosted = true;
    }

    /// The places a playback plays, as the app last sent them ([`ToUi::Outputs`]), until the host
    /// takes them.
    pub fn take_outputs(&mut self) -> Option<Vec<u8>> {
        self.outputs.take()
    }

    /// The sound the window's player decoded since this was last asked, as stereo 48 kHz
    /// interleaved S16: the one stream the host plays in every place the session's outputs name,
    /// so several speakers and a cast target carry the same sound.
    pub fn take_audio(&self) -> Vec<i16> {
        let mut samples = Vec::new();
        audio_of(self.body.as_ref(), &mut samples);
        samples
    }

    /// Say `text` in the app's window as a notice of `kind`: a place the session plays that
    /// refused or stopped, said where the person looks instead of only in the log.
    pub fn say_notice(&mut self, text: &str, kind: wire::NoticeKind) {
        self.notice(&Words::Plain(text.to_owned()), kind, false);
    }

    /// The action the window answers by address, for a press no control of its tree declares: an
    /// action whose chord is `pressed`, on the resource the window shows. A row's action is answered
    /// by the row it is on, never by the window.
    fn listed_action(
        &self,
        pressed: &tilo_ui_base::platform::Shortcut,
    ) -> Option<tilo_actions::ActionAddress> {
        let shown: Vec<String> = [self.root.as_ref(), self.detail.as_ref()]
            .into_iter()
            .flatten()
            .map(|view| view.target.id_string())
            .collect();
        self.offered
            .offered()
            .find(|(resource, action)| {
                shown.iter().any(|shown| shown == resource)
                    && action
                        .state
                        .shortcut
                        .as_deref()
                        .is_some_and(|chord| same_press(chord, pressed))
            })
            .map(|(resource, action)| tilo_actions::ActionAddress::new(resource, &action.id))
    }

    /// `messages` with each of the person's presses in them served under the act their device
    /// signed for it ([`signed_presses`]), where the window signs presses.
    fn signed(&mut self, messages: Vec<ToApp>) -> Vec<ToApp> {
        let Some(sign) = self.signs_presses.as_mut() else {
            return messages;
        };
        let reconciler = self.reconciler.borrow();
        let form = self.form.as_ref();
        signed_presses(messages, sign, &|message| {
            pressed_call(message, &reconciler, form)
        })
    }

    /// The serial of the person's press the window is handling now, during the turn of their
    /// input: none outside it.
    #[cfg(target_os = "linux")]
    pub(crate) fn input_press(&self) -> Option<u32> {
        self.events.press()
    }

    /// Take the current press serial for this call alone.
    pub(crate) fn take_input_press(&self) -> Option<u32> {
        self.events.take_press()
    }

    /// The person chose `address` from the window's command palette with `argument`, or pressed a
    /// control the app published the action for: the app runs it as their own step. `argument` is
    /// the palette's collected text or canonical JSON arguments, as a prompt or typed form encodes
    /// them. `press` is the serial of the input the window was handling when they asked for it:
    /// `None` for a call no press of theirs proves, which the app runs only once they say yes to
    /// it. An action whose key a text field of the view declares (a list's entry) is pressed
    /// where that field is: the press puts the keyboard in it, as the key does, instead of making
    /// an empty item nobody typed.
    pub fn invoke_action(
        &mut self,
        address: tilo_actions::ActionAddress,
        argument: Option<String>,
        press: Option<u32>,
    ) {
        let key = self
            .offered
            .offered()
            .find(|(resource, action)| *resource == address.resource && action.id == address.action)
            .and_then(|(_, action)| action.state.shortcut.clone());
        if argument.is_none()
            && let Some(key) = key
            && let Some(field) = self.built.as_ref().and_then(|built| {
                focus_field(built, &tilo_ui_base::platform::Shortcut::from(key.as_str()))
            })
        {
            self.focus_request = Some(field.key.clone());
            self.flush();
            return;
        }
        // What the person typed since the last batch goes out first: an action that reads the field
        // it was asked for (a save, a send) reads every character typed before it, never the text
        // as it stood before the last key of a burst.
        self.take_events();
        // A press like any other: what the person types while the app runs it goes where it leaves
        // the keyboard, and what it makes opens as their input.
        self.count_press();
        self.tell_press(press);
        self.tell(ToApp::Invoke {
            address,
            argument,
            by: press.map_or(InvokedBy::Unproven, InvokedBy::Pressed),
        });
    }

    /// Tell the app the compositor's serial `press` of the press the window handles now, when it
    /// changed: the call the press makes next names it, whether the press fired a control or ran
    /// an action.
    fn tell_press(&mut self, press: Option<u32>) {
        if press != self.press_sent {
            self.press_sent = press;
            self.out.push(ToApp::Pressed(press));
        }
    }

    /// Whether the app asked for the window to come forward since this was last asked
    /// ([`ToUi::Activate`]).
    pub fn take_activation(&mut self) -> bool {
        std::mem::take(&mut self.activations) > 0
    }

    /// The first task run a change mark in the window asked to show and the window has not
    /// taken yet ([`ToUi::ShowRun`]): the window shows it where the system keeps its log.
    pub fn take_shown_run(&mut self) -> Option<String> {
        (!self.shown_runs.is_empty()).then(|| self.shown_runs.remove(0))
    }

    /// Hand the app `layout`, the desktop this window is shown on as its person reads it there
    /// ([`ToApp::Desktop`]), when it is not the one it was last handed. Counted as a press: the
    /// window is answered once the app took it ([`Self::presses_unanswered`]), so what it shows
    /// next shows that desktop.
    pub fn hand_desktop(&mut self, layout: String) {
        if self.desktop.handed.as_ref() == Some(&layout) {
            return;
        }
        self.desktop.handed = Some(layout.clone());
        // The app is told of the desktop as a press it owes an answer, but the desktop is no
        // press of the person's: it opens nothing they type for, and it takes no keyboard move
        // or kept letter that the person's own press asked for.
        self.fired = self.fired.saturating_add(1);
        self.desk_press = Some(self.fired);
        self.tell(ToApp::Desktop { layout });
    }

    /// The layout's actions the app asked the desktop this window is shown on to carry out since
    /// this was last asked, oldest first ([`ToUi::Desktop`]): each `(action, argument)`.
    pub fn take_desktop_asks(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.desktop.asks)
    }

    /// What the app's connection heard of the people at the app since this was last asked
    /// ([`ToUi::Heard`]): the window's toolkit shows it as it shows what a connection of its own
    /// hears.
    pub fn take_heard(&mut self) -> Vec<ui::component_lifecycle::Heard> {
        std::mem::take(&mut self.heard)
    }

    /// Say `said`, one word of the window's person, on the app's connection: the window has none
    /// of its own ([`ToApp::Said`]).
    pub fn say(&mut self, said: &ui::component_lifecycle::Said) {
        match serde_json::to_vec(said) {
            Ok(said) => self.out.push(ToApp::Said(said)),
            Err(error) => tracing::warn!(%error, "a presence word does not write"),
        }
    }

    pub fn receive(&mut self) -> bool {
        let earlier = std::mem::take(&mut self.received_before_leave);
        self.receive_ready() || earlier
    }

    fn receive_ready(&mut self) -> bool {
        if self.retire_closed_page_peer() {
            return true;
        }
        let mut any = false;
        // NotStarted ends the connection with the reason the app supplied.
        // Leave it on screen even when the peer has already hung up.
        while self.connection == Connection::Live {
            let batch = match self.transport.recv() {
                Ok(Some(batch)) => batch,
                Ok(None) => break,
                Err(error) => {
                    // The app's end is gone: nothing more comes of it. Reading it again on every
                    // frame would refuse the same end again, and a refusal that replaced the
                    // error state each time would keep the window from ever settling.
                    self.connection = Connection::Ended;
                    self.fail(&error.to_string());
                    break;
                }
            };
            if self.retire_closed_page_peer() {
                return true;
            }
            // Account for input against the tree and bound values the person saw. A
            // reply can arrive after the field reported a key but before the turn's
            // flush. Applying it first could replace the draft with an older echo.
            if !any && !self.recovering_page() {
                self.take_events();
            }
            any = true;
            let messages: Vec<ToUi> = match wire::decode_batch(&batch) {
                Ok(messages) => messages,
                Err(error) => {
                    self.fail(&error.to_string());
                    continue;
                }
            };
            let messages = self.valid(messages);
            if let Err(error) = self.apply(messages) {
                self.fail(&error);
            }
        }
        if any {
            self.page_title = self.shown_item_title();
            // What the app sent may have drawn its controls again: the one under the pointer has
            // not seen it stand there, so the press or release that follows tells it first.
            self.pointer_replay.mark_unsettled();
        }
        any
    }

    /// What of `messages` the window takes. A message that breaks the protocol is refused alone:
    /// what the app says beside the views (a notice, its actions, the presses it took) still
    /// counts. Its views are patched against what the app last sent, so a view left out leaves
    /// every later patch against a tree the window does not hold: the window takes no view of
    /// this batch and asks for them whole ([`Self::fail`]).
    fn valid(&mut self, messages: Vec<ToUi>) -> Vec<ToUi> {
        let validator = Validator::new(crate::adapter::catalogue(), self.limits);
        if let Err(error) = validator.to_ui(&messages) {
            self.fail(&error.to_string());
            return messages
                .into_iter()
                .filter(|message| {
                    !shows_a_view(message) && validator.to_ui(std::slice::from_ref(message)).is_ok()
                })
                .collect();
        }
        messages
    }

    /// Refuse what the app sent: the window shows the platform's error state, saying why, and
    /// takes no view until the app sends its root whole again, which it asks for at once
    /// ([`ToApp::Resend`]). The app's answer replaces the error state, so a window that refused
    /// one update goes on showing what its app sends. One whose app's answer is refused again
    /// keeps the error state, with Try again to ask once more.
    fn fail(&mut self, why: &str) {
        self.retire_navigation();
        if self.recovering_page() {
            // A malformed replacement cannot redeem a later batch on the same connection.
            self.connection = Connection::Ended;
        }
        // The same failure again is the state already standing: replacing it would rebuild the
        // window for a reason it already shows, and a window that reads its app every frame
        // would never settle.
        if self.failed.as_deref() == Some(why) {
            return;
        }
        tracing::warn!(app = %self.app_id, why, "a window refused what its app sent");
        if !self.resend_asked && self.connection == Connection::Live {
            self.ask_resend();
        }
        // The app cannot answer what it owes: its end stands nowhere.
        self.end_owed_work();
        self.retry = Retry::Resend;
        if self.connection == Connection::Ended && (self.paused_page() || self.pause_page()) {
            return;
        }
        self.show_error(why);
    }

    /// A live app can send its view again. Once disconnected, only reopening
    /// the app can restore the connection.
    fn show_error(&mut self, why: &str) {
        let state = if self.connection == Connection::Ended {
            ui::widget::EmptyState::new(t("tilolang-disconnected"))
                .with_message(t("tilolang-reopen"))
        } else {
            let try_again = Rc::clone(&self.try_again);
            ui::widget::EmptyState::new(t("tilolang-view-failed"))
                .with_quote(why)
                .with_action(t("tilolang-try-again"))
                .with_action_id("window-try-again")
                .on_click(move || try_again.set(true))
        };
        // What the window held of its views is no longer what the app holds: the app sends again
        // the levels it shows, and a detail it no longer shows is gone with the rest.
        if self.detail.take().is_some() {
            self.forget_level(Level::Detail);
        }
        if let Some(pane) = self.shell_pane() {
            pane.set(Box::new(state));
        }
        self.built = None;
        self.structure_dirty = true;
        self.failed = Some(why.to_owned());
    }

    /// Whether a view opened at `level` is all the window shows of its app: its root, or the
    /// detail level of a part that has no root of its own. One opening there ends the error state.
    fn opens_whole(&self, level: Level) -> bool {
        level == Level::Root || (self.shape == Shape::Part && self.root.is_none())
    }

    /// Ask the app for its views whole: what the window shows is the app's again once it takes
    /// the root they open.
    fn ask_resend(&mut self) {
        self.resend_asked = true;
        self.out.push(ToApp::Resend);
    }

    /// The app's end of the window went before it sent a view: the window shows the platform's
    /// error state, with `why` under it, and takes nothing more. A page showing the window
    /// answers the page as it stands rather than waiting for a view that never comes.
    pub fn app_gone(&mut self, why: &str) {
        tracing::warn!(why, "an app's window went before it opened");
        if self.failed.is_none() {
            let state = ui::widget::EmptyState::new(t("tilolang-open-failed")).with_quote(why);
            if let Some(pane) = self.shell_pane() {
                pane.set(Box::new(state));
            }
            self.built = None;
            self.structure_dirty = true;
        }
        // Nothing this app owes the window is answered from here.
        self.end_owed_work();
        self.retry = Retry::Resend;
        self.connection = Connection::Ended;
        self.failed = Some(why.to_owned());
    }

    /// Do what the app asked of the window's page, and answer it: an operation the page answers
    /// at once is done here; one the page thinks about waits with the window's next frames.
    fn page_asked(
        &mut self,
        request_id: u32,
        request: Vec<u8>,
        invoker: Option<wire::PageInvoker>,
    ) {
        let Ok(request) = String::from_utf8(request) else {
            self.page_binding.refuse();
            self.refuse_page(request_id, "a page request is no text");
            return;
        };
        self.page_binding.observe(&request, invoker.as_ref());
        let previous = self
            .page
            .borrow()
            .as_ref()
            .map(|page| std::sync::Arc::clone(page.engine()));
        let local_owner = invoker.as_ref().is_some_and(|by| by.local_owner);
        let access = invoker
            .as_ref()
            .map_or(wire::PageAccess::Inspect, |by| by.access);
        let author = invoker.and_then(page_calls::Author::of);
        let answer = crate::page_runner::ask_with_picker(
            &self.page,
            &request,
            self.page_accounts.as_ref(),
            self.page_picker.as_ref(),
            author.as_ref().map(page_calls::Author::handle),
            local_owner,
            access,
        );
        let switched = previous.is_some_and(|previous| {
            self.page
                .borrow()
                .as_ref()
                .is_none_or(|page| !std::sync::Arc::ptr_eq(&previous, page.engine()))
        });
        if switched {
            self.refuse_previous_page_requests();
        }
        match answer {
            Ok(crate::page_runner::Asked::Answered(answer)) => {
                self.out.push(ToApp::PageAnswer {
                    request_id,
                    answer: answer.into_bytes(),
                });
            }
            Ok(crate::page_runner::Asked::Waiting(action)) => {
                self.page_asks.wait(action, request_id, author);
            }
            Err(why) => self.refuse_page(request_id, &why),
        }
    }

    /// Page action numbers start again with a new profile. A late answer from a different
    /// page must never stand in for an old request or leave its caller waiting forever.
    fn refuse_previous_page_requests(&mut self) {
        for request_id in std::mem::take(&mut self.page_asks).unfinished() {
            self.refuse_page(
                request_id,
                "The window changed pages before the request finished",
            );
        }
    }

    /// Answer a page request the window cannot run, so the action waiting on it is told why and
    /// never waits for good.
    fn refuse_page(&mut self, request_id: u32, why: &str) {
        self.out.push(ToApp::PageAnswer {
            request_id,
            answer: tilo_page_engine::codec::refused(why).into_bytes(),
        });
    }

    /// Whether the window, showing the error state, leaves `message` aside: it takes no view
    /// until the app opens its root anew, though a page request in it still answers, so an
    /// action waiting on the page is never left waiting. What the app says beside its views (a
    /// notice, its actions, the presses it took) still counts.
    fn refuses(&mut self, message: &ToUi) -> bool {
        if self.failed.is_none()
            || !shows_a_view(message)
            || matches!(message, ToUi::Open { level, .. } if self.opens_whole(*level))
        {
            return false;
        }
        if let ToUi::Page { request_id, .. } | ToUi::PageFor { request_id, .. } = message {
            self.refuse_page(*request_id, "this window shows no page");
        }
        true
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per message of one closed protocol"
    )]
    fn apply(&mut self, messages: Vec<ToUi>) -> Result<(), String> {
        if !self.recovering_page()
            && messages
                .iter()
                .any(|m| matches!(m, ToUi::ResumePage { .. }))
        {
            // A proposal belongs to the replacement wire alone. In particular,
            // its accompanying Open may never replace an existing document.
            tracing::warn!("an unexpected page handover was ignored");
            return Ok(());
        }
        // What the keyboard's editor holds before this batch: the record a change in it is
        // measured against.
        self.leave_editor_whose_record_changed();
        let mut content = false;
        // Rows the app sent for a list: its selection then names rows it did not hold yet.
        let mut arrived = false;
        let mut front = None;
        // The window after the root's closed: a narrow window returns to the list it covered.
        let mut detail_closed = false;
        // A view a person's press opened: its first field takes the keyboard.
        let mut opened_for_input = false;
        // A batch may build or replace the shell that owns its notices.
        // Deliver them to the resulting view, including on the very first frame.
        let mut notices = Vec::new();
        // What an agent opened aside, offered on the bar with Show, once the shell stands.
        let mut announced = Vec::new();
        for message in messages {
            self.leave_update(&message);
            if self.recovering_page() {
                // Stage only the proposed document. No calls, controls, or
                // side effects are admitted before the acknowledgment.
                match &message {
                    ToUi::Open {
                        level: Level::Root,
                        front: None,
                        capture_protected: false,
                        ..
                    } if self.root.is_none() && self.page_binding.confirmed() => {}
                    ToUi::ResumePage { .. }
                    | ToUi::PageItem { beside: false, .. }
                    | ToUi::Spaces {
                        level: Level::Root, ..
                    }
                    | ToUi::Bound {
                        level: Level::Root, ..
                    }
                    | ToUi::Undoable { .. } => {}
                    ToUi::Loading | ToUi::Heard(_) | ToUi::Save(_) | ToUi::Emoji { .. } => continue,
                    _ => return Err(t("tilolang-page-reopen")),
                }
            }
            if self.refuses(&message) {
                continue;
            }
            match message {
                ToUi::Loading => self.show_loading(),
                ToUi::Activate => self.activations = self.activations.saturating_add(1),
                ToUi::ShowRun { run } => self.shown_runs.push(run),
                ToUi::Desktop { action, argument } => self.desktop.asks.push((action, argument)),
                ToUi::Speak(language) => tilo_ui_base::i18n::I18nManager::set_locale(&language),
                ToUi::Save(status) => self.saved(status),
                // The session refused the instance: the window says why in place of its view.
                ToUi::NotStarted(why) => self.app_gone(&why),
                // The window's page does what the app asked, and its answer goes back as the
                // engine gave it. An operation the page answers at once is done here; one the
                // page thinks about waits with the window's next frames.
                ToUi::Page {
                    request_id,
                    request,
                } => self.page_asked(request_id, request, None),
                ToUi::PageFor {
                    request_id,
                    invoker,
                    request,
                } => self.page_asked(request_id, request, Some(invoker)),
                // Its page goes back to what the window shows ([`Self::compose`]).
                ToUi::History(shown) => content |= self.shows_history(shown),
                // What the window shows of people never stops it showing the app.
                ToUi::Heard(heard) => match serde_json::from_slice(&heard) {
                    Ok(heard) => self.heard.push(heard),
                    Err(error) => tracing::warn!(%error, "what the app heard does not read"),
                },
                // The call's newest pictures, decoded where this window draws them.
                ToUi::CallPictures { shown, pictures } => {
                    content |= self.call_pictures_arrived(&shown, pictures);
                }
                ToUi::Open {
                    level,
                    target,
                    tree,
                    front: brought,
                    capture_protected,
                } => {
                    // A view sent whole is sent by an app that may hold nothing of what the
                    // window sent before it (one that started over): the next gesture of each of
                    // its rich-text fields goes whole.
                    self.rich_sent.retain(|(of, _, _), _| *of != level);
                    opened_for_input |=
                        self.opened(level, target, tree, brought, capture_protected);
                    content = true;
                    front = brought.or(front);
                }
                ToUi::Close => {
                    if self.detail.take().is_some() {
                        self.forget_level(Level::Detail);
                        detail_closed = true;
                        content = true;
                    }
                }
                ToUi::Front {
                    front: brought,
                    shows,
                } => {
                    front = Some(brought);
                    opened_for_input |= self.fronted(brought, shows);
                }
                ToUi::Patch { level, patches } => {
                    let view = match level {
                        Level::Root => self.root.as_mut(),
                        Level::Detail => self.detail.as_mut(),
                    }
                    .ok_or("a patch to a view the window does not show")?;
                    for patch in patches {
                        match (level, changed_at(&patch), self.patched.as_mut()) {
                            (Level::Root, Some(path), Some(paths)) => paths.push(path.to_vec()),
                            _ => self.patched = None,
                        }
                        patch
                            .apply(&mut view.tree)
                            .map_err(|error| error.to_string())?;
                    }
                    self.track_rows();
                    content = true;
                }
                ToUi::Bound {
                    level,
                    key,
                    value,
                    acked,
                } => self.take_bound(level, &key, value, acked),
                rows @ (ToUi::Rows { .. } | ToUi::RowsChanged { .. }) => {
                    self.take_rows(rows);
                    // A row that arrived can hold a list of its own (the document of a row open), whose rows the app sends next.
                    self.track_rows();
                    arrived = true;
                }
                ToUi::Spaces { level, keys } => self.take_spaces(level, keys),
                ToUi::Notice { words, kind, undo } => notices.push((words, kind, undo)),
                // A part says it where its embedder says things, with nothing to show it in.
                ToUi::Opened { words, .. } if self.shape == Shape::Part => {
                    notices.push((words, wire::NoticeKind::Info, false));
                }
                ToUi::Opened { words, target } => announced.push((words, target)),
                ToUi::Ask(ask) => self.rebuild_ask(ask.as_ref()),
                ToUi::Form(form) => self.show_form(form.as_deref()),
                ToUi::Actions(catalogue) => self.take_actions(&catalogue)?,
                ToUi::Undoable { undo, redo } => self.undoable = Some((undo, redo)),
                ToUi::Terminal { session, frame } => {
                    #[cfg(not(target_arch = "wasm32"))]
                    self.reconciler
                        .borrow_mut()
                        .terminals
                        .receive(session, &frame);
                    #[cfg(target_arch = "wasm32")]
                    let _ = (session, frame);
                }
                ToUi::Outputs(outputs) => self.outputs = Some(outputs),
                ToUi::Took { fired } => {
                    self.took = self.took.max(fired);
                    if !self.presses_unanswered() {
                        self.answered_at = Some(tilo_process_services::time::now());
                    }
                    // The person's newest press has its answer: a desktop hand-over sent since
                    // is no press of theirs, and takes nothing the answer opened.
                    if !self.persons_presses_unanswered() {
                        self.answer_for = self.person_press;
                    }
                    // What was typed after the presses it ran goes to what they opened, before what
                    // a later press opened (further on in this batch) takes its place.
                    opened_for_input = false;
                    let opened = self.opened.take().is_some();
                    self.send_typed_into(opened);
                }
                // The app asks where the keyboard goes: a control by its key in the composed tree,
                // or no control at all (the `blur()` a view applies), which the tree reads as an
                // empty request.
                ToUi::Focus { key } => {
                    // The app's own word on where the keyboard goes outlasts the first field of
                    // the page a press showed: a row the press added takes it from the title.
                    opened_for_input = false;
                    self.opened = None;
                    self.page_focus = None;
                    self.focus_request = Some(key.unwrap_or_default());
                    self.structure_dirty = true;
                }
                // The workspace's emoji, as the app reads them: the window's views draw them
                // from now on, whichever of its controls lays out `:name:`.
                ToUi::Emoji { emoji, may_add } => self
                    .emoji
                    .get_or_insert_with(|| {
                        ui::sent_emoji::SentEmoji::register(
                            &tilo_process_services::wake::WakeHandle::new(),
                        )
                    })
                    .show(
                        emoji
                            .into_iter()
                            .map(|emoji| (emoji.name, emoji.picture))
                            .collect(),
                        may_add,
                    ),
                ToUi::EmojiAdded(added) => {
                    if let Some(emoji) = &self.emoji {
                        emoji.added(added);
                    }
                }
                ToUi::ResumePage { item, invoker } => {
                    if !self.page_binding.resume(&item, &invoker) {
                        return Err(t("tilolang-page-reopen"));
                    }
                }
                ToUi::PageItem { item, beside } => {
                    self.page_binding.named(&item, beside);
                    if !self.recovering_page() {
                        ui::shell_tabs::page_item(item, beside);
                    }
                }
                // The app closed its window: it goes as the person closing it does.
                ToUi::CloseWindow => {
                    self.held_answer = None;
                    ui::shell_tabs::close_this();
                }
            }
        }
        self.check_budget()?;
        if content {
            self.compose();
        }
        for (words, kind, undo) in notices {
            self.notice(&words, kind, undo);
        }
        for (words, target) in announced {
            if let Some(shell) = self.shell() {
                shell.toast_with_action(say(&words), ToastKind::Info, "eye", t("tilolang-show"));
                self.offers_to_show = Some(target);
            }
        }
        if detail_closed {
            self.front_after_detail_closed();
        }
        if arrived {
            // The list can name the row of the view shown only now that it holds the rows.
            self.select_shown();
        }
        self.send_typed_into(opened_for_input);
        self.keep_page_focus();
        self.leave_editor_whose_record_changed();
        if content
            && let LaunchTyping::Pending(Some(original)) = &self.launch
            && (self.detail.is_some()
                || self.root.as_ref().and_then(launch_field).as_ref() != Some(original))
        {
            self.cancel_launch();
        }
        if self.fired <= self.took {
            self.opened = None;
            if self.app_saved && !self.ended_entries.is_empty() {
                // Reset only the local draft. An empty edit here would erase the
                // title of the item the person just made.
                self.reconciler
                    .borrow_mut()
                    .clear_texts(|key| self.ended_entries.contains(key));
                for key in self.ended_entries.drain() {
                    self.texts.remove(&key);
                    self.bound.borrow_mut().remove(&key);
                }
            }
        }
        if let Some(front) = front {
            self.show_content(match front {
                wire::Front::Input => by_input(),
                wire::Front::Action => MotionSource::Action,
            });
        }
        Ok(())
    }

    /// The level `level` opened on `target` with the tree `tree`, coming to the front of a narrow
    /// window when `brought` names the press that opened it. Whether that press takes the keyboard
    /// into the page.
    fn opened(
        &mut self,
        level: Level,
        target: ResourceRef,
        tree: UiNode,
        brought: Option<wire::Front>,
        capture_protected: bool,
    ) -> bool {
        if self.opens_whole(level) {
            self.failed = None;
            self.retry = Retry::Resend;
            self.resend_asked = false;
        }
        // A page of another resource is no place for what the person drafted on the page before
        // it, whose fields share its keys: they start empty there. An action's form over the
        // window is no page's, and keeps what is typed in it.
        if self
            .drafted_for
            .insert(level, target.clone())
            .is_some_and(|before| before != target)
        {
            self.reconciler.borrow_mut().clear_texts(|key| {
                of_level(level, key)
                    && !key
                        .strip_prefix(DETAIL)
                        .unwrap_or(key)
                        .starts_with(crate::form::KEY)
            });
        }
        self.forget_level(level);
        let view = View {
            target,
            tree,
            capture_protected,
        };
        match level {
            Level::Root => {
                if self.root.is_none()
                    && page::shown_item_of(&view.tree).is_some()
                    && content_nodes(&view.tree)
                        .into_iter()
                        .any(|node| first_bound_field(node).is_some())
                {
                    self.launch = LaunchTyping::Pending(launch_field(&view));
                }
                self.root = Some(view);
                self.patched = None;
                // What the window's own view showed in place is no part of a view that opened
                // again.
                self.shown_in_place = None;
                self.page_focus = None;
                self.page_focus_tries = 0;
                // A save is about the page the window showed. A window that opens a page starts
                // with none under way, so a save left `Saving` for the page before it is not
                // said over this one: it would turn into "Not saved" while the window drew the
                // page, saying a page that failed to save when nothing here was written. A
                // save that failed stands until one succeeds, and stays said as it was.
                if self.save_report.is_none()
                    && matches!(self.save.state(), Some(ui::SaveState::Saving))
                {
                    self.save = ui::SaveStatusSurface::new();
                    self.save.publish();
                    ui::window_toolbar::show_edited(false);
                }
            }
            Level::Detail => {
                self.detail = Some(view);
                self.page_arrival = PageArrival::Arriving;
            }
        }
        self.track_rows();
        // The page a press shows takes the words the person typed after that press, while the page
        // was on its way, into its first field: whether the app names the press it answers or not,
        // and whether the page stands beside the list or as the whole window (an empty notebook's
        // first note). They go as the field's own edit, so the app reads them where the page shows.
        let took = self.took;
        let held = self.typed.iter().any(|typed| {
            typed.after <= took && typed.follows && !typed.moved && typed.key.is_none()
        });
        if held {
            let tree = match level {
                Level::Root => self.root.as_ref().map(|view| &view.tree),
                Level::Detail => self.detail.as_ref().map(|view| &view.tree),
            };
            let field = tree.and_then(|tree| match level {
                Level::Root => content_nodes(tree).into_iter().find_map(first_bound_field),
                Level::Detail => first_bound_field(tree),
            });
            if let Some(field) = field {
                let field = field.key.clone();
                let target = self.target(level);
                for typed in &mut self.typed {
                    if typed.after <= took && typed.follows && !typed.moved && typed.key.is_none() {
                        let insert = match &typed.held {
                            Held::Text { base, now } => splice_between(base, now).2,
                            Held::Rich { base, now, .. } => {
                                splice_between(&rich_text_of(base), &rich_text_of(now)).2
                            }
                        };
                        typed.held = Held::Text {
                            base: String::new(),
                            now: insert.trim_end_matches('\n').to_owned(),
                        };
                        typed.sent = None;
                        typed.moved = true;
                        typed.key = Some(field.clone());
                        typed.target.clone_from(&target);
                    }
                }
                self.ask_focus(field);
            }
        }
        if level == Level::Detail && brought == Some(wire::Front::Input) {
            // Its Took may come in a later batch: what is typed until then follows the press into
            // it.
            self.opened = Some(self.fired);
            return true;
        }
        false
    }

    /// The page the person's press showed is built again with the item: the keyboard goes into it
    /// once it is there, and once more if the page was built after the first ask. The request is
    /// the host's to place in the tree it lays out next ([`Widget::take_focus_request`]), where a
    /// field not built yet is waited for: the window's structure stays as it stands.
    fn keep_page_focus(&mut self) {
        let Some(field) = self.page_focus.clone() else {
            return;
        };
        if self.focused_field().as_deref() == Some(field.as_str()) || self.page_focus_tries >= 2 {
            self.page_focus = None;
        } else {
            self.page_focus_tries = self.page_focus_tries.saturating_add(1);
            self.focus_request = Some(field);
        }
    }

    /// What the app offers the person at the window now ([`crate::catalogue::Offered::take`]).
    fn take_actions(&mut self, catalogue: &[u8]) -> Result<(), String> {
        self.offered.take(catalogue)?;
        // The window publishes each action as the resource its controls are on.
        let published = self.catalogue().to_vec();
        self.bind_published(&published);
        Ok(())
    }

    /// Bind the window's controls to the actions the app publishes (`published`): a control whose
    /// event runs one of them runs it through the action API, the one path anyone else running the action
    /// takes, and is where an agent running it is seen. An app whose instance runs in the window's
    /// own process publishes its actions itself and binds them here; an app in a window sends them
    /// ([`ToUi::Actions`]).
    pub fn bind_published(&mut self, published: &[tilo_actions::ResourceSpec]) {
        // A control is bound to the action its event runs when its widget is built. The offered
        // actions changing says which controls would convert differently now; the window's own
        // re-render builds those again in their place, as any change of the view does, and the
        // rest of the window stays as it stands. The app publishing the same actions again binds
        // nothing anew.
        let (changed, rows_changed) = {
            let reconciler = self.reconciler.borrow();
            let adapter = reconciler.adapter();
            let Some(mut shown) = adapter.published(published.to_vec()) else {
                return;
            };
            // A list builds its rows from the nodes the app rendered them as, which are not in
            // the window's tree: each is named changed, so its list builds it again from the
            // actions offered now.
            let mut rows_changed = false;
            for rows in self.rows.borrow().values() {
                rows_changed |= rows.borrow_mut().rebind();
            }
            let built = self.built_whole();
            let changed = built
                .as_ref()
                .and_then(|built| rebind::rebound(&mut shown, adapter, built));
            (changed, rows_changed)
        };
        if changed.is_some() || rows_changed {
            self.reconciler.borrow_mut().rebound(changed);
            self.compose();
        }
        // A press that waited for these actions is delivered to the control built again with
        // them, as the person made it.
        self.deliver_held_answer();
    }

    /// Rows of a virtual list, or what changed of them, into the list that shows them.
    fn take_rows(&mut self, message: ToUi) {
        let (level, list) = match &message {
            ToUi::Rows { level, list, .. } | ToUi::RowsChanged { level, list, .. } => {
                (*level, list)
            }
            _ => return,
        };
        let registry = self.rows.borrow();
        let Some(held) = registry.get(&composed_key(level, list)) else {
            return;
        };
        let mut held = held.borrow_mut();
        match message {
            ToUi::Rows {
                len,
                start,
                keys,
                rows,
                ..
            } => held.rows(len as usize, start as usize, keys, rows),
            ToUi::RowsChanged { len, changes, .. } => held.changed(len as usize, changes),
            _ => return,
        }
        // A named event still needs the original control to interpret it.
        // Already resolved invocations retain their own target.
        if !held.retired.is_empty() {
            // Took counts delivered presses. Compact only the unsent suffix,
            // never acknowledge an earlier live press on the peer's behalf.
            // Derive serials from the queue as it stands now. A withdrawn
            // navigation changes message positions but owns no receipt.
            let counted = |m: &ToApp| {
                matches!(
                    m,
                    ToApp::Fire { .. } | ToApp::Invoke { .. } | ToApp::Desktop { .. }
                )
            };
            let pending = self.out.iter().filter(|m| counted(m)).count();
            let mut serial = self.fired.saturating_sub(pending as u64);
            let mut removed = Vec::new();
            self.out.retain(|message| {
                if counted(message) {
                    serial = serial.saturating_add(1);
                }
                let retire = matches!(message, ToApp::Fire { level: at, key, .. }
                    if *at == level && held.retired.contains(&composed_key(level, key)));
                if retire {
                    removed.push(serial);
                }
                !retire
            });
            if removed.is_empty() {
                return;
            }
            let compact = |n: u64| n.saturating_sub(removed.partition_point(|&at| at <= n) as u64);
            self.fired = compact(self.fired);
            self.desk_press = self.desk_press.map(compact);
            self.person_press = self.person_press.map(compact).filter(|&n| n != 0);
            self.pointed_after = self.pointed_after.map(compact);
            if let Some((_, _, pointed)) = &mut self.begun {
                *pointed = pointed.map(compact);
            }
            for typed in &mut self.typed {
                typed.after = compact(typed.after);
            }
        }
    }

    fn check_budget(&self) -> Result<(), String> {
        let rows: usize = self
            .rows
            .borrow()
            .values()
            .map(|rows| {
                let rows = rows.borrow();
                rows.rendered()
                    .iter()
                    .filter_map(|key| rows.row(key))
                    .map(UiNode::count)
                    .sum::<usize>()
            })
            .sum();
        let nodes = [self.root.as_ref(), self.detail.as_ref()]
            .into_iter()
            .flatten()
            .map(|view| view.tree.count())
            .sum::<usize>()
            .saturating_add(rows);
        if nodes > self.limits.nodes as usize {
            return Err(format!(
                "the window holds {nodes} nodes, over its budget of {}",
                self.limits.nodes
            ));
        }
        Ok(())
    }

    fn show_loading(&mut self) {
        let loading =
            ui::widget::EmptyState::new(tilo_ui_base::i18n::widget_text("arriving-loading")).busy();
        if let Some(pane) = self.shell_pane() {
            pane.set(Box::new(loading));
        }
        self.built = None;
        self.structure_dirty = true;
    }

    fn forget_level(&mut self, level: Level) {
        let ours = |key: &String| of_level(level, key);
        self.rows.borrow_mut().retain(|key, rows| {
            if ours(key) {
                rows.borrow().forget_all();
            }
            !ours(key)
        });
        self.bound.borrow_mut().retain(|key, _| !ours(key));
        self.texts.retain(|key, _| !ours(key));
        self.ended_entries.retain(|key| !ours(key));
        self.seqs.retain(|key, _| !ours(key));
        let waiting = !self.awaiting_edits.is_empty();
        self.persisting.retain(|key| !ours(key));
        self.awaiting_edits.retain(|key| !ours(key));
        if waiting && self.awaiting_edits.is_empty() && self.app_saved {
            // Leaving a page is no acknowledgement of its edits.
            self.app_saved = false;
            self.say_save(ui::SaveState::Idle);
        }
        // The field a press opened for this level is gone with it: what was typed for it goes to the
        // resource it was typed into, wherever the level shows now.
        if self.landing.as_ref().is_some_and(ours) {
            self.landing = None;
        }
    }

    fn track_rows(&self) {
        let mut wanted: Vec<Rows> = Vec::new();
        for (view, level, prefix) in [
            (self.root.as_ref(), Level::Root, ""),
            (self.detail.as_ref(), Level::Detail, DETAIL),
        ] {
            let Some(view) = view else { continue };
            for (list, item, heading) in crate::rows::lists(&view.tree) {
                wanted.push(Rows::new(prefix, level, &list, item, heading));
            }
        }
        // A row a list holds can hold a list of its own — the document of a row held open where
        // it stands — and so can that list's rows.
        let mut at = 0;
        while let Some(rows) = wanted.get(at) {
            let (level, prefix, heading) = (rows.level, rows.prefix, rows.heading.clone());
            let inner: Vec<(String, String, Option<String>)> = self
                .rows
                .borrow()
                .get(&rows.key)
                .map(|rows| {
                    let rows = rows.borrow();
                    rows.rendered()
                        .iter()
                        .filter_map(|row| rows.row(row))
                        .flat_map(|row| crate::rows::lists_under(row, heading.as_deref()))
                        .collect()
                })
                .unwrap_or_default();
            for (list, item, heading) in inner {
                wanted.push(Rows::new(prefix, level, &list, item, heading));
            }
            at = at.saturating_add(1);
        }
        let mut registry = self.rows.borrow_mut();
        registry.retain(|key, rows| {
            let kept = wanted
                .iter()
                .any(|want| &want.key == key && rows.borrow().reads(want.level, &want.list));
            if !kept {
                rows.borrow().forget_all();
            }
            kept
        });
        for rows in wanted {
            let kept = registry.entry(rows.key.clone()).or_insert_with(|| {
                let reader = Rc::new(RefCell::new(Reconciler::sharing(&self.reconciler.borrow())));
                Rc::new(RefCell::new(RemoteRows::new(
                    rows.level,
                    &rows.list,
                    &rows.item,
                    rows.prefix,
                    reader,
                    Rc::clone(&self.bound),
                )))
            });
            kept.borrow_mut().under(rows.heading.clone());
        }
    }

    /// What the bound control `key` of `level` shows now, as the app sends it: taken unless the
    /// person typed into it since what the app took (`acked`).
    fn take_bound(&mut self, level: Level, key: &str, value: Value, acked: u64) {
        let key = composed_key(level, key);
        if self.page_binding.draft.as_ref() == Some(&key) {
            self.page_binding.draft = None;
        }
        self.app_bound.insert(key.clone(), value.clone());
        // The field keeps what the person typed into it while a press was running, while it still
        // shows the resource they typed into.
        let shows = self.target(level);
        // The app sent it before it took every edit the window sent of the field: it is the field
        // as it was before some of the person's typing, which the app still applies after it.
        let sent = self.seqs.get(&key).copied().unwrap_or_default();
        let before_our_edits = sent > acked;
        if !before_our_edits && self.awaiting_edits.remove(&key) {
            if self.saving {
                self.persisting.insert(key.clone());
            } else if self.awaiting_edits.is_empty() && self.app_saved {
                self.say_save(ui::SaveState::Saved);
            }
        }
        // A whole view can be sent again after a patch was refused. The
        // window forgot the old fields, but the app still counts their edits.
        // Continue from its acknowledgement so the next key is newer than
        // any reply already in flight for this field.
        if acked > sent {
            self.seqs.insert(key.clone(), acked);
        }
        if let Some(typed) = self.typed.iter_mut().find(|typed| {
            typed.key.as_deref() == Some(key.as_str())
                && typed.target.is_some()
                && typed.target == shows
        }) {
            // What the app sent for the field: the typing goes against it when the app ran the
            // press. The field keeps showing what the person typed into it, which the app has not
            // taken: a value it held before is no reason to take their words away. A value sent
            // before the app took the edits typed ahead of the held typing is no place to put
            // it: placed against that, the held typing would land before letters typed earlier
            // ("Q3 summari" sent, "se" held: "Q3se summari"). The held typing then goes against what the
            // field showed when it was typed, which is what the app holds once it took them.
            if !before_our_edits {
                typed.sent = Some(value);
            }
            return;
        }
        if before_our_edits {
            return;
        }
        if let Value::Text(text) = &value {
            self.texts.insert(key.clone(), text.clone());
        }
        self.bound.borrow_mut().insert(key, value);
        self.refresh_bound();
    }

    /// Whether the window shows the history of what it shows ([`ToUi::History`]). Its shell is
    /// built again: the history's page goes back to what the window shows.
    fn shows_history(&mut self, shown: bool) -> bool {
        self.history = ui::history_api::HistoryControl::of(shown);
        true
    }

    /// Say in the window's bar how the save of the person's changes stands: one under way says
    /// nothing until it stalls, one the store took says nothing a person waited for, and one it
    /// refused stands with "Try again" until a save lands.
    fn saved(&mut self, status: wire::SaveStatus) {
        if matches!(status, wire::SaveStatus::Failed(_)) {
            self.ended_entries.clear();
        }
        self.saving = matches!(status, wire::SaveStatus::Saving);
        if matches!(status, wire::SaveStatus::Saved) {
            self.persisting.clear();
        }
        self.app_saved = matches!(status, wire::SaveStatus::Saved);
        let state = match status {
            wire::SaveStatus::Saved if !self.awaiting_edits.is_empty() => ui::SaveState::Saving,
            wire::SaveStatus::Saving => ui::SaveState::Saving,
            wire::SaveStatus::Saved => ui::SaveState::Saved,
            wire::SaveStatus::Failed(why) if why.is_empty() => {
                ui::SaveState::Failed(tilo_ui_base::i18n::widget_text("save-status-failed-detail"))
            }
            wire::SaveStatus::Failed(why) => ui::SaveState::Failed(why),
        };
        self.say_save(state);
    }

    /// Say this page's save status where its window says it: the window it stands in when one
    /// presents it ([`Self::report_saves_to`]), else this window's own bar.
    fn say_save(&mut self, state: ui::SaveState) {
        if let Some(report) = self.save_report.clone() {
            report(state);
            return;
        }
        let now = tilo_process_services::time::now();
        self.save.set(state, now);
        self.save.advance(now);
        self.save.publish();
        ui::window_toolbar::show_edited(self.save.shows_unsaved());
    }

    /// A file dropped on the window where nothing of the app's own took it: kept in the device's
    /// content store, and handed to the app's view as the `File` it reads — its name, its media
    /// type, its size and where its bytes are — so an app whose process reads content addresses,
    /// never paths, can take it. Whether the view takes files dropped on the window at all.
    fn drop_on_window(&mut self, paths: &[std::path::PathBuf]) -> bool {
        let Some(shell) = self.built.as_ref() else {
            return false;
        };
        // Only a view that declared the window's `drop` event takes files dropped anywhere on it.
        if !shell.events.contains_key("drop") {
            return false;
        }
        let key = shell.key.clone();
        let mut files = Vec::new();
        for path in paths {
            match ui::files::dropped_file(path) {
                Ok(file) => files.push(tilo_ui_base::component::Value::File(file)),
                Err(refusal) => {
                    let words = Words::Plain(refusal.words());
                    self.notice(&words, wire::NoticeKind::Error, false);
                }
            }
        }
        if files.is_empty() {
            // The window already explained why the drop failed.
            return true;
        }
        self.reconciler.borrow().adapter().fire(
            &key,
            "drop",
            Some(tilo_ui_base::component::Value::List(files)),
        );
        true
    }

    fn notice(&mut self, words: &Words, kind: wire::NoticeKind, undo: bool) {
        self.offers_to_show = None;
        let text = say(words);
        // What the app says nothing of takes the one up down: the app's own way to take back a
        // notice it no longer means. A part has none of its own, and says nothing.
        if text.is_empty() {
            if let Some(shell) = self.shell() {
                shell.dismiss_toast();
            }
            return;
        }
        if self.shape == Shape::Part {
            // A part has no window to toast in: its embedder says it where the shell says things
            // ([`Self::take_notices`]).
            self.notices.push((kind, text));
            return;
        }
        let Some(shell) = self.shell() else {
            return;
        };
        match (kind, undo) {
            (_, true) => {
                shell.toast_with_action(text, ToastKind::Info, "undo-2", t("tilolang-undo"));
            }
            (wire::NoticeKind::Error, false) => shell.toast(text, ToastKind::Error),
            (wire::NoticeKind::Warning, false) => shell.toast(text, ToastKind::Warning),
            (wire::NoticeKind::Success, false) => shell.toast(text, ToastKind::Success),
            (wire::NoticeKind::Info, false) => shell.toast(text, ToastKind::Info),
        }
    }

    /// The pane the shell stands in.
    fn shell_pane(&mut self) -> Option<&mut Pane> {
        self.body
            .children_mut()
            .into_iter()
            .next()?
            .as_any_mut()?
            .downcast_mut::<Pane>()
    }

    fn shell(&mut self) -> Option<&mut NavShell> {
        fn find(widget: &mut dyn Widget) -> Option<&mut NavShell> {
            if widget.as_any_mut().is_some_and(|any| any.is::<NavShell>()) {
                return widget
                    .as_any_mut()
                    .and_then(|any| any.downcast_mut::<NavShell>());
            }
            for child in widget.children_mut() {
                if let Some(found) = find(child) {
                    return Some(found);
                }
            }
            None
        }
        find(self.shell_pane()?.content_mut().as_mut())
    }

    /// A one-column window whose body holds only an empty state opens on the list that chooses
    /// for it (the overview beside the body, else the sidebar): "Nothing open" with the way to
    /// choose a press away is nothing to do. The window knows its width and the app does not, so
    /// the choice is the window's. It is made once for each turn the body has nothing in it, so a
    /// person who looks at the empty body anyway keeps it.
    fn front_the_chooser(&mut self) {
        let Some(chooser) = self.front_chooser else {
            return;
        };
        // Only a window that shows one column at a time chooses: where both stand, the body is
        // beside the list and there is nothing to put in front of what. The sidebar's screen is
        // one such window, and so is one whose list and body do not fit side by side: its body is
        // a screen pushed over the list.
        let one_column = self.shell().is_some_and(|shell| {
            let geometry = shell.geometry();
            geometry.sidebar == SidebarPlacement::Screen || !geometry.side_by_side
        });
        if !one_column {
            return;
        }
        self.front_chooser = None;
        if self
            .shell()
            .is_some_and(|shell| shell.front_pane() != chooser)
        {
            self.front = Some(chooser);
            if let Some(shell) = self.shell() {
                shell.show_from(chooser, MotionSource::Action);
            }
            self.structure_dirty = true;
        }
    }

    fn show_content(&mut self, source: MotionSource) {
        // The shell reports the columns its own front moves, and owes the frame that slides them; a
        // window whose content already stood in front (a press on what the person was reading)
        // changed nothing its layout is built for.
        let already_in_front = self.front == Some(NavPane::Content);
        if let Some(shell) = self.shell() {
            shell.show_from(NavPane::Content, source);
        }
        self.front = Some(NavPane::Content);
        if !already_in_front {
            self.structure_dirty = true;
        }
    }

    fn set_body_part(&mut self, index: usize, element: Element, fit: Fit) {
        if let Some(arranged) = self.body.as_any_mut().and_then(|any| {
            any.downcast_mut::<ui::widget::arrange::Arranged<ui::widget::arrange::FlexLayout>>()
        }) {
            let mut parts = arranged.take_parts();
            if let Some(target) = parts.get_mut(index) {
                *target = part(element, fit);
            }
            arranged.set_parts(parts);
        }
        self.structure_dirty = true;
    }

    /// The window after the root's as the shell's detail: its tree laid out as a window shows
    /// it, and the mark that it is a page of its own when the app opened it with a view
    /// ([`crate::shell::PAGE`]).
    fn detail_shell(&self) -> Option<UiNode> {
        let detail = self.detail.as_ref()?;
        let page = crate::shell::is_page(&detail.tree);
        let tree = crate::reconcile::normalize_shown(&detail.tree);
        let mut shell = crate::shell::prefixed(&crate::shell::as_shell(&tree), DETAIL);
        if page {
            shell
                .props
                .insert(crate::shell::PAGE.to_owned(), Value::Bool(true));
        }
        Some(shell)
    }

    /// Back from the window after the root's: a narrow window returns to the list the detail
    /// stood over, the screen its push came in from. Where the list and the body stand side by
    /// side, the list is already there.
    fn front_after_detail_closed(&mut self) {
        let (list, side_by_side, front) = match self.shell() {
            Some(shell) => (
                shell.has_overview(),
                shell.geometry().side_by_side,
                shell.front_pane(),
            ),
            None => return,
        };
        if !list || side_by_side {
            return;
        }
        if front != NavPane::Overview
            && let Some(shell) = self.shell()
        {
            shell.show_from(NavPane::Overview, MotionSource::Action);
        }
        self.front = Some(NavPane::Overview);
        self.structure_dirty = true;
    }

    /// Bring the shell up to date with the views: the root's shell with the view after it as its
    /// content, reconciled into the widgets it was built into.
    fn compose(&mut self) {
        // Constructing a WebView starts a new engine and opens its address. A
        // replacement must finish its handover before it can build any widgets.
        if self.recovering_page() {
            return;
        }
        // Layout and shortcut changes can rebuild the view between an input and
        // its flush. Record edits against the old tree before restoring bindings.
        self.take_events();
        // A window that refused what its app sent shows the error state until the app opens its
        // root anew. Building the last view it took again (a layout that moved the sidebar, a
        // command the person moved) would show a page that looks alive while it takes nothing.
        if self.failed.is_some() {
            return;
        }
        if self.shape == Shape::Part && self.root.is_none() {
            // A part whose whole view is another app's state has no root of its own: what it shows
            // is the detail level's view, keyed as a window's detail view is so a press reaches the
            // view that drew it.
            let Some(detail) = self.detail.as_ref() else {
                return;
            };
            let tree = crate::reconcile::normalize_shown(&detail.tree);
            let composed = crate::shell::prefixed(&tree, DETAIL);
            self.reconcile_into_pane(&composed);
            self.built = Some(composed);
            self.forget_what_left();
            self.refresh_bound();
            return;
        }
        if self.shape == Shape::Part {
            self.compose_part();
            return;
        }
        self.patched = None;
        let Some(root) = self.root.as_ref() else {
            return;
        };
        let root_tree = crate::reconcile::normalize_shown(&root.tree);
        let root_shell = crate::shell::as_shell(&root_tree);
        let detail_page = self
            .detail
            .as_ref()
            .is_some_and(|detail| crate::shell::is_page(&detail.tree));
        let detail_shell = self.detail_shell();
        let composed = crate::shell::compose(&root_shell, detail_shell.as_ref());
        // A page while it shows something other than the window itself: a view that shows the
        // resource the window already is (`show(r)` of the app's own root, a scenario that stages
        // it) is where the window opens, with nothing to go back to. The history of what the
        // window shows goes back to it.
        let composed = match (&self.root, &self.detail) {
            (Some(root), Some(detail))
                if !self.history.is_open()
                    && !detail_page
                    && (root.target == detail.target
                        // A page the window's own view already shows (a tree beside what it
                        // shows) is no page after it: nothing behind it to go back to.
                        || {
                            let mut chosen = None;
                            chosen_item(&root.tree, &mut chosen);
                            chosen == Some(&detail.target)
                        }) =>
            {
                let mut shell = composed;
                shell.events.remove(crate::shell::BACK);
                shell
                    .props
                    .insert("can_go_back".to_owned(), Value::Bool(false));
                shell
            }
            _ => composed,
        };
        let mut composed = crate::shell::header_rules(composed);
        // An empty state says nothing is there yet, so it is also where the first one is made:
        // the body's offers the window's primary action. At a width that keeps the sidebar a
        // screen of its own the body's bar control is not drawn, and the list's state is where
        // that action stands instead. A window folded onto one state keeps its bar, which holds
        // that action already: the state repeats no control standing over it.
        let folded = composed.props.contains_key(NOTHING_LISTED);
        self.offered_presses.clear();
        if !folded {
            self.offered_presses.extend(crate::shell::offer_primary(
                &mut composed,
                &["content"],
                None,
            ));
        }
        if self.standing == SidebarPlacement::Screen {
            self.offered_presses
                .extend(crate::shell::tree_primary(&mut composed));
            // The control is the state's own here, so the line under it names what it starts;
            // where the columns stand beside each other the bar's control speaks for itself, and
            // the state keeps its words alone.
            let message = crate::i18n::t("tilolang-empty-start-here");
            self.offered_presses.extend(crate::shell::offer_primary(
                &mut composed,
                &["sidebar", "overview"],
                Some(message.as_str()),
            ));
        }
        // A body that holds only an empty state says nothing is chosen or open: a one-column
        // window fronts the list that chooses. When the whole collection is empty the body's
        // start state is the one screen, so it is drawn in the list's body
        // ([`Self::present_empty`]).
        let composed = self.present_empty(composed);
        // Where the person is now, not where the last frame laid them out: a place chosen in this
        // very input put its page in front, and the shell its choice builds anew keeps it there.
        // A shell never laid out has no screen in front yet.
        if self.front.is_some()
            && let Some(shell) = self.shell()
        {
            self.front = Some(shell.front_pane());
        }
        // A window that had nothing at all to list and now lists something shows its columns again,
        // and opens on the screen it would have opened on: the front of a column that was gone is
        // no screen to keep (a notebook staged after its window opened keeps its tree in front on a
        // phone, not the first note).
        if !composed.props.contains_key(crate::shell::NOTHING_LISTED)
            && self
                .built
                .as_ref()
                .is_some_and(|built| built.props.contains_key(crate::shell::NOTHING_LISTED))
        {
            self.front = None;
        }
        let composed = self.arriving_page(match self.front {
            // A shell built anew opens on the screen a new window opens on: the window hands it the
            // one it shows, so the person stays where they are.
            Some(front) => with_front(composed, front),
            None => composed,
        });
        self.reconcile_into_pane(&composed);
        self.built = Some(composed);
        self.forget_what_left();
        self.select_shown();
        self.refresh_bound();
    }

    /// The page the window just opened comes with the banners it shows: until it has been drawn,
    /// they stand at rest in the frame they are first built in, rather than opening into place
    /// and moving what follows them under the person's pointer.
    fn arriving_page(&self, mut composed: UiNode) -> UiNode {
        if self.page_arrival == PageArrival::Arriving {
            arrivals_in_place(&mut composed);
        }
        composed
    }

    /// What a one-column window fronts, and where an empty body's state is drawn. The list a
    /// window chooses from fronts when the body holds nothing. When the whole collection is empty
    /// — the list has no rows and no state of its own — the body's start state is the one screen,
    /// so it is drawn in the list's body at a phone's width ([`crate::shell::mirror_in_list`]), and
    /// the bar does not repeat the primary action the start state offers it ([`crate::shell::header_rules`]).
    fn present_empty(&mut self, mut composed: UiNode) -> UiNode {
        let nothing = crate::shell::shows_nothing(&composed);
        let list = if crate::shell::has_overview(&composed) {
            NavPane::Overview
        } else {
            NavPane::Sidebar
        };
        let part = if list == NavPane::Overview {
            "overview"
        } else {
            "sidebar"
        };
        let start = nothing && crate::shell::lists_nothing(&composed, part);
        self.mirrored_state = if start && self.standing == SidebarPlacement::Screen {
            crate::shell::mirror_in_list(&mut composed)
        } else {
            None
        };
        // The start state replaces the bar button visually. Its press still
        // belongs to that button in the app's original view. The next compose
        // rebuilds the routes from scratch, including when the first item opens.
        if start {
            composed = crate::shell::header_rules(composed);
        }
        let was_nothing = self.built.as_ref().is_some_and(crate::shell::shows_nothing);
        if nothing && !was_nothing {
            self.front_chooser = Some(list);
        } else if !nothing {
            self.front_chooser = None;
        }
        composed
    }

    /// What the app drew beside its shells: the window's top layer, the root's surfaces and the
    /// page's, the page's keyed as its own view so a press reaches it.
    fn beside(&self) -> Vec<UiNode> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        let tree = crate::reconcile::normalize_shown(&root.tree);
        let mut beside = crate::shell::surfaces(&tree);
        if let Some(detail) = &self.detail {
            let tree = crate::reconcile::normalize_shown(&detail.tree);
            beside.extend(
                crate::shell::surfaces(&tree)
                    .into_iter()
                    .map(|node| crate::shell::prefixed(&node, DETAIL)),
            );
        }
        beside
    }

    /// The root the window built last, with what stood beside its shell then: what the next
    /// reconcile starts from, and what a change of the offered actions walks to find the controls
    /// it must build again.
    fn built_whole(&self) -> Option<UiNode> {
        let built = self.built.as_ref()?;
        Some(crate::shell::with_surfaces(
            built.clone(),
            self.built_beside.clone(),
        ))
    }

    /// Let go of what the adapter holds of the nodes that left what the window built: their
    /// controls are gone, and nothing reads their events again.
    fn forget_what_left(&mut self) {
        fn walk(node: &UiNode, out: &mut HashSet<String>) {
            out.insert(node.key.clone());
            for child in &node.children {
                walk(child, out);
            }
        }
        // What the window built now, by key: the composed tree and the surfaces beside it, read
        // where they stand. A compose runs for every frame that changes anything, so rebuilding
        // the tree to walk it costs more than the keys it yields.
        let mut now = HashSet::new();
        if let Some(built) = self.built.as_ref() {
            walk(built, &mut now);
            if !self.built_beside.is_empty() {
                now.insert(format!("{}~beside", built.key));
            }
        }
        for beside in &self.built_beside {
            walk(beside, &mut now);
        }
        let Ok(reconciler) = self.reconciler.try_borrow() else {
            return;
        };
        let gone = self
            .built_keys
            .iter()
            .filter(|key| !now.contains(*key))
            .cloned()
            .collect();
        reconciler.adapter().forget(&gone);
        drop(reconciler);
        self.built_keys = now;
    }

    /// A shell's part is its view, with no window shell composed around it. What its patches
    /// changed is drawn again and reconciled where it stands; the rest of the tree, and the
    /// widgets built for it, stand as they are.
    fn compose_part(&mut self) {
        let patched = self.patched.replace(Vec::new());
        if self.detail.is_none()
            && let Some(paths) = patched
            && self.redraw_patched(&paths)
        {
            self.refresh_bound();
            return;
        }
        let Some(root) = self.root.as_ref() else {
            return;
        };
        let root_tree = crate::reconcile::normalize_shown(&root.tree);
        self.reconcile_into_pane(&root_tree);
        self.built = Some(root_tree);
        self.forget_what_left();
        self.refresh_bound();
    }

    /// Draw again what the root's patches changed at `paths`, in the tree built last, and reconcile
    /// it where it stands: whether it could, or the whole tree is to be drawn anew (its root
    /// changed, the person moved a command the window relabels, nothing was built yet).
    fn redraw_patched(&mut self, paths: &[Vec<String>]) -> bool {
        if self.built.is_none()
            || self.wrapped
            || !self.drawn.is_empty()
            // A change of the offered actions waits for the reconcile that converts the controls
            // it changed: drawing the patched parts only would leave them unbound.
            || self.reconciler.borrow().rebinding()
            || !self
                .moved
                .relabels(&self.app_id, |action| self.declared_keys(action))
                .is_empty()
        {
            return false;
        }
        if paths.is_empty() {
            return true;
        }
        let (Some(root), Some(built)) = (self.root.as_ref(), self.built.as_mut()) else {
            return false;
        };
        let Some(dirt) = crate::reconcile::redraw_changed(built, &root.tree, paths) else {
            return false;
        };
        let reconciler = Rc::clone(&self.reconciler);
        let _window = tilo_ui_base::motion::laying_out_window(true);
        let built = self.built.take();
        if let (Some(built), Some(pane)) = (built.as_ref(), self.shell_pane()) {
            let swapped = reconciler
                .borrow_mut()
                .update_changed(pane.content_mut(), built, dirt);
            if let Some(swapped) = swapped {
                pane.set(swapped);
            }
        }
        self.built = built;
        self.forget_what_left();
        true
    }

    fn reconcile_into_pane(&mut self, composed: &UiNode) {
        // What the app drew beside its shell is the window's top layer, never dropped with the
        // fragments around the shell.
        let beside = self.beside();
        let root = crate::shell::with_surfaces(composed.clone(), beside.clone());
        self.wrapped = root.kind != composed.kind;
        let composed = &root;
        // A shell built anew in place of this one keeps the notice it had up: an action that
        // changes what the app publishes rebinds the window's controls, and the person's offer to
        // undo what they just did outlives the shell it stood in.
        let held = self.shell().and_then(|shell| shell.held_notice());
        let relabels = self
            .moved
            .relabels(&self.app_id, |action| self.declared_keys(action));
        let drawn = std::mem::replace(&mut self.drawn, relabels.clone());
        // The pane holds the shell built last with what stood beside it then: the reconcile
        // starts from the two together, so a sheet the app no longer draws is taken away even
        // where the shell itself stays.
        let was_beside = std::mem::replace(&mut self.built_beside, beside);
        let old = self
            .built
            .take()
            .map(|old| crate::shell::with_surfaces(old, was_beside));
        let old = old.as_ref().map(|old| moved::relabeled(old, &drawn));
        let composed = &*moved::relabeled(composed, &relabels);
        let reconciler = Rc::clone(&self.reconciler);
        // What an update builds into a composed window arrives; its first tree shows at rest.
        let _window = tilo_ui_base::motion::laying_out_window(old.is_some());
        let mut rebuilt = false;
        if let Some(pane) = self.shell_pane() {
            let mut reconciler = reconciler.borrow_mut();
            match &old {
                Some(old) if old.key == composed.key && old.kind == composed.kind => {
                    if let Some(replaced) = reconciler.update_in(pane.content_mut(), old, composed)
                    {
                        pane.set(replaced);
                    }
                }
                _ => {
                    pane.set(reconciler.build(composed));
                    rebuilt = true;
                }
            }
        }
        if rebuilt
            && let Some(held) = held
            && let Some(shell) = self.shell()
        {
            shell.restore_notice(held);
        }
        // What the reconcile converted, it converted from the actions the window offers now.
        self.reconciler.borrow_mut().reconciled();
    }

    /// Select, in each list of the overview, the row of the view shown after it: the app keeps no
    /// selection beside it. The sidebar's place follows what the content shows the same way: a
    /// place names the resource it shows by the id alone, so the window chooses the one that names
    /// the shown resource, and leaves the app's choice when none does. A window that shows no view
    /// after its overview, and showed none, leaves the list the choice its view gives it (the row
    /// of the item its own content column holds open); the row of a view that closed is let go.
    fn select_shown(&mut self) {
        let shown = self.detail.as_ref().map(|detail| detail.target.id_string());
        let showed = std::mem::replace(&mut self.chose_shown, shown.clone());
        if shown.is_none() && showed.is_none() {
            return;
        }
        if let Some(shell) = self.shell() {
            if let Some(shown) = &shown
                && let Some(sidebar) = shell.sidebar_mut::<ui::widget::NavList>()
            {
                sidebar.select_naming(shown);
            }
            if let Some(list) = shell.overview_list_mut() {
                list.select_presenting(shown.as_deref());
            }
        }
    }

    /// Show what the bound fields and view state hold now in the controls that edit them: the
    /// shell's, and those of the rows its lists show.
    fn refresh_bound(&self) {
        if let Some(built) = &self.built {
            let reconciler = self.reconciler.borrow();
            let bound = self.bound.borrow();
            // The shell and its sibling surfaces share the reconciler. Dialogs
            // and sheets receive initial values and remote edits just like pages.
            for tree in std::iter::once(built).chain(&self.built_beside) {
                show_bound(tree, "", &bound, &reconciler);
            }
        }
        for rows in self.rows.borrow().values() {
            rows.borrow_mut().refresh_bound();
        }
    }

    /// The Ask bar: trusted chrome naming who asks for what, with the person's choices. It is the
    /// system's permission prompt, which no app can draw, so an app cannot forge it.
    fn ask_bar(ask: &wire::Ask) -> Element {
        let question = t_args(
            "tilolang-ask-action",
            &[("action", ask.action.as_str().into())],
        );
        Box::new(
            // Who asks stands over the question, as an app asking for a capability does.
            PermissionPrompt::for_owner(ask.invoker.clone(), question)
                .with_icon(tilo_ui_base::icons::Icon::Shield)
                .with_choices(vec![
                    (PromptChoice::Allow, t("tilolang-ask-confirm")),
                    (PromptChoice::Always, t("tilolang-ask-always")),
                    (PromptChoice::Deny, t("tilolang-ask-decline")),
                ]),
        )
    }

    /// The person's answer on the Ask bar since the last look, taken from the prompt.
    fn take_ask_answer(&mut self) -> Option<Answer> {
        self.ask.as_ref()?;
        let prompt = self
            .body
            .children_mut()
            .into_iter()
            .nth(Self::ASK_PART)?
            .as_any_mut()?
            .downcast_mut::<PermissionPrompt>()?;
        Some(match prompt.pending_choice.take()? {
            PromptChoice::Allow | PromptChoice::Session => Answer::Allow,
            PromptChoice::Always => Answer::Always,
            PromptChoice::Deny => Answer::Decline,
        })
    }

    const ASK_PART: usize = 1;

    fn rebuild_ask(&mut self, ask: Option<&wire::Ask>) {
        let bar: Element = match ask {
            Some(ask) => Self::ask_bar(ask),
            None => Box::new(Absent::new()),
        };
        self.ask = ask.cloned();
        self.set_body_part(Self::ASK_PART, bar, Fit::hug());
    }

    const FORM_PART: usize = 2;

    /// Show the form `form` of an action waiting for its arguments, or none. The form the window
    /// shows already, sent again as it reads now, is reconciled in place.
    fn show_form(&mut self, form: Option<&wire::Form>) {
        let Some(form) = form else {
            if self.form.take().is_some() {
                self.set_body_part(Self::FORM_PART, Box::new(Absent::new()), Fit::hug());
                // The field the question's keyboard was on its way to is gone with it: what the
                // person typed for it goes to the field the keyboard is in now.
                if self
                    .landing
                    .as_deref()
                    .is_some_and(|field| field.starts_with(crate::form::KEY))
                {
                    self.landing = None;
                }
            }
            return;
        };
        let reconciler = Rc::clone(&self.reconciler);
        if let Some(shown) = self.form.as_mut().filter(|shown| shown.id == form.id) {
            let sheet = self
                .body
                .children_mut()
                .into_iter()
                .nth(Self::FORM_PART)
                .and_then(crate::form::sheet_of);
            if let Some(sheet) = sheet {
                shown.update(form, sheet, &mut reconciler.borrow_mut());
                self.structure_dirty = true;
                return;
            }
        }
        let (shown, mut sheet) = crate::form::Shown::build(form, &mut reconciler.borrow_mut());
        // A question the window shows in place of another: the field the old one's keyboard was on
        // its way to is gone with it.
        if self
            .landing
            .as_deref()
            .is_some_and(|field| field.starts_with(crate::form::KEY))
        {
            self.landing = None;
        }
        // A form of a field or two is a popover beside the control that ran it.
        if crate::form::fits_a_popover(form)
            && let Some((level, key)) = &form.from
        {
            sheet.set_anchor(rect_of(self.body.as_ref(), &composed_key(*level, key)));
        }
        self.form = Some(shown);
        self.set_body_part(Self::FORM_PART, Box::new(sheet), Fit::hug());
        // A question a press opened takes the keyboard in its first text field: what the person
        // typed after the press, before the field holds the keyboard, is that field's, never the
        // one the keyboard was leaving. The window asks for it now, and holds the typing until it
        // arrives, as a page a press opened does. A question the app raised by itself, with no
        // press waiting on it, takes the keyboard as the modal it is and takes nothing the person
        // was typing from the field they are in.
        if self.presses_unanswered()
            && let Some(field) = self.form.as_ref().and_then(crate::form::Shown::first_field)
        {
            self.opened = Some(self.fired);
            self.ask_focus(field);
        }
    }

    /// What the person answered in the form's own controls since the last frame. Cancel closes it
    /// at once; what they typed stays the app's.
    fn take_form_answer(&mut self) {
        let Some(answer) = self.form.as_ref().and_then(crate::form::Shown::take_answer) else {
            return;
        };
        if matches!(answer, ToApp::FormCancel { .. }) {
            self.show_form(None);
        }
        self.out.push(answer);
    }

    /// Whether what the window sent waits for its app to read enough to make room for it: its
    /// host wakes the window once the connection can take it ([`Transport::waits_for_room`]),
    /// and the window's next receive hands it over.
    #[must_use]
    pub fn waits_for_room(&self) -> bool {
        self.transport.waits_for_room()
    }

    /// Whether the window holds a message for the app it has not sent: a space a layout gave a
    /// view, what the person did, a row asked for. An embedder that only sends when it has
    /// something to say asks this, so a window nothing touches hands the app what its frame gave
    /// its views.
    #[must_use]
    pub fn owes(&self) -> bool {
        !self.out.is_empty()
            || (self.connection == Connection::Live
                && (!self.page_asks.is_empty()
                    || crate::page_runner::prompts_waiting(&self.page)
                    || crate::page_runner::choosers_waiting(&self.page)
                    || crate::page_runner::notes_waiting(&self.page)))
            || !self.events.is_empty()
            || (self.save_report.is_none() && self.save.needs_publish())
            || self
                .save
                .next_wake_deadline()
                .is_some_and(|due| due <= tilo_process_services::time::now())
            || self
                .rows
                .borrow()
                .values()
                .any(|rows| rows.borrow().wants())
    }

    /// Whether the app has not yet said it ran every press the window sent it (`ToUi::Took`).
    #[must_use]
    pub fn presses_unanswered(&self) -> bool {
        self.fired > self.took
    }

    /// What the person typed into the window's fields that it has not sent its app yet: its
    /// instance moved to another process, and the window that shows it from there sends it
    /// ([`Self::take_over_typing`]).
    pub fn hand_on_typing(&mut self) -> UnsentTyping {
        // What was sent left the queue as it went: everything still in it is unsent, a field's
        // letters the app echoed meanwhile included.
        UnsentTyping(std::mem::take(&mut self.typed))
    }

    /// Send what the person typed into the fields of the window that showed this instance before
    /// it moved, which it never sent: the press it waited on went with the old process, and the
    /// fields are this window's now.
    pub fn take_over_typing(&mut self, typing: UnsentTyping) {
        let mut keyless = false;
        for mut typed in typing.0 {
            typed.after = 0;
            typed.waits_focus = false;
            // The old process's press is gone with it.
            typed.press = None;
            // The field's words are rebased against what this process shows now: the old one's
            // echo is no part of what the person typed into the field here.
            if let Some(key) = typed.key.clone() {
                let shown = self.bound.borrow().get(&key).cloned();
                typed.sent.clone_from(&shown);
                match (&mut typed.held, shown) {
                    (Held::Text { base, .. }, Some(Value::Text(now))) => *base = now,
                    (Held::Rich { base, .. }, Some(Value::Rich(now))) => *base = now,
                    (Held::Text { base, .. }, None) => base.clear(),
                    _ => {}
                }
            } else {
                typed.sent = None;
                keyless = true;
            }
            self.typed.push_back(typed);
        }
        if keyless {
            self.kept_since
                .get_or_insert_with(tilo_process_services::time::now);
        }
        self.send_typed();
    }

    /// The app the window shows is gone: its connection ended or its instance stopped. Every
    /// press it owes the window ends now, as a failure the person sees, rather than holding their
    /// input until the ceiling.
    pub fn fail_unanswered_work(&mut self, why: &str) {
        self.end_owed_work();
        self.say_notice(why, tilo_render_protocol::patch::NoticeKind::Error);
        self.structure_dirty = true;
    }

    /// Every press the app owes the window is one it never answers: it ends now. What waited on
    /// those answers — typing the answer would have placed, the keyboard it would have moved, a
    /// desktop it was handed — ends with them, so nothing of the person's is held for a window
    /// that is gone.
    fn end_owed_work(&mut self) {
        self.cancel_launch();
        self.took = self.fired;
        self.answer_for = None;
        self.answered_at = None;
        self.opened = None;
        self.landing = None;
        self.focus_request = None;
        self.focus_asked = None;
        // The desktop this window handed it is one nobody answered.
        self.desktop.handed = None;
        self.give_up_unplaced_typing();
        self.structure_dirty = true;
    }

    /// The window sends its app a press: the app answers it ([`ToUi::Took`]), and until it does,
    /// what the person types meanwhile waits for what the press opens.
    fn count_press(&mut self) {
        self.fired = self.fired.saturating_add(1);
        self.person_press = Some(self.fired);
        // A press made since is the newest: an answer that was the one to a press before it no
        // longer names what the keyboard does.
        self.answer_for = None;
    }

    /// Whether the window waits for its app's answer to a press of the person's: until it comes,
    /// however long the app takes. An app that answers slowly still shows the view the person
    /// typed for. A desktop hand-over is no press of theirs: it opens nothing they type for, so
    /// it holds nothing.
    fn answer_awaited(&self) -> bool {
        self.persons_presses_unanswered()
    }

    /// Whether the keyboard is still on its way to the field the window asked it into: the frame
    /// that lays the field out puts it there. A field the window no longer holds is not waited for.
    fn focus_awaited(&self) -> bool {
        self.focus_asked.as_ref().is_some_and(|field| {
            self.focused_control().as_deref() != Some(field.as_str()) && self.holds_control(field)
        })
    }

    /// Whether the window's tree holds the control `key`.
    fn holds_control(&self, key: &str) -> bool {
        fn holds(widget: &dyn Widget, key: &str) -> bool {
            widget.test_id() == Some(key)
                || widget.children().into_iter().any(|child| holds(child, key))
        }
        holds(self.body.as_ref(), key)
    }

    /// The letters kept for the field the keyboard reaches next, which no field took yet.
    fn has_kept_typing(&self) -> bool {
        self.typed
            .iter()
            .any(|typed| typed.key.is_none() && typed.after <= self.took)
    }

    /// When letters kept for the field the keyboard reaches next have waited longer than the person
    /// can be thought to still mean them: from when they were kept, whatever press answered since.
    fn unplaced_typing_due(&self) -> Option<tilo_process_services::time::Instant> {
        let since = self.kept_since?;
        self.has_kept_typing().then(|| {
            since
                .checked_add(tilo_ui_base::interaction::HELD_INPUT_CEILING)
                .unwrap_or(since)
        })
    }

    /// The kept letters that are no longer kept: their time starts again with the next ones.
    fn note_kept_typing(&mut self) {
        if !self.has_kept_typing() {
            self.kept_since = None;
        }
    }

    /// Whether the presses the person made are answered: a desktop hand-over the app has not
    /// taken yet is no person's press, and holds nothing of theirs.
    fn persons_presses_unanswered(&self) -> bool {
        let desk = u64::from(self.desk_press == Some(self.fired) && self.took < self.fired);
        self.fired.saturating_sub(self.took) > desk
    }

    /// Whether letters typed for what the app's last answer opened, which no field took, are still
    /// kept for the field the keyboard reaches next: the app answered every press of the person's.
    fn unplaced_typing_kept(&self) -> bool {
        self.fired > 0 && !self.persons_presses_unanswered() && self.answered_at.is_some()
    }

    /// Whether letters typed now with no field holding the keyboard wait for the field the
    /// keyboard reaches next: the field a window's first view opens, or the field a press's
    /// answer opens.
    fn keeps_typing_ahead(&self) -> bool {
        self.person_press.is_none() || self.unplaced_typing_kept()
    }

    /// The keyboard stands in the field the window asked it into: nothing waits for it any more,
    /// wherever the person moves it next.
    fn note_focus_landed(&mut self) {
        if self
            .focus_asked
            .as_ref()
            .is_some_and(|field| self.focused_control().as_deref() == Some(field.as_str()))
        {
            // Once the first field took focus, the next page update must
            // not ask for it again after the person moved elsewhere.
            if self.page_focus == self.focus_asked {
                self.page_focus = None;
            }
            self.focus_asked = None;
        }
    }

    /// The letters typed for what the app's last answer opened, which no field took, and what
    /// else waits: kept apart, this answer's typing from the rest.
    fn take_unplaced_typing(
        &mut self,
    ) -> (
        std::collections::VecDeque<Typed>,
        std::collections::VecDeque<Typed>,
    ) {
        let took = self.took;
        std::mem::take(&mut self.typed)
            .into_iter()
            .partition(|typed| typed.key.is_none() && typed.after <= took)
    }

    /// Letters kept for the field the app's answer puts the keyboard in had no such field: the
    /// person put the keyboard somewhere themselves, or they waited longer than they can be
    /// thought to still mean them. The window says they had nowhere to go, never typing them
    /// where nobody typed them.
    fn give_up_unplaced_typing(&mut self) {
        let (unplaced, kept) = self.take_unplaced_typing();
        self.typed = kept;
        self.note_kept_typing();
        for typed in unplaced {
            self.say_unplaced(&typed);
        }
    }

    /// Letters kept for the field the keyboard reaches next, typed into the field that has it
    /// now, as the person typed them: the letters were typed before it, and the key that opened
    /// it was typed after them, so they do not wait for a key after that one.
    fn type_unplaced_typing(&mut self, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        // The letters are typed as the person typed them, with no key held: Control held for
        // this input is no part of them. What this input does is judged on its own: the letters
        // typed before it say nothing of whether the field takes it.
        static NO_MODIFIERS: std::sync::LazyLock<ui::winit::event::Modifiers> =
            std::sync::LazyLock::new(ui::winit::event::Modifiers::default);
        let (unplaced, kept) = self.take_unplaced_typing();
        self.typed = kept;
        self.note_kept_typing();
        if unplaced.is_empty() {
            return;
        }
        let (handled, modifiers) = (*ctx.handled, ctx.modifiers);
        // The letters are typed as if before this input: whether it has been taken says
        // nothing of whether the field they go in takes them.
        *ctx.handled = false;
        ctx.modifiers = &NO_MODIFIERS;
        for typed in unplaced {
            // Typed as the key press that typed them: what a field calls for them names the
            // person's press of that key, not this input's.
            let newest = tilo_ui_base::press::current();
            if let Some(press) = typed.press {
                tilo_ui_base::press::note(press);
            }
            for letter in typed.held.texts().1.chars() {
                let key = ui::synthetic_input::char_key(&letter.to_string());
                self.body.handle_event(&key, ctx);
            }
            match newest {
                Some(newest) => tilo_ui_base::press::note(newest),
                None => tilo_ui_base::press::unhandled(),
            }
        }
        (*ctx.handled, ctx.modifiers) = (handled, modifiers);
    }

    /// A key the person typed while ahead of the app put the keyboard in a field: the letters
    /// kept before it go in now, never waiting for the next key they type.
    fn settle_unplaced_into_focus(&mut self, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if !tilo_ui_base::interaction::input_waited()
            || self.focused_field().is_none()
            || !self.keeps_typing_ahead()
        {
            return;
        }
        self.type_unplaced_typing(ctx);
    }

    /// Say that what `typed` holds reached no field.
    fn say_unplaced(&mut self, typed: &Typed) {
        let typed_text = typed.held.texts().1;
        if !typed_text.is_empty() {
            let words = Words::Plain(t_args(
                "tilolang-typing-unplaced",
                &[("typed", typed_text.as_str().into())],
            ));
            self.notice(&words, wire::NoticeKind::Info, false);
        }
    }

    /// Letters typed for what the app's last answer opened, which no field took, waited longer
    /// than the person can be thought to still mean them: they are let go, never typed into a
    /// field the keyboard reaches much later, and the window says so. Whether any were.
    fn let_go_of_unplaced_typing(&mut self, now: tilo_process_services::time::Instant) -> bool {
        if self.unplaced_typing_due().is_none_or(|due| now < due)
            || !self.typed.iter().any(|typed| typed.key.is_none())
        {
            return false;
        }
        self.give_up_unplaced_typing();
        true
    }

    /// Whether `event`, a key or what an input method gives, waits for the answer the window
    /// awaits before anything in the window takes it ([`Widget::keeps_input`]): a key that types
    /// no letter (Enter, Tab, a chord), while the app has not answered a press or the keyboard is
    /// on its way to a field; a letter, or composed text, while the app has not answered and no
    /// field takes it, for the field the answer opens. A field that has asked for the keyboard and
    /// does not have it yet holds every key and composed text until the frame that places it. A
    /// letter the window can place (in the field the keyboard is on its way to, or the one it is
    /// in) does not wait. A click in a reusable page field selects the control, but its
    /// resource is not settled until the preceding press answers.
    fn keeps_for_answer(
        &self,
        event: &ui::winit::event::WindowEvent,
        modifiers: ui::winit::event::Modifiers,
    ) -> bool {
        use ui::winit::event::{ElementState, Ime, WindowEvent};
        if self.shape != Shape::Window || self.failed.is_some() {
            return false;
        }
        // A field that has asked for the keyboard and does not have it yet holds everything the
        // person types until the frame that places it: a key typed in the gap is that field's,
        // whether the keyboard is still somewhere else or nowhere. It comes before the field the
        // person points into: keys typed as the keyboard moves are the moving field's.
        // A question's field is the form's own keyboard, which routes what the person types to
        // it; a request for the control that has the keyboard asks for nothing either.
        let form_owns = |field: &str| {
            !field.is_empty() && self.form.as_ref().is_some_and(|form| form.has_field(field))
        };
        let requested = self.focus_request.as_deref().is_some_and(|field| {
            !form_owns(field) && self.focused_control().as_deref() != Some(field)
        });
        let asked = self
            .focus_asked
            .as_deref()
            .is_some_and(|field| !form_owns(field))
            && self.focus_awaited();
        let focus_waits = requested
            || asked
            || (self.form.is_none() && tilo_ui_base::widget::waits_for_focus(self.body.as_ref()));
        // A notebook can reuse the same title input across a New press. A click
        // there before the reply must not split one word across the two notes.
        let page_waits = self.answer_awaited()
            && self
                .focused_field()
                .is_some_and(|field| self.pointed_into(&field) && self.page_field(&field));
        if focus_waits || page_waits {
            match event {
                WindowEvent::KeyboardInput { event: key, .. } => {
                    return key.state == ElementState::Pressed;
                }
                WindowEvent::Ime(Ime::Commit(_) | Ime::Preedit(..)) => return true,
                _ => return false,
            }
        }
        if self
            .focused_field()
            .is_some_and(|field| self.pointed_into(&field))
        {
            return false;
        }
        let awaited = self.answer_awaited();
        let key = match event {
            WindowEvent::KeyboardInput { event: key, .. } => key,
            WindowEvent::Ime(Ime::Commit(_) | Ime::Preedit(..)) => {
                return awaited && !takes_typing(self.body.as_ref());
            }
            _ => return false,
        };
        if key.state != ElementState::Pressed {
            return false;
        }
        // A letter held with Control, Alt or the logo key is a chord, not a letter.
        let held = modifiers.state();
        let letters = !(held.control_key() || held.alt_key() || held.super_key())
            && key
                .text
                .as_deref()
                .is_some_and(|text| !text.is_empty() && !text.chars().any(char::is_control));
        if letters {
            return awaited && self.landing.is_none() && !takes_typing(self.body.as_ref());
        }
        awaited || self.landing.is_some()
    }

    /// A control the window drew again since the pointer's last move has not seen the pointer
    /// stand over it: it learns where the pointer is before the press or release that follows, as
    /// the window a shell draws does, so the person's click is not lost to the rebuild.
    fn replay_pointer(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        if let Some(moved) = self.pointer_replay.before(event) {
            let handled = *ctx.handled;
            self.body.handle_event(&moved, ctx);
            *ctx.handled = handled;
        }
    }

    /// The body took the event, and it is the release that ends the press the window carries.
    fn end_press_once(&mut self, event: &ui::winit::event::WindowEvent) {
        if ui::pointer_replay::PointerReplay::ends_press(event) {
            self.pointer_replay.end_press();
        }
        // A control that answered nothing says so from the gesture that answered it. While the
        // app has not published its actions yet, the press waits for them: the control is built
        // again when they land ([`Self::bind_published`]), and the press is delivered then. A
        // window that already has the catalogue refuses the press at the control instead.
        if let Some((control, event, words, rect)) =
            tilo_ui_base::widget::controls::take_unanswered_press()
        {
            if self.catalogue().is_empty() {
                self.held_answer = Some(HeldAnswer {
                    control,
                    words,
                    rect,
                    event,
                    press: self.events.press(),
                });
            } else {
                tilo_ui_base::widget::controls::note_unanswered_press(
                    &control, &event, &words, rect,
                );
            }
        }
    }

    /// Deliver the press held on a control that answered nothing, once the window draws that
    /// control with a press of its own: the app's action landing rebuilds it in its place, and
    /// the person's gesture is the one it would have taken then.
    fn deliver_held_answer(&mut self) {
        let Some(held) = self.held_answer.as_ref() else {
            return;
        };
        if self.catalogue().is_empty() {
            return;
        }
        let (level, key) = level_of(&held.control);
        let pressable = match level {
            Level::Root => self.root.as_ref(),
            Level::Detail => self.detail.as_ref(),
        }
        .is_some_and(|view| {
            node_at(&view.tree, &key)
                .is_some_and(|node| node.events.contains_key(held.event.as_str()))
        });
        let Some(held) = self.held_answer.take() else {
            return;
        };
        if !pressable {
            // The app's actions are here and none makes this control answer: the window says so
            // at the control the press stood on, as any refused press is said.
            tilo_ui_base::widget::controls::note_unanswered_press(
                &held.control,
                &held.event,
                &held.words,
                held.rect,
            );
            return;
        }
        self.event(
            UiEvent::Fire(held.control, held.event, None, None),
            held.press,
        );
        self.take_events();
    }

    /// Send the app what the window holds for it, and take up what the person did and what the
    /// page answered. Whether there was any of it: a flush that found nothing changed nothing,
    /// so a host that flushes every turn owes no frame for it.
    pub fn flush(&mut self) -> bool {
        let took = self.send_turn();
        // The input the window handled ends with the flush its turn ends with: a control that
        // reports after it (an agent's act, an accessibility action) follows no press.
        self.events.handling_input(false);
        took
    }

    fn send_turn(&mut self) -> bool {
        if self.recovering_page() {
            // PageResumed is the sole message a staged instance may receive.
            self.out.clear();
            return false;
        }
        self.retire_closed_page_peer();
        #[cfg(not(target_arch = "wasm32"))]
        self.reconciler.borrow_mut().terminals.send(&mut self.out);
        // What the person did in the window since the last flush: the keys it took, the events
        // its controls raised. What they lead to changes the window, as what goes out does.
        let input = std::mem::take(&mut self.keys.input);
        let mut took = input || !self.events.is_empty();
        if took {
            // A control this frame draws again is a new control under the pointer: it learns
            // where the pointer is before the press or release that follows.
            self.pointer_replay.mark_unsettled();
        }
        // A save under way that stalled, and a notice whose time ran: the bar says it as this
        // frame goes out, and a save that gave up asks the app for its changes again.
        let now = tilo_process_services::time::now();
        if self.save_report.is_none() {
            took |= self.save.advance(now);
            self.save.publish();
            ui::window_toolbar::show_edited(self.save.shows_unsaved());
            if self.save.take_retry() {
                took = true;
                self.out.push(ToApp::SaveAgain);
            }
        }
        took |= self.send_emoji_asks();
        if self.connection == Connection::Live {
            took |= self.poll_page();
        }
        // What was typed while the keyboard was on its way to the field a press opened goes there
        // once it arrived.
        took |= self.release_landing();
        if let Some(answer) = self.take_ask_answer() {
            self.answers.borrow_mut().push(answer);
        }
        for answer in std::mem::take(&mut *self.answers.borrow_mut()) {
            self.out.push(ToApp::Answer(answer));
        }
        self.take_events();
        self.take_form_answer();
        if self.shell().and_then(NavShell::take_toast_action).is_some() {
            self.out.push(match self.offers_to_show.take() {
                Some(resource) => ToApp::Open { resource },
                None => ToApp::Undo,
            });
        }
        if self.save_report.is_none() && self.save.take_bar_action().is_some() {
            self.out.push(ToApp::SaveAgain);
            self.save.publish();
        }
        if self.try_again.take() && self.failed.is_some() {
            self.retry_failed();
        }
        if input {
            self.follow_focus();
        }
        let wanted: Vec<(Level, String, crate::rows::Asked)> = self
            .rows
            .borrow()
            .values()
            .filter_map(|rows| rows.borrow_mut().take_wanted())
            .collect();
        for (level, list, asked) in wanted {
            self.out.push(ToApp::Rows {
                level,
                list,
                start: u32::try_from(asked.range.start).unwrap_or(u32::MAX),
                end: u32::try_from(asked.range.end).unwrap_or(u32::MAX),
                open: asked.open,
                menu: asked.menu,
                store: asked.store,
            });
        }
        // Hosts may flush before receiving. Check the link before signing a
        // navigation or accepting discard, and still report the frame to
        // the host on its next receive (including activation and redraw).
        if self.navigation_pending() && self.receive_ready() {
            self.received_before_leave = true;
            took = true;
        }
        self.guard_departure();
        // Nothing reaches an app whose end is gone: what the window would tell it stands nowhere.
        if self.out.is_empty() || self.connection == Connection::Ended {
            self.out.clear();
            return took;
        }
        let messages = std::mem::take(&mut self.out);
        // What the person typed goes out with when the window took their keystroke: a run of
        // typing is one step of theirs in the app's history, and a busy app must not mistake
        // the time it took to write each letter for the person's own pause between them.
        let messages = took_at(messages, tilo_process_services::time::unix_now_ms());
        if messages.iter().any(|m| matches!(m, ToApp::Open { .. })) {
            self.announced_target = None;
        }
        let messages = self.signed(messages);
        match wire::encode_batch(&messages) {
            Ok(batch) => {
                if let Err(error) = self.transport.send(batch) {
                    // What the person did since cannot reach the app: the window says so, as it
                    // does when it cannot read the app, rather than taking keys that go nowhere.
                    tracing::warn!(%error, "the app's connection failed");
                    self.connection = Connection::Ended;
                    self.fail(&error.to_string());
                }
            }
            Err(error) => tracing::error!(%error, "a frame's batch did not encode"),
        }
        true
    }

    /// The error state's Try again: ask the app for its views whole, or build the last view it
    /// sent again when the tree, not what it sent, could not settle.
    fn retry_failed(&mut self) {
        if self.retry == Retry::Rebuild {
            self.failed = None;
            self.retry = Retry::Resend;
            self.structure_dirty = true;
            self.compose();
        } else if self.connection == Connection::Live {
            self.ask_resend();
        }
    }

    /// Only a live instance may start a chooser or receive what the page asks.
    fn poll_page(&mut self) -> bool {
        let choosers = crate::page_runner::choosers(&self.page);
        for chooser in &choosers {
            self.ask_page_picker(chooser);
        }
        self.page_asks.answer(&self.page, &mut self.out);
        for prompt in crate::page_runner::notes(&self.page)
            .into_iter()
            .chain(crate::page_runner::prompts(&self.page))
        {
            self.out.push(ToApp::PagePrompt {
                prompt: prompt.into_bytes(),
            });
        }
        !choosers.is_empty()
    }

    /// Ask the person for the files the page's input takes, in the host's picker, and answer the
    /// page with what they chose. The picker answers in its own time, so it runs off the frame
    /// and the answer goes to the engine, which wakes the window when it lands. A window the
    /// host gave no picker answers the page with nothing, so no page waits on a chooser no one
    /// can answer.
    fn ask_page_picker(&self, chooser: &tilo_webview::FileChooser) {
        #[cfg(target_arch = "wasm32")]
        {
            // A page's file input is the browser's own, in its own chrome: the host has no
            // picker to ask, so the chooser is answered with nothing.
            crate::page_runner::answer_chooser(&self.page, chooser.id, Vec::new());
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(picker) = self.page_picker.clone() else {
                crate::page_runner::answer_chooser(&self.page, chooser.id, Vec::new());
                return;
            };
            let engine = crate::page_runner::engine_of(&self.page);
            let files = PageFiles {
                title: chooser.title.clone(),
                several: chooser.mode == tilo_webview::FileChooserMode::Several,
                folder: chooser.mode == tilo_webview::FileChooserMode::Folder,
                accept: chooser.accept.clone(),
            };
            let id = chooser.id;
            let choosing = std::sync::Arc::clone(&self.page_binding.choosing);
            let asked = std::thread::Builder::new()
                .name("tilo-page-file-chooser".to_owned())
                .spawn(move || {
                    let paths = picker.pick(&files);
                    engine.send(tilo_webview::WebViewCommand::AnswerFileChooser { id, paths });
                    drop(choosing);
                });
            if asked.is_err() {
                crate::page_runner::answer_chooser(&self.page, id, Vec::new());
            }
        }
    }

    fn take_events(&mut self) {
        // One queue, in the order the person did things.
        for (event, press) in self.events.take() {
            self.note_pressed_control(&event, press);
            self.event(event, press);
        }
    }

    /// `event` is what the press this window is handling made a control do: the control's rect
    /// is where a question the call it makes raises stands. A call no press of this window made
    /// (a program's, an agent's, a timer's) notes nothing.
    fn note_pressed_control(&self, event: &UiEvent, press: Option<u32>) {
        if press.is_none() {
            return;
        }
        let (UiEvent::Press(key) | UiEvent::Fire(key, _, _, _)) = event else {
            return;
        };
        let Some(rect) = rect_of(self.body.as_ref(), key) else {
            return;
        };
        tilo_ui_base::press::note_control(rect);
    }

    /// The offsets the person's wheel or fingers asked of a scroll bound to a host's pan, oldest
    /// first, leaving the queue empty: the host presents them as its own pan.
    pub fn take_pan_asks(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.pan_asks)
    }

    /// Tell the app which bound control the keyboard focus is in now, when that changed: what its
    /// presence shows of the person (where they type).
    fn follow_focus(&mut self) {
        let now = self.focused_field();
        if now == self.focus {
            return;
        }
        self.out.push(ToApp::Focus {
            at: now.as_deref().map(level_of),
        });
        self.focus = now;
    }

    /// The record and field the bound control `field` edits, by its key in the composed tree.
    fn field_binding(&self, field: &str) -> Option<(String, String)> {
        let (level, key) = level_of(field);
        let tree = match level {
            Level::Root => self.root.as_ref(),
            Level::Detail => self.detail.as_ref(),
        }?;
        let node = node_at(&tree.tree, &key)?;
        let (target, field) = node.binding.as_ref()?.field()?;
        Some((target.to_owned(), field.to_owned()))
    }

    /// The editor holding the keyboard now edits another record than it did: an editor the view
    /// rebuilt for another one (a deck's next slide) gives the keyboard up, as closing it did, so
    /// what the person types next never lands in a record they did not choose.
    fn leave_editor_whose_record_changed(&mut self) {
        let Some(now) = self.focused_field() else {
            self.focus_binding = None;
            return;
        };
        let binding = self.field_binding(&now);
        let left = matches!(
            (&self.focus_binding, &binding),
            (Some((key, before)), Some(after)) if key == &now && before != after
        );
        self.focus_binding = binding.map(|binding| (now, binding));
        if left {
            self.keys.blur_request = true;
            self.structure_dirty = true;
            self.focus = None;
            self.out.push(ToApp::Focus { at: None });
        }
    }

    /// The action the press `event` hands to the app, when it does: the window runs nothing of it,
    /// and the app runs it as the person's own step and asks them where it must.
    fn hands_the_press_to_the_app(&self, event: &UiEvent) -> Option<tilo_actions::ActionAddress> {
        let UiEvent::Fire(key, name, _, _) = event else {
            return None;
        };
        self.reconciler
            .borrow()
            .adapter()
            .handed_to_the_app(key, name)
    }

    /// A field's first change begins the record it names, with the words typed: from then on the
    /// field holds the record's text, so what is typed after it is an edit of that text and not of
    /// the empty field it began in.
    fn note_begun_text(&mut self, event: &UiEvent) {
        if let UiEvent::Fire(key, name, Some(Value::Text(text)), _) = event
            && name.as_str() == "begin"
        {
            self.texts.insert(key.clone(), text.clone());
            self.ended_entries.remove(key);
            self.began.insert(key.clone());
            self.begun = Some((level_of(key).0, text.clone(), self.pointed_after));
        }
    }

    /// All typing before this blur has gone to the record. The next edit
    /// starts a new entry, even when it arrives before the app replies.
    fn finish_entry(&mut self, key: &str, event: &str) {
        if event == "blur" && self.began.remove(key) {
            self.ended_entries.insert(key.to_owned());
            self.begun = None;
        }
    }

    /// A cancelled address can leave the app's value unchanged. Restore
    /// it locally without submitting or sending a synthetic edit.
    fn cancel_recovered_address(&mut self, event: &UiEvent) {
        if let UiEvent::Fire(key, name, _, _) = event
            && name == "cancel"
            && self.page_binding.draft.as_ref() == Some(key)
        {
            self.page_binding.draft = None;
            self.show_bound_again(key);
        }
    }

    /// Resolve a start state copied into the list, then the toolbar control
    /// that a start state or tree header offers on the app's behalf.
    fn original_event(&self, mut event: UiEvent) -> UiEvent {
        if let UiEvent::Fire(key, name, _, _) = &mut event {
            if name == crate::shell::OFFERED
                && let Some((copy, original)) = &self.mirrored_state
                && key == copy
            {
                key.clone_from(original);
            }
            if (name == crate::shell::OFFERED || name == "press")
                && let Some(control) = self.offered_presses.get(key)
            {
                key.clone_from(control);
                "press".clone_into(name);
            }
        }
        event
    }

    /// `event`, reported during the person's press of `press` (none for a report no press made).
    fn event(&mut self, event: UiEvent, press: Option<u32>) {
        self.cancel_recovered_address(&event);
        // A scroll bound to a host's offset is not the app's event: the host presents the offset
        // the person asked for.
        if let UiEvent::Pan(_, at) = &event {
            self.pan_asks.push(*at);
            return;
        }
        let event = self.original_event(event);
        // A press of an action the window hands to its app is that action's invocation, not a view
        // event: the window presses it as a control of its own, and the app runs it as the
        // person's own step, asking them where it must.
        if let Some(address) = self.hands_the_press_to_the_app(&event) {
            let press = press.and_then(tilo_actions::remote::press_points::take);
            self.invoke_action(address, None, press);
            return;
        }
        if crate::form::in_form(&event) {
            if let Some(edit) = self.form.as_mut().and_then(|form| form.edit(&event)) {
                self.out.push(edit);
            }
            return;
        }
        if let UiEvent::Fire(key, name, _, _) = &event
            && *name == crate::shell::BACK
            && self.detail.is_some()
            && self.built.as_ref().is_some_and(|built| built.key == *key)
        {
            self.out.push(ToApp::Back);
            return;
        }
        // A control pressed where a field declares its same key leads the person to the field, as
        // the key does: the window's Primary brings them to a list's entry to type the item,
        // instead of making one nobody typed.
        if let UiEvent::Press(key) | UiEvent::Fire(key, _, None, _) = &event
            && let Some(field) = self.press_leads_a_field(key)
        {
            self.focus_request = Some(field);
            return;
        }
        if matches!(event, UiEvent::Press(_) | UiEvent::Fire(..)) {
            self.note_begun_text(&event);
            // What the person typed into a field before this press goes to the app first, through
            // the same splice the app acks: the action the press runs reads the field as they left
            // it, even while the app has not run an earlier press the typing was held for.
            self.send_typed_before_press();
            // What the person held with the press goes before it, when it changed: the app reads
            // it as the press's `host.Press`.
            if self.held != self.held_sent {
                self.held_sent = self.held;
                self.out.push(ToApp::Held(self.held));
            }
            self.tell_press(press);
        }
        let message = match event {
            UiEvent::Press(key) => {
                let (level, key) = level_of(&key);
                ToApp::Fire {
                    level,
                    key,
                    event: "press".to_owned(),
                    value: None,
                    gesture: None,
                }
            }
            UiEvent::Fire(key, event, value, gesture) => {
                self.finish_entry(&key, &event);
                let (level, key) = level_of(&key);
                ToApp::Fire {
                    level,
                    key,
                    event,
                    value,
                    gesture,
                }
            }
            UiEvent::Edit(composed, text) => match self.edit(&composed, text) {
                Some(message) => message,
                None => return,
            },
            UiEvent::EditRich(composed, edits, gesture) => {
                match self.edited_rich(&composed, edits, gesture) {
                    Some(message) => message,
                    None => return,
                }
            }
            UiEvent::Toggle(key, checked) => {
                let (level, key) = level_of(&key);
                let Some(target) = self.target(level) else {
                    return;
                };
                ToApp::Toggle {
                    level,
                    target,
                    key,
                    checked,
                }
            }
            UiEvent::Open(resource) => ToApp::Open { resource },
            UiEvent::OpenReference(reference) => ToApp::OpenReference { reference },
            // Taken before the app's own events, for the host that presents the offset.
            UiEvent::Pan(..) => return,
        };
        self.tell(message);
    }

    /// The bound control `composed` now holds `text`: a splice of what it showed when it edits
    /// text, the new text when it edits another value (a number, a date).
    fn edit(&mut self, composed: &str, text: String) -> Option<ToApp> {
        self.ended_entries.remove(composed);
        if self.page_binding.draft.as_deref() == Some(composed) {
            self.page_binding.draft = None;
        }
        let held = Held::Text {
            base: self.texts.get(composed).cloned().unwrap_or_default(),
            now: text,
        };
        self.bound_text(composed, held, None)
    }

    fn edited_rich(
        &mut self,
        composed: &str,
        mut edits: wire::rich::RichEdits,
        gesture: Option<String>,
    ) -> Option<ToApp> {
        // A control that hands its whole value (a composer) is edited against what the window
        // last showed it; a rich-text editor hands the value it was shown itself.
        if edits.base.blocks.is_empty()
            && !edits.accepted
            && !edits.record
            && let Some(Value::Rich(before)) = self.bound.borrow().get(composed)
        {
            edits.base = before.clone();
        }
        let held = Held::Rich {
            base: edits.base,
            now: edits.now,
            record: edits.record,
            accepted: edits.accepted,
        };
        self.bound_text(composed, held, gesture)
    }

    /// The bound control `composed` now holds `held`: shown as the person left it, and sent, unless
    /// a press it was typed after has not run yet; then it waits, like every control that takes
    /// typing ([`Self::hold`]).
    fn bound_text(&mut self, composed: &str, held: Held, gesture: Option<String>) -> Option<ToApp> {
        let (level, key) = level_of(composed);
        // A control that edits no text (a number, a date) sends the value it now holds: how its
        // edits merge, as its component's description says. A control no component built holds text
        // when what it shows is text.
        let edits_text = matches!(held, Held::Rich { .. })
            || match self.reconciler.borrow().adapter().merge_of(composed) {
                Some(merge) => merge == tilo_ui_base::component::Merge::Splice,
                None => match self.bound.borrow().get(composed) {
                    Some(Value::Text(_)) | None => true,
                    Some(Value::Opt(held)) => {
                        matches!(held.as_deref(), Some(Value::Text(_)) | None)
                    }
                    Some(_) => false,
                },
            };
        if !edits_text {
            let Held::Text { now, .. } = held else {
                return None;
            };
            let target = self.target(level)?;
            return Some(ToApp::Edit {
                level,
                target,
                key,
                text: now,
                taken_at: None,
            });
        }
        let shown = match &held {
            Held::Text { now, .. } => Value::Text(now.clone()),
            Held::Rich { now, .. } => Value::Rich(now.clone()),
        };
        // Typing after a press the app has not run yet waits for it: the press may open something
        // else into the field the person types into. An edit that is one part of a gesture with a
        // press of its own (a picture pasted in, whose name the app records) does not wait: the
        // two changes are one step of the person's whether they land one before the other. Nor
        // does what they type after pointing into a field themselves: that field is in front of
        // them, not what the press opened, and the press they make next answers their words.
        if self.fired > self.took && gesture.is_none() && !self.pointed_into(composed) {
            self.hold(composed, level, held, shown);
            return None;
        }
        match held {
            Held::Text { base, now } => self.splice(composed, &base, now),
            Held::Rich {
                base,
                now,
                record,
                accepted,
            } => {
                let target = self.target(level)?;
                self.sent_edit(composed);
                self.bound
                    .borrow_mut()
                    .insert(composed.to_owned(), Value::Rich(now.clone()));
                Some(self.rich_edit(
                    (level, target, key),
                    wire::rich::RichEdits {
                        base,
                        now,
                        record,
                        accepted,
                    },
                    gesture,
                ))
            }
        }
    }

    /// Hold what the person typed in the bound control `composed` of `level` until the presses the
    /// app has not run yet did, showing `shown` meanwhile: what they typed goes where the keyboard
    /// would have been had the press run at once.
    fn hold(&mut self, composed: &str, level: Level, held: Held, shown: Value) {
        self.cancel_leave();
        let fired = self.fired;
        let target = self.target(level);
        let same_field =
            |typed: &Typed| typed.key.as_deref() == Some(composed) && typed.target == target;
        // The person moved on to another field meanwhile: what they typed before stays where they
        // typed it.
        if self
            .typed
            .back()
            .is_some_and(|typed| typed.after == fired && typed.key.is_some() && !same_field(typed))
            && let Some(typed) = self.typed.pop_back()
        {
            self.send_typed_now(typed);
        }
        if !self
            .typed
            .back()
            .is_some_and(|typed| typed.after == fired && same_field(typed))
        {
            let follows = self.pointed_after != Some(self.fired);
            self.typed.push_back(Typed {
                after: fired,
                key: Some(composed.to_owned()),
                target,
                follows,
                moved: false,
                waits_focus: false,
                held,
                sent: None,
                press: None,
            });
        } else if let Some(typed) = self.typed.back_mut() {
            // Every key after the first keeps what the control held before the person began: what
            // they typed is read from there.
            match (&mut typed.held, held) {
                (Held::Text { now, .. }, Held::Text { now: newer, .. }) => now.clone_from(&newer),
                (Held::Rich { now, .. }, Held::Rich { now: newer, .. }) => *now = newer,
                (part, newer) => *part = newer,
            }
        }
        // What the field shows is what the person typed, until the app takes it.
        if let Some(Held::Text { now, .. }) = self.typed.back().map(|typed| &typed.held) {
            self.texts.insert(composed.to_owned(), now.clone());
        }
        self.bound.borrow_mut().insert(composed.to_owned(), shown);
    }

    /// The view a person's press opened takes the keyboard in its first text field, and what they
    /// typed after the press, before it ran, goes there, as it would have had the press run at
    /// once. What they typed before the press, or into a field they put the keyboard in since, is
    /// that field's, of the resource it showed.
    fn focus_opened(&mut self) {
        // A question the press raised: its first text field takes the keyboard, and what was
        // typed after the press, before the question's field held it, is that field's text.
        if let Some(field) = self.form.as_ref().and_then(crate::form::Shown::first_field) {
            self.typed_into_form(&field);
            self.ask_focus(field);
            return;
        }
        // The page a press showed: the item opened after the window's own, or, for a window whose
        // page is its own (a tree beside what it shows), the first field of its content.
        let page = self
            .detail
            .as_ref()
            .and_then(|detail| first_bound_field(&detail.tree))
            .map(|field| (composed_key(Level::Detail, &field.key), Level::Detail));
        let (field, level) = if let Some(page) = page {
            page
        } else {
            let Some(root) = self.root.as_ref() else {
                return;
            };
            let Some(field) = content_nodes(&root.tree)
                .into_iter()
                .find_map(first_bound_field)
            else {
                return;
            };
            (field.key.clone(), Level::Root)
        };
        // What was typed with no field focused after the press the app just ran, not after a later
        // one.
        let took = self.took;
        let target = self.target(level);
        // What the field the keyboard goes to holds: a body's rich text typed into a title is
        // words, and the title takes words.
        let rich = self
            .built
            .as_ref()
            .and_then(|built| node_of_key(built, level_of(&field).1.as_str()))
            .is_some_and(|node| node.kind == crate::adapter::kind("RichInput"));
        // The fields the typing leaves show what the app has of them again, not the words that went
        // elsewhere.
        let mut left = Vec::new();
        for typed in &mut self.typed {
            if typed.after <= took && typed.follows && !typed.moved {
                if typed.key.is_some() {
                    // Only what the person typed moves, never what the field held before it, and a
                    // line break a body's text ends with does not move into a title.
                    let insert = match &typed.held {
                        Held::Text { base, now } => splice_between(base, now).2,
                        Held::Rich { base, now, .. } => {
                            splice_between(&rich_text_of(base), &rich_text_of(now)).2
                        }
                    };
                    let kept = insert.trim_end_matches('\n').to_owned();
                    typed.held = match &mut typed.held {
                        Held::Rich { now, .. } if rich => Held::Rich {
                            base: wire::rich::RichText::default(),
                            now: rich_spliced_at(now, 0, rich_text_of(now).len(), &kept),
                            record: false,
                            accepted: false,
                        },
                        _ => Held::Text {
                            base: String::new(),
                            now: kept,
                        },
                    };
                }
                // Its old value is no part of the field it goes to now: what it holds there is read
                // from that field.
                typed.sent = None;
                typed.moved = true;
                if let Some(old) = typed.key.replace(field.clone())
                    && old != field
                {
                    left.push(old);
                }
                typed.target.clone_from(&target);
            }
        }
        for key in left {
            self.show_bound_again(&key);
        }
        if level == Level::Root && self.detail.is_none() {
            self.page_focus = Some(field.clone());
            self.page_focus_tries = 0;
        }
        self.ask_focus(field);
    }

    /// What the person typed after the press the app just ran, before the question it raised
    /// held the keyboard, is the question's field `field`: it goes there at the field's end, after
    /// what the app drew in it.
    fn typed_into_form(&mut self, field: &str) {
        let base = self
            .form
            .as_ref()
            .and_then(|form| form.field_text(field))
            .unwrap_or_default();
        let took = self.took;
        let mut left = Vec::new();
        for typed in &mut self.typed {
            if typed.after <= took && typed.follows && !typed.moved {
                // Only what the person typed moves, never what the field held before it, and a
                // line break a body's text ends with does not move into a form's field.
                let insert = match &typed.held {
                    Held::Text { base, now } => splice_between(base, now).2,
                    Held::Rich { base, now, .. } => {
                        splice_between(&rich_text_of(base), &rich_text_of(now)).2
                    }
                };
                let kept = insert.trim_end_matches('\n');
                typed.held = Held::Text {
                    base: base.clone(),
                    now: format!("{base}{kept}"),
                };
                typed.sent = None;
                typed.moved = true;
                if let Some(old) = typed.key.replace(field.to_owned())
                    && old != field
                {
                    left.push(old);
                }
                // A field of a question belongs to no record: the message it goes out as names
                // the form, not a resource.
                typed.target = None;
            }
        }
        for key in left {
            self.show_bound_again(&key);
        }
    }

    /// Ask the app to put the keyboard in `field` (its key in the composed tree), and keep what the
    /// person types until it has it that field's ([`Self::hold_for_landing`]).
    fn ask_focus(&mut self, field: String) {
        self.landing = Some(field.clone());
        self.focus_request = Some(field);
    }

    /// What the person typed while the keyboard was on its way to the field a press opened goes
    /// there once the app took the window's request for it.
    fn release_landing(&mut self) -> bool {
        if self.landing.is_some() || !self.typed.iter().any(|typed| typed.waits_focus) {
            return false;
        }
        for typed in &mut self.typed {
            typed.waits_focus = false;
        }
        self.send_typed();
        true
    }

    /// Hold `text`, typed before what waits for the keyboard to land in `field` already, for that
    /// field: it goes in ahead of what was typed after it.
    fn hold_before_landing(&mut self, field: &str, text: &str) {
        let waiting = self
            .typed
            .iter_mut()
            .rev()
            .find(|typed| typed.waits_focus && typed.key.as_deref() == Some(field));
        let Some(typed) = waiting else {
            self.hold_for_landing(field, text);
            return;
        };
        match &mut typed.held {
            Held::Text { base, now } => now.insert_str(base.len(), text),
            Held::Rich { base, now, .. } => {
                *now = rich_spliced_at(now, rich_text_of(base).len(), 0, text);
            }
        }
    }

    /// Hold the text the person typed while the keyboard was on its way to `field`, the field a
    /// press opened, showing it there as they type: it goes when the keyboard arrives.
    fn hold_for_landing(&mut self, field: &str, text: &str) {
        self.cancel_leave();
        // A question's field holds no record: what is typed while the keyboard is on its way to it
        // is its text, and goes out as the field's own edit once it arrives.
        if self.form.as_ref().is_some_and(|form| form.has_field(field)) {
            self.hold_in_form(field, text);
            return;
        }
        let after = self.fired;
        let (level, _) = level_of(field);
        let target = self.target(level);
        if let Some(typed) = self
            .typed
            .back_mut()
            .filter(|typed| typed.waits_focus && typed.key.as_deref() == Some(field))
        {
            match &mut typed.held {
                Held::Text { now, .. } => now.push_str(text),
                Held::Rich { now, .. } => {
                    *now = rich_spliced_at(now, rich_text_of(now).len(), 0, text);
                }
            }
        } else {
            // What the app has for the field: the text the person's typing goes after, and what its
            // echo is measured against.
            let before = self.bound.borrow().get(field).cloned();
            let (held, shown) = match before {
                Some(Value::Rich(rich)) => (
                    Held::Rich {
                        now: rich_spliced_at(&rich, rich_text_of(&rich).len(), 0, text),
                        base: rich.clone(),
                        record: false,
                        accepted: false,
                    },
                    Value::Rich(rich),
                ),
                Some(Value::Text(base)) => (
                    Held::Text {
                        base: base.clone(),
                        now: format!("{base}{text}"),
                    },
                    Value::Text(base),
                ),
                _ => (
                    Held::Text {
                        base: String::new(),
                        now: text.to_owned(),
                    },
                    Value::Text(String::new()),
                ),
            };
            self.typed.push_back(Typed {
                after,
                key: Some(field.to_owned()),
                target,
                follows: true,
                moved: true,
                waits_focus: true,
                held,
                sent: Some(shown),
                press: None,
            });
        }
        // The field shows what the person typed, as it would had the keyboard arrived first.
        match self.typed.back().map(|typed| &typed.held) {
            Some(Held::Text { now, .. }) => {
                self.texts.insert(field.to_owned(), now.clone());
                self.bound
                    .borrow_mut()
                    .insert(field.to_owned(), Value::Text(now.clone()));
            }
            Some(Held::Rich { now, .. }) => {
                self.bound
                    .borrow_mut()
                    .insert(field.to_owned(), Value::Rich(now.clone()));
            }
            None => {}
        }
        self.refresh_bound();
    }

    /// [`Self::hold_for_landing`] for a question's field: the app drew what the field holds, and the
    /// person's typing goes after it, shown in the field until the app reads it.
    fn hold_in_form(&mut self, field: &str, text: &str) {
        let after = self.fired;
        if let Some(typed) = self
            .typed
            .back_mut()
            .filter(|typed| typed.waits_focus && typed.key.as_deref() == Some(field))
        {
            match &mut typed.held {
                Held::Text { now, .. } => now.push_str(text),
                Held::Rich { now, .. } => {
                    *now = rich_spliced_at(now, rich_text_of(now).len(), 0, text);
                }
            }
        } else {
            // What the app has for the field: the text the person's typing goes after, and what an
            // answer it wrote before reading these letters is measured against.
            let before = self
                .form
                .as_ref()
                .and_then(|form| form.shown_text(field))
                .unwrap_or_default();
            self.typed.push_back(Typed {
                after,
                key: Some(field.to_owned()),
                target: None,
                follows: true,
                moved: true,
                waits_focus: true,
                held: Held::Text {
                    base: before.clone(),
                    now: format!("{before}{text}"),
                },
                sent: Some(Value::Text(before)),
                press: None,
            });
        }
        let Some(now) = self.typed.back().map(|typed| match &typed.held {
            Held::Text { now, .. } => now.clone(),
            Held::Rich { now, .. } => rich_text_of(now),
        }) else {
            return;
        };
        if let Some(form) = self.form.as_mut() {
            form.note_typing(field, &now);
        }
        // The field shows what the person typed, as it would had the keyboard arrived first.
        self.reconciler.borrow().set_text(field, &now);
    }

    /// Whether the person pointed into `field` since the last press: they put the keyboard there
    /// with a click or a touch, and it is still there, so what they type is in front of them, that
    /// field's, never what the press opens. A key or a press that moved the keyboard into the
    /// field does not count: what they type there belongs to the press they typed it after.
    fn pointed_into(&self, field: &str) -> bool {
        self.pointed_after == Some(self.fired) && self.focused_field().as_deref() == Some(field)
    }

    fn cancel_launch(&mut self) {
        if matches!(self.launch, LaunchTyping::Pending(_)) {
            self.launch = LaunchTyping::Cancelled;
        }
    }

    /// Recheck the record and the live editor after the shell's queue drains.
    /// The original event must reach the editor itself, before the next key.
    fn focus_launch_field(&mut self, launch: &LaunchField) -> bool {
        use tilo_ui_controls::widget::{TextInput, TextInputKind};
        if self.root.as_ref().and_then(launch_field).as_ref() != Some(launch)
            || launch.app != self.app_id
            || !matches!(self.bound.borrow().get(&launch.key), Some(Value::Text(value)) if value.is_empty())
            || !visible_editor(self.body.as_ref(), &launch.key, self.body.get_rect())
        {
            return false;
        }
        let Some(input) = tilo_ui_base::widget::find_test_id_mut(self.body.as_mut(), &launch.key)
            .and_then(tilo_ui_base::widget::find_mut::<TextInput>)
        else {
            return false;
        };
        if !input.is_focusable()
            || input.is_disabled()
            || input.is_read_only()
            || input.is_secret()
            || input.kind() != TextInputKind::Prose
            || !input.value().is_empty()
        {
            return false;
        }
        input.set_focus(true);
        self.ask_focus(launch.key.clone());
        true
    }

    /// Hold `event` when it types text for the field the keyboard is on its way to, which a press
    /// opened: the field shows it at once, and it goes to the app once the keyboard lands. Whether
    /// it was held.
    fn hold_typing(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        modifiers: ui::winit::keyboard::ModifiersState,
    ) -> bool {
        let ui::winit::event::WindowEvent::KeyboardInput { event: key, .. } = event else {
            return false;
        };
        if key.state != ui::winit::event::ElementState::Pressed {
            return false;
        }
        // A direct press, navigation or command ends the queued launch burst.
        let waited = tilo_ui_base::interaction::input_waited();
        if !waited || modifiers.control_key() || modifiers.super_key() || key.text.is_none() {
            self.launch = LaunchTyping::Inactive;
        }
        let Some(text) = key
            .text
            .as_deref()
            .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
        else {
            return false;
        };
        // A press the window's controls reported since the last event counts: the key may follow it
        // in the same frame.
        self.take_events();
        if matches!(self.launch, LaunchTyping::Cancelled) {
            return true;
        }
        // The keyboard is on its way to the field a press opened: what the person types meanwhile
        // is that field's, never the one the keyboard is leaving.
        if let Some(field) = self.landing.clone().or_else(|| self.focus_asked.clone())
            && self.focused_control().as_deref() != Some(field.as_str())
        {
            self.hold_for_landing(&field, text);
            return true;
        }
        // Letters typed for the field a press the app has not answered opens wait in the
        // window's queue for it ([`Self::keeps_for_answer`]). Its answer put the keyboard nowhere
        // (nothing has it, the person did not point since): what they typed for it goes to the
        // field the keyboard reaches next, in the order they typed it, unless they point first or
        // it waits longer than an app may leave a press unanswered. A key the view declares is
        // its own press.
        if waited
            && self.keeps_typing_ahead()
            && self.pointed_after != Some(self.fired)
            && self.focused_control().is_none()
            && !takes_typing(self.body.as_ref())
            && self.declared_shortcut(event, modifiers).is_none()
        {
            if !self.first_view_over
                && self.pointed_after.is_none()
                && self.form.is_none()
                && self.detail.is_none()
                && self.typed.is_empty()
                && matches!(self.launch, LaunchTyping::Pending(_))
            {
                // A selected page with no unambiguous editor cannot leave letters
                // for a later focus: that same key may then edit a different item.
                if let LaunchTyping::Pending(Some(launch)) =
                    std::mem::replace(&mut self.launch, LaunchTyping::Cancelled)
                    && self.focus_launch_field(&launch)
                {
                    self.launch = LaunchTyping::Pending(Some(launch));
                    return false;
                }
                return true;
            }
            // The press this typing waits for is the person's newest: a desktop hand-over since
            // opens nothing they typed for, and is no answer to wait on.
            self.cancel_leave();
            let fired = self.person_press.unwrap_or(0);
            let press = tilo_ui_base::press::current();
            match self
                .typed
                .back_mut()
                .filter(|typed| typed.after == fired && typed.key.is_none() && typed.press == press)
            {
                Some(typed) => match &mut typed.held {
                    Held::Text { now, .. } => now.push_str(text),
                    Held::Rich { now, .. } => {
                        *now = rich_spliced_at(now, rich_text_of(now).len(), 0, text);
                    }
                },
                None => self.typed.push_back(Typed {
                    after: fired,
                    key: None,
                    target: None,
                    follows: true,
                    moved: false,
                    waits_focus: false,
                    held: Held::Text {
                        base: String::new(),
                        now: text.to_owned(),
                    },
                    sent: None,
                    press,
                }),
            }
            self.kept_since
                .get_or_insert_with(tilo_process_services::time::now);
            return true;
        }
        false
    }

    /// Enter in a field of one line that submits nothing moves the keyboard on to the next field of
    /// its view, as native Notes goes from a note's title to its body. A field with `submit` keeps
    /// Enter: it submits. Whether it moved.
    fn enter_moves_on(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        modifiers: ui::winit::keyboard::ModifiersState,
    ) -> bool {
        use ui::winit::keyboard::{Key, NamedKey};
        let ui::winit::event::WindowEvent::KeyboardInput { event: key, .. } = event else {
            return false;
        };
        if key.state != ui::winit::event::ElementState::Pressed
            || key.logical_key != Key::Named(NamedKey::Enter)
            || self.keys.composing
            || modifiers.shift_key()
            || modifiers.control_key()
            || modifiers.alt_key()
            || modifiers.super_key()
        {
            return false;
        }
        let Some(next) = self
            .focused_field()
            .zip(self.built.as_ref())
            .and_then(|(field, built)| field_after_enter(built, &field))
        else {
            return false;
        };
        // The window's own request, taken once its tree is laid out again.
        self.ask_focus(next);
        self.structure_dirty = true;
        true
    }

    /// The press the app declared for `event` (`key: "Ctrl+Enter"`, `key: "e"`) in this window,
    /// when no text field the keyboard is in uses it: see [`Press`]. A paste, or a key an input
    /// method is composing, is no press of an app's.
    fn declared_shortcut(
        &self,
        event: &ui::winit::event::WindowEvent,
        modifiers: ui::winit::keyboard::ModifiersState,
    ) -> Option<Press> {
        if self.keys.composing {
            return None;
        }
        let ui::winit::event::WindowEvent::KeyboardInput { event: key, .. } = event else {
            return None;
        };
        if key.state != ui::winit::event::ElementState::Pressed || key.repeat {
            return None;
        }
        if key
            .text
            .as_ref()
            .is_some_and(|text| text.chars().count() > 1)
        {
            return None;
        }
        let pressed = tilo_ui_base::platform::Shortcut::pressed(
            &key.logical_key,
            modifiers,
            tilo_ui_base::platform::PlatformConventions::default(),
        )?;
        self.press_where(&pressed)
    }

    /// Where a press of `pressed` leads in the window: the field it brings the person to, the field
    /// that carries it out (the keyboard is already there), or the control that runs it — on the
    /// item the keyboard is on first, then what that is in, then the window. A key is a binding to
    /// an action: the control that declares it runs it with the arguments the view bound, and a
    /// chord no control declares runs the action the window offers on the resource it shows, by its
    /// address, as the palette runs it. The person's own chords are the session's: it claims them
    /// before a window sees the press.
    ///
    /// A command the person moved to other keys (`settings.shortcuts` `rebind-command`) is
    /// pressed on those, as the app declared it, and the keys the app gave it are no longer its.
    /// The keys the app declared its action `action` on.
    fn declared_keys(&self, action: &str) -> Option<String> {
        self.offered
            .offered()
            .find(|(_, offered)| offered.id == action)
            .and_then(|(_, offered)| offered.state.shortcut.clone())
    }

    /// The app's commands the person moved, as the window's palette shows them.
    pub(crate) fn moved_now(&self) -> Vec<(String, Option<String>)> {
        self.moved.now(&self.app_id)
    }

    fn press_where(&self, pressed: &tilo_ui_base::platform::Shortcut) -> Option<Press> {
        match self
            .moved
            .press(&self.app_id, pressed, |action| self.declared_keys(action))
        {
            moved::MovedPress::Unmoved => self.press_as_declared(pressed),
            moved::MovedPress::To(declared) => self.press_as_declared(&declared),
            moved::MovedPress::Off => None,
        }
    }

    /// Where a press of `pressed` leads, as the app declared its keys.
    fn press_as_declared(&self, pressed: &tilo_ui_base::platform::Shortcut) -> Option<Press> {
        let built = self.built.as_ref()?;
        let focused = self.focused_control();
        if let Some(press) = field_press(built, focused.as_deref(), pressed) {
            return Some(press);
        }
        if let Some(found) = shortcut_action_where(built, focused.as_deref(), pressed) {
            return Some(Press::Run(found.0, found.1, found.2));
        }
        self.listed_action(pressed).map(Press::RunAction)
    }

    /// The press the field the keyboard is in takes as its own: Enter, which a field of one line
    /// that submits commits what it holds with.
    fn enter_press(&mut self, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let enter = tilo_ui_base::synthetic_input::named_key(ui::winit::keyboard::NamedKey::Enter);
        self.body.handle_event(&enter, ctx);
    }

    /// The field a press on the control `key` leads the person to: one whose declared key is the
    /// shortcut that control names, when there is one. See [`focus_field`].
    fn press_leads_a_field(&self, key: &str) -> Option<String> {
        let built = self.built.as_ref()?;
        let declared = shortcut_declared(built, key)?;
        focus_field(built, &declared).map(|field| field.key.clone())
    }

    /// Send what the person typed after each press the app ran since, into the view a press opened
    /// for them when `opened` (its first field takes the keyboard).
    fn send_typed_into(&mut self, opened: bool) {
        if opened {
            self.focus_opened();
        }
        self.send_typed();
    }

    fn send_typed(&mut self) {
        let mut sent = false;
        let mut kept = std::collections::VecDeque::new();
        while let Some(typed) = self.typed.pop_front() {
            // Its press has not run yet, or the field a press opened has not taken the keyboard:
            // what the person typed waits for it.
            if typed.after > self.took || (typed.waits_focus && self.landing.is_some()) {
                kept.push_back(typed);
                continue;
            }
            // Letters kept for the field the app's answer puts the keyboard in go only there (the
            // field a press opened, or the one the answer asks for): a field the keyboard is in
            // otherwise is no answer's, and may be one the person chose.
            if typed.key.is_none() && self.landing.is_none() {
                kept.push_back(typed);
                continue;
            }
            self.send_typed_now(typed);
            sent = true;
        }
        self.typed = kept;
        if sent {
            self.refresh_bound();
        }
    }

    /// Send what the person typed into a field before the press now being taken, before the press
    /// itself, so the action it runs reads the field as they left it: the words go through the same
    /// splice the app acks as any other. Typing into a field the window draws goes too, even while
    /// the app has not answered the window's request for the keyboard to go there: the person typed
    /// into the field in front of them, and the press reads what it shows. Typing meant for a field
    /// no view of the app has shown yet still waits for the press that opens it, and typing whose
    /// field the window does not know yet is left to the press that places it.
    fn send_typed_before_press(&mut self) {
        if self.typed.is_empty() {
            return;
        }
        let mut typed = std::mem::take(&mut self.typed);
        let mut kept = std::collections::VecDeque::new();
        while let Some(entry) = typed.pop_front() {
            let send = entry
                .key
                .as_deref()
                .is_some_and(|key| !entry.waits_focus || self.field_drawn(key));
            if send {
                self.send_typed_now(entry);
            } else {
                kept.push_back(entry);
            }
        }
        self.typed = kept;
        self.refresh_bound();
    }

    /// Whether the window draws the field `field` (its key in the composed tree): the app has
    /// shown it, so an edit of it is one the app can apply now.
    fn field_drawn(&self, field: &str) -> bool {
        self.built
            .as_ref()
            .is_some_and(|built| node_of_key(built, level_of(field).1.as_str()).is_some())
    }

    /// Send what the person typed while a press was running into the field it went into, against
    /// what the field shows now: what they typed keeps its place from the field's end. Typed while
    /// no field had the keyboard: it goes to the field the press opened, the keyboard on its way
    /// there; with none, the window says it went nowhere.
    fn send_typed_now(&mut self, mut typed: Typed) {
        if typed.key.is_none() {
            // The field the press showed takes it: the page beside a list, or the page after the
            // window's own, named while the keyboard goes there.
            let Some(field) = self.landing.clone() else {
                self.say_unplaced(&typed);
                return;
            };
            typed.sent = self.bound.borrow().get(&field).cloned();
            typed.target = self.field_target_for(&field, Some(typed.after));
            typed.key = Some(field);
        }
        let Some(key) = typed.key else {
            return;
        };
        // A question's field: what the person typed while the keyboard was on its way is its
        // text, sent as the edit the field would report had it arrived first.
        if key.starts_with(crate::form::KEY) {
            let text = match &typed.held {
                Held::Text { now, .. } => now.clone(),
                Held::Rich { now, .. } => rich_text_of(now),
            };
            if let Some(form) = self.form.as_mut()
                && let Some(message) = form.edit(&UiEvent::Edit(key, text))
            {
                self.out.push(message);
            }
            return;
        }
        // What the field shows now, when the window did not hold what the person typed: their
        // typing is no part of what the app has of it.
        if typed.moved && typed.sent.is_none() {
            typed.sent = self.bound.borrow().get(&key).cloned();
        }
        let (level, field) = level_of(&key);
        // A notebook reuses one title field for every page. A search or
        // agent can bring another page forward before the press receipt
        // arrives. Only update the visible field if it still shows the
        // page the press opened. Otherwise use the offscreen edit path.
        let page = self.page_field(&key);
        let target = self.field_target(&key);
        if page {
            typed.target = self
                .shows_by_press
                .get(&typed.after)
                .cloned()
                .or_else(|| target.clone());
        }
        let still_shown = typed.target.is_none() || typed.target == target;
        // What the field shows now: what the app sent for it since, or what it showed when the
        // person began typing (the window showed their typing meanwhile, which is no part of what
        // it shows now).
        let shown = match typed.sent.take() {
            Some(sent) if !page => sent,
            _ => match &typed.held {
                Held::Text { base, .. } => Value::Text(base.clone()),
                Held::Rich { base, .. } => Value::Rich(base.clone()),
            },
        };
        if still_shown && let Some(target) = target {
            self.send_typed_into_field(&key, level, field, target, &typed.held, &shown);
            return;
        }
        // The level moved on to another resource: what they typed goes to the one it was typed into,
        // and the field the level shows now keeps what it shows.
        let Some(target) = typed.target else {
            return;
        };
        if page
            && !self.awaiting_edits.contains(&key)
            && !self
                .typed
                .iter()
                .any(|later| later.key.as_ref() == Some(&key))
        {
            self.show_bound_again(&key);
        }
        let message = self.typed_elsewhere(&key, level, field, target, &typed.held, &shown);
        if let ToApp::EditRich {
            level,
            target,
            key: field,
            edits,
            ..
        } = &message
        {
            self.counted(&key);
            self.rich_sent
                .insert((*level, target.clone(), field.clone()), edits.now.clone());
        }
        self.out.push(message);
    }

    /// `text` as the whole of the field `field` of the record a `begin` made, whose control is
    /// `key` in the composed tree: the edit that sets the record's field to it.
    fn whole_text(
        &mut self,
        key: &str,
        level: Level,
        field: String,
        target: ResourceRef,
        text: String,
    ) -> ToApp {
        self.counted(key);
        self.bound
            .borrow_mut()
            .insert(key.to_owned(), Value::Text(text.clone()));
        self.texts.insert(key.to_owned(), text.clone());
        ToApp::Edit {
            level,
            target,
            key: field,
            text,
            taken_at: None,
        }
    }

    /// Send what the person typed in `key` of `level` into the field the level shows now (`target`),
    /// against what it shows (`shown`).
    fn send_typed_into_field(
        &mut self,
        key: &str,
        level: Level,
        field: String,
        target: ResourceRef,
        held: &Held,
        shown: &Value,
    ) {
        // The field the app grew again for the record a `begin` made is a new control, and what
        // the person typed into the one before it is the record's already: the words typed on
        // are joined to them, as the record's whole text, when no press moved the person since.
        if !self.began.contains(key)
            && let Some((at, begun, pointed)) = self.begun.clone()
            && at == level
            && pointed == self.pointed_after
            && let Held::Text { base, now } = held
            && base.is_empty()
            && !now.is_empty()
        {
            self.begun = None;
            let edit = self.whole_text(key, level, field, target, format!("{begun}{now}"));
            self.out.push(edit);
            return;
        }
        if self.began.contains(key)
            && let Held::Text { now, .. } = held
        {
            let edit = self.whole_text(key, level, field, target, now.clone());
            self.out.push(edit);
            return;
        }
        // What a rich editor holds is the whole of what the person made of it: its paragraphs'
        // kinds, their marks and its words. It goes on as the value it is, base and now, never as
        // a splice of its words: a paragraph they split in two, a heading they set or a run they
        // bolded while the press before it was still running would be lost in a splice. A text
        // held over a rich field is spliced into it below, where the words are all the person
        // made.
        match held {
            Held::Rich {
                base,
                now,
                record,
                accepted,
            } => {
                self.sent_edit(key);
                self.bound
                    .borrow_mut()
                    .insert(key.to_owned(), Value::Rich(now.clone()));
                let edit = self.rich_edit(
                    (level, target, field),
                    wire::rich::RichEdits {
                        base: base.clone(),
                        now: now.clone(),
                        record: *record,
                        accepted: *accepted,
                    },
                    None,
                );
                self.out.push(edit);
            }
            Held::Text { now, .. } => {
                let (show_at, delete, insert) = Self::place_of(held, shown);
                match shown {
                    Value::Rich(before) => {
                        let rich = rich_spliced_at(before, show_at, delete, &insert);
                        self.sent_edit(key);
                        self.bound
                            .borrow_mut()
                            .insert(key.to_owned(), Value::Rich(rich.clone()));
                        let edit = self.rich_edit(
                            (level, target, field),
                            wire::rich::RichEdits {
                                base: before.clone(),
                                now: rich,
                                record: false,
                                accepted: false,
                            },
                            None,
                        );
                        self.out.push(edit);
                    }
                    Value::Text(before) => {
                        let text =
                            splice_text(before, (show_at, show_at.saturating_add(delete)), &insert);
                        // Nothing of what they typed is left to make: the field shows it already.
                        if text == *before {
                            return;
                        }
                        if let Some(message) = self.splice(key, before, text) {
                            self.out.push(message);
                        }
                    }
                    _ => self.out.push(ToApp::Edit {
                        level,
                        target,
                        key: field,
                        text: now.clone(),
                        taken_at: None,
                    }),
                }
            }
        }
    }

    /// What the person typed, where it goes in what the field shows now: their edit of what the
    /// field showed when they began (`held`'s base), rebased over the app's edit of that same
    /// text to what it sent since (`shown`), as a splice of the shown text.
    fn place_of(held: &Held, shown: &Value) -> (usize, usize, String) {
        let (base_text, now_text) = held.texts();
        let shown = match shown {
            Value::Text(text) => text.clone(),
            Value::Rich(rich) => rich_text_of(rich),
            _ => base_text.clone(),
        };
        rebase_splice(
            splice_between(&base_text, &now_text),
            splice_between(&base_text, &shown),
        )
    }

    /// What the person typed into the field of a resource the level left: an edit of the resource
    /// they typed into.
    fn typed_elsewhere(
        &self,
        key: &str,
        level: Level,
        field: String,
        target: ResourceRef,
        held: &Held,
        shown: &Value,
    ) -> ToApp {
        // A rich editor's own value is what goes to the resource it was typed into: its kinds,
        // its marks and its words as the person left them, base and now, never a splice.
        let (show_at, delete, insert) = Self::place_of(held, shown);
        match (held, shown) {
            (
                Held::Rich {
                    base,
                    now,
                    record,
                    accepted,
                },
                _,
            ) => ToApp::EditRich {
                level,
                target,
                key: field,
                edits: wire::rich::RichEdits {
                    base: base.clone(),
                    now: now.clone(),
                    record: *record,
                    accepted: *accepted,
                },
                gesture: None,
                taken_at: None,
            },
            (Held::Text { .. }, Value::Rich(before)) => ToApp::EditRich {
                level,
                target,
                key: field,
                edits: wire::rich::RichEdits {
                    base: before.clone(),
                    now: rich_spliced_at(before, show_at, delete, &insert),
                    record: false,
                    accepted: false,
                },
                gesture: None,
                taken_at: None,
            },
            (Held::Text { .. }, _) => {
                let before = match shown {
                    Value::Text(text) => text.clone(),
                    _ => String::new(),
                };
                let typed_text =
                    splice_text(&before, (show_at, show_at.saturating_add(delete)), &insert);
                let (at, delete, insert) = splice_between(&before, &typed_text);
                ToApp::Splice {
                    level,
                    target,
                    key: field,
                    seq: self.seqs.get(key).copied().unwrap_or_default(),
                    at: u32::try_from(at).unwrap_or(u32::MAX),
                    delete: u32::try_from(delete).unwrap_or(u32::MAX),
                    insert,
                    shown: before,
                    taken_at: None,
                }
            }
        }
    }

    /// The key press this window handles answered the control `key`: its place in the window is
    /// where a question the call it makes raises stands. A control not laid out says nothing.
    fn note_key_control(&self, key: Option<&str>) {
        if let Some(rect) = key.and_then(|key| rect_of(self.body.as_ref(), key)) {
            tilo_ui_base::press::note_control(rect);
        }
    }

    fn focused_control(&self) -> Option<String> {
        fn focused(widget: &dyn Widget) -> Option<String> {
            if widget.is_focused()
                && let Some(id) = widget.test_id()
            {
                return Some(id.to_owned());
            }
            widget.children().into_iter().find_map(focused)
        }
        focused(self.body.as_ref())
    }

    fn focused_field(&self) -> Option<String> {
        let field = self.focused_control()?;
        matches!(
            self.bound.borrow().get(&field),
            Some(Value::Text(_) | Value::Rich(_))
        )
        .then_some(field)
    }

    /// Whether the keyboard is in a field that takes typing: a text field's keys are its own until
    /// it says it does not use one.
    fn typing(&self) -> bool {
        takes_typing(self.body.as_ref())
    }

    /// The splice of the bound text control `composed` from `before` to `text`, which it now shows.
    fn splice(&mut self, composed: &str, before: &str, text: String) -> Option<ToApp> {
        let (level, key) = level_of(composed);
        // Of the resource the field belongs to: the app applies it there, whatever the level shows
        // by the time it takes it.
        let target = self.field_target(composed)?;
        // A field whose first change made the record it edits takes the words typed as that
        // record's text as a whole: against a splice of text the app has not sent back, the first
        // letter would land twice or the rest of the burst at its start.
        if self.began.contains(composed) {
            return Some(self.whole_text(composed, level, key, target, text));
        }
        let (at, delete, insert) = splice_between(before, &text);
        let seq = self.sent_edit(composed);
        // What the field shows is what the person typed, whatever the window shows it again from
        // before the app takes it.
        self.bound
            .borrow_mut()
            .insert(composed.to_owned(), Value::Text(text.clone()));
        self.texts.insert(composed.to_owned(), text);
        Some(ToApp::Splice {
            level,
            target,
            key,
            seq,
            at: u32::try_from(at).unwrap_or(u32::MAX),
            delete: u32::try_from(delete).unwrap_or(u32::MAX),
            insert,
            shown: before.to_owned(),
            taken_at: None,
        })
    }

    /// The gesture `edits` of the rich-text field `field` (its level, resource and key), as it goes
    /// to the app: the words of one paragraph spliced when it goes on from the value the window
    /// last sent of the field, so a key costs what it changed rather than the paragraph it
    /// changed; else the gesture whole, which the app holds as the field's value from then on.
    fn rich_edit(
        &mut self,
        (level, target, key): (Level, ResourceRef, String),
        edits: wire::rich::RichEdits,
        gesture: Option<String>,
    ) -> ToApp {
        let field = (level, target, key);
        let spliced = self
            .rich_sent
            .get(&field)
            .is_some_and(|sent| *sent == edits.base)
            .then(|| paragraph_splice(&edits.base, &edits.now))
            .flatten();
        let (level, target, key) = field.clone();
        let wire::rich::RichEdits {
            base,
            now,
            record,
            accepted,
        } = edits;
        let message = match spliced {
            Some((block, splice, marks)) => ToApp::SpliceRich {
                level,
                target,
                key,
                block: u32::try_from(block).unwrap_or(u32::MAX),
                at: u32::try_from(splice.at).unwrap_or(u32::MAX),
                delete: u32::try_from(splice.delete).unwrap_or(u32::MAX),
                insert: splice.insert,
                marks,
                record,
                accepted,
                gesture,
                taken_at: None,
            },
            None => ToApp::EditRich {
                level,
                target,
                key,
                edits: wire::rich::RichEdits {
                    base,
                    now: now.clone(),
                    record,
                    accepted,
                },
                gesture,
                taken_at: None,
            },
        };
        self.rich_sent.insert(field, now);
        message
    }

    /// Only edits to fields still on screen receive a numbered Bound reply.
    fn sent_edit(&mut self, composed: &str) -> u64 {
        self.cancel_leave();
        if self.awaiting_edits.is_empty() && self.app_saved {
            self.say_save(ui::SaveState::Saving);
        }
        self.awaiting_edits.insert(composed.to_owned());
        self.counted(composed)
    }

    /// The window's count of the edits it has sent of the bound control `composed`, given the
    /// edit it sends now: a rich text's value is counted as a splice is, so a value the app sent
    /// before it took the words the person typed after them never becomes the base they are
    /// placed against.
    fn counted(&mut self, composed: &str) -> u64 {
        let sent = self.seqs.entry(composed.to_owned()).or_default();
        *sent = sent.saturating_add(1);
        *sent
    }

    fn target(&self, level: Level) -> Option<ResourceRef> {
        match level {
            Level::Root => self.root.as_ref(),
            Level::Detail => self.detail.as_ref(),
        }
        .map(|view| view.target.clone())
    }

    /// A view that declares `protect capture` or a private browser page keeps the entire
    /// window out of captures and streams, from the first frame that could show it.
    #[must_use]
    pub fn capture_protected(&self) -> bool {
        self.page
            .borrow()
            .as_ref()
            .is_some_and(tilo_page_engine::PageSession::withholds_captures)
            || [self.root.as_ref(), self.detail.as_ref()]
                .into_iter()
                .flatten()
                .any(|view| view.capture_protected)
    }

    #[must_use]
    pub fn composed(&self) -> Option<&UiNode> {
        self.built.as_ref()
    }

    #[must_use]
    pub fn root_tree(&self) -> Option<UiNode> {
        self.root
            .as_ref()
            .map(|view| crate::reconcile::normalize(&view.tree))
    }

    #[must_use]
    pub fn detail_tree(&self) -> Option<UiNode> {
        self.detail
            .as_ref()
            .map(|view| crate::reconcile::normalize(&view.tree))
    }

    #[must_use]
    pub fn detail_target(&self) -> Option<&ResourceRef> {
        self.detail.as_ref().map(|view| &view.target)
    }

    #[must_use]
    pub fn root_target(&self) -> Option<&ResourceRef> {
        self.root.as_ref().map(|view| &view.target)
    }

    #[must_use]
    pub fn lists(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.rows.borrow().keys().cloned().collect();
        keys.sort();
        keys
    }

    #[must_use]
    pub fn rows_of(&self, key: &str) -> Option<Rc<RefCell<RemoteRows>>> {
        self.rows.borrow().get(key).cloned()
    }

    #[must_use]
    pub fn bound_value(&self, key: &str) -> Option<Value> {
        self.bound.borrow().get(key).cloned()
    }

    #[must_use]
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    #[must_use]
    pub fn broken_components(&self) -> Vec<String> {
        self.reconciler.borrow().broken()
    }

    #[must_use]
    pub fn asks(&self) -> Option<&wire::Ask> {
        self.ask.as_ref()
    }

    pub fn answer(&self, answer: Answer) {
        self.answers.borrow_mut().push(answer);
    }

    /// Send the app what the person asked of the workspace's emoji (a picture they chose at the
    /// picker's Add tile), which it calls the record's own actions for, under the press they were
    /// asked with. Whether there was any.
    fn send_emoji_asks(&mut self) -> bool {
        let asks = self
            .emoji
            .as_ref()
            .map(|emoji| emoji.take_asks())
            .unwrap_or_default();
        let any = !asks.is_empty();
        if any {
            let press = self.events.press();
            self.tell_press(press);
        }
        self.out.extend(asks.into_iter().map(|ask| match ask {
            ui::sent_emoji::EmojiAsk::Add {
                name,
                after_file,
                picture,
            } => ToApp::AddEmoji {
                name,
                after_file,
                picture,
            },
            ui::sent_emoji::EmojiAsk::Remove { name } => ToApp::RemoveEmoji { name },
        }));
        any
    }

    /// Tell the app `message` with the next batch: what the embedder knows that the app does not,
    /// such as the names of the workspace's members.
    pub fn tell(&mut self, message: ToApp) {
        // The peer counts every Fire, including search and closing search.
        if matches!(message, ToApp::Fire { .. }) {
            self.count_press();
        }
        self.out.push(message);
    }

    /// Report what a person did: an event of a control of the composed shell, by its key there.
    pub fn act(&self, event: UiEvent) {
        self.events.push(event);
    }

    #[must_use]
    pub fn shell_ref(&self) -> Option<&NavShell> {
        self.body
            .children()
            .into_iter()
            .next()?
            .as_any()?
            .downcast_ref::<Pane>()?
            .content()
            .as_any()?
            .downcast_ref::<NavShell>()
    }

    pub fn shell_mut(&mut self) -> Option<&mut NavShell> {
        self.shell()
    }
}

enum LaunchTyping {
    Inactive,
    /// The initial selection. None means it had no unique document editor.
    Pending(Option<LaunchField>),
    /// Reject the rest of this burst until the next direct input.
    Cancelled,
}

#[derive(PartialEq)]
struct LaunchField {
    root: ResourceRef,
    app: String,
    key: String,
    record: String,
    property: String,
}

/// Follow the same first-field and Enter order as a page opened by a press.
/// A standalone input or a form is not a document heading followed by its body.
fn launch_field(view: &View) -> Option<LaunchField> {
    fn editors(node: &UiNode) -> usize {
        usize::from(node.kind == crate::adapter::kind("TextInput"))
            .saturating_add(node.children.iter().map(editors).sum::<usize>())
    }
    let tree = &view.tree;
    let selected = page::shown_item_of(tree)?;
    let content = content_nodes(tree);
    if content.iter().map(|node| editors(node)).sum::<usize>() != 1 {
        return None;
    }
    let field = content.into_iter().find_map(first_bound_field)?;
    let (record, property) = field.binding.as_ref()?.field()?;
    let (app, id) = record.strip_prefix("tl:")?.split_once(':')?;
    let next = field_after_enter(tree, &field.key)?;
    let body = node_at(tree, &next)?;
    if view.capture_protected
        || selected != id
        || body.kind != crate::adapter::kind("BlockEditor")
        || body.binding.as_ref()?.field()?.0 != record
    {
        return None;
    }
    Some(LaunchField {
        root: view.target.clone(),
        app: app.to_owned(),
        key: field.key.clone(),
        record: record.to_owned(),
        property: property.to_owned(),
    })
}

fn visible_editor(widget: &dyn Widget, key: &str, clip: ui::kurbo::Rect) -> bool {
    if widget.accessibility_hidden() {
        return false;
    }
    if widget.test_id() == Some(key) {
        let visible = clip.intersect(widget.get_rect());
        return visible.width() > 0.0 && visible.height() > 0.0;
    }
    let clip = widget
        .child_clip_rect()
        .map_or(clip, |rect| clip.intersect(rect));
    widget
        .children()
        .into_iter()
        .any(|child| visible_editor(child, key, clip))
}

fn first_bound_field(node: &UiNode) -> Option<&UiNode> {
    if node.binding.is_some()
        && (node.kind == crate::adapter::kind("TextInput")
            || node.kind == crate::adapter::kind("RichInput")
            || (node.kind == crate::adapter::kind("CodeEditor")
                && !matches!(node.props.get("read_only"), Some(Value::Bool(true)))))
    {
        return Some(node);
    }
    node.children.iter().find_map(first_bound_field)
}

/// Whether `event` is a key going down: a press the person made with the keyboard.
fn is_key_press(event: &ui::winit::event::WindowEvent) -> bool {
    matches!(
        event,
        ui::winit::event::WindowEvent::KeyboardInput { event: key, .. }
            if key.state == ui::winit::event::ElementState::Pressed && !key.repeat
    )
}

/// The node whose own shell or children `patch` changes, by path from the root's children down:
/// `None` for a patch that replaces the root.
pub(crate) fn changed_at(patch: &wire::Patch) -> Option<&[String]> {
    match patch {
        wire::Patch::SetRoot(_) => None,
        wire::Patch::Insert { parent, .. }
        | wire::Patch::Remove { parent, .. }
        | wire::Patch::Move { parent, .. } => Some(parent),
        wire::Patch::SetProp { path, .. }
        | wire::Patch::SetBinding { path, .. }
        | wire::Patch::SetEvent { path, .. }
        | wire::Patch::SetAnchor { path, .. }
        | wire::Patch::SpliceProp { path, .. } => Some(path),
    }
}

/// Whether the composed key `key` stands in the view of `level`.
fn of_level(level: Level, key: &str) -> bool {
    match level {
        Level::Root => !key.starts_with(DETAIL),
        Level::Detail => key.starts_with(DETAIL),
    }
}

fn composed_key(level: Level, key: &str) -> String {
    match level {
        Level::Root => key.to_owned(),
        Level::Detail => format!("{DETAIL}{key}"),
    }
}

fn with_front(mut shell: UiNode, pane: NavPane) -> UiNode {
    let case = match pane {
        NavPane::Sidebar => "sidebar",
        NavPane::Overview => "overview",
        NavPane::Content => "content",
    };
    shell.props.insert("pane".to_owned(), Value::text(case));
    shell
}

/// The banners of `tree` stand at rest in the frame they are first built in: a page comes with
/// the banners it shows, so the page a person opens shows as it will stay.
fn arrivals_in_place(tree: &mut UiNode) {
    if tree.kind == crate::adapter::kind("Banner") {
        tree.props.insert("in_place".to_owned(), Value::Bool(true));
    }
    for child in &mut tree.children {
        arrivals_in_place(child);
    }
}

fn say(words: &Words) -> String {
    match words {
        Words::Plain(text) => text.clone(),
        Words::Phrase { id, args } => {
            let args: Vec<(&str, tilo_ui_base::i18n::ArgValue)> = args
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str().into()))
                .collect();
            t_args(id, &args)
        }
    }
}

/// The splice `ours` of a text, made against the same text as `theirs`, as a splice of the text
/// `theirs` made: what both inserted stays, ours after theirs where both insert at one place,
/// and what ours deletes that theirs deleted already is gone. Offsets are bytes.
#[must_use]
pub fn rebase_splice(
    (at, delete, insert): (usize, usize, String),
    (their_at, their_delete, their_insert): (usize, usize, String),
) -> (usize, usize, String) {
    let end = at.saturating_add(delete);
    let their_end = their_at.saturating_add(their_delete);
    let added = their_insert.len();
    // Wholly before what they changed: in place. An insert where theirs is goes after it.
    if end < their_at || (end == their_at && delete > 0) {
        return (at, delete, insert);
    }
    // Wholly after: moved by what theirs grew or shrank the text by.
    if at >= their_end {
        let moved = at.saturating_sub(their_delete).saturating_add(added);
        return (moved, delete, insert);
    }
    // Ours starts in what theirs replaced: it goes after their insert, deleting only what theirs
    // left of its range.
    if at >= their_at {
        let after = their_at.saturating_add(added);
        return (after, end.saturating_sub(their_end), insert);
    }
    // Ours starts before theirs and reaches into it: ours deletes from its start to theirs, and on
    // past theirs as far as it reached; their insert stays, after ours.
    let past = end.saturating_sub(their_end);
    let reach = their_at
        .saturating_sub(at)
        .saturating_add(added)
        .saturating_add(past);
    (at, reach, insert + &their_insert)
}

/// How `now` differs from `base` when only one paragraph's words and marks do: the paragraph's
/// place, the splice of its words in characters, and the marks it has now. `None` for any other
/// change: a paragraph added, removed or of another kind, a look, a picture.
fn paragraph_splice(
    base: &wire::rich::RichText,
    now: &wire::rich::RichText,
) -> Option<(usize, tilo_actions::Splice, Vec<wire::rich::Mark>)> {
    if base.blocks.len() != now.blocks.len()
        || base.embeds != now.embeds
        || base.styles != now.styles
    {
        return None;
    }
    let mut changed = base
        .blocks
        .iter()
        .zip(&now.blocks)
        .enumerate()
        .filter(|(_, (was, is))| was != is);
    let (block, (was, is)) = changed.next()?;
    if changed.next().is_some() || was.kind != is.kind || was.attrs != is.attrs {
        return None;
    }
    let splice =
        tilo_actions::splice_between(&was.text, &is.text).unwrap_or(tilo_actions::Splice {
            at: 0,
            delete: 0,
            insert: String::new(),
        });
    Some((block, splice, is.marks.clone()))
}

#[must_use]
pub fn splice_between(before: &str, after: &str) -> (usize, usize, String) {
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start = start.saturating_sub(1);
    }
    let room = before.len().min(after.len()).saturating_sub(start);
    let mut end = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len().saturating_sub(end))
        || !after.is_char_boundary(after.len().saturating_sub(end))
    {
        end = end.saturating_sub(1);
    }
    let delete = before.len().saturating_sub(end).saturating_sub(start);
    let insert = after
        .get(start..after.len().saturating_sub(end))
        .unwrap_or_default()
        .to_owned();
    (start, delete, insert)
}

/// The text a bound control holds `value` as: an actor as [`tilo_ui_base::component::actor_text`] spells
/// it, so the edit it reports reads back as the same actor; anything else as it shows.
fn bound_text(value: &Value) -> String {
    match value {
        Value::Actor(who) => tilo_ui_base::component::actor_text(&who.id),
        Value::Opt(Some(inner)) => bound_text(inner),
        other => crate::reconcile::display(other),
    }
}

/// Whether a chord as the app published it, or the person moved it, is the press `pressed`, matched
/// as the toolkit matches every shortcut: one key in one spelling, read through the keyboard in use.
fn same_press(chord: &str, pressed: &tilo_ui_base::platform::Shortcut) -> bool {
    tilo_ui_base::platform::Shortcut::from(chord).same_press(pressed)
}

/// Show what each bound control under `node` is bound to, as `bound` holds it by key in the
/// composed tree (each of `node`'s keys carrying `prefix` there), reporting whether any control was
/// given a value other than the one it showed.
pub fn show_bound<S: std::hash::BuildHasher>(
    node: &UiNode,
    prefix: &str,
    bound: &HashMap<String, Value, S>,
    reconciler: &Reconciler,
) -> bool {
    let mut changed = false;
    if node.binding.is_some() {
        let key = format!("{prefix}{}", node.key);
        if let Some(value) = bound.get(&key) {
            // What the control binds, as its description declares it: a number control shows a
            // field of whole numbers, and a value a field holds as optional is its value.
            let bound_ty = crate::adapter::description_of(node)
                .and_then(|description| description.bindings.first())
                .map(|binding| binding.ty.clone());
            let number = matches!(bound_ty, Some(tilo_render_protocol::patch::PropType::Float));
            let flag = matches!(bound_ty, Some(tilo_render_protocol::patch::PropType::Bool))
                || node.kind == "checkbox"
                || node.kind == "toggle"
                || node.kind == crate::adapter::kind("ListRow");
            let mut value = value;
            while let Value::Opt(Some(inner)) = value {
                value = &**inner;
            }
            changed |= match value {
                Value::Bool(checked) => reconciler.set_flag(&key, *checked),
                Value::Int(number_of) if flag => reconciler.set_flag(&key, *number_of != 0),
                Value::Int(number_of) if number =>
                {
                    #[expect(
                        clippy::cast_precision_loss,
                        reason = "a setting's whole number is far inside f64"
                    )]
                    reconciler.set_number(&key, *number_of as f64)
                }
                Value::Int(number_of) => reconciler.set_count(&key, *number_of),
                Value::Float(number_of) => reconciler.set_number(&key, *number_of),
                Value::Rich(rich) => reconciler.set_rich(&key, rich),
                // A field that holds none, in a control that can show none: a switch is off and a
                // text is empty; a number keeps what it showed.
                Value::Opt(None) if flag => reconciler.set_flag(&key, false),
                Value::Opt(None) if number => false,
                Value::Opt(None) => reconciler.set_text(&key, ""),
                other => reconciler.set_text(&key, &bound_text(other)),
            };
        }
    }
    for child in &node.children {
        changed |= show_bound(child, prefix, bound, reconciler);
    }
    changed
}

/// The window stands for its body in the layout and in every walk of the widgets (it adds no node
/// of its own, so a walk that pairs widgets with layout nodes meets the body's children under it),
/// taking the person's input and its own changes on the way. How much a view's size has to change,
/// in rem, before the app is told: less moves no class boundary and no size a view would show
/// differently.
const SPACE_STEP_REM: f32 = 0.125;

impl AppWindow {
    /// Tell the app the space each view is offered where layout placed it, when it changed: a view
    /// reads `space` from its own container (layout.md, "Responding to space"). The app decides
    /// the classes, with their hysteresis, and runs a view again only when what it read of it
    /// changed. A level's own view is measured every layout; each view call the app declared as
    /// reading its space ([`ToUi::Spaces`]) is measured too.
    ///
    /// The space is the room layout offers the call ([`tilo_ui_base::widget::offered_room`]), never the size
    /// of what it drew: a call packed by its content (a part in a bar) reads the room its parent
    /// has, so drawing less never makes it read less and draw less again.
    fn follow_spaces(&mut self, taffy: &ui::taffy::TaffyTree<()>, body: ui::taffy::NodeId) {
        if self.rem <= 0.0 {
            return;
        }
        let mut wanted: [Vec<(String, String)>; 2] = [Vec::new(), Vec::new()];
        for ((level, slots), readers) in [Level::Root, Level::Detail]
            .into_iter()
            .zip(&mut wanted)
            .zip([&self.root_readers, &self.detail_readers])
        {
            let root = match level {
                Level::Root => self.root.as_ref().map(|view| view.tree.key.clone()),
                Level::Detail => self
                    .detail
                    .as_ref()
                    .map(|view| composed_key(Level::Detail, &view.tree.key)),
            };
            if let Some(key) = root {
                slots.push((String::new(), key));
            }
            for key in readers {
                slots.push((key.clone(), composed_key(level, key)));
            }
        }
        if wanted.iter().all(Vec::is_empty) {
            return;
        }
        // The room a level's own view stands in: the window, or the column a page stands beside
        // the list. A level's view whose root draws no box of its own (a shell built around a
        // page) is measured there rather than left out.
        let level_boxes = self.level_boxes(taffy, body);
        let rects = widget_rects(self.body.as_ref());
        let covered = self.call_nodes(&wanted);
        // The nodes of the build this layout solved: another build's are not this tree's.
        let nodes = self
            .laid_nodes
            .as_ref()
            .filter(|(built, _)| *built == body)
            .map(|(_, nodes)| nodes);
        let offered = |key: &str| offered_room(nodes, &rects, taffy, key);
        let mut told: Vec<(Level, String, (f32, f32, f32))> = Vec::new();
        for ((level, slots), level_box) in [Level::Root, Level::Detail]
            .into_iter()
            .zip(&wanted)
            .zip(level_boxes)
        {
            let spaces = match level {
                Level::Root => &mut self.root_space,
                Level::Detail => &mut self.detail_space,
            };
            for (key, in_tree) in slots {
                // The box layout gave the call, or, where a row or a part takes the call's
                // nodes for its own, the room they take together.
                let placed =
                    |rect: &ui::vello::kurbo::Rect| rect.width() > 0.0 && rect.height() > 0.0;
                let outermost = covered.get(in_tree).map_or_else(Vec::new, |nodes| {
                    outermost_placed(nodes, |node| rects.get(node).is_some_and(placed))
                });
                let rect = rects.get(in_tree).copied().filter(placed).or_else(|| {
                    outermost
                        .iter()
                        .filter_map(|node| rects.get(*node).copied())
                        .filter(placed)
                        .reduce(|a, b| a.union(b))
                });
                let Some(rect) =
                    rect.or_else(|| key.is_empty().then_some(level_box).flatten().filter(placed))
                else {
                    // A view call layout has not placed yet: measured again after the next one.
                    continue;
                };
                // The room offered the call's own box, or, where its nodes are a row's or a
                // part's, the most room any of them is offered. A node no build of this tree
                // made (a list's row, laid out in a tree of its own) is offered what it was given.
                let room = offered(in_tree).or_else(|| {
                    outermost
                        .iter()
                        .filter_map(|node| offered(node))
                        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
                });
                let (width, height) = room.unwrap_or_else(|| (rect.width(), rect.height()));
                let space = (width as f32 / self.rem, height as f32 / self.rem, self.rem);
                let moved = spaces.get(key).is_none_or(|before| {
                    (before.0 - space.0).abs() >= SPACE_STEP_REM
                        || (before.1 - space.1).abs() >= SPACE_STEP_REM
                        // The rem is the step a view's size is told in: a root font size that
                        // moved re-measures every view, whatever its own space became.
                        || before.2.to_bits() != space.2.to_bits()
                });
                if moved {
                    spaces.insert(key.clone(), space);
                    told.push((level, key.clone(), space));
                }
            }
            spaces.retain(|key, _| slots.iter().any(|(wanted, _)| wanted == key));
        }
        self.out.extend(
            told.into_iter()
                .map(|(level, key, (width, height, rem))| ToApp::Space {
                    level,
                    key,
                    width,
                    height,
                    rem,
                }),
        );
    }

    /// The room each level's own view stands in: the window for the root's, the column a page
    /// stands beside the list for the page's. A level's view whose root draws no box of its own
    /// (a shell built around a page) is measured there rather than left out.
    fn level_boxes(
        &mut self,
        taffy: &ui::taffy::TaffyTree<()>,
        body: ui::taffy::NodeId,
    ) -> [Option<ui::vello::kurbo::Rect>; 2] {
        let window = taffy.layout(body).ok().map(|layout| {
            ui::vello::kurbo::Rect::from_origin_size(
                (f64::from(layout.location.x), f64::from(layout.location.y)),
                (f64::from(layout.size.width), f64::from(layout.size.height)),
            )
        });
        let page = self.shell().map(|shell| shell.geometry().content_column);
        [window, page]
    }

    /// The nodes each declared view call drew, by the call's key in the window's tree, each with
    /// how deep under the call it stands (a nested call that draws no box of its own adds no
    /// depth): what to measure where layout kept no box for the call itself. A row or a grid takes
    /// a call's nodes as its items, and a component takes them as a part of its own, so the call's
    /// room there is the room of what it drew.
    fn call_nodes(
        &self,
        wanted: &[Vec<(String, String)>; 2],
    ) -> HashMap<String, Vec<(usize, String)>> {
        fn drawn(node: &UiNode, row: Option<&str>, depth: usize, out: &mut Vec<(usize, String)>) {
            for child in &node.children {
                if child.kind == "fragment" {
                    drawn(child, row, depth, out);
                } else {
                    // A virtual list mounts a ListRow under the key of the
                    // rendered item. Measure that slot even when the only
                    // independently placed child is a trailing control.
                    if child.kind == "ui.ListRow"
                        && let Some(key) = row
                    {
                        out.push((depth, key.to_owned()));
                    }
                    out.push((depth, child.key.clone()));
                    drawn(child, None, depth.saturating_add(1), out);
                }
            }
        }
        fn walk(
            node: &UiNode,
            row: Option<&str>,
            calls: &HashSet<String>,
            out: &mut HashMap<String, Vec<(usize, String)>>,
        ) {
            if node.kind == "fragment" && calls.contains(&node.key) {
                // The call's own node first: a list places a row's call as the row it lays out.
                let nodes = out.entry(node.key.clone()).or_default();
                nodes.push((0, node.key.clone()));
                drawn(node, row, 1, nodes);
            }
            let row = match node.kind.as_str() {
                "ui.ListItem" => row.or(Some(node.key.as_str())),
                "fragment" => row,
                _ => None,
            };
            for child in &node.children {
                walk(child, row, calls, out);
            }
        }
        let calls: HashSet<String> = wanted
            .iter()
            .flatten()
            .map(|(_, in_tree)| in_tree.clone())
            .collect();
        let mut out = HashMap::new();
        for tree in self.built.as_slice() {
            walk(tree, None, &calls, &mut out);
        }
        for rows in self.rows.borrow().values() {
            let rows = rows.borrow();
            for key in rows.rendered() {
                if let Some(row) = rows.row(&key) {
                    walk(row, Some(&key), &calls, &mut out);
                }
            }
        }
        out
    }

    /// The app says which view calls of `level` read the space layout gives them: what the window
    /// measures after every layout, and no others.
    fn take_spaces(&mut self, level: Level, keys: Vec<String>) {
        let readers = match level {
            Level::Root => &mut self.root_readers,
            Level::Detail => &mut self.detail_readers,
        };
        // The app measures these calls again: one that started again reads the room its caller
        // has until it is told its own, and a room this window told a call's predecessor is not
        // the room it is laid out in.
        let spaces = match level {
            Level::Root => &mut self.root_space,
            Level::Detail => &mut self.detail_space,
        };
        spaces.retain(|key, _| key.is_empty() || !keys.contains(key));
        *readers = keys;
        self.structure_dirty = true;
    }
}

/// The layout node of every widget of `window` that answers to a key, among the nodes `build_layout`
/// just made under `root` (`node_map` names the widget each stands for): where the room a view call
/// is offered is read from. Widgets are matched by address, never read through the map.
fn keyed_nodes(
    window: &dyn Widget,
    taffy: &ui::taffy::TaffyTree<()>,
    root: ui::taffy::NodeId,
    node_map: &HashMap<ui::taffy::NodeId, *mut dyn Widget>,
) -> HashMap<String, ui::taffy::NodeId> {
    fn keys<'a>(widget: &'a dyn Widget, out: &mut HashMap<*const (), &'a str>) {
        if let Some(id) = widget.test_id() {
            out.entry(std::ptr::from_ref(widget).cast::<()>())
                .or_insert(id);
        }
        for child in widget.children() {
            keys(child, out);
        }
    }
    let mut by_address = HashMap::new();
    keys(window, &mut by_address);
    let mut out = HashMap::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some(widget) = node_map.get(&node)
            && let Some(key) = by_address.get(&widget.cast_const().cast::<()>())
        {
            out.entry((*key).to_owned()).or_insert(node);
        }
        stack.extend(taffy.children(node).unwrap_or_default());
    }
    out
}

/// Every widget of `window` that answers to a key, with the rect layout gave it: where a view call
/// is placed, read from the layout that placed it.
/// The room layout offered the view call `key`, when the build this tree solved placed it: a
/// call packed by its content reads the room its parent has, and a node no build made (a list's
/// row) is offered what it was given.
fn offered_room(
    nodes: Option<&HashMap<String, ui::taffy::NodeId>>,
    rects: &HashMap<String, ui::vello::kurbo::Rect>,
    taffy: &ui::taffy::TaffyTree<()>,
    key: &str,
) -> Option<(f64, f64)> {
    let node = *nodes?.get(key)?;
    let solved = taffy.layout(node).ok()?.size;
    let placed = rects
        .get(key)
        .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)?;
    if (f64::from(solved.width) - placed.width()).abs() > 1.0
        || (f64::from(solved.height) - placed.height()).abs() > 1.0
    {
        return None;
    }
    let room = tilo_ui_base::widget::offered_room(taffy, node);
    Some((f64::from(room.width), f64::from(room.height)))
}

fn widget_rects(window: &dyn Widget) -> HashMap<String, ui::vello::kurbo::Rect> {
    fn walk(widget: &dyn Widget, out: &mut HashMap<String, ui::vello::kurbo::Rect>) {
        if let Some(id) = widget.test_id() {
            out.insert(id.to_owned(), widget.get_rect());
        }
        for child in widget.children() {
            walk(child, out);
        }
    }
    let mut out = HashMap::new();
    walk(window, &mut out);
    out
}

/// The event a view's window frame declares where its search writes: what is typed in the window's
/// bar narrows what the frame lists, as a place chosen in its sidebar does.
const SEARCH: &str = "search";

impl AppWindow {
    /// Look up the event on its original frame. A composed frame can
    /// keep the shelf's key while showing a document's content and actions.
    fn search_frame(&self, level: Level) -> Option<&UiNode> {
        let view = match level {
            Level::Root => self.root.as_ref(),
            Level::Detail => self.detail.as_ref(),
        }?;
        crate::shell::shell_of(&view.tree).filter(|frame| frame.events.contains_key(SEARCH))
    }

    fn search_target(&self) -> Option<(Level, &UiNode)> {
        let overview = crate::shell::has_overview(self.composed()?);
        Level::search_order(self.detail.is_some(), overview)
            .iter()
            .find_map(|&level| self.search_frame(level).map(|frame| (level, frame)))
    }

    /// How many rows the window's list shows now: the rows of the first list its views show, a
    /// tree's rows counting as a list's do.
    fn shown_rows(&self) -> Option<usize> {
        fn first_list(node: &UiNode) -> Option<&str> {
            if tilo_render_protocol::patch::is_virtual_list(&node.kind) {
                return Some(&node.key);
            }
            node.children.iter().find_map(first_list)
        }
        let key = first_list(self.composed()?)?;
        let rows = self.rows.borrow().get(key).map(Rc::clone)?;
        let len = tilo_ui_base::component::RowSource::len(&*rows.borrow());
        Some(len)
    }

    /// Whether the window's search narrows what the frame lists: the frame says where it goes. A
    /// document in the window is found in as well, so the one search does both.
    fn offers_search(&self) -> bool {
        self.search_target().is_some()
    }

    /// Type `text` into the window's search: the frame narrows what it lists, as a place chosen in
    /// the sidebar narrows it. Closing the search widens it again.
    fn narrow_to(&mut self, text: &str) {
        let Some((level, frame)) = self.search_target() else {
            return;
        };
        let key = frame.key.clone();
        if text.is_empty() {
            self.search_total = None;
        } else if self.search_total.is_none() {
            // The rows the list had before anything was typed: what the search counts of.
            self.search_total = self.shown_rows();
        }
        self.tell(ToApp::Fire {
            level,
            key,
            event: SEARCH.to_owned(),
            value: Some(Value::text(text)),
            gesture: None,
        });
    }
}

/// The window's search narrows what the views list where their frame declares it: the app hears the
/// text as the frame's `search` event and narrows its query, so the list beside the person narrows
/// in place, found by the same search the store answers every text field from.
impl ui::widget::Queryable for AppWindow {
    fn set_query_text(&mut self, text: &str) {
        self.narrow_to(text);
    }

    fn query_opened(&mut self) {
        self.search_owner = self
            .search_target()
            .map(|(level, frame)| (level, frame.key.clone()));
    }

    fn query_current(&self) -> bool {
        self.search_owner.as_ref().is_none_or(|(level, key)| {
            self.search_target()
                .is_some_and(|(active, frame)| *level == active && *key == frame.key)
        })
    }

    fn enter_results(&mut self) {
        if let Some((level, frame)) = self.search_target()
            && frame.events.contains_key("submit_search")
        {
            self.tell(ToApp::Fire {
                level,
                key: frame.key.clone(),
                event: "submit_search".to_owned(),
                value: None,
                gesture: None,
            });
        }
    }

    fn query_closed(&mut self) {
        self.search_total = None;
        let Some((level, key)) = self.search_owner.take() else {
            self.narrow_to("");
            return;
        };
        if self
            .search_frame(level)
            .is_some_and(|frame| frame.key == key)
        {
            self.tell(ToApp::Fire {
                level,
                key,
                event: SEARCH.to_owned(),
                value: Some(Value::text("")),
                gesture: None,
            });
        }
    }

    /// The rows the list shows now, of the rows it held before anything was typed. The app answers
    /// a search a frame after it hears it, so the window reads the count off the frame the app
    /// sent, again each time the search asks.
    fn query_count(&self) -> Option<ui::widget::FilterCount> {
        let shown = self.shown_rows()?;
        Some(ui::widget::FilterCount::new(
            shown,
            self.search_total.unwrap_or(shown).max(shown),
        ))
    }
}

/// What a window shown on a device's desktop exchanges with its app about that desktop.
#[derive(Default)]
struct ShownDesktop {
    /// The layout as the window last handed the app ([`AppWindow::hand_desktop`]).
    handed: Option<String>,
    /// The layout's actions the app asked the desktop to carry out ([`ToUi::Desktop`]), each
    /// `(action, argument)`, until the device that shows the window takes them
    /// ([`AppWindow::take_desktop_asks`]).
    asks: Vec<(String, String)>,
}

/// A window is on its way until its app sent the view it opens with: the keys a person types
/// meanwhile wait for that view (a shortcut the app declares, a field it puts the keyboard in),
/// and go to it once it stands. A part of a shell waits for nothing of the shell's.
impl ui::widget::AwaitsContent for AppWindow {
    fn awaits_content(&self) -> bool {
        self.shape == Shape::Window && self.root.is_none() && self.failed.is_none()
    }

    /// The app has not answered a press (for no longer than an app may leave one unanswered), or
    /// the keyboard is on its way to the field the window asked it into.
    fn awaits_answer(&self) -> bool {
        self.shape == Shape::Window
            && self.failed.is_none()
            && (self.answer_awaited()
                || self.landing.is_some()
                || self.focus_request.is_some()
                || self.focus_awaited()
                || tilo_ui_base::widget::waits_for_focus(self.body.as_ref()))
    }
}

/// The window bar's History shows the system's history of what the window shows: the app's
/// instance draws it in the window's page, and Back or a second press closes it. A window offers it
/// once it shows something.
impl ui::widget::WindowHistory for AppWindow {
    fn set_window_presents_history(&mut self, _tab_presents: bool) {}

    fn window_history_control(&self) -> Option<ui::history_api::HistoryControl> {
        self.root.is_some().then_some(self.history)
    }

    fn invoke_window_history_control(
        &mut self,
        control: ui::history_api::HistoryControl,
    ) -> Result<(), String> {
        self.tell(ToApp::History {
            open: !control.is_open(),
        });
        Ok(())
    }
}

/// The fullscreen intent a view declares, at any depth: a player sits inside the shell's
/// containers, so the window asks down the tree and reports the first intent it finds to the
/// host, which fullscreens the window.
fn fullscreen_intent_of(root: &dyn Widget) -> Option<bool> {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::FullscreenProvider,
    >(root)
        && let Some(intent) = provider.fullscreen_intent()
    {
        return Some(intent);
    }
    let mut found = None;
    root.for_each_child(&mut |child| {
        if found.is_none() {
            found = fullscreen_intent_of(child);
        }
    });
    found
}

impl tilo_ui_base::widget::FullscreenProvider for AppWindow {
    fn fullscreen_intent(&self) -> Option<bool> {
        fullscreen_intent_of(self.body.as_ref())
    }

    fn fullscreen_params(&self) -> tilo_ui_base::fullscreen::FullscreenRequest {
        fullscreen_params_of(self.body.as_ref()).unwrap_or_else(|| {
            tilo_ui_base::fullscreen::FullscreenRequest::mirror(
                tilo_ui_base::fullscreen::FullscreenTarget::Largest,
            )
        })
    }
}

/// The view that gives the audience a view of its own while it is presented, at whatever depth
/// the view's containers nest it: a slide deck's presentation inside the app's shell.
fn audience_view(
    root: &dyn Widget,
) -> Option<&dyn tilo_ui_base::widget::AudiencePresentationProvider> {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::AudiencePresentationProvider,
    >(root)
    {
        return Some(provider);
    }
    root.children().into_iter().find_map(audience_view)
}

/// `messages` with the moment the window took the person's keystrokes, `taken_at`, on the ones
/// that carry typing: a run of a person's keys is one step of theirs in the app's history,
/// however long the app's own writes of its letters take.
fn took_at(messages: Vec<ToApp>, taken_at: u64) -> Vec<ToApp> {
    messages
        .into_iter()
        .map(|message| message.with_taken_at(Some(taken_at)))
        .collect()
}

/// Run `act` on the same view, to tell it of the audience's window or have it draw there. Whether
/// there was one.
fn with_audience_view(
    root: &mut dyn Widget,
    act: &mut dyn FnMut(&mut dyn tilo_ui_base::widget::AudiencePresentationProvider),
) -> bool {
    if let Some(view) = tilo_ui_base::widget::capability::capability_mut::<
        dyn tilo_ui_base::widget::AudiencePresentationProvider,
    >(root)
    {
        act(view);
        return true;
    }
    root.children_mut()
        .into_iter()
        .any(|child| with_audience_view(child, act))
}

/// The window answers the host's audience questions for the view that gives the audience a view
/// of its own, however the view's containers nest it.
impl tilo_ui_base::widget::AudiencePresentationProvider for AppWindow {
    fn audience_presentation_request(
        &self,
    ) -> Option<tilo_ui_base::fullscreen::AudiencePresentationRequest> {
        audience_view(self.body.as_ref())?.audience_presentation_request()
    }

    fn on_audience_presentation_changed(&mut self, active: bool) {
        with_audience_view(self.body.as_mut(), &mut |view| {
            view.on_audience_presentation_changed(active);
        });
    }

    fn draw_audience_presentation(
        &mut self,
        scene: &mut tilo_ui_base::widget::Scene,
        transform: ui::kurbo::Affine,
        text_renderer: &mut tilo_ui_base::text_render::TextRenderer,
        theme: &tilo_ui_base::theme::Theme,
        rect: ui::kurbo::Rect,
    ) -> bool {
        let mut drawn = false;
        with_audience_view(self.body.as_mut(), &mut |view| {
            drawn = view.draw_audience_presentation(scene, transform, text_renderer, theme, rect);
        });
        drawn
    }

    fn on_audience_presentation_closed(&mut self) {
        with_audience_view(self.body.as_mut(), &mut |view| {
            view.on_audience_presentation_closed();
        });
    }
}

/// The request the view's fullscreen intent carries, wherever it stands in the tree: which
/// screen a presentation fills, and whether it is the window or a surface of its own.
fn fullscreen_params_of(root: &dyn Widget) -> Option<tilo_ui_base::fullscreen::FullscreenRequest> {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::FullscreenProvider,
    >(root)
        && provider.fullscreen_intent().is_some()
    {
        return Some(provider.fullscreen_params());
    }
    let mut found = None;
    root.for_each_child(&mut |child| {
        if found.is_none() {
            found = fullscreen_params_of(child);
        }
    });
    found
}

/// A player or a page in the view asked for picture-in-picture, at whatever depth the view's
/// containers nest it: the window answers for its tree and names the app's own picture as the
/// floating surface's source, so the surface shows the live video where it stands, with the role
/// a small video above the window has.
impl ui::floating_surface::FloatingSurfaceProvider for AppWindow {
    fn take_floating_surface_request(&mut self) -> Option<FloatingSurfaceRequest> {
        let ask = picture_in_picture_of(self.body.as_ref())?;
        let aspect = ask.aspect;
        Some(FloatingSurfaceRequest {
            id: self.pip_surface_id(),
            title: ask.title,
            role: FloatingRole::PictureInPicture,
            source: FloatingSource::AppElement {
                app_id: self.app_id.clone(),
                element_id: "video_surface".to_owned(),
                region: ask.region,
            },
            preferred_size: ui::kurbo::Size::new(360.0, 360.0 / aspect),
            aspect_ratio: Some(aspect),
            initial_rect: None,
            presentation_rect: None,
            tracking_source: None,
        })
    }

    /// The surface this window's picture has while the view floats it. A picture the person
    /// brought back stops being one, and the host returns it to what draws it.
    fn active_floating_surface_ids(&self) -> Vec<String> {
        picture_in_picture_floating(self.body.as_ref())
            .then(|| self.pip_surface_id())
            .into_iter()
            .collect()
    }

    fn on_floating_surface_host_message(&mut self, message: &FloatingSurfaceHostMessage) {
        match message {
            FloatingSurfaceHostMessage::PrepareSurface {
                id,
                rect,
                content_rect,
                ..
            } if id == &self.pip_surface_id() => {
                if let (Ok(rect), Ok(content)) =
                    (protocol_rect(*rect), protocol_rect(*content_rect))
                {
                    self.pip_window = Some(PipWindow {
                        rect,
                        content_rect: content,
                    });
                }
            }
            FloatingSurfaceHostMessage::Closed { id }
            | FloatingSurfaceHostMessage::Reattach { id }
                if id == &self.pip_surface_id() =>
            {
                self.pip_window = None;
                self.pip_region_told = None;
                picture_in_picture_returned(self.body.as_mut());
            }
            _ => {}
        }
    }

    /// The floating window the shell stands for this window's picture, at the place it was told.
    fn floating_surface_presentations(&self) -> Vec<FloatingSurfacePresentation> {
        let Some(window) = self.pip_window else {
            return Vec::new();
        };
        if !picture_in_picture_floating(self.body.as_ref()) {
            return Vec::new();
        }
        vec![FloatingSurfacePresentation {
            id: self.pip_surface_id(),
            content_rect: window.content_rect,
            window_rect: window.rect,
            input_rect: None,
            returning_to_app: false,
        }]
    }

    /// The picture, drawn into the floating window the shell stood for it.
    fn draw_floating_surface(
        &mut self,
        id: &str,
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
    ) -> bool {
        if id != self.pip_surface_id() {
            return false;
        }
        let Some(window) = self.pip_window else {
            return false;
        };
        picture_in_picture_drawn(self.body.as_mut(), window.content_rect, ctx)
    }

    /// Where the picture stands now, once it moved: a page that scrolled or a window that resized
    /// carries the floated surface with it. A picture the shell stands nowhere has nothing to
    /// move, and one that stands where it did is not told again.
    fn take_floating_surface_source_updates(&mut self) -> Vec<(String, ui::kurbo::Rect)> {
        let region = self
            .pip_window
            .is_some()
            .then(|| picture_in_picture_region(self.body.as_ref()))
            .flatten();
        if region == self.pip_region_told {
            return Vec::new();
        }
        self.pip_region_told = region;
        region
            .map(|region| vec![(self.pip_surface_id(), region)])
            .unwrap_or_default()
    }

    /// The picture is dragged where the person wants it, and the card the shell's own keeps its
    /// buttons to itself.
    fn floating_surface_moves_on_drag(&self, id: &str) -> bool {
        id == self.pip_surface_id()
    }
}

impl AppWindow {
    /// The floating surface the view's picture stands on: one per window, whatever floats it.
    fn pip_surface_id(&self) -> String {
        format!("{app}:picture-in-picture", app = self.app_id)
    }
}

/// The shell's window for the view's picture went away, at any depth: what kept the float is
/// done, and the picture draws in its own window again.
fn picture_in_picture_returned(root: &mut dyn Widget) {
    if let Some(provider) = tilo_ui_base::widget::capability::capability_mut::<
        dyn tilo_ui_base::widget::PictureInPictureProvider,
    >(root)
    {
        provider.picture_in_picture_returned();
    }
    for child in root.children_mut() {
        picture_in_picture_returned(child);
    }
}

/// Where the picture the view floats stands in its window now, at any depth: the region the
/// floated surface mirrors.
fn picture_in_picture_region(root: &dyn Widget) -> Option<ui::kurbo::Rect> {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::PictureInPictureProvider,
    >(root)
        && let Some(region) = provider.floating_picture_in_picture_region()
    {
        return Some(region);
    }
    let mut found = None;
    root.for_each_child(&mut |child| {
        if found.is_none() {
            found = picture_in_picture_region(child);
        }
    });
    found
}

/// Draw the picture the view floats into the floating window, at any depth: the provider that
/// reports where the picture stands draws it.
fn picture_in_picture_drawn(
    root: &mut dyn Widget,
    target: ui::kurbo::Rect,
    ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
) -> bool {
    if let Some(provider) = tilo_ui_base::widget::capability::capability_mut::<
        dyn tilo_ui_base::widget::PictureInPictureProvider,
    >(root)
        && let Some(source) = provider.floating_picture_in_picture_region()
        && provider.draw_picture_in_picture(source, target, ctx)
    {
        return true;
    }
    for child in root.children_mut() {
        if picture_in_picture_drawn(child, target, ctx) {
            return true;
        }
    }
    false
}

/// Whether the view floats a picture now, at any depth: a page's video or a player's, which the
/// app keeps floating until its own control takes it back.
fn picture_in_picture_floating(root: &dyn Widget) -> bool {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::PictureInPictureProvider,
    >(root)
        && provider.picture_in_picture_floating()
    {
        return true;
    }
    let mut found = false;
    root.for_each_child(&mut |child| {
        if !found {
            found = picture_in_picture_floating(child);
        }
    });
    found
}

/// Whether a player in the view has a picture-in-picture request waiting, at any depth.
fn picture_in_picture_wanted(root: &dyn Widget) -> bool {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::PictureInPictureProvider,
    >(root)
        && provider.wants_picture_in_picture()
    {
        return true;
    }
    let mut found = false;
    root.for_each_child(&mut |child| {
        if !found {
            found = picture_in_picture_wanted(child);
        }
    });
    found
}

/// The player in the view that asked for picture-in-picture, at any depth: a player sits inside
/// the shell's containers, so the window asks down the tree for the one that has a request.
fn picture_in_picture_of(root: &dyn Widget) -> Option<PictureInPictureAsk> {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::PictureInPictureProvider,
    >(root)
        && let Some(ask) = provider.take_picture_in_picture()
    {
        return Some(ask);
    }
    let mut found = None;
    // Many children may hold a player; the one that asked is the only one with a request, and
    // asking each in turn takes it at most once.
    root.for_each_child(&mut |child| {
        if found.is_none() {
            found = picture_in_picture_of(child);
        }
    });
    found
}

/// The sound every player in the view decoded since it was last taken, at whatever depth the
/// view's containers nest it: the window answers for its tree, and the host plays the stream in
/// the places the session's outputs name.
fn audio_of(root: &dyn Widget, samples: &mut Vec<i16>) {
    if let Some(provider) = tilo_ui_base::widget::capability::capability::<
        dyn tilo_ui_base::widget::AudioTapProvider,
    >(root)
    {
        samples.extend(provider.take_audio());
    }
    root.for_each_child(&mut |child| audio_of(child, samples));
}

impl tilo_ui_base::widget::Decorator for AppWindow {
    type Inner = dyn Widget;

    /// A place for the keyboard the window holds for its host is laid out for: the host answers
    /// it in the tree its next layout stands on.
    fn is_layout_dirty(&self) -> bool {
        self.focus_request.is_some() || self.keys.blur_request || self.body.is_layout_dirty()
    }

    /// A view that declared `protect capture` is left out of captures and streams wherever the
    /// window shows it.
    fn withholds_captures(&self) -> bool {
        self.capture_protected()
    }

    /// The body's paint, after which what the bar says of the save is seen: a save that gave up
    /// has nothing more due once the person could read it, so the window stops waking for it.
    #[expect(
        clippy::disallowed_methods,
        reason = "a decorator is the widget it wraps: that widget draws under the decorator's key"
    )]
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        self.note_focus_landed();
        let page = self.drawing_page();
        self.inner_mut().draw(ctx);
        self.remember_page_frame(page);
        self.save.seen();
        // The page it opened has been drawn: from here its banners come and go as changes do.
        self.page_arrival = PageArrival::Settled;
    }

    /// When the window next needs a frame by itself, its app saying nothing: a save under way
    /// that stalls speaks to a person who is not typing, so the host's clock wakes at the
    /// surface's next stage, as it does at any widget's deadline, and no input is needed for the
    /// bar to say it.
    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        // Letters no field took are let go once they waited too long to still be meant
        // ([`Self::serve_deadline`]).
        let typing = self.unplaced_typing_due();
        let due = match (
            self.save_report
                .is_none()
                .then(|| self.save.next_wake_deadline())
                .flatten(),
            self.inner().next_wake_deadline(),
        ) {
            (Some(save), Some(inner)) => Some(save.min(inner)),
            (save, inner) => save.or(inner),
        };
        // A login awaiting the engine or vault must also settle if neither wakes the window.
        let login = self
            .page
            .borrow()
            .as_ref()
            .and_then(tilo_page_engine::PageSession::login_deadline);
        [due, typing, login].into_iter().flatten().min()
    }

    // The window is the publisher of the app's actions and the one that answers choosing one
    // ([`crate::catalogue`]), and it answers for the views' search where their frame says where it
    // goes; everything else is the body's and forwarded to it.
    fn provide<'a>(&'a self, request: &mut tilo_ui_base::widget::capability::Request<'a, '_>) {
        if request.wants::<dyn ui::widget::Queryable>() && self.offers_search() {
            request.provide::<dyn ui::widget::Queryable>(self);
            return;
        }
        if request.wants::<dyn ui::widget::resources::PublishesResources>() {
            request.provide::<dyn ui::widget::resources::PublishesResources>(self);
            return;
        }
        if request.wants::<dyn tilo_ui_base::host_operation::ResourceOperations>() {
            request.provide::<dyn tilo_ui_base::host_operation::ResourceOperations>(self);
            return;
        }
        if request.wants::<dyn ui::widget::AwaitsContent>() {
            request.provide::<dyn ui::widget::AwaitsContent>(self);
            return;
        }
        if request.wants::<dyn ui::component_lifecycle::ComponentLifecycle>() {
            request.provide::<dyn ui::component_lifecycle::ComponentLifecycle>(self);
            return;
        }
        if request.wants::<dyn ui::widget::WindowHistory>() && self.shape == Shape::Window {
            request.provide::<dyn ui::widget::WindowHistory>(self);
            return;
        }
        // A player in the view asks the window for fullscreen, however the view's containers
        // nest it: the window answers the host's one question, and the host fullscreens it.
        if request.wants::<dyn tilo_ui_base::widget::FullscreenProvider>()
            && fullscreen_intent_of(self.body.as_ref()).is_some()
        {
            request.provide::<dyn tilo_ui_base::widget::FullscreenProvider>(self);
            return;
        }
        // And a presentation's view for the audience, which the host shows in a window of its own.
        if request.wants::<dyn tilo_ui_base::widget::AudiencePresentationProvider>()
            && audience_view(self.body.as_ref()).is_some()
        {
            request.provide::<dyn tilo_ui_base::widget::AudiencePresentationProvider>(self);
            return;
        }
        // Likewise a player's picture-in-picture: the window floats the picture the view asked
        // for, however deeply its containers nest it.
        if request.wants::<dyn ui::floating_surface::FloatingSurfaceProvider>()
            && picture_in_picture_wanted(self.body.as_ref())
        {
            request.provide::<dyn ui::floating_surface::FloatingSurfaceProvider>(self);
            return;
        }
        self.body.provide(request);
    }

    fn provide_mut<'a>(
        &'a mut self,
        request: &mut tilo_ui_base::widget::capability::RequestMut<'a, '_>,
    ) {
        if request.wants::<dyn ui::widget::Queryable>()
            && (self.search_owner.is_some() || self.offers_search())
        {
            request.provide::<dyn ui::widget::Queryable>(self);
            return;
        }
        if request.wants::<dyn ui::widget::resources::PublishesResources>() {
            request.provide::<dyn ui::widget::resources::PublishesResources>(self);
            return;
        }
        if request.wants::<dyn tilo_ui_base::host_operation::ResourceOperations>() {
            request.provide::<dyn tilo_ui_base::host_operation::ResourceOperations>(self);
            return;
        }
        if request.wants::<dyn ui::component_lifecycle::ComponentLifecycle>() {
            request.provide::<dyn ui::component_lifecycle::ComponentLifecycle>(self);
            return;
        }
        if request.wants::<dyn ui::widget::WindowHistory>() && self.shape == Shape::Window {
            request.provide::<dyn ui::widget::WindowHistory>(self);
            return;
        }
        if request.wants::<dyn tilo_ui_base::widget::FullscreenProvider>()
            && fullscreen_intent_of(self.body.as_ref()).is_some()
        {
            request.provide::<dyn tilo_ui_base::widget::FullscreenProvider>(self);
            return;
        }
        if request.wants::<dyn tilo_ui_base::widget::AudiencePresentationProvider>()
            && audience_view(self.body.as_ref()).is_some()
        {
            request.provide::<dyn tilo_ui_base::widget::AudiencePresentationProvider>(self);
            return;
        }
        if request.wants::<dyn ui::floating_surface::FloatingSurfaceProvider>()
            && picture_in_picture_wanted(self.body.as_ref())
        {
            request.provide::<dyn ui::floating_surface::FloatingSurfaceProvider>(self);
            return;
        }
        self.body.provide_mut(request);
    }

    fn build_layout(
        &mut self,
        taffy: &mut ui::taffy::TaffyTree<()>,
        theme: &tilo_ui_base::Theme,
        node_map: &mut HashMap<ui::taffy::NodeId, *mut dyn Widget>,
    ) -> ui::taffy::NodeId {
        // A width class a layout found builds the body again, with what its empty states offer
        // there ([`Self::standing`]): before the tree is built is where the body may be
        // replaced.
        // A command the person moved since the controls were drawn shows its new keys on them.
        if self.compose_at.take().is_some() || self.moves_undrawn() {
            self.compose();
        }
        // The keys the controls were drawn with: the next move compares against these, so moving
        // a command back onto the keys its app declared draws them as the app's again.
        self.drawn = self
            .moved
            .relabels(&self.app_id, |action| self.declared_keys(action));
        self.rem = ui::widget::arrange::rem_of(theme);
        let node = self.body.build_layout(taffy, theme, node_map);
        self.laid_nodes = Some((node, keyed_nodes(self.body.as_ref(), taffy, node, node_map)));
        node
    }

    // A remount changes the body's tree in place under the node it keeps: a keyed widget it moved
    // or replaced stands at a new node, and the one it left is gone from the tree.
    fn remount_children(&mut self, remount: &mut tilo_ui_base::widget::Remount<'_>) -> bool {
        let applied = self.body.remount_children(remount);
        if let Some((body, _)) = &self.laid_nodes {
            let body = *body;
            let (taffy, node_map) = remount.laid_out();
            self.laid_nodes = Some((body, keyed_nodes(self.body.as_ref(), taffy, body, node_map)));
        }
        applied
    }

    fn apply_layout(
        &mut self,
        taffy: &ui::taffy::TaffyTree<()>,
        node: ui::taffy::NodeId,
        origin: ui::kurbo::Point,
    ) {
        self.body.apply_layout(taffy, node, origin);
        self.follow_spaces(taffy, node);
        // Where the person is stays the window's across the shell being built anew: the column the
        // narrow stack has in front, as they left it (Back, a place, a row).
        if let Some(shell) = self.shell() {
            self.front = Some(shell.front_pane());
        }
        self.front_the_chooser();
        // What an empty state offers follows the width: where the sidebar is a screen of its own
        // it carries the primary action, and the body stands beside it at a wider width. A change
        // of that builds the body again.
        let standing = self
            .shell()
            .map_or(SidebarPlacement::None, |shell| shell.geometry().sidebar);
        if standing != self.standing {
            self.standing = standing;
            self.compose_at = Some(standing);
            self.structure_dirty = true;
        }
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.save
            .with_accessible_status(self.inner().accessibility())
    }

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.body.as_ref()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.body.as_mut()
    }

    fn name(&self) -> &'static str {
        "TilolangWindow"
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one input's stages in the order it reaches them: the landing a press opened, the \
                  pointer replayed for a control drawn again, the keyboard, and what the window \
                  declares"
    )]
    fn handle_event(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        use ui::winit::event::WindowEvent;
        if self.paused_page() || self.retire_closed_page_peer() {
            return;
        }
        if matches!(self.departure, Some(departure::Departure::Asking { .. }))
            && matches!(event, WindowEvent::KeyboardInput { .. })
        {
            self.keys.input = true;
            self.body.handle_event(event, ctx);
            *ctx.handled = true;
            return;
        }
        let pointed_press = matches!(
            event,
            WindowEvent::MouseInput {
                state: ui::winit::event::ElementState::Pressed,
                ..
            }
        ) || matches!(event, WindowEvent::Touch(touch) if touch.phase == ui::winit::event::TouchPhase::Started);
        // What the controls reported before this input comes first: a key the person typed into a
        // field before this event is judged with that field still holding the keyboard, not with
        // the one this event moves it to.
        self.take_events();
        self.note_focus_landed();
        // Letters kept for what the app's answer opens go to the field the answer puts the
        // keyboard in ([`Self::take_focus_request`]), or to the one input typed with them before
        // the answer put it in (a Tab that waited behind them): they are typed there as the
        // person typed them, before what this input types. Once they are kept no longer, or the
        // person put the keyboard in a field after the answer, they had nowhere to go.
        if !self.keeps_typing_ahead() {
            self.give_up_unplaced_typing();
        } else if self.focused_field().is_some() {
            if tilo_ui_base::interaction::input_waited() {
                self.type_unplaced_typing(ctx);
            } else {
                self.give_up_unplaced_typing();
            }
        } else if !tilo_ui_base::interaction::input_waited() {
            // A key the person types at what they see, with no field to take it, is no answer's:
            // the kept letters had nowhere to go.
            self.give_up_unplaced_typing();
        }
        // What the controls report from here until the flush this turn ends with is this input's:
        // a call it makes names the press the window is handling.
        self.events.handling_input(true);
        // A press in the window is the person putting the keyboard where they chose: a keyboard
        // still on its way to the field a press opened stays where it was.
        if pointed_press {
            self.page_focus = None;
            self.launch = LaunchTyping::Inactive;
            self.landing = None;
            self.focus_request = None;
            self.focus_asked = None;
            // Letters kept for the field the keyboard reached next are not the field's the person
            // points to: the window says they had nowhere to go. Letters typed after a press since
            // are that press's, and wait for its answer. One rule gives them up, wherever the
            // window learns its field is not coming ([`Self::give_up_unplaced_typing`]).
            self.give_up_unplaced_typing();
            // A drag this window gave the desktop ended somewhere else: what is dropped here
            // later comes from another app, even the same files.
            ui::widget::drag_bus::forget_offer();
        }
        self.replay_pointer(event, ctx);
        // What the person typed while the keyboard was on its way to the field a press opened goes
        // there first, before the input this event brings.
        self.release_landing();
        // Focus moves on a key, a press or a touch, never on a pointer that only moves.
        if matches!(
            event,
            WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::Touch(_)
                | WindowEvent::Ime(_)
        ) {
            self.keys.input = true;
        }
        let modifiers = ctx.modifiers.state();
        self.held = wire::Held {
            shift: modifiers.shift_key(),
            command: tilo_ui_base::PlatformConventions::default().command_modifier_down(modifiers),
            alt: modifiers.alt_key(),
        };
        if let WindowEvent::Ime(ime) = event {
            let composing =
                matches!(ime, ui::winit::event::Ime::Preedit(text, _) if !text.is_empty());
            if composing != self.keys.composing {
                self.cancel_leave();
                self.keys.composing = composing;
                self.out.push(ToApp::Composing(composing));
            }
        }
        if pointed_press {
            self.pointed_after = Some(self.fired);
        }
        // A key answers the control the keyboard is in, unless a control declares it (below):
        // where a question its call raises stands.
        if is_key_press(event) {
            self.note_key_control(self.focused_control().as_deref());
        }
        if self.hold_typing(event, ctx.modifiers.state())
            || self.enter_moves_on(event, ctx.modifiers.state())
        {
            *ctx.handled = true;
            return;
        }
        // A focused web page accepts every character, including the shell's
        // tab shortcuts. Leave those to the host after giving a page's own
        // declared command (for example a new private page) first choice.
        if self.held.command
            && self.page.borrow().is_some()
            && let WindowEvent::KeyboardInput { event: key, .. } = event
            && ui::shell_tabs::chord_request(
                &key.logical_key,
                self.held.command,
                self.held.shift,
                modifiers.alt_key() || (modifiers.control_key() && modifiers.super_key()),
            )
            .is_some()
            && self.declared_shortcut(event, modifiers).is_none()
        {
            self.end_press_once(event);
            return;
        }
        // A field the keyboard is in takes the keys it uses, and says which they are by taking
        // them: the rest are the app's.
        let typing = self.typing();
        // A command such as New can still open another item while typing.
        // Selection, clipboard, and undo/redo keys belong to the editor first, even
        // when a menu offers the same operation on the containing folder.
        let field_edit = typing
            && self.held.command
            && !self.held.shift
            && !self.held.alt
            && matches!(event, WindowEvent::KeyboardInput { event: key, .. }
                if key.logical_key.to_text().is_some_and(|text|
                    ["a", "c", "x", "v"].iter().any(|k| text.eq_ignore_ascii_case(k))));
        let command = typing
            && self.held.command
            && !field_edit
            && !edits_text(event, modifiers)
            && self.declared_shortcut(event, modifiers).is_some();
        if typing && !command {
            {
                // Only the focused native field receives this key's clipboard operation.
                #[cfg(target_os = "linux")]
                let _selection = self.clipboard_press(event);
                self.body.handle_event(event, ctx);
            }
            self.end_press_once(event);
            self.settle_unplaced_into_focus(ctx);
            if *ctx.handled {
                return;
            }
        }
        let Some(press) = self.declared_shortcut(event, ctx.modifiers.state()) else {
            if !typing {
                self.body.handle_event(event, ctx);
                self.end_press_once(event);
            }
            self.settle_unplaced_into_focus(ctx);
            // A file dropped where nothing of the app's own took it is the window's: it is kept,
            // and the app's view hears of it as the `File` its process reads, so a document
            // dropped anywhere on an app that takes one is not lost.
            // A drag of this window's own files let go where no target took them lands nowhere:
            // they are not taken in again as another app's.
            if !*ctx.handled
                && let WindowEvent::DroppedFile(path) = event
                && (ui::widget::drag_bus::came_back_nowhere(path)
                    || self.drop_on_window(std::slice::from_ref(path)))
            {
                *ctx.handled = true;
            }
            return;
        };
        match press {
            // The field the keyboard is in carries the key out as its own press does: Enter, which
            // submits what it holds there.
            Press::Commit => {
                self.enter_press(ctx);
            }
            // The keyboard goes to the field the key leads to, which takes it from there.
            Press::Lead { field, select } => {
                if select
                    && let Some(input) =
                        tilo_ui_base::widget::find_test_id_mut(self.body.as_mut(), &field).and_then(
                            tilo_ui_base::widget::find_mut::<tilo_ui_controls::widget::TextInput>,
                        )
                    && !input.is_disabled()
                {
                    input.select_all();
                }
                self.focus_request = Some(field);
                self.take_events();
            }
            // The control that declares the action runs it.
            Press::Run(node_key, event, value) => {
                self.note_key_control(Some(&node_key));
                self.act(UiEvent::Fire(node_key, event, value, None));
                self.take_events();
            }
            // A key the window answers for an action no control of its tree declares: the action
            // runs from its address, as choosing it in the palette does.
            Press::RunAction(address) => {
                let press = self.events.take_press();
                self.invoke_action(address, None, press);
                self.take_events();
            }
        }
        *ctx.handled = true;
    }

    fn keeps_input(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        modifiers: ui::winit::event::Modifiers,
    ) -> bool {
        // A press the window's controls reported since the last event counts: the key may follow
        // it in the same frame.
        self.take_events();
        self.note_focus_landed();
        // The question is already on screen. Its keys must not wait for
        // the press that the editor's earlier typing still belongs to.
        if matches!(self.departure, Some(departure::Departure::Asking { .. }))
            && matches!(event, ui::winit::event::WindowEvent::KeyboardInput { .. })
        {
            return false;
        }
        self.keeps_for_answer(event, modifiers) || self.body.keeps_input(event, modifiers)
    }

    /// Let go of letters no field took, and answer a login left waiting for its helper or vault.
    fn serve_deadline(&mut self, now: tilo_process_services::time::Instant) -> bool {
        let let_go = self.let_go_of_unplaced_typing(now);
        let login = self
            .page
            .borrow_mut()
            .as_mut()
            .is_some_and(|page| page.expire_logins(now));
        self.inner_mut().serve_deadline(now) || let_go || login
    }

    fn take_focus_request(&mut self) -> Option<String> {
        // No field: the view ended the keyboard's place in an editor (`blur()`), or the editor
        // now edits another record.
        if std::mem::take(&mut self.keys.blur_request) {
            return Some(String::new());
        }
        let request = self
            .focus_request
            .take()
            .or_else(|| self.body.take_focus_request());
        // A question's field is the form's own keyboard: the modal routes what the person types
        // to that field, and the window's tree is told to focus no control for it.
        if let Some(field) = &request
            && !field.is_empty()
            && self.form.as_ref().is_some_and(|form| form.has_field(field))
        {
            // The modal routes what the person types to its own field, and the window's tree is
            // told to focus no control for it: the field stands where the modal put it, and
            // every key typed on its way is held in the form until the question closes.
            self.landing = None;
            self.focus_asked = Some(field.clone());
            return None;
        }
        // The first place the window's view puts the keyboard is the one a person typing ahead
        // waits for; a keyboard the app moves later, when no press of theirs asks for it, is no
        // such answer. A view that stands without a field has placed none.
        let first_view = !self.first_view_over;
        // The app places the keyboard now: what the person typed while it was on its way is the
        // field's it is arriving in, and goes at once rather than waiting on a frame that no
        // longer owes anything for it.
        if let Some(field) = &request {
            if !field.is_empty() {
                self.first_view_over = true;
            }
            self.landing = None;
            self.focus_asked = (!field.is_empty()).then(|| field.clone());
            // Letters kept since the app's last answer, which no field took, go only to the focus
            // that answers the press they were typed after, or to the field a window's first view
            // opens: a keyboard move of the app's own later is not their field's.
            if !field.is_empty() && self.keeps_typing_ahead() {
                let takes_text = self.form.as_ref().is_some_and(|form| form.has_field(field))
                    || matches!(
                        self.bound.borrow().get(field.as_str()),
                        Some(Value::Text(_) | Value::Rich(_))
                    );
                let (unplaced, kept) = self.take_unplaced_typing();
                self.typed = kept;
                self.note_kept_typing();
                let answer = self.answer_for;
                let may_take = takes_text
                    && !unplaced.is_empty()
                    && unplaced.iter().all(|typed| {
                        (first_view && typed.after == 0)
                            || answer.is_some_and(|answered| typed.after == answered)
                    });
                if may_take {
                    let text: String = unplaced.iter().map(|typed| typed.held.texts().1).collect();
                    self.hold_before_landing(field, &text);
                } else {
                    for typed in &unplaced {
                        self.say_unplaced(typed);
                    }
                }
            }
            self.send_typed();
        }
        request
    }

    fn take_structure_dirty(&mut self) -> bool {
        let dirty = std::mem::take(&mut self.structure_dirty);
        self.body.take_structure_dirty() || dirty
    }

    /// The host skipped its frame because the window's page would not settle: the page is
    /// replaced by the platform's error state, saying why, rather than the person left the frame
    /// before it. Try again builds the app's last view again.
    fn layout_failed(&mut self, why: &str) -> bool {
        if self.failed.as_deref() == Some(why) {
            return false;
        }
        tracing::error!(app = %self.app_id, why, "a window's page could not be laid out");
        self.retry = Retry::Rebuild;
        self.show_error(why);
        true
    }

    /// The window's own changes (a shell built, a bar shown) rebuild; what its body describes (a
    /// column's content changed in place) stays described.
    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        let own =
            tilo_ui_base::widget::StructureChange::of(std::mem::take(&mut self.structure_dirty));
        own.join(self.body.take_structure_change())
    }
}

/// What a page's file input takes, as the window asks the host's picker for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFiles {
    /// The chooser's own title, empty for the picker's.
    pub title: String,
    /// One file or more.
    pub several: bool,
    /// One folder, with what it holds.
    pub folder: bool,
    /// What the input accepts, a hint to the picker and never a rule the page may rely on.
    pub accept: Vec<String>,
}

/// The person's own picker, as the window needs it: the files an input takes, answered with
/// exactly the paths the person chose there, or none when they cancelled. A host implements it
/// over its chooser; the window never draws a picker of its own.
pub trait PagePicker: Send + Sync {
    fn pick(&self, files: &PageFiles) -> Vec<String>;

    /// Ask the person where to save a completed transfer, on a worker. A
    /// successful commit gives the chosen name and reference. Cancellation
    /// gives no file.
    ///
    /// # Errors
    /// The host cannot choose, write or commit the file.
    #[cfg(not(target_arch = "wasm32"))]
    fn save_download(
        &self,
        name: &str,
        source: std::fs::File,
        cancel: &tilo_process_services::portal::PickCancellation,
    ) -> tilo_page_engine::SaveResult {
        let _ = (name, source, cancel);
        Err("This window has no save dialog".to_owned())
    }
}

/// Of the nodes a call drew, the outermost ones layout placed: a window on a canvas the call
/// holds stands where the canvas puts it, and says nothing of the room the call was given.
fn outermost_placed(nodes: &[(usize, String)], placed: impl Fn(&String) -> bool) -> Vec<&String> {
    let top = nodes
        .iter()
        .filter(|(_, node)| placed(node))
        .map(|(depth, _)| *depth)
        .min();
    nodes
        .iter()
        .filter(|(depth, _)| Some(*depth) == top)
        .map(|(_, node)| node)
        .collect()
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "event_action_tests.rs"]
mod event_action_tests;

#[cfg(test)]
#[path = "default_focus_tests.rs"]
mod default_focus_tests;

#[cfg(test)]
#[path = "motion_tests.rs"]
mod motion_tests;

#[cfg(test)]
#[path = "window_motion_tests.rs"]
mod part_motion_tests;

#[cfg(test)]
#[path = "swap_tests.rs"]
mod swap_tests;

#[cfg(test)]
#[path = "swapped_component_tests.rs"]
mod swapped_component_tests;
