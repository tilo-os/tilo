//! `NavList` — the one navigation list. Every sidebar in Tilo lists its destinations with a
//! `NavList`: mailboxes, channels, playlists, settings categories, places.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use vello::kurbo::{Point, Rect};
use vello::peniko::Color;

use self::nav_row::{NavCount, nav_row_height};
use crate::widget::attached::MenuPart;
use crate::{widget::ListModel, widget::RowStatus, widget::VirtualList};
use model::{NavModel, NavRowData, NavRowKind, NavState};
use row::{NavPaint, NavRow};
use tilo_ui_base::LocalState;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::local_state::LocalBinding;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{reorder::DropPlacement, reorder::DropTarget, reorder::ReorderDrop};
use tilo_ui_base::{widget::AppModel, widget::ModelPath, widget::Theme, widget::Tone};
use tilo_ui_controls::{widget::FilterCount, widget::Filterable};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, Debug, PartialEq)]
pub struct NavSection {
    pub id: String,
    /// Sentence case ("Mailboxes", "On this device"). An empty title draws
    /// no header: the items stand at the top level.
    pub title: String,
    pub collapsible: bool,
    pub collapsed: bool,
    /// A trailing action on the header (usually "New …" with
    /// [`Icon::Plus`]); reported through [`NavList::on_section_action`].
    pub trailing_action: Option<NavAction>,
    pub summary: Option<String>,
    pub empty_caption: Option<String>,
    pub pending: u8,
    pub filterable: bool,
    /// The colour the section is marked in, from the theme's series: a dot before its heading,
    /// where the account a group of calendars comes from has a colour, or a notebook's own.
    pub tone: Option<tilo_ui_base::chart_palette::SeriesTone>,
    /// The title can be renamed in place ([`NavList::on_rename_action`]).
    pub editable_title: bool,
    /// The header has a menu ([`NavList::on_context_menu`]).
    pub menu: bool,
    pub items: Vec<NavItem>,
}

impl NavSection {
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>, items: Vec<NavItem>) -> Self {
        Self::new_owned(id.into(), title.into(), items)
    }

    /// [`Self::new`] once its text is owned: one copy in the toolkit
    /// rather than one in every app that calls the generic constructor.
    fn new_owned(id: String, title: String, items: Vec<NavItem>) -> Self {
        Self {
            id,
            title,
            collapsible: false,
            collapsed: false,
            trailing_action: None,
            summary: None,
            empty_caption: None,
            pending: 0,
            filterable: false,
            tone: None,
            editable_title: false,
            menu: false,
            items,
        }
    }

    #[must_use]
    pub fn untitled(id: impl Into<String>, items: Vec<NavItem>) -> Self {
        Self::new(id, "", items)
    }

    #[must_use]
    pub fn collapsible(mut self) -> Self {
        self.collapsible = true;
        self
    }

    #[must_use]
    pub fn collapsed(mut self) -> Self {
        self.collapsible = true;
        self.collapsed = true;
        self
    }

    #[must_use]
    pub fn trailing_action(mut self, action: NavAction) -> Self {
        self.trailing_action = Some(action);
        self
    }

    /// A summary below the heading, shown with the open section's contents.
    #[must_use]
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// What the section says while it holds nothing ("No drafts"): one
    /// sentence, in tertiary ink, where its first row would be.
    #[must_use]
    pub fn empty_caption(mut self, caption: impl Into<String>) -> Self {
        self.empty_caption = Some(caption.into());
        self
    }

    /// While the section has no items because they are still being read, `rows` rows stand in
    /// for them: the shape of a row (its icon and its label), in the skeleton tone, so nothing
    /// moves when the items arrive.
    #[must_use]
    pub fn pending(mut self, rows: u8) -> Self {
        self.pending = rows;
        self
    }

    /// Let the window's search narrow this section's items: the window bar's field, or a
    /// shell's own [`super::NavShell::with_filter`] field. The section draws no field itself.
    #[must_use]
    pub fn filterable(mut self) -> Self {
        self.filterable = true;
        self
    }

    /// The person can rename the section in place: F2 on its header, or
    /// [`NavFeed::begin_rename`] from its menu.
    #[must_use]
    pub fn editable_title(mut self) -> Self {
        self.editable_title = true;
        self
    }

    /// A dot in the theme's series place `tone`, before the section's heading: the colour the
    /// group has of its own (the account a set of calendars comes from), kept as the palette's
    /// name so it follows the theme it is drawn on.
    #[must_use]
    pub fn tone(mut self, tone: tilo_ui_base::chart_palette::SeriesTone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// The header asks for its menu as an item's row does: a right click, a
    /// long press, the Menu key ([`NavList::on_context_menu`], with the
    /// section's id).
    #[must_use]
    pub fn with_menu(mut self) -> Self {
        self.menu = true;
        self
    }
}

/// A command offered on a row or a section header: an icon, and the name it
/// is announced and tooltipped by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavAction {
    pub id: String,
    pub icon: Icon,
    pub label: String,
    /// Pressing it asks for the row's menu ([`NavList::on_context_menu`])
    /// instead of reporting the action.
    pub opens_menu: bool,
    /// What pressing it does, as the identity anyone presses it by
    /// ([`tilo_ui_base::component::Event::identity`]): said on the button the row draws, so a
    /// person, a screen reader and an agent reach it by what it does in every language.
    pub does: Option<String>,
}

impl NavAction {
    #[must_use]
    pub fn new(id: impl Into<String>, icon: Icon, label: impl Into<String>) -> Self {
        Self::new_owned(id.into(), icon, label.into())
    }

    /// [`Self::new`] once its text is owned: one copy in the toolkit
    /// rather than one in every app that calls the generic constructor.
    fn new_owned(id: String, icon: Icon, label: String) -> Self {
        Self {
            id,
            icon,
            label,
            opens_menu: false,
            does: None,
        }
    }

    /// The row's "More" action: pressing it opens the row's menu under the
    /// action, the same menu a right click opens.
    #[must_use]
    pub fn opens_context_menu(mut self) -> Self {
        self.opens_menu = true;
        self
    }
}

/// Something a [`NavItem`] is also found by: a thing it holds, by its name
/// and the other words for it, or words for the destination itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavSearchTerm {
    pub name: Option<String>,
    /// Other words that find it; a word matches a query at a word start.
    pub words: Vec<String>,
}

impl NavSearchTerm {
    /// A thing the destination holds, found by `name`.
    #[must_use]
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            words: Vec::new(),
        }
    }

    /// Words that find the destination itself; the row shows nothing more.
    #[must_use]
    pub fn words(words: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            name: None,
            words: words.into_iter().map(Into::into).collect(),
        }
    }

    #[must_use]
    pub fn also(mut self, words: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.words.extend(words.into_iter().map(Into::into));
        self
    }

    /// Whether `query` (folded) finds this term: at the start of a word of
    /// its name or of one of its words, so "light" finds "Night light" and
    /// "light mode" but not "flight mode".
    fn matches(&self, query: &str) -> bool {
        self.name
            .iter()
            .chain(&self.words)
            .any(|text| matches_word_start(text, query))
    }
}

/// Whether `query` occurs in `text` (both folded) where a word starts.
fn matches_word_start(text: &str, query: &str) -> bool {
    let text = tilo_ui_base::text_match::normalize_search_text(text);
    let mut before: Option<char> = None;
    text.char_indices().any(|(at, here)| {
        let starts_word = before.is_none_or(|before| !before.is_alphanumeric());
        before = Some(here);
        starts_word && text.get(at..).is_some_and(|rest| rest.starts_with(query))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavItem {
    /// Stable across rebuilds; selection, expansion and focus follow it.
    pub id: String,
    pub label: String,
    /// The resource the place shows, when it is one (a conversation, a project): what the
    /// list chooses as the place shown while a window shows that resource, whatever its id is
    /// ([`NavList::select_naming`]).
    pub resource: Option<String>,
    pub icon: Option<Icon>,
    pub count: Option<NavCount>,
    /// Show the list's item actions ([`NavList::item_actions`]) on this row
    /// on hover and focus.
    pub actions: bool,
    pub children: Vec<NavItem>,
    pub expanded: bool,
    pub ensure_expanded: bool,
    /// Other items may be dragged into this one ([`NavList::on_move`]).
    pub drop_target: bool,
    /// The label can be renamed in place ([`NavList::on_rename_action`]).
    pub editable_label: bool,
    /// Choosing the row does something beyond showing a place (joining a
    /// call), so a click or Enter chooses it and the arrow keys only pass it
    /// ([`Self::chosen_by_press`]).
    pub chosen_by_press: bool,
    pub secondary: Option<String>,
    pub meta: Option<String>,
    pub status: Option<NavItemStatus>,
    pub status_label: Option<(String, Tone)>,
    pub badge: Option<String>,
    pub swatch: Option<Color>,
    /// The colour it is marked in, from the theme's series: what `swatch` is, by a name, so the
    /// dot follows the theme rather than a colour a view baked in.
    pub tone: Option<tilo_ui_base::chart_palette::SeriesTone>,
    pub art: Option<NavArt>,
    pub checked: Option<bool>,
    pub level: Option<f32>,
    pub presence: Vec<String>,
    pub person: Option<NavPerson>,
    pub unread: bool,
    /// The key assistive technology and tests address the row by; the
    /// default is `nav:item:{id}`.
    pub semantic_key: Option<String>,
    /// What choosing the place does, as the identity anyone presses it by
    /// ([`tilo_ui_base::component::Event::identity`]): said on the row, so a person, a screen
    /// reader and an agent reach it by what it does in every language.
    pub does: Option<String>,
    /// What else the row is found by when the list is filtered: the things the destination
    /// holds ("Tap to click" on a touchpad page) and the words people use for them.
    pub search_terms: Vec<NavSearchTerm>,
}

/// A picture in a row's icon place ([`NavItem::art`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NavArt {
    /// What the picture is of; its initials stand in while there is none.
    pub name: String,
    pub image: Option<vello::peniko::ImageData>,
}

/// The person a row stands for ([`NavItem::person`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NavPerson {
    /// Who they are, which picks their face ([`tilo_ui_base::widget::AvatarFace::member`]).
    pub who: tilo_actions::Actor,
    /// Their colour in the workspace, ringing the avatar; `None` takes the colour their
    /// identity carries ([`AvatarFace::new`]), which every window paints the same.
    pub colour: Option<Color>,
    pub speaking: bool,
    /// The name their initials come from, when the label says more than
    /// their name ("Dana (via Discord)"); else the label.
    pub name: Option<String>,
    /// Their picture; their initials stand in while there is none.
    pub image: Option<vello::peniko::ImageData>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavItemStatus(RowStatus);

impl NavItemStatus {
    #[must_use]
    pub fn row_status(&self) -> RowStatus {
        self.0
    }
}

impl NavItem {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new_owned(id.into(), label.into())
    }

    /// [`Self::new`] once its text is owned: one copy in the toolkit
    /// rather than one in every app that calls the generic constructor.
    fn new_owned(id: String, label: String) -> Self {
        Self {
            id,
            label,
            resource: None,
            icon: None,
            count: None,
            actions: true,
            children: Vec::new(),
            expanded: false,
            ensure_expanded: false,
            drop_target: false,
            editable_label: false,
            chosen_by_press: false,
            secondary: None,
            meta: None,
            status: None,
            status_label: None,
            badge: None,
            swatch: None,
            tone: None,
            art: None,
            person: None,
            unread: false,
            checked: None,
            level: None,
            presence: Vec::new(),
            semantic_key: None,
            does: None,
            search_terms: Vec::new(),
        }
    }

    /// Also found, when the list is filtered, by `terms`: what the
    /// destination holds and the words people use for it.
    #[must_use]
    pub fn search_terms(mut self, terms: impl IntoIterator<Item = NavSearchTerm>) -> Self {
        self.search_terms = terms.into_iter().collect();
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A quiet count (items in a folder). Zero shows nothing: a count means
    /// something wants attention, and nothing does.
    #[must_use]
    pub fn count(mut self, count: u32) -> Self {
        self.count = (count > 0).then_some(NavCount::Neutral(count));
        self
    }

    /// A count that wants attention (unread, mentions): the list's one
    /// filled badge, in the person's colour. Zero shows nothing.
    #[must_use]
    pub fn live_count(mut self, count: u32) -> Self {
        self.count = (count > 0).then_some(NavCount::Live(count));
        self
    }

    #[must_use]
    pub fn children(mut self, children: Vec<NavItem>) -> Self {
        self.children = children;
        self
    }

    #[must_use]
    pub fn expanded(mut self) -> Self {
        self.expanded = true;
        self
    }

    /// Open this item whenever the sections are handed over, even where the
    /// person folded it: the place the app is revealing (the database a
    /// connection just opened).
    #[must_use]
    pub fn ensure_expanded(mut self) -> Self {
        self.expanded = true;
        self.ensure_expanded = true;
        self
    }

    #[must_use]
    pub fn drop_target(mut self) -> Self {
        self.drop_target = true;
        self
    }

    #[must_use]
    pub fn editable_label(mut self) -> Self {
        self.editable_label = true;
        self
    }

    /// Choosing the row does something beyond showing a place, as a call's
    /// row joins the call: a click or Enter chooses it, and the arrow
    /// keys move past it to the rows beyond without choosing it, so walking
    /// the list never joins a call on the way.
    #[must_use]
    pub fn chosen_by_press(mut self) -> Self {
        self.chosen_by_press = true;
        self
    }

    #[must_use]
    pub fn without_actions(mut self) -> Self {
        self.actions = false;
        self
    }

    /// One `Caption` line under the label (a host and port, a schedule).
    /// It elides; the row grows to hold it. An empty line is no line: an app that says
    /// `secondary: if hidden { "Hidden" } else { "" }` keeps the list's own rhythm while nothing
    /// is hidden.
    #[must_use]
    pub fn secondary(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.secondary = (!text.trim().is_empty()).then_some(text);
        self
    }

    #[must_use]
    pub fn meta(mut self, text: impl Into<String>) -> Self {
        self.meta = Some(text.into());
        self
    }

    /// A status dot at the trailing edge: a drive's health, a connection's
    /// state, an account that needs attention, a person's presence.
    #[must_use]
    pub fn status(mut self, status: RowStatus) -> Self {
        self.status = Some(NavItemStatus(status));
        self
    }

    #[must_use]
    pub fn status_label(mut self, label: impl Into<String>, tone: Tone) -> Self {
        self.status_label = Some((label.into(), tone));
        self
    }

    /// A short leading code that classifies the row (`GET`, `POST`). The
    /// codes of one section share a column, so their labels line up.
    #[must_use]
    pub fn badge(mut self, code: impl Into<String>) -> Self {
        self.badge = Some(code.into());
        self
    }

    #[must_use]
    pub fn swatch(mut self, color: Color) -> Self {
        self.swatch = Some(color);
        self
    }

    /// A dot in the theme's series place `tone`, in the icon's place: the colour a place has of
    /// its own, kept as the palette's name so it follows the theme it is drawn on.
    #[must_use]
    pub fn tone(mut self, tone: tilo_ui_base::chart_palette::SeriesTone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// A small rounded picture in the icon's place: what the destination holds (an album's
    /// cover), or the initials of `name` while it has none.
    #[must_use]
    pub fn art(mut self, name: impl Into<String>, image: Option<vello::peniko::ImageData>) -> Self {
        self.art = Some(NavArt {
            name: name.into(),
            image,
        });
        self
    }

    /// A checkbox in the leading slot (a calendar shown or hidden).
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// A usage bar under the label, `fraction` of it filled (a backup
    /// destination's space).
    #[must_use]
    pub fn level(mut self, fraction: f32) -> Self {
        self.level = Some(fraction.clamp(0.0, 1.0));
        self
    }

    #[must_use]
    pub fn presence(mut self, identity: impl Into<String>) -> Self {
        self.presence.push(identity.into());
        self
    }

    /// The row stands for a person (someone in a call): their avatar, in `colour`, in the
    /// icon's place, ringed while `speaking`.
    #[must_use]
    pub fn person(
        mut self,
        who: impl Into<tilo_actions::Actor>,
        colour: Option<Color>,
        speaking: bool,
    ) -> Self {
        self.person = Some(NavPerson {
            who: who.into(),
            colour,
            speaking,
            name: None,
            image: None,
        });
        self
    }

    /// The face of the person the row stands for ([`Self::person`]): the
    /// name their initials come from and their picture.
    #[must_use]
    pub fn person_face(
        mut self,
        name: impl Into<String>,
        image: Option<vello::peniko::ImageData>,
    ) -> Self {
        if let Some(person) = &mut self.person {
            person.name = Some(name.into());
            person.image = image;
        }
        self
    }

    #[must_use]
    pub fn unread(mut self, unread: bool) -> Self {
        self.unread = unread;
        self
    }

    /// The key assistive technology, agents and tests address the row by.
    #[must_use]
    pub fn semantic_key(mut self, key: impl Into<String>) -> Self {
        self.semantic_key = Some(key.into());
        self
    }

    #[must_use]
    pub fn resource(mut self, id: impl Into<String>) -> Self {
        self.resource = Some(id.into());
        self
    }
}

/// Where a dragged item lands (see [`NavList::on_move`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavDrop {
    /// Into a drop target, as its last child.
    Into(String),
    /// Just before this item.
    Before(String),
    /// Just after this item.
    After(String),
}

fn count_items(items: &[NavItem]) -> usize {
    items
        .iter()
        .map(|item| 1usize.saturating_add(count_items(&item.children)))
        .sum()
}

type Callback<A> = Option<Box<dyn FnMut(A)>>;

/// The id the app gave the item or section a row key names
/// (`item:{id}` → `id`).
fn app_id(key: &str) -> &str {
    key.strip_prefix("item:")
        .or_else(|| key.strip_prefix("section:"))
        .unwrap_or(key)
}

/// The row key a row control's semantic target names: `section-action:{key}`,
/// `row-action:{index}:{key}`, `check:{key}`.
fn control_row(target: &str) -> Option<&str> {
    target
        .strip_prefix("section-action:")
        .or_else(|| target.strip_prefix("check:"))
        .or_else(|| {
            target
                .strip_prefix("row-action:")
                .and_then(|rest| rest.split_once(':'))
                .map(|(_, key)| key)
        })
}

#[derive(Default)]
struct NavShared {
    checkable: HashSet<String>,
    /// The row keys of items a press chooses and the arrow keys only pass
    /// ([`NavItem::chosen_by_press`]).
    chosen_by_press: HashSet<String>,
    item_actions: Vec<String>,
    section_actions: HashMap<String, String>,
    view: Callback<String>,
    selection_actions: HashMap<String, tilo_ui_base::widget::ActionEmitter<()>>,
    component_places: HashSet<String>,
    section_add_actions: HashMap<String, tilo_ui_base::widget::ActionEmitter<()>>,
    component_adds: HashSet<String>,
    selection_emitted: bool,
    /// What the list's gestures run as published actions ([`NavList::item_action`]
    /// and the rest of `bound.rs`).
    bound: bound::NavBindings,
    on_action: Option<Box<dyn FnMut(&str, &str)>>,
    on_section_action: Option<Box<dyn FnMut(&str, &str)>>,
    /// What a [`NavFeed`] hears of renames and checks.
    on_rename: Option<Box<dyn FnMut(&str, String)>>,
    on_check: Option<Box<dyn FnMut(&str, bool)>>,
    on_move: Option<Box<dyn FnMut(&str, NavDrop)>>,
    on_expand: Option<Box<dyn FnMut(&str, bool)>>,
    on_delete: Callback<String>,
    on_menu: Option<Box<dyn FnMut(&str, Rect, Point)>>,
    /// A row's menu the list engine was asked for: the row's key, its box
    /// and where the menu opens. The list answers it with the row's lift.
    asked_menu: Option<(String, Rect, Point)>,
    binding: Option<LocalBinding<Option<String>>>,
    selected: Option<String>,
    navigated: bool,
}

impl NavShared {
    /// Whether choosing destination `id` runs an action that is unavailable now.
    fn blocked(&self, id: &str) -> bool {
        self.selection_actions
            .get(id)
            .is_some_and(|action| !action.is_available())
    }

    /// The person chose the row of `key`: a click, or the keyboard moving
    /// the selection.
    fn choose(&mut self, key: &str) {
        let Some(id) = key.strip_prefix("item:").map(str::to_owned) else {
            return;
        };
        if self.blocked(&id) {
            return;
        }
        self.navigated = true;
        if self.selected.as_deref() == Some(id.as_str()) {
            if let Some(action) = self.selection_actions.get_mut(&id) {
                let _ = action.emit(());
            } else if let Some(view) = self.view.as_mut() {
                view(id.clone());
            }
            self.selection_emitted = false;
            return;
        }
        self.selection_emitted = false;
        self.selected = Some(id.clone());
        if let Some(binding) = self.binding.as_mut() {
            binding.publish(&Some(id.clone()));
        }
        if let Some(action) = self.selection_actions.get_mut(&id) {
            let _ = action.emit(());
            self.selection_emitted = true;
        } else if let Some(view) = self.view.as_mut() {
            view(id);
        }
    }

    /// The person activated the row of `key` (Enter): the chosen
    /// destination's screen opens again.
    fn activate(&mut self, key: &str) {
        let Some(id) = key.strip_prefix("item:").map(str::to_owned) else {
            return;
        };
        if self.blocked(&id) {
            return;
        }
        self.navigated = true;
        if std::mem::take(&mut self.selection_emitted) {
            return;
        }
        if let Some(action) = self.selection_actions.get_mut(&id) {
            let _ = action.emit(());
        } else {
            self.choose(key);
        }
    }

    fn run_item_action(&mut self, key: &str, index: usize) {
        let Some(action) = self.item_actions.get(index).cloned() else {
            return;
        };
        let id = app_id(key).to_owned();
        if let Some(emitter) = self.bound.items.get_mut(&action) {
            bound::emit(emitter, id);
        } else if let Some(callback) = self.on_action.as_mut() {
            callback(&id, &action);
        }
    }

    fn run_section_action(&mut self, key: &str) -> bool {
        let Some(action) = self.section_actions.get(key).cloned() else {
            return false;
        };
        let section = app_id(key).to_owned();
        if let Some(emitter) = self.bound.sections.get_mut(&action) {
            bound::emit(emitter, section);
        } else if let Some(emitter) = self.section_add_actions.get_mut(key) {
            let _ = emitter.emit(());
        } else if let Some(callback) = self.on_section_action.as_mut() {
            callback(&section, &action);
        }
        true
    }

    /// Ask the host for the menu of the row of `key`, the row marked by
    /// `lift`, at `at`.
    fn report_menu(&mut self, key: &str, lift: Rect, at: Point) {
        if let Some(callback) = self.on_menu.as_mut() {
            callback(app_id(key), lift, at);
        }
    }
}

pub struct NavList {
    list: Box<VirtualList<NavModel>>,
    shared: Rc<RefCell<NavShared>>,
    paint: Rc<RefCell<NavPaint>>,
    state: NavState,
    sections: Vec<NavSection>,
    filter: String,
    /// The state the filter is kept in ([`Self::bind_filter`]).
    filter_binding: Option<LocalBinding<String>>,
    source: Option<NavSource>,
    /// The app declared its places come under headings, even while none
    /// has loaded yet ([`Self::with_headings`]).
    headings: bool,
    /// The feed the list answers "which place is here?" through, for a
    /// drag the app runs over it ([`NavFeed::place_at`]).
    feed: Option<NavFeed>,
    /// The name assistive technology, agents and tests read for the list as
    /// a whole: what it narrows, apart from the app's own title.
    semantic_key: Option<String>,
    row_actions: Vec<NavAction>,
    key: String,
    /// A drag staged for a capture, shown once the rows stand placed
    /// ([`Self::stage_drag`]).
    staged_drag: Option<(String, String)>,
    /// The menu each row offers, by row key (`item:<key>`, `section:<id>`): the parts its view
    /// placed ([`NavList::set_row_menus`]). The list paints the menu itself, so a row's commands
    /// run where the row stands rather than through the host's menu.
    row_menus: Rc<RefCell<HashMap<String, Vec<MenuPart>>>>,
}

/// What a followed list reads: the sections and the chosen destination, or
/// `None` while the state cannot be read (it is borrowed elsewhere).
type NavSource = Box<dyn FnMut() -> Option<(Vec<NavSection>, Option<String>)>>;

impl NavList {
    /// Erase the widget type in the SDK, keeping the navigation list's widget
    /// implementation in the shared runtime rather than in each thin app.
    /// The boxed widget still downcasts to `NavList`.
    #[must_use]
    pub fn into_widget(self) -> Box<dyn tilo_ui_base::widget::Widget> {
        Box::new(self)
    }

    #[must_use]
    pub fn new(sections: Vec<NavSection>) -> Self {
        let state = NavState::default();
        let model = model::build(&sections, "", &state);
        let shared = Rc::new(RefCell::new(NavShared::default()));
        let paint = Rc::new(RefCell::new(NavPaint::default()));
        let row_paint = Rc::clone(&paint);
        let (select_shared, activate_shared, rename_shared, delete_shared) = (
            Rc::clone(&shared),
            Rc::clone(&shared),
            Rc::clone(&shared),
            Rc::clone(&shared),
        );
        let list = VirtualList::with_selection_delegate(
            model,
            tilo_ui_base::num::f32_of_f64(nav_row_height(&Theme::dark())),
            move |model: &NavModel, index, _key, build| {
                let row = model.row(index).cloned().unwrap_or(NavRowData {
                    key: String::new(),
                    kind: NavRowKind::Pending { id: String::new() },
                });
                Box::new(NavRow::new(row, Rc::clone(&row_paint), build.selection))
            },
        )
        .filling()
        .flush()
        .navigation_scrollbar()
        .rows_paint_focus()
        .selection_follows_focus()
        .with_semantic_key(Clone::clone)
        .on_select(move |key, _| select_shared.borrow_mut().choose(&key))
        .on_activate(move |key| activate_shared.borrow_mut().activate(&key))
        .on_rename(move |key, title| {
            let mut shared = rename_shared.borrow_mut();
            let id = app_id(&key).to_owned();
            if let Some(emitter) = shared.bound.rename.as_mut() {
                bound::emit(emitter, (id, title));
            } else if let Some(callback) = shared.on_rename.as_mut() {
                callback(&id, title);
            }
        })
        .on_delete(move |key| {
            let mut shared = delete_shared.borrow_mut();
            let Some(id) = key.strip_prefix("item:").map(str::to_owned) else {
                return;
            };
            if let Some(emitter) = shared.bound.delete.as_mut() {
                bound::emit(emitter, id);
            } else if let Some(callback) = shared.on_delete.as_mut() {
                callback(id);
            }
        });
        // A row's own menu is the list's: it opens where the row stands and paints over the
        // rows, with the parts its view placed. A list the host gives a menu reporter replaces
        // this one ([`Self::on_context_menu`]).
        let row_menus: Rc<RefCell<HashMap<String, Vec<MenuPart>>>> = Rc::default();
        let reading = Rc::clone(&row_menus);
        let offering = Rc::clone(&row_menus);
        let list = list.with_context_menu_offered_by(
            move |_model: &NavModel, key: &String| offering.borrow().contains_key(key),
            move |_model: &NavModel, key: Option<&String>| {
                let Some(parts) = key.and_then(|key| {
                    reading
                        .borrow()
                        .get(key)
                        .map(|parts| parts.iter().map(MenuPart::again).collect::<Vec<_>>())
                }) else {
                    return Vec::new();
                };
                let entries = crate::widget::attached::menu_entries(parts);
                entries
                    .into_iter()
                    .map(crate::widget::MenuEntry::into_item)
                    .collect()
            },
            |_, _| {},
        );
        let list = Self {
            list: Box::new(list),
            shared,
            paint,
            state,
            sections,
            filter: String::new(),
            filter_binding: None,
            source: None,
            headings: false,
            feed: None,
            semantic_key: None,
            row_actions: Vec::new(),
            key: String::new(),
            staged_drag: None,
            row_menus,
        };
        list.refresh_shared();
        list
    }

    fn refresh_shared(&self) {
        let model = self.list.model();
        let mut shared = self.shared.borrow_mut();
        shared.checkable = (0..model.len())
            .filter_map(|index| model.row(index))
            .filter(|row| model.is_checkable(&row.key))
            .map(|row| row.key.clone())
            .collect();
        shared.chosen_by_press = all_items(&self.sections)
            .into_iter()
            .filter(|item| item.chosen_by_press)
            .map(|item| format!("item:{}", item.id))
            .collect();
        shared.section_actions = self
            .sections
            .iter()
            .filter_map(|section| {
                let action = section.action_id()?;
                Some((format!("section:{}", section.id), action.to_owned()))
            })
            .collect();
    }

    #[must_use]
    pub fn with_id(self, id: impl Into<String>) -> Self {
        self.identified(id.into())
    }

    #[inline(never)]
    fn identified(mut self, id: String) -> Self {
        self.list = Box::new(self.list.with_id(id.clone()));
        self.key = id;
        self
    }

    #[must_use]
    pub fn with_accessible_name(self, name: impl Into<String>) -> Self {
        self.named(name.into())
    }

    #[inline(never)]
    fn named(mut self, name: String) -> Self {
        self.list = Box::new(self.list.with_accessible_name(name));
        self
    }

    /// The list's stable identity for assistive technology: its place in the
    /// window, on its own, for what it narrows rather than the app.
    #[must_use]
    pub fn with_semantic_key(self, key: impl Into<String>) -> Self {
        self.semantically_keyed(key.into())
    }

    #[inline(never)]
    fn semantically_keyed(mut self, key: String) -> Self {
        self.list = Box::new(self.list.with_id(key.clone()));
        self.semantic_key = Some(key);
        self
    }

    /// Choose `id` and bring its row into view. Does not report through
    /// [`Self::on_choose`].
    #[must_use]
    pub fn selected(mut self, id: &str) -> Self {
        self.set_selected(Some(id));
        self
    }

    /// Keep the chosen destination in `state`: the list shows what the state
    /// holds (and brings it into view) and writes the person's choice back.
    #[must_use]
    pub fn bind_selection(mut self, state: &LocalState<Option<String>>) -> Self {
        let (value, binding) = LocalBinding::new(state);
        self.set_selected(value.as_deref());
        self.shared.borrow_mut().binding = Some(binding);
        self
    }

    /// Keep the filter in `state`: the list narrows to what the state holds,
    /// and a filter given to the list (the window's search, through its
    /// [`Filterable`]) is written back, so a view reads what the person
    /// searches for from its own state.
    #[must_use]
    pub fn bind_filter(mut self, state: &LocalState<String>) -> Self {
        let (value, binding) = LocalBinding::new(state);
        self.set_filter(&value);
        self.filter_binding = Some(binding);
        self
    }

    /// Keep the list in step with app state: `source` answers the sections and the chosen
    /// destination, read now and at every sync and update.
    #[must_use]
    pub fn follow(
        mut self,
        source: impl FnMut() -> Option<(Vec<NavSection>, Option<String>)> + 'static,
    ) -> Self {
        self.source = Some(Box::new(source));
        self.pull();
        self
    }

    /// Read the followed state; whether the list changed.
    fn pull(&mut self) -> bool {
        let Some((sections, selected)) = self.source.as_mut().and_then(|source| source()) else {
            return false;
        };
        let changed = sections != self.sections;
        self.set_sections(sections);
        if self.selected_id() == selected {
            return changed;
        }
        self.set_selected(selected.as_deref());
        true
    }

    /// Called with the item id when a destination is chosen, whether a click, a key or a screen
    /// reader chose it; `id` names the list.
    #[must_use]
    pub fn on_choose(self, id: impl Into<String>, f: impl FnMut(String) + 'static) -> Self {
        self.set_on_choose(f);
        self.with_id(id)
    }

    /// [`Self::on_choose`] after construction: what choosing a destination does.
    fn set_on_choose(&self, f: impl FnMut(String) + 'static) {
        self.shared.borrow_mut().view = Some(Box::new(f));
    }

    /// Bind each destination to its published typed action. Bound rows route
    /// selection through host ownership; unbound rows choose through
    /// [`Self::on_choose`].
    #[must_use]
    pub fn selection_actions(
        self,
        bindings: impl IntoIterator<Item = (String, tilo_actions::ActionBinding<()>)>,
    ) -> Self {
        self.shared.borrow_mut().selection_actions = bindings
            .into_iter()
            .map(|(id, binding)| {
                (
                    id,
                    tilo_ui_base::widget::ActionEmitter::new(tilo_ui_controls::Bind::bound(
                        binding,
                    )),
                )
            })
            .collect();
        self
    }

    /// Actions shown on hover and focus at the trailing edge of every item that has not opted
    /// out ([`NavItem::without_actions`]); reported with the item id and the action id through
    /// `on_action`.
    #[must_use]
    pub fn item_actions(
        mut self,
        actions: Vec<NavAction>,
        on_action: impl FnMut(&str, &str) + 'static,
    ) -> Self {
        self.row_actions = actions;
        self.shared.borrow_mut().on_action = Some(Box::new(on_action));
        self.with_installed_row_actions()
    }

    fn with_installed_row_actions(self) -> Self {
        self.paint.borrow_mut().actions = self
            .row_actions
            .iter()
            .map(|action| (action.icon, action.label.clone()))
            .collect();
        self.shared.borrow_mut().item_actions = self
            .row_actions
            .iter()
            .map(|action| action.id.clone())
            .collect();
        self
    }

    #[must_use]
    pub fn on_section_action(self, f: impl FnMut(&str, &str) + 'static) -> Self {
        self.set_section_action(f);
        self
    }

    fn set_section_action(&self, f: impl FnMut(&str, &str) + 'static) {
        self.shared.borrow_mut().on_section_action = Some(Box::new(f));
    }

    /// Bind places' selection and sections' adds to the actions a view bound to them: choosing
    /// a place or pressing a heading's add runs that action through the list's control API, as
    /// a destination bound with [`Self::selection_actions`] does.
    fn bind_actions(
        &self,
        places: &HashMap<String, tilo_ui_base::component::Event>,
        adds: &HashMap<String, tilo_ui_base::component::Event>,
    ) {
        let mut shared = self.shared.borrow_mut();
        for key in std::mem::take(&mut shared.component_places) {
            shared.selection_actions.remove(&key);
        }
        for (key, event) in places {
            if let tilo_ui_base::component::Event::Action(binding) = event {
                shared.selection_actions.insert(
                    key.clone(),
                    tilo_ui_base::widget::ActionEmitter::new(tilo_ui_controls::Bind::bound(
                        binding.clone(),
                    )),
                );
                shared.component_places.insert(key.clone());
            }
        }
        for key in std::mem::take(&mut shared.component_adds) {
            shared.section_add_actions.remove(&key);
        }
        for (key, event) in adds {
            if let tilo_ui_base::component::Event::Action(binding) = event {
                shared.section_add_actions.insert(
                    format!("section:{key}"),
                    tilo_ui_base::widget::ActionEmitter::new(tilo_ui_controls::Bind::bound(
                        binding.clone(),
                    )),
                );
                shared.component_adds.insert(format!("section:{key}"));
            }
        }
    }

    /// Report renames to `f`: how a [`NavFeed`] hears of them.
    fn on_rename(mut self, f: impl FnMut(&str, String) + 'static) -> Self {
        self.shared.borrow_mut().on_rename = Some(Box::new(f));
        self.list = Box::new(self.list.rename_on_double_click());
        self
    }

    /// Report checks to `f`: how a [`NavFeed`] hears of them.
    fn on_check(self, f: impl FnMut(&str, bool) + 'static) -> Self {
        self.shared.borrow_mut().on_check = Some(Box::new(f));
        self
    }

    /// Called with the item or section id and whether it is now open when
    /// the person folds or unfolds it, so the app can keep what was folded.
    #[must_use]
    pub fn on_expand(self, f: impl FnMut(&str, bool) + 'static) -> Self {
        self.shared.borrow_mut().on_expand = Some(Box::new(f));
        self
    }

    /// Called with the focused item's id when the person presses Delete
    /// (never Backspace, which belongs to whatever editor sits beside the
    /// list).
    #[must_use]
    pub fn on_delete(self, f: impl FnMut(String) + 'static) -> Self {
        self.shared.borrow_mut().on_delete = Some(Box::new(f));
        self
    }

    /// Called when the person asks for an item's menu: a right click or a long press on its
    /// row, the Menu key or Shift+F10 on it, or an item action that [opens the
    /// menu](NavAction::opens_context_menu).
    #[must_use]
    pub fn on_context_menu(mut self, f: impl FnMut(&str, Rect, Point) + 'static) -> Self {
        self.shared.borrow_mut().on_menu = Some(Box::new(f));
        let shared = Rc::clone(&self.shared);
        self.list = Box::new(self.list.with_row_menu_reporter(move |key, row, at| {
            shared.borrow_mut().asked_menu = Some((key, row, at));
        }));
        self
    }

    /// Bind where a dragged place lands to the event the app answers, as
    /// [`Self::on_move_action`] binds it in Rust: the place's key and the key it was dropped on,
    /// in that order.
    pub fn set_reorder_event(&mut self, reorder: tilo_ui_base::component::Event) {
        if reorder.is_none() {
            return;
        }
        let this = std::mem::replace(self, Self::new(Vec::new()));
        *self = this.on_move(move |source: &str, drop: NavDrop| {
            let target = match drop {
                NavDrop::Into(target) | NavDrop::Before(target) | NavDrop::After(target) => target,
            };
            reorder.fire(Some(tilo_ui_base::component::Value::List(vec![
                tilo_ui_base::component::Value::Text(source.to_owned()),
                tilo_ui_base::component::Value::Text(target),
            ])));
        });
    }

    /// Let the person drag items: into an item marked [`NavItem::drop_target`], or before and
    /// after items in the same section.
    #[must_use]
    pub fn on_move(self, f: impl FnMut(&str, NavDrop) + 'static) -> Self {
        self.shared.borrow_mut().on_move = Some(Box::new(f));
        self.with_reordering()
    }

    fn with_reordering(mut self) -> Self {
        let shared = Rc::clone(&self.shared);
        self.list = Box::new(self.list.with_reorder(
            |model: &NavModel, source: &String, target: &DropTarget<String>| {
                if !model.is_item(source) || !model.is_item(&target.key) {
                    return false;
                }
                match target.placement {
                    DropPlacement::Inside => model.takes_children(&target.key),
                    DropPlacement::Before | DropPlacement::After => true,
                }
            },
            move |_model: &mut NavModel, dropped: ReorderDrop<String>| {
                let source = app_id(&dropped.source).to_owned();
                let target = app_id(&dropped.target.key).to_owned();
                let drop = match dropped.target.placement {
                    DropPlacement::Inside => NavDrop::Into(target),
                    DropPlacement::Before => NavDrop::Before(target),
                    DropPlacement::After => NavDrop::After(target),
                };
                let mut shared = shared.borrow_mut();
                if let Some(emitter) = shared.bound.moves.as_mut() {
                    bound::emit(emitter, (source, drop));
                } else if let Some(callback) = shared.on_move.as_mut() {
                    callback(&source, drop);
                }
                // The app owns the order; the list changes when it hands
                // back new sections.
                false
            },
        ));
        self
    }

    /// The places come in groups under headings (a contact book's groups, a mail account's
    /// folders), even where none has loaded yet or the person has made none.
    #[must_use]
    pub fn with_headings(mut self) -> Self {
        self.headings = true;
        self
    }

    /// An icon-over-label compact rail (a workspace switcher, a channel
    /// rail). Section titles give way to space; counts become a mark;
    /// captions wrap to a second line before they elide.
    #[must_use]
    pub fn rail(mut self) -> Self {
        self.set_rail_rows(true);
        self
    }

    /// Paint the rows as a rail's tiles or as list rows; whether that
    /// changed. The rows change shape in place, keeping the selection,
    /// focus and scroll.
    fn set_rail_rows(&mut self, rail: bool) -> bool {
        if self.paint.borrow().rail == rail {
            return false;
        }
        self.paint.borrow_mut().rail = rail;
        self.list.update_model(|_| ());
        true
    }

    /// Replace the destinations, keeping the selection, expansion and focus
    /// of every id that is still there.
    pub fn set_sections(&mut self, sections: Vec<NavSection>) {
        if sections == self.sections {
            return;
        }
        self.sections = sections;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let selected = self.selected_id();
        let model = model::build(&self.sections, &self.filter, &self.state);
        let changed: Vec<String> = {
            let current = self.list.model();
            (0..model.len())
                .filter_map(|index| model.row(index))
                .filter(|row| current.row_of(&row.key) != Some(*row))
                .map(|row| row.key.clone())
                .collect()
        };
        self.list.update_model_changes(
            &[tilo_ui_base::collection_transition::ListModelChange::RowsChanged { keys: changed }],
            move |current| *current = model,
        );
        self.refresh_shared();
        self.select_quietly(selected.as_deref());
    }

    /// Do what the app asked through its feed: open or fold rows
    /// ([`NavFeed::set_open`]) and open a rename field
    /// ([`NavFeed::begin_rename`]). Whether anything changed.
    fn take_asks(&mut self) -> bool {
        let Some(feed) = self.feed.clone() else {
            return false;
        };
        let mut changed = false;
        for (key, open) in feed.take_openings() {
            if self.is_expanded(&key) != open {
                self.set_expanded(&key, open);
                changed = true;
            }
        }
        let Some(id) = feed.take_rename_request() else {
            return changed;
        };
        let Some(key) = self.row_key(&id) else {
            return changed;
        };
        self.list.reveal(&key);
        self.list.begin_rename(&key) || changed
    }

    /// The key of the row showing item or section `id`, when it shows.
    fn row_key(&self, id: &str) -> Option<String> {
        let model = self.list.model();
        model.row_id(id).and_then(|index| model.key_at(index))
    }

    /// Choose `id` (or nothing) without reporting it, and bring its row
    /// into view (once the list has a viewport, if it has none yet).
    pub fn set_selected(&mut self, id: Option<&str>) {
        if let Some(key) = self.select_quietly(id) {
            self.list.reveal(&key);
        }
    }

    /// Choose the place that names the resource `id`, without reporting it, when the list has
    /// one: the place follows the content the window shows.
    pub fn select_naming(&mut self, id: &str) -> bool {
        let Some(item) = self.list.model().item_naming(id).map(str::to_owned) else {
            return false;
        };
        self.set_selected(Some(&item));
        true
    }

    fn select_quietly(&mut self, id: Option<&str>) -> Option<String> {
        let key = id
            .map(|id| format!("item:{id}"))
            .filter(|key| self.list.model().is_item(key));
        match &key {
            Some(key) => {
                self.list.select_only(Some(key.clone()));
                self.list.focus_row(key.clone());
            }
            None => self.list.select_only(None),
        }
        self.shared.borrow_mut().selected = key.as_deref().map(app_id).map(str::to_owned);
        key
    }

    #[must_use]
    pub fn selected_id(&self) -> Option<String> {
        let model = self.list.model();
        self.list
            .selection()
            .stored_keys()
            .find(|key| model.is_item(key))
            .map(|key| app_id(key).to_owned())
    }

    /// How many things the chosen destination holds, where the list draws that count beside
    /// it: the number a column header of the same list would otherwise draw a second time.
    #[must_use]
    pub fn selected_count(&self) -> Option<NavCount> {
        let key = self.selected_id()?;
        all_items(&self.sections)
            .into_iter()
            .find(|item| item.id == key)
            .and_then(|item| item.count)
    }

    /// Whether the list is a compact rail of icons, where a count draws as a mark rather than
    /// as its number.
    #[must_use]
    pub fn is_rail(&self) -> bool {
        self.paint.borrow().rail
    }

    /// The person's or the app's fold of item or section `id`, whether or
    /// not its row shows now.
    fn fold_key(&self, id: &str) -> Option<String> {
        if all_items(&self.sections).iter().any(|item| item.id == id) {
            return Some(format!("item:{id}"));
        }
        self.sections
            .iter()
            .any(|section| section.id == id)
            .then(|| format!("section:{id}"))
    }

    /// Open or fold item or section `id` without reporting it.
    pub fn set_expanded(&mut self, id: &str, open: bool) {
        let Some(key) = self.fold_key(id) else {
            return;
        };
        self.state.set_open(&key, open);
        self.rebuild();
    }

    /// Open or fold the row of `key` as the person asked, and report it.
    fn fold(&mut self, key: &str, open: bool) {
        self.state.set_open(key, open);
        self.rebuild();
        if let Some(callback) = self.shared.borrow_mut().on_expand.as_mut() {
            callback(app_id(key), open);
        }
    }

    /// Whether item or section `id` is open.
    #[must_use]
    pub fn is_expanded(&self, id: &str) -> bool {
        if let Some(section) = self.sections.iter().find(|section| section.id == id) {
            return !section.collapsible
                || self
                    .state
                    .open(&format!("section:{id}"), !section.collapsed, false);
        }
        all_items(&self.sections)
            .into_iter()
            .find(|item| item.id == id)
            .is_some_and(|item| {
                !item.children.is_empty()
                    && self
                        .state
                        .open(&format!("item:{id}"), item.expanded, item.ensure_expanded)
            })
    }

    /// The painted rect of item or section `id`'s row, edge to edge of the
    /// list, when it is in view.
    #[must_use]
    pub fn row_rect(&self, id: &str) -> Option<Rect> {
        self.list.row_rect(&self.row_key(id)?)
    }

    /// The lift of item `id`'s row: where its hover and selection paint.
    /// Hand it to `ContextMenu::anchor_row` so a menu marks the row.
    #[must_use]
    pub fn row_lift_rect(&self, id: &str) -> Option<Rect> {
        let key = format!("item:{id}");
        let row = self.list.model().row_of(&key)?;
        self.paint
            .borrow()
            .lift_rect(row, self.list.row_rect(&key)?)
    }

    /// Where item action `action` sits on item `id`'s row (whether or not
    /// the row is hovered), to open a menu at it with `open_anchored`.
    #[must_use]
    pub fn item_action_rect(&self, id: &str, action: &str) -> Option<Rect> {
        let index = self
            .shared
            .borrow()
            .item_actions
            .iter()
            .position(|known| known == action)?;
        self.list.row_action_rect(&format!("item:{id}"), index)
    }

    /// Show item `id` being dragged to just before item `before`, for a capture: the row lifts
    /// under a resting pointer and the drop line shows. Nothing moves unless the person
    /// releases it.
    pub fn stage_drag(&mut self, id: &str, before: &str) {
        self.staged_drag = Some((format!("item:{id}"), format!("item:{before}")));
        self.apply_staged_drag();
    }

    fn apply_staged_drag(&mut self) {
        if let Some((source, before)) = self.staged_drag.take()
            && !self.list.stage_reorder(&source, &before)
        {
            self.staged_drag = Some((source, before));
        }
    }

    /// The menu each row offers on its own, by row key (`item:<key>`, `section:<id>`): the
    /// parts a view placed (`ui.NavItem(menu: …)`, `ui.NavSection(menu: …)`). A right click, the
    /// Menu key or a long press opens it where the row stands, and a row named in none offers
    /// none. A list the host gives its own menu reporter keeps that instead
    /// ([`Self::on_context_menu`]).
    pub fn set_row_menus(&mut self, menus: &HashMap<String, Vec<MenuPart>>) {
        let mut held = self.row_menus.borrow_mut();
        held.clear();
        for (key, parts) in menus {
            held.insert(key.clone(), parts.iter().map(MenuPart::again).collect());
        }
    }

    /// Narrow the filterable sections to `query` (an empty query shows everything). The shell's
    /// filter field calls this; an app with its own field may too.
    pub fn set_filter(&mut self, query: &str) {
        if query == self.filter {
            return;
        }
        query.clone_into(&mut self.filter);
        self.rebuild();
        if let Some(binding) = self.filter_binding.as_mut() {
            binding.publish(&self.filter);
        }
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Stable item ids in the current expanded and filtered row order.
    /// Section headers are omitted.
    #[must_use]
    pub fn visible_item_ids(&self) -> Vec<String> {
        let model = self.list.model();
        (0..model.len())
            .filter_map(|index| model.row(index))
            .filter_map(|row| match &row.kind {
                NavRowKind::Item { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    /// Place the list at `rect` for a host that paints its own layout and
    /// positions its children by hand rather than through the layout tree.
    pub fn place_at(&mut self, rect: Rect) {
        let theme = self.paint.borrow().theme.clone();
        let _ = tilo_ui_base::text_render::with_layout_renderer(&theme, |text| {
            tilo_ui_base::widget::layout::lay_out_detached(self, rect, &theme, text)
        });
    }
}

/// The person's hand and keys on the rows' own controls: the list engine
/// selects, opens, renames, drags and asks for menus; the list answers the
/// navigation rows' headers, disclosures, checks and actions.
impl NavList {
    /// Hand the rows what they show of the list's own state: the row
    /// renamed, the row holding the keyboard, a drag.
    fn sync_paint(&self) {
        let mut paint = self.paint.borrow_mut();
        paint.renaming = self.list.renaming().cloned();
        paint.focused = tilo_ui_base::widget::Widget::is_focused(&*self.list)
            .then(|| self.list.focused_key().cloned())
            .flatten();
        paint.dragging = self.list.is_dragging();
    }

    fn placed(&self, key: &str) -> Option<(NavRowData, Rect)> {
        let key = key.to_owned();
        let row = self.list.model().row_of(&key)?.clone();
        Some((row, self.list.row_rect(&key)?))
    }

    /// Follow the pointer to `point` (or off the list): the row under it
    /// shows its hover and its actions.
    fn hover(&self, point: Option<Point>) {
        let key = point.and_then(|point| self.list.key_at_point(point));
        self.paint.borrow_mut().hovered = key.zip(point);
    }

    /// A press at `point` on one of a row's own controls. Whether it was
    /// one, so the list engine does not select the row.
    fn press_control(&mut self, point: Point) -> bool {
        let Some(key) = self.list.key_at_point(point) else {
            return false;
        };
        let Some((row, rect)) = self.placed(&key) else {
            return false;
        };
        // The keyboard follows the hand to the row it pressed.
        self.list.focus_row(key.clone());
        let (actions, disclosure, section_action) = {
            let paint = self.paint.borrow();
            (
                paint.action_rects(&row, rect),
                paint.disclosure_rect(&row, rect),
                paint.section_action_rect(&row, rect),
            )
        };
        match &row.kind {
            NavRowKind::Section { open, .. } => {
                if section_action.is_some_and(|action| action.contains(point)) {
                    self.shared.borrow_mut().run_section_action(&key);
                } else if disclosure.is_some_and(|band| band.contains(point)) {
                    self.fold(&key, !open);
                }
                true
            }
            NavRowKind::Caption { .. } | NavRowKind::Pending { .. } => true,
            NavRowKind::Item { open, spec, .. } => {
                if let Some(index) = actions.iter().position(|action| action.contains(point)) {
                    self.press_item_action(&key, index, actions[index]);
                    return true;
                }
                if disclosure.is_some_and(|chevron| chevron.contains(point)) {
                    self.fold(&key, !open);
                    return true;
                }
                if spec.checked.is_some() {
                    self.toggle_check(&key);
                    return true;
                }
                false
            }
        }
    }

    /// The semantic target of the row control drawn at `point`, as a press there runs it
    /// (`press_control`): a row's button, its section header's button, or the row itself
    /// (`key:{key}`: its check or the place it chooses). `None` on a part that is no control.
    fn control_at(&self, point: Point) -> Option<String> {
        let key = self.list.key_at_point(point)?;
        let (row, rect) = self.placed(&key)?;
        let paint = self.paint.borrow();
        match &row.kind {
            NavRowKind::Section { .. } => paint
                .section_action_rect(&row, rect)
                .filter(|action| action.contains(point))
                .map(|_| format!("section-action:{key}")),
            NavRowKind::Caption { .. } | NavRowKind::Pending { .. } => None,
            NavRowKind::Item { .. } => {
                if let Some(index) = paint
                    .action_rects(&row, rect)
                    .iter()
                    .position(|action| action.contains(point))
                {
                    return Some(format!("row-action:{index}:{key}"));
                }
                if paint
                    .disclosure_rect(&row, rect)
                    .is_some_and(|chevron| chevron.contains(point))
                {
                    return None;
                }
                Some(format!("key:{key}"))
            }
        }
    }

    /// The actions the row control `control` runs: none while its action is unavailable or it
    /// opens a menu.
    fn control_actions(&self, control: &str) -> Vec<tilo_actions::ActionAddress> {
        {
            let shared = self.shared.borrow();
            if shared.bound.unavailable_button(control, &shared) {
                return Vec::new();
            }
        }
        tilo_ui_base::widget::controls::bound_addresses(
            tilo_ui_base::widget::controls::ActionControls::control_action_bindings(self)
                .into_iter()
                .filter(|binding| binding.control_id == control),
        )
    }

    /// Run item action `index` on the row of `key`, at `rect`: an
    /// action that opens the menu asks for the row's menu at its corner.
    fn press_item_action(&self, key: &str, index: usize, rect: Rect) {
        if self
            .row_actions
            .get(index)
            .is_some_and(|action| action.opens_menu)
        {
            if let Some((row, placed)) = self.placed(key) {
                let lift = self.paint.borrow().lift_rect(&row, placed);
                if let Some(lift) = lift {
                    self.shared
                        .borrow_mut()
                        .report_menu(key, lift, Point::new(rect.x0, rect.y1));
                }
            }
            return;
        }
        self.shared.borrow_mut().run_item_action(key, index);
    }

    /// Toggle the checkable row of `key`: the row shows the new state at
    /// once, and the app's next sections confirm it.
    fn toggle_check(&mut self, key: &str) -> bool {
        let checked = match self.list.model().row_of(key).map(|row| &row.kind) {
            Some(NavRowKind::Item { spec, .. }) => match spec.checked {
                Some(checked) => checked,
                None => return false,
            },
            _ => return false,
        };
        if self
            .shared
            .borrow()
            .bound
            .check
            .as_ref()
            .is_some_and(|emitter| !emitter.is_available())
        {
            return true;
        }
        self.state.set_checked(key, !checked);
        self.rebuild();
        let mut shared = self.shared.borrow_mut();
        let id = app_id(key).to_owned();
        if let Some(emitter) = shared.bound.check.as_mut() {
            bound::emit(emitter, (id, !checked));
        } else if let Some(callback) = shared.on_check.as_mut() {
            callback(&id, !checked);
        }
        true
    }

    /// Hand the keyboard to the row at `index`: a destination is chosen as
    /// it is reached, a header that folds only takes the keyboard.
    fn focus_stop(&mut self, index: usize) {
        let Some(key) = self.list.model().key_at(index) else {
            return;
        };
        self.list.reveal(&key);
        if !self.list.model().is_item(&key) {
            return;
        }
        if self.shared.borrow().chosen_by_press.contains(&key) {
            // The keyboard rests on it; Enter chooses it.
            let left = self.list.focused_key().cloned();
            self.list.focus_row(key.clone());
            self.list.invalidate_rows(left.into_iter().chain([key]));
            return;
        }
        self.list.select_only(Some(key.clone()));
        self.shared.borrow_mut().choose(&key);
    }

    /// The row a key on the row of `key` folds or leaves for: the item or
    /// header it stands under.
    fn parent_row(&self, index: usize) -> Option<usize> {
        let model = self.list.model();
        let depth = |row: &NavRowData| match &row.kind {
            NavRowKind::Item { spec, .. } => Some(spec.depth),
            _ => None,
        };
        let own = depth(model.row(index)?)?;
        (0..index).rev().find(|above| {
            model.row(*above).is_some_and(|row| match depth(row) {
                Some(depth) => depth < own,
                None => matches!(
                    row.kind,
                    NavRowKind::Section {
                        collapsible: true,
                        ..
                    }
                ),
            })
        })
    }

    /// A key on the focused row the navigation rows answer themselves:
    /// the arrows pass over captions and headers that do not fold, Left and
    /// Right fold, Space and Enter check a checkable row and fold a header.
    fn key(&mut self, key: &Key, modifiers: winit::keyboard::ModifiersState) -> bool {
        if modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
            return false;
        }
        let press = matches!(key, Key::Named(NamedKey::Space | NamedKey::Enter))
            || matches!(key, Key::Character(text) if text.as_str() == " ");
        let control = self.paint.borrow().focused_control.clone();
        if let Some(control) = control {
            if press
                && self.perform_row_action(&control, &tilo_ui_base::a11y::Action::Activate)
                    == Some(true)
            {
                return true;
            }
            self.focus_control(None);
        }
        let focused = self.list.focused_key().cloned();
        let index = focused
            .as_ref()
            .and_then(|key| self.list.model().index_of(key));
        let model = self.list.model();
        let stop = match key {
            Key::Named(NamedKey::ArrowDown) => Some(match index {
                Some(index) => model.stop_from(index, true),
                None => model.first_stop(),
            }),
            Key::Named(NamedKey::ArrowUp) => Some(match index {
                Some(index) => model.stop_from(index, false),
                None => model.first_stop(),
            }),
            Key::Named(NamedKey::Home) => Some(model.first_stop()),
            Key::Named(NamedKey::End) => Some(model.last_stop()),
            _ => None,
        };
        if let Some(stop) = stop {
            if let Some(stop) = stop {
                self.focus_stop(stop);
            }
            return true;
        }
        let (Some(focused), Some(index)) = (focused, index) else {
            return false;
        };
        let branch = model.is_branch(&focused);
        let open = model.is_open(&focused);
        let section = matches!(
            model.row_of(&focused).map(|row| &row.kind),
            Some(NavRowKind::Section { .. })
        );
        match key {
            Key::Named(NamedKey::ArrowRight) if branch && !open => self.fold(&focused, true),
            Key::Named(NamedKey::ArrowLeft) if branch && open => self.fold(&focused, false),
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(parent) = self.parent_row(index) {
                    self.focus_stop(parent);
                }
            }
            Key::Named(NamedKey::ArrowRight) => {}
            _ if press && model.is_checkable(&focused) => {
                self.toggle_check(&focused);
            }
            _ if press && section => {
                if branch {
                    self.fold(&focused, !open);
                }
            }
            _ => return false,
        }
        true
    }

    /// Hand the keyboard to a row's own control (its semantic target), or
    /// back to the row: the rows involved announce it anew.
    fn focus_control(&mut self, target: Option<&str>) {
        let before = std::mem::replace(
            &mut self.paint.borrow_mut().focused_control,
            target.map(str::to_owned),
        );
        if before.as_deref() != target {
            let rows = [before.as_deref(), target]
                .into_iter()
                .flatten()
                .filter_map(control_row)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            self.list.invalidate_rows(rows);
        }
    }

    /// Answer a row's menu the list engine was asked for, with the row's
    /// lift: at the pointer when the pointer asked, otherwise (the keyboard,
    /// assistive technology) at the bottom-leading corner of the row.
    fn take_menu(&self, by_pointer: bool) {
        let Some((key, row, at)) = self.shared.borrow_mut().asked_menu.take() else {
            return;
        };
        let Some(data) = self.list.model().row_of(&key) else {
            return;
        };
        if !matches!(
            data.kind,
            NavRowKind::Item { .. } | NavRowKind::Section { menu: true, .. }
        ) {
            return;
        }
        let Some(lift) = self.paint.borrow().lift_rect(data, row) else {
            return;
        };
        let at = if by_pointer {
            at
        } else {
            Point::new(lift.x0, lift.y1)
        };
        self.shared.borrow_mut().report_menu(&key, lift, at);
    }

    /// Answer what assistive technology asks of a row's own controls.
    fn perform_row_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
    ) -> Option<bool> {
        use tilo_ui_base::a11y::Action;
        if matches!(action, Action::Focus) {
            let Some(key) = control_row(target) else {
                // The row itself takes the keyboard: the list answers.
                self.focus_control(None);
                return None;
            };
            if self.list.model().row_of(key).is_none() {
                return Some(false);
            }
            self.list.focus_row(key.to_owned());
            self.focus_control(Some(target));
            return Some(true);
        }
        if let Some(key) = target.strip_prefix("section-action:") {
            return Some(
                matches!(action, Action::Activate)
                    && self.shared.borrow_mut().run_section_action(key),
            );
        }
        if let Some(rest) = target.strip_prefix("row-action:") {
            let (index, key) = rest.split_once(':')?;
            let index = index.parse::<usize>().ok()?;
            if !matches!(action, Action::Activate) || !self.list.model().shows_row_actions(key) {
                return Some(false);
            }
            let rect = self
                .list
                .row_action_rect(&key.to_owned(), index)
                .unwrap_or_default();
            self.press_item_action(key, index, rect);
            return Some(true);
        }
        if let Some(key) = target.strip_prefix("check:") {
            return Some(
                matches!(action, Action::Activate | Action::ToggleCheck) && self.toggle_check(key),
            );
        }
        let key = target.strip_prefix("key:")?.to_owned();
        let model = self.list.model();
        let (branch, open) = (model.is_branch(&key), model.is_open(&key));
        let (checkable, item) = (model.is_checkable(&key), model.is_item(&key));
        match action {
            Action::Expand | Action::Collapse if branch => {
                let expand = matches!(action, Action::Expand);
                if open != expand {
                    self.fold(&key, expand);
                }
                Some(true)
            }
            Action::ToggleCheck => Some(self.toggle_check(&key)),
            Action::Activate if checkable => Some(self.toggle_check(&key)),
            Action::Activate if !item => {
                if branch {
                    self.fold(&key, !open);
                }
                Some(branch)
            }
            _ => None,
        }
    }
}

impl Filterable for NavList {
    fn set_filter(&mut self, query: &str) {
        Self::set_filter(self, query);
    }

    fn filter_count(&self) -> Option<FilterCount> {
        let filterable: Vec<&NavSection> = self
            .sections
            .iter()
            .filter(|section| section.filterable)
            .collect();
        if filterable.is_empty() {
            return None;
        }
        let total = filterable
            .iter()
            .map(|section| count_items(&section.items))
            .sum();
        let shown = model::filtered(&self.sections, &self.filter)
            .iter()
            .filter(|section| section.filterable)
            .map(|section| count_items(&section.items))
            .sum();
        Some(FilterCount::new(shown, total))
    }
}

/// Lets the shell hosting a list learn that the person just chose a
/// destination, so a narrow window can move on to the content.
pub trait NavigationSource {
    fn take_navigation(&mut self) -> bool;
}

/// A rail whose width follows its destinations' words
/// ([`crate::widget::nav_list::nav_row::rail_width_fitting`]).
pub trait RailExtent {
    fn fitted_rail_width(&self, theme: &tilo_ui_base::Theme) -> Option<f64>;
}

impl RailExtent for NavList {
    fn fitted_rail_width(&self, theme: &tilo_ui_base::Theme) -> Option<f64> {
        if !self.is_rail() {
            return None;
        }
        let items = all_items(&self.sections);
        Some(tilo_ui_base::text_render::with_layout_renderer(
            theme,
            |text| {
                crate::widget::nav_list::nav_row::rail_width_fitting(
                    theme,
                    text,
                    items.iter().map(|item| item.label.as_str()),
                )
            },
        ))
    }
}

/// A navigation sidebar whose width decides how it reads: narrow, a rail of tiles (icon over a
/// short caption); wide, a list (icon beside the label).
pub trait AdaptiveNav {
    /// The width of the list as a rail: its longest word whole, up to the
    /// rail's cap ([`crate::widget::nav_list::nav_row::sidebar_rail_width_fitting`]).
    fn rail_fit(&self, theme: &tilo_ui_base::Theme) -> f64;
    /// The width at which every label stands whole beside its icon
    /// ([`crate::widget::nav_list::nav_row::nav_list_width_fitting`]): from here on it is a
    /// list.
    fn list_fit(&self, theme: &tilo_ui_base::Theme) -> f64;
    fn set_rail(&mut self, rail: bool) -> bool;
}

/// Every destination of `sections`, nested ones included, in order.
fn all_items(sections: &[NavSection]) -> Vec<&NavItem> {
    fn walk<'a>(items: &'a [NavItem], out: &mut Vec<&'a NavItem>) {
        for item in items {
            out.push(item);
            walk(&item.children, out);
        }
    }
    let mut out = Vec::new();
    for section in sections {
        walk(&section.items, &mut out);
    }
    out
}

impl AdaptiveNav for NavList {
    fn rail_fit(&self, theme: &tilo_ui_base::Theme) -> f64 {
        let items = all_items(&self.sections);
        tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            crate::widget::nav_list::nav_row::sidebar_rail_width_fitting(
                theme,
                text,
                items.iter().map(|item| item.label.as_str()),
            )
        })
    }

    fn list_fit(&self, theme: &tilo_ui_base::Theme) -> f64 {
        let items = all_items(&self.sections);
        tilo_ui_base::text_render::with_layout_renderer(theme, |text| {
            crate::widget::nav_list::nav_row::nav_list_width_fitting(
                theme,
                text,
                items.iter().map(|item| item.label.as_str()),
            )
        })
    }

    fn set_rail(&mut self, rail: bool) -> bool {
        self.set_rail_rows(rail)
    }
}

/// The navigation sidebar `widget` is, when it is one ([`AdaptiveNav`]).
pub fn adaptive(widget: &dyn tilo_ui_base::widget::Widget) -> Option<&(dyn AdaptiveNav + 'static)> {
    tilo_ui_base::widget::capability::capability::<dyn AdaptiveNav>(widget)
}

pub fn adaptive_mut(
    widget: &mut dyn tilo_ui_base::widget::Widget,
) -> Option<&mut (dyn AdaptiveNav + 'static)> {
    tilo_ui_base::widget::capability::capability_mut::<dyn AdaptiveNav>(widget)
}

/// The width of the first rail in `widget`'s subtree under `theme`
/// ([`RailExtent`]), or `None` where it holds none.
pub fn fitted_rail_width(
    widget: &dyn tilo_ui_base::widget::Widget,
    theme: &tilo_ui_base::Theme,
) -> Option<f64> {
    if let Some(rail) = tilo_ui_base::widget::capability::capability::<dyn RailExtent>(widget) {
        return rail.fitted_rail_width(theme);
    }
    widget
        .children()
        .into_iter()
        .find_map(|child| fitted_rail_width(child, theme))
}

impl NavigationSource for NavList {
    fn take_navigation(&mut self) -> bool {
        std::mem::take(&mut self.shared.borrow_mut().navigated)
    }
}

/// Whether anything in `widget`'s subtree reported a navigation since the
/// last ask (and forget it).
pub fn take_navigation(widget: &mut dyn tilo_ui_base::widget::Widget) -> bool {
    if let Some(source) =
        tilo_ui_base::widget::capability::capability_mut::<dyn NavigationSource>(widget)
    {
        return source.take_navigation();
    }
    let mut found = false;
    for child in widget.children_mut() {
        found |= take_navigation(child);
    }
    found
}

/// Whether `node` is a row or a row's button whose action is unavailable.
fn unavailable(node: &tilo_ui_base::a11y::AccessNode, shared: &NavShared) -> bool {
    let Some(target) = node.action_target.as_deref() else {
        return false;
    };
    if let Some(key) = target.strip_prefix("key:") {
        return key
            .strip_prefix("item:")
            .is_some_and(|id| shared.blocked(id))
            || shared
                .bound
                .unavailable_check(shared.checkable.contains(key));
    }
    if let Some(key) = target.strip_prefix("check:") {
        return shared
            .bound
            .unavailable_check(shared.checkable.contains(key));
    }
    shared.bound.unavailable_button(target, shared)
}

fn any_unavailable(shared: &NavShared) -> bool {
    shared
        .selection_actions
        .values()
        .any(|action| !action.is_available())
        || shared.bound.any_unavailable()
}

/// Whether [`disable_unavailable`] would change anything under `node`.
fn has_unavailable(node: &tilo_ui_base::a11y::AccessNode, shared: &NavShared) -> bool {
    (!node.state.disabled && unavailable(node, shared))
        || node
            .children
            .iter()
            .any(|child| has_unavailable(child, shared))
}

/// Publish `node` and every control under it whose action is unavailable
/// as disabled.
fn disable_unavailable(node: &mut tilo_ui_base::a11y::AccessNode, shared: &NavShared) {
    node.state.disabled |= unavailable(node, shared);
    for child in &mut node.children {
        disable_unavailable(child, shared);
    }
}

impl tilo_ui_base::widget::identity::concrete::Decorator for NavList {
    type Inner = VirtualList<NavModel>;

    fn inner(&self) -> &Self::Inner {
        &self.list
    }

    fn inner_mut(&mut self) -> &mut Self::Inner {
        &mut self.list
    }

    fn provide<'a>(&'a self, request: &mut tilo_ui_base::widget::capability::Request<'a, '_>) {
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
            return;
        }
        if request.wants::<dyn RailExtent>() {
            request.provide::<dyn RailExtent>(self);
            return;
        }
        if request.wants::<dyn AdaptiveNav>() {
            request.provide::<dyn AdaptiveNav>(self);
            return;
        }
        tilo_ui_base::widget::Widget::provide(&*self.list, request);
    }

    fn provide_mut<'a>(
        &'a mut self,
        request: &mut tilo_ui_base::widget::capability::RequestMut<'a, '_>,
    ) {
        if request.wants::<dyn tilo_ui_base::widget::controls::ActionControls>() {
            request.provide::<dyn tilo_ui_base::widget::controls::ActionControls>(self);
            return;
        }
        if request.wants::<dyn NavigationSource>() {
            request.provide::<dyn NavigationSource>(self);
            return;
        }
        if request.wants::<dyn AdaptiveNav>() {
            request.provide::<dyn AdaptiveNav>(self);
            return;
        }
        if request.wants::<dyn Filterable>()
            && self.sections.iter().any(|section| section.filterable)
        {
            request.provide::<dyn Filterable>(self);
            return;
        }
        tilo_ui_base::widget::Widget::provide_mut(&mut *self.list, request);
    }

    fn build_layout(
        &mut self,
        taffy: &mut crate::taffy::TaffyTree<()>,
        theme: &tilo_ui_base::Theme,
        node_map: &mut HashMap<crate::taffy::NodeId, *mut dyn tilo_ui_base::widget::Widget>,
    ) -> crate::taffy::NodeId {
        if self.paint.borrow().theme != *theme {
            self.paint.borrow_mut().theme = theme.clone();
            self.list.update_model(|_| ());
        }
        let node =
            tilo_ui_base::widget::Widget::build_layout(&mut *self.list, taffy, theme, node_map);
        // The published owner is NavList, so host lookup and synthetic
        // accessibility routing must identify this same retained wrapper.
        node_map.insert(
            node,
            std::ptr::from_mut::<dyn tilo_ui_base::widget::Widget>(self),
        );
        if let Some(feed) = &self.feed {
            feed.publish_node(node);
        }
        node
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        let next = self
            .shared
            .borrow_mut()
            .binding
            .as_mut()
            .and_then(LocalBinding::poll);
        if let Some(next) = next {
            self.set_selected(next.as_deref());
        }
        if let Some(filter) = self.filter_binding.as_mut().and_then(LocalBinding::poll) {
            self.set_filter(&filter);
        }
        self.pull();
        self.take_asks();
        tilo_ui_base::widget::Widget::sync(&mut *self.list, state, path);
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        let pulled = self.pull() | self.take_asks();
        tilo_ui_base::widget::Widget::update(&mut *self.list, state, path) || pulled
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.hover(Some(ctx.logical(position)));
            }
            WindowEvent::CursorLeft { .. } => self.hover(None),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.list.renaming().is_none() => {
                let point = self
                    .paint
                    .borrow()
                    .hovered
                    .as_ref()
                    .map(|(_, point)| *point);
                self.focus_control(None);
                if let Some(point) = point
                    && self.press_control(point)
                {
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                    return;
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && self.list.renaming().is_none()
                    && tilo_ui_base::widget::Widget::is_focused(&*self.list)
                    && self.key(&event.logical_key, ctx.modifiers.state()) =>
            {
                *ctx.handled = true;
                return;
            }
            _ => {}
        }
        tilo_ui_base::widget::Widget::handle_event(&mut *self.list, event, ctx);
        self.take_menu(matches!(event, WindowEvent::MouseInput { .. }));
    }

    /// The list carries out its own structural changes in place: rows a scroll or a new extent
    /// mounts, and rows it lets go of, are mounted under the list's node.
    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        tilo_ui_base::widget::Widget::take_structure_change(&mut *self.list)
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        if let Some(done) = self.perform_row_action(target, action) {
            self.take_menu(false);
            return done;
        }
        let done = tilo_ui_base::widget::Widget::perform_semantic_action(
            &mut *self.list,
            target,
            action,
            state,
            path,
        );
        self.take_menu(false);
        done
    }

    fn apply_layout(
        &mut self,
        taffy: &crate::taffy::TaffyTree<()>,
        node: crate::taffy::NodeId,
        origin: Point,
    ) {
        tilo_ui_base::widget::Widget::apply_layout(&mut *self.list, taffy, node, origin);
        self.apply_staged_drag();
    }

    fn needs_redraw(&self) -> bool {
        self.sync_paint();
        tilo_ui_base::widget::Widget::needs_redraw(&*self.list)
    }

    fn set_focus(&mut self, focused: bool) {
        if !focused {
            self.focus_control(None);
        }
        tilo_ui_base::widget::Widget::set_focus(&mut *self.list, focused);
    }

    fn tooltip_target_at(&self, point: Point) -> Option<(Rect, String)> {
        let mut found = None;
        tilo_ui_base::widget::Widget::for_each_child(&*self.list, &mut |row| {
            if found.is_none() {
                found = row.tooltip_target_at(point);
            }
        });
        found
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        tilo_ui_base::widget::identity::concrete::Decorator::accessibility_shared(self)
            .map(tilo_ui_base::a11y::SharedAccessNode::into_owned)
    }

    /// The list's rows as the engine keeps them between walks, each the very node of the last
    /// walk while nothing it is built from changed: a keystroke in the pane beside the list
    /// builds none of them.
    fn accessibility_shared(&self) -> Option<tilo_ui_base::a11y::SharedAccessNode> {
        let mut access = tilo_ui_base::widget::Widget::accessibility_shared(&*self.list)?;
        access.node.role = tilo_ui_base::a11y::Role::Tree;
        if let Some(key) = &self.semantic_key {
            access.node.semantic_key = Some(key.clone());
        }
        let shared = self.shared.borrow();
        if any_unavailable(&shared) {
            disable_unavailable(&mut access.node, &shared);
            for row in &mut access.children {
                if has_unavailable(row, &shared) {
                    disable_unavailable(std::sync::Arc::make_mut(row), &shared);
                }
            }
        }
        Some(access)
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let width = tilo_ui_base::widget::Widget::get_rect(&*self.list).width();
        self.sync_paint();
        let rail = {
            let mut paint = self.paint.borrow_mut();
            let resized = (paint.width - width).abs() > f64::EPSILON;
            paint.width = width;
            resized && paint.rail
        };
        if rail {
            self.list.update_model(|_| ());
        }
        DrawChild::draw_child(&mut *self.list, scene, transform, text, theme, &env);
        if let Some(feed) = &self.feed {
            let model = self.list.model();
            let rows = (0..model.len())
                .filter_map(|index| model.row(index))
                .filter_map(|row| {
                    let rect = self.list.row_rect(&row.key)?;
                    Some((row.kind.id().to_owned(), rect))
                })
                .collect();
            feed.publish_rows(tilo_ui_base::widget::Widget::get_rect(&*self.list), rows);
        }
    }

    /// Never hidden: answered without building the rows.
    fn accessibility_hidden(&self) -> bool {
        tilo_ui_base::widget::Widget::accessibility_hidden(&*self.list)
    }

    fn accessibility_root(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut root = tilo_ui_base::widget::Widget::accessibility_root(&*self.list)?;
        root.role = tilo_ui_base::a11y::Role::Tree;
        if let Some(key) = &self.semantic_key {
            root.semantic_key = Some(key.clone());
        }
        disable_unavailable(&mut root, &self.shared.borrow());
        Some(root)
    }

    fn name(&self) -> &'static str {
        "NavList"
    }
}

mod bound;
mod feed;
pub(crate) mod model;
pub mod nav_row;
pub(crate) mod row;
pub use feed::NavFeed;

impl tilo_ui_base::widget::controls::ActionControls for NavList {
    /// A press reaches the one control of the row it lands on: the row's own button, its section
    /// header's button, its check or the place it chooses; never the other rows' or the other
    /// buttons of its own. Where it lands on a part that runs nothing (a chevron, a caption) it
    /// reaches nothing of the list's. A menu the list opened over its rows answers first.
    fn action_addresses_at(&self, point: Point) -> Option<Vec<tilo_actions::ActionAddress>> {
        if let Some(over) = tilo_ui_base::widget::controls::bound_actions_at(&*self.list, point) {
            return Some(over);
        }
        let control = self.control_at(point)?;
        let actions = self.control_actions(&control);
        // A row's button stands where it is drawn, bound or not (a menu button runs nothing);
        // a row whose press runs no action leaves the press to what holds the list.
        (!actions.is_empty() || !control.starts_with("key:")).then_some(actions)
    }

    /// The list answers for its rows where it draws them.
    fn held_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        tilo_ui_base::widget::controls::ActionControls::control_action_bindings(self)
    }

    /// Enter or Space runs the control that holds the keyboard: a row's button it was handed to,
    /// else the focused row's check or the place it chooses. A section header folds.
    fn focused_action_addresses(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        if !key.activates() {
            return Some(Vec::new());
        }
        let handed = self.paint.borrow().focused_control.clone();
        let control = if let Some(target) = handed {
            target
                .strip_prefix("check:")
                .map_or_else(|| target.clone(), |key| format!("key:{key}"))
        } else {
            let Some(key) = self.list.focused_key() else {
                return Some(Vec::new());
            };
            if !self.list.model().is_item(key) {
                return Some(Vec::new());
            }
            format!("key:{key}")
        };
        Some(self.control_actions(&control))
    }

    fn attach_controls(
        &mut self,
        domain: &tilo_ui_base::ControlDomain,
        attachment: tilo_ui_base::control_domain::DomainAttachment,
    ) {
        let mut shared = self.shared.borrow_mut();
        for action in shared.selection_actions.values_mut() {
            let _ = action.attach(domain, attachment);
        }
        for action in shared.section_add_actions.values_mut() {
            let _ = action.attach(domain, attachment);
        }
        shared.bound.attach(domain, attachment);
        drop(shared);
        tilo_ui_base::widget::controls::attach_controls(&mut *self.list, domain, attachment);
    }

    fn take_control_invocation(&mut self) -> Option<tilo_actions::ControlInvocation> {
        let taken = {
            let mut shared = self.shared.borrow_mut();
            let selection = shared
                .selection_actions
                .values_mut()
                .find_map(tilo_ui_base::widget::ActionEmitter::take);
            selection
                .or_else(|| {
                    shared
                        .section_add_actions
                        .values_mut()
                        .find_map(tilo_ui_base::widget::ActionEmitter::take)
                })
                .or_else(|| shared.bound.take())
        };
        taken.or_else(|| tilo_ui_base::widget::controls::take_control_invocation(&mut *self.list))
    }

    fn control_action_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        let shared = self.shared.borrow();
        let model = self.list.model();
        let mut bindings = tilo_ui_base::widget::controls::control_action_bindings(&*self.list);
        // The list exports only the rows it builds. Keep its control
        // inventory the same set, so a row a screen reader reaches is one a
        // control search finds, including after filtering or scrolling.
        for row in self
            .list
            .mounted_rows()
            .filter_map(|index| model.row(index))
        {
            let key = &row.key;
            for bound in shared.bound.row_controls(key, &shared, model) {
                bindings.retain(|binding| binding.control_id != bound.control_id);
                bindings.push(bound);
            }
            if shared.checkable.contains(key)
                && let Some(check) = shared.bound.check_control(key)
            {
                bindings.retain(|binding| binding.control_id != check.control_id);
                bindings.push(check);
                continue;
            }
            let Some(id) = key.strip_prefix("item:") else {
                continue;
            };
            if let Some(action) = shared
                .selection_actions
                .get(id)
                .map(|action| action.metadata(format!("key:{key}")))
            {
                bindings.retain(|binding| binding.control_id != action.control_id);
                bindings.push(action);
            }
        }
        for row in self
            .list
            .mounted_rows()
            .filter_map(|index| model.row(index))
        {
            let Some(add) = shared.section_add_actions.get(&row.key) else {
                continue;
            };
            let add = add.metadata(format!("section-action:{}", row.key));
            bindings.retain(|binding| binding.control_id != add.control_id);
            bindings.push(add);
        }
        bindings
    }

    /// Whether `Self::control_action_bindings` holds an action, answered without building the
    /// rows' semantics it also lists: the host asks it on every frame.
    fn has_action_control_bindings(&self) -> bool {
        let shared = self.shared.borrow();
        let model = self.list.model();
        let rows = || {
            self.list
                .mounted_rows()
                .filter_map(|index| model.row(index))
        };
        let selection = !shared.selection_actions.is_empty()
            && rows().any(|row| {
                row.key
                    .strip_prefix("item:")
                    .is_some_and(|id| shared.selection_actions.contains_key(id))
            });
        let adds = !shared.section_add_actions.is_empty()
            && rows().any(|row| shared.section_add_actions.contains_key(&row.key));
        let bound = shared.bound.is_bound()
            && rows().any(|row| {
                (shared.checkable.contains(&row.key)
                    && shared.bound.check_control(&row.key).is_some())
                    || !shared
                        .bound
                        .row_controls(&row.key, &shared, model)
                        .is_empty()
            });
        selection
            || adds
            || bound
            || tilo_ui_base::widget::controls::has_action_control_bindings(&*self.list)
    }

    fn refresh_control_action_availability(
        &mut self,
        allowed: &HashSet<tilo_actions::ActionAddress>,
    ) {
        let mut shared = self.shared.borrow_mut();
        for action in shared.selection_actions.values_mut() {
            action.refresh_availability(allowed);
        }
        for action in shared.section_add_actions.values_mut() {
            action.refresh_availability(allowed);
        }
        shared.bound.refresh_availability(allowed);
        drop(shared);
        tilo_ui_base::widget::controls::refresh_control_action_availability(
            &mut *self.list,
            allowed,
        );
    }
}

mod component;
pub use component::{NavEntry, NavItemProps, NavListProps, NavSectionProps};

/// What a navigation list's tests read of it from outside the module.
#[cfg(feature = "test-support")]
impl NavList {
    /// The rows it builds and keeps.
    #[must_use]
    pub fn test_list(&self) -> &VirtualList<NavModel> {
        &self.list
    }

    /// Choose the row at `key`, as a person pressing it would.
    pub fn test_choose(&mut self, key: &str) {
        self.shared.borrow_mut().choose(key);
    }

    /// Run the section action at `key`; whether it answered.
    #[must_use]
    pub fn test_run_section_action(&mut self, key: &str) -> bool {
        self.shared.borrow_mut().run_section_action(key)
    }

    /// The rows it builds and keeps, to move one as a person would.
    #[must_use]
    pub fn test_list_mut(&mut self) -> &mut VirtualList<NavModel> {
        &mut self.list
    }

    /// The sections as the view gave them.
    #[must_use]
    pub fn test_sections(&self) -> &[NavSection] {
        &self.sections
    }

    /// Put the keyboard in the list, as a press on a row does.
    pub fn test_inner_focus(&mut self) {
        tilo_ui_base::widget::Widget::set_focus(&mut *self.list, true);
    }

    /// Where the section action at `key` is pressed, painted in `header`.
    #[must_use]
    pub fn test_section_action_rect(&self, key: &str, header: Rect) -> Option<Rect> {
        let model = self.list.model();
        let row = model.row_of(key)?;
        self.paint.borrow().section_action_rect(row, header)
    }
}

#[cfg(test)]
mod tests {
    use super::NavItem;

    /// An app says what it explains of a row under its name in one expression
    /// (`secondary: if hidden { "Hidden" } else { "" }`): an empty answer asks for no line, so the
    /// row keeps the list's own height rather than standing a caption high with nothing in it.
    #[test]
    fn an_empty_secondary_line_is_no_line() {
        let plain = NavItem::new("all", "All calendars");
        assert_eq!(plain.secondary, None);
        assert_eq!(plain.clone().secondary("").secondary, None);
        assert_eq!(plain.clone().secondary("   ").secondary, None);
        assert_eq!(
            plain.secondary("Hidden").secondary.as_deref(),
            Some("Hidden")
        );
    }
}
