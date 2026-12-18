//! A composition as a web page: one renderer over the semantics every window already produces for
//! assistive technology, written as semantic HTML in the shared components' styles.
//!
//! Each widget is the element its role names: a button a `<button>`, a field an `<input>` or a
//! `<textarea>`, a heading an `<h2>`, a document an `<article>` of its blocks, a list a
//! `role=list` of its items. What it shows is its words (its name, its value), styled by the
//! page's stylesheet from the theme's tokens, so the browser lays the text out, selects it and
//! finds it. A widget whose look its words cannot say (an icon, a chart, a canvas, a control
//! whose name does not fit its box) shows a picture of its paint, inside the element its role
//! names and with what it holds that acts (a toolbar's tools) as elements over it where they stand.
//!
//! A container whose children stand where its layout node's style puts them is a CSS flex or
//! grid box with that style, and one whose children tile it (a shell's columns) a grid of the
//! tracks their edges make; one that places its children anywhere else places them at their
//! bounds.
//!
//! Every element the page acts on carries `data-p`, a short number that [`Page`] keeps for a
//! widget's path from one render to the next. What the person does on it comes back as that
//! node's accessibility action: `data-a` is the action (`activate`, `toggle`, `value`, `edit`,
//! `increment`, `decrement`), `data-t` the node's action target and `data-v` the value it sets.
//! `data-c` is the one call a press of a control makes, where the host that laid the view out
//! says ([`AccessNode::press`]): the browser signs it with the person's press.
//! [`Page::render`] answers the whole document body. [`Page::patch`] answers only the elements
//! that changed since the last render, each replacing the element with its `data-p`.

mod document;
mod inline;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

pub use tilo_headless_schema::PageAction;
pub use tilo_ui_base::page_css::{PAGE_CSS, escape, theme_css};

use super::{Composed, Composition};
use tilo_ui_base::{a11y::AccessNode, a11y::Action, a11y::Autofill, a11y::Role};

/// One page's render of a window: the numbers its elements carry, kept by
/// path, and the elements it last sent, so the next render answers only what
/// changed.
#[derive(Default)]
pub struct Page {
    ids: HashMap<String, u32>,
    paths: Vec<String>,
    /// The target each numbered element acts on, where it is a part of a widget that publishes
    /// one (a list's row, a control over a picture): what a press on it names, whether or not
    /// the ask that presses it carries the target itself.
    targets: Vec<Option<String>>,
    last: Option<Element>,
    /// What the page's host shows in each well, by place (a window node naming the place it
    /// shows, [`well_place`]): the markup that stands where the compositor would show the
    /// place's window natively (a link to the app's own page). A well the host fills with
    /// nothing stays empty.
    pub wells: HashMap<String, String>,
    /// What the last render showed other than as the browser's own elements.
    shown: Shown,
}

/// What a page shows other than as the browser's own elements, by widget, with how many of each
/// it holds: `painted`, widgets shown as a picture of their paint, which stays empty where no
/// host draws it; `placed`, containers that place their children at rectangles of their own,
/// which the page places at those rectangles rather than flowing them.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[tilo_ui_base::component::not_a_component(
    framework,
    "the page's record of what it drew, never a view a person places"
)]
pub struct Shown {
    pub painted: BTreeMap<String, usize>,
    pub placed: BTreeMap<String, usize>,
}

/// The accessibility action `action` is on the node its element stands for; `None` for the
/// page's own size, which the window is laid out at rather than acted on.
#[must_use]
pub fn semantic(action: PageAction) -> Option<Action> {
    Some(match action {
        PageAction::Activate => Action::Activate,
        PageAction::Toggle => Action::ToggleCheck,
        PageAction::Focus => Action::Focus,
        PageAction::Value(value) => Action::SetValue(value),
        PageAction::Select { anchor, focus } => Action::SetSelection {
            anchor: usize::try_from(anchor).unwrap_or(usize::MAX),
            focus: usize::try_from(focus).unwrap_or(usize::MAX),
        },
        PageAction::Increment => Action::Increment,
        PageAction::Decrement => Action::Decrement,
        PageAction::Resize { .. } => return None,
    })
}

/// One change to the page, by its elements' numbers (`data-p`): what [`Page::patch`] answers, a
/// host applying them in order. An element that comes or goes is put in or taken out alone, so
/// everything around it stays the element it was: its scroll, its focus, its motion.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Patch {
    /// The element numbered `id` becomes `html`.
    Replace { id: u32, html: String },
    /// `html` goes in as the element numbered `parent`'s child element `at`, counted once every
    /// [`Patch::Remove`] before it is applied.
    Insert { parent: u32, at: u32, html: String },
    /// The element numbered `id` is taken out.
    Remove { id: u32 },
}

/// One element of the rendered page: its opening tag, what it shows of its own,
/// and its keyed children.
#[derive(Clone, Debug, PartialEq)]
struct Element {
    id: Option<u32>,
    tag: &'static str,
    attrs: String,
    /// Markup before its children (its words, a field's value).
    own: String,
    children: Vec<Element>,
}

impl Element {
    fn new(tag: &'static str) -> Self {
        Self {
            id: None,
            tag,
            attrs: String::new(),
            own: String::new(),
            children: Vec::new(),
        }
    }

    fn attr(&mut self, name: &str, value: &str) {
        let _ = write!(self.attrs, " {name}=\"{}\"", escape(value));
    }

    fn flag(&mut self, name: &str) {
        let _ = write!(self.attrs, " {name}");
    }

    fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(self.tag);
        if let Some(id) = self.id {
            let _ = write!(out, " data-p=\"{id}\"");
        }
        out.push_str(&self.attrs);
        out.push('>');
        if VOID.contains(&self.tag) {
            return;
        }
        out.push_str(&self.own);
        for child in &self.children {
            child.write(out);
        }
        let _ = write!(out, "</{}>", self.tag);
    }

    fn html(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    /// The elements of `self` that differ from `old`, outermost first: an element
    /// whose own markup or whose children changed is replaced whole. One with no
    /// number of its own is replaced as part of the nearest one that has.
    fn diff(&self, old: &Self, out: &mut Vec<Patch>) -> bool {
        if self.tag != old.tag
            || self.id != old.id
            || self.attrs != old.attrs
            || self.own != old.own
        {
            return false;
        }
        let same_children = self.children.len() == old.children.len()
            && self
                .children
                .iter()
                .zip(&old.children)
                .all(|(new, old)| new.id == old.id && new.tag == old.tag);
        if same_children {
            return Self::diff_children(self.children.iter().zip(&old.children), out);
        }
        // Children came or went (a menu opening over the window, a row added to a list): each is
        // put in or taken out by its number, and the ones that stayed are compared as they are.
        let Some(parent) = self.id else {
            return false;
        };
        let numbers = |children: &[Self]| {
            children
                .iter()
                .map(|child| child.id)
                .collect::<Option<std::collections::HashSet<u32>>>()
        };
        let (Some(new_numbers), Some(old_numbers)) =
            (numbers(&self.children), numbers(&old.children))
        else {
            return false;
        };
        let stayed_new = self
            .children
            .iter()
            .filter(|child| child.id.is_some_and(|id| old_numbers.contains(&id)));
        let stayed_old = old
            .children
            .iter()
            .filter(|child| child.id.is_some_and(|id| new_numbers.contains(&id)));
        if !stayed_new
            .clone()
            .zip(stayed_old.clone())
            .all(|(new, old)| new.id == old.id && new.tag == old.tag)
        {
            return false;
        }
        let mut inner = Vec::new();
        inner.extend(
            old.children
                .iter()
                .filter_map(|child| child.id)
                .filter(|id| !new_numbers.contains(id))
                .map(|id| Patch::Remove { id }),
        );
        if !Self::diff_children(stayed_new.zip(stayed_old), &mut inner) {
            return false;
        }
        for (at, child) in self.children.iter().enumerate() {
            if child.id.is_some_and(|id| !old_numbers.contains(&id)) {
                inner.push(Patch::Insert {
                    parent,
                    at: u32::try_from(at).unwrap_or(u32::MAX),
                    html: child.html(),
                });
            }
        }
        out.extend(inner);
        true
    }

    /// The changes within children that stand in the same places, each pair compared: `false`
    /// when one changed and has no number to be replaced by.
    fn diff_children<'a>(
        pairs: impl Iterator<Item = (&'a Self, &'a Self)>,
        out: &mut Vec<Patch>,
    ) -> bool {
        for (new, old) in pairs {
            if new == old {
                continue;
            }
            let mut inner = Vec::new();
            if new.diff(old, &mut inner) {
                out.extend(inner);
            } else if let Some(id) = new.id {
                out.push(Patch::Replace {
                    id,
                    html: new.html(),
                });
            } else {
                return false;
            }
        }
        true
    }
}

const VOID: [&str; 5] = ["input", "br", "hr", "img", "wbr"];

/// How a node shows on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shows {
    /// Its words, in its role's element.
    Words,
    /// An editable field holding its value.
    Field,
    /// The nodes it publishes, each its own element.
    Structure,
    /// A picture of its paint, with what acts in it over it.
    Paint,
    /// A live picture the host decodes into the element's own canvas, as a call's tile shows.
    Call,
    /// The window of the place it names, which the page's host fills.
    Well,
}

/// Whether the widget `semantics` describes, standing at `rect` with no children laid out under
/// it, shows on a page as a picture of its paint: what its words cannot say.
#[must_use]
pub fn shows_paint(semantics: Option<&AccessNode>, rect: [f64; 4]) -> bool {
    shows_paint_widget("", semantics, rect)
}

/// Whether `widget` (a leaf with no child widgets laid out under it), described by `semantics` at
/// `rect`, shows on a page as a 2x-DPI picture of its Vello paint with interactive overlays.
#[must_use]
pub fn shows_paint_widget(widget: &str, semantics: Option<&AccessNode>, rect: [f64; 4]) -> bool {
    if matches!(
        widget,
        "EmptyState"
            | "ToggleGroup"
            | "Toolbar"
            | "ColorSwatchPicker"
            | "Slider"
            | "Rule"
            | "SectionDivider"
    ) {
        return false;
    }
    // Icon-only buttons and glyph widgets render as crisp inline vector SVGs (`<svg class="tilo-glyph">`)
    // that inherit `currentColor` and switch Light/Dark themes instantaneously without raster PNGs.
    if matches!(
        widget,
        "Button" | "MenuButton" | "SearchButton" | "IconWidget"
    ) && semantics.is_some_and(|s| s.icon.is_some())
    {
        return false;
    }
    rect[2] > 0.0
        && rect[3] > 0.0
        && (is_painted_widget(widget, rect)
            || semantics.is_some_and(has_2d_bounds)
            || shows(semantics, Some(rect[2])) == Shows::Paint)
}

/// Leaf widgets whose own Vello paint is a rich 2D visual (calendar grids, mini-calendars, charts,
/// maps, timelines, drawings) that cannot be flattened into a vertical text list.
fn is_painted_widget(widget: &str, rect: [f64; 4]) -> bool {
    match widget {
        // Inline calendar grids (`height >= 120px`) paint their 2D month grid; compact date-picker
        // trigger buttons render as semantic HTML with `<time datetime="...">`.
        "DatePicker" => rect[3] >= 120.0,
        "Timeline" | "TrackTimeline" | "TimePicker" | "Chart" | "Plot" | "Histogram"
        | "Drawing" | "HexGrid" | "DiffGrid" | "Map" | "StatTile" | "Sparkline" | "WebView" => true,
        _ => false,
    }
}

/// Whether a `Role::Group` leaf publishes children laid out across multiple columns in 2D space
/// (such as a month calendar grid or timed week columns): flattening those children into a vertical
/// HTML column destroys the visual grid.
fn has_2d_bounds(node: &AccessNode) -> bool {
    if node.role != Role::Group || node.children.len() < 2 {
        return false;
    }
    let mut first_x: Option<f64> = None;
    for child in &node.children {
        if let Some(bounds) = child.bounds {
            match first_x {
                None => first_x = Some(bounds.x0),
                Some(x) if (bounds.x0 - x).abs() > 2.0 => return true,
                _ => {}
            }
        }
    }
    false
}

/// How the node `semantics` describes shows, for a widget `width` wide (`None` for a node with no
/// widget of its own, which has no paint).
fn shows(semantics: Option<&AccessNode>, width: Option<f64>) -> Shows {
    let Some(node) = semantics else {
        return Shows::Paint;
    };
    if well_place(node).is_some() {
        return Shows::Well;
    }
    let words = node_words(node);
    let fits = |text: &str| {
        width.is_none_or(|width| {
            let chars = text.chars().count().min(400);
            #[allow(clippy::cast_precision_loss, reason = "a count of at most 400")]
            let needs = chars as f64 * 6.5 + 8.0;
            needs <= width
        })
    };
    let structured = !node.children.is_empty();
    // A part that holds something drawn and controls standing on it, nothing else (a screenshot
    // being marked up), is its paint, with the controls over it.
    if width.is_some()
        && node.children.iter().any(drawn)
        && node
            .children
            .iter()
            .all(|child| drawn(child) || child.action_target.is_some() && child.bounds.is_some())
    {
        return Shows::Paint;
    }
    match node.role {
        Role::TextInput | Role::MultilineTextInput | Role::SpinButton | Role::Slider
            if !node.state.read_only =>
        {
            Shows::Field
        }
        Role::Separator => Shows::Words,
        Role::StaticText
        | Role::Label
        | Role::Heading { .. }
        | Role::Paragraph
        | Role::Tooltip
        | Role::TextInput
        | Role::MultilineTextInput
        | Role::SpinButton
        // A link is its words, wherever they fit or not, as any link on the web is.
        | Role::Link => {
            // A link's own controls (its Copy link) are what the browser's own menu offers on
            // an <a href>, so they never make it a container.
            let structured = if node.role == Role::Link {
                node.children.iter().any(|child| child.role != Role::Button)
            } else {
                structured
            };
            if structured {
                Shows::Structure
            } else if words.is_some() || width.is_none() {
                Shows::Words
            } else {
                Shows::Paint
            }
        }
        Role::List
        | Role::ListBox
        | Role::Table
        | Role::Tree
        | Role::Menu
        | Role::TabBar
        | Role::TabPanel
        | Role::Document
        | Role::Dialog
        | Role::Row
        | Role::Group
        | Role::Window
        | Role::Generic => {
            if structured
                || width.is_none()
                || (node.role == Role::Group
                    && node.live == Some(tilo_ui_base::a11y::Politeness::Assertive)
                    && words.is_some())
            {
                Shows::Structure
            } else {
                Shows::Paint
            }
        }
        Role::Button
        | Role::ToggleButton
        | Role::MenuItem
        | Role::Tab
        | Role::ListItem
        | Role::ListBoxOption
        | Role::TreeItem
        | Role::Cell
        | Role::ComboBox => {
            if structured {
                Shows::Structure
            } else if words.is_some_and(|words| fits(&words.title)) || width.is_none() {
                Shows::Words
            } else {
                Shows::Paint
            }
        }
        Role::Checkbox
        | Role::RadioButton
        | Role::Switch
        | Role::Slider
        | Role::ProgressBar
        | Role::Spinner
        | Role::Image
        | Role::Canvas
        | Role::Terminal
        | Role::Toolbar
        | Role::Unknown => {
            if width.is_none() {
                Shows::Words
            } else {
                Shows::Paint
            }
        }
        #[expect(clippy::unreachable, reason = "the base marks it non_exhaustive for crates outside the toolkit, and every variant it has is matched above")]
        other => unreachable!("a role no page shows: {other:?}"),
    }
}

/// Whether a node is drawn and says nothing more of itself: a picture or a canvas with no parts.
fn drawn(node: &AccessNode) -> bool {
    matches!(node.role, Role::Image | Role::Canvas) && node.children.is_empty()
}

/// What a call's tile holds on a page: the canvas the host decodes the call's stream into, the
/// face that stands there until a picture arrives, and the name it wears with what the person
/// shows (their microphone off, the screen they share). The host marks the tile while it draws
/// frames (`data-picture`), which takes the face away, and its state while the person talks or
/// is muted (`data-speaking`, `data-muted`).
fn call_into(element: &mut Element, node: &Composed) {
    element.attr("class", "tilo-call");
    if let Some(live) = node.live.as_deref() {
        element.attr("data-live", &escape(live));
    }
    let name = node
        .semantics
        .as_ref()
        .and_then(|access| access.title.as_deref())
        .filter(|name| !name.trim().is_empty());
    if let Some(name) = name {
        let mut face = Element::new("span");
        face.attr("class", "tilo-call-face");
        face.attr("aria-hidden", "true");
        face.own
            .push_str(&escape(&tilo_ui_base::widget::initials_for_name(name)));
        element.children.push(face);
    }
    let mut picture = Element::new("canvas");
    picture.attr("class", "tilo-call-picture");
    picture.attr("aria-hidden", "true");
    element.children.push(picture);
    if let Some(name) = name {
        let mut pill = Element::new("span");
        pill.attr("class", "tilo-call-name");
        pill.attr("aria-hidden", "true");
        let screen = node
            .live
            .as_deref()
            .is_some_and(|live| live.ends_with("/screen"));
        if screen {
            pill.own.push_str(&tilo_ui_base::icons::glyph_svg(
                tilo_ui_base::icons::Icon::ScreenShare,
            ));
        }
        let mut muted = Element::new("span");
        muted.attr("class", "tilo-call-muted");
        muted.own.push_str(&tilo_ui_base::icons::glyph_svg(
            tilo_ui_base::icons::Icon::MicOff,
        ));
        pill.children.push(muted);
        let mut words = Element::new("span");
        words.own.push_str(&escape(name));
        pill.children.push(words);
        element.children.push(pill);
    }
}

/// The place whose window a node shows, which the page's host fills ([`Page::wells`]): a window
/// node inside the window, naming the place as the item it shows.
#[must_use]
pub fn well_place(node: &AccessNode) -> Option<&str> {
    (node.role == Role::Window)
        .then_some(node.item.as_deref())
        .flatten()
}

/// What a node says on a page: its title (the words it leads with) and what it says after them.
struct Words {
    title: String,
    detail: Option<String>,
}

fn node_words(node: &AccessNode) -> Option<Words> {
    let shown = match node.role {
        Role::StaticText
        | Role::Label
        | Role::Heading { .. }
        | Role::Paragraph
        | Role::TextInput
        | Role::MultilineTextInput
        | Role::SpinButton => node
            .value
            .as_ref()
            .filter(|v| !v.trim().is_empty())
            .or(node.name.as_ref()),
        Role::ComboBox => node.value.as_ref().or(node.name.as_ref()),
        _ => node.name.as_ref().or(node.value.as_ref()),
    }?;
    let shown = shown.trim();
    if shown.is_empty() {
        return None;
    }
    // A row's name joins its title and the lines after it: the title leads, the rest is said
    // after it.
    let (title, rest) = match node.title.as_deref().map(str::trim) {
        Some(title) if !title.is_empty() && shown.starts_with(title) => {
            let rest = shown
                .strip_prefix(title)
                .unwrap_or_default()
                .trim_start_matches(|c: char| c == ',' || c.is_whitespace())
                .trim();
            (
                title.to_owned(),
                (!rest.is_empty()).then(|| rest.to_owned()),
            )
        }
        _ => (shown.to_owned(), None),
    };
    let detail = rest.or_else(|| {
        node.description
            .as_ref()
            .map(|description| description.trim().to_owned())
            .filter(|description| !description.is_empty() && *description != title)
    });
    Some(Words { title, detail })
}

/// Where a node's element sits among its parent's: in the flow, at its bounds from the
/// parent's corner, or over the window as a layer of its own.
#[derive(Clone, Copy)]
enum Place {
    Flow,
    At([f64; 2]),
    Over,
}

/// What an element in a document is: a field a person edits in place, as a document's text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Plain,
    Document,
}

impl Page {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The number a widget's element carries, for its `path`.
    fn id(&mut self, path: &str) -> u32 {
        if let Some(id) = self.ids.get(path) {
            return *id;
        }
        let id = u32::try_from(self.paths.len()).unwrap_or(u32::MAX);
        self.paths.push(path.to_owned());
        self.targets.push(None);
        self.ids.insert(path.to_owned(), id);
        id
    }

    /// [`Self::id`] for an element that is a part of a widget, acting on `target`: the target is
    /// kept with the number, so a press that names only the element presses what it publishes.
    fn id_targeted(&mut self, path: &str, target: &str) -> u32 {
        let id = self.id(path);
        if let Some(held) = self.targets.get_mut(id as usize) {
            *held = Some(target.to_owned());
        }
        id
    }

    /// The path of the widget whose element carries `id`.
    #[must_use]
    pub fn path(&self, id: u32) -> Option<&str> {
        self.paths.get(id as usize).map(String::as_str)
    }

    /// The target the element numbered `id` acts on, where it is a part of a widget that
    /// publishes one: what a press on it names when the ask does not carry the target itself.
    #[must_use]
    pub fn target(&self, id: u32) -> Option<&str> {
        self.targets.get(id as usize)?.as_deref()
    }

    /// Where what the person did on the element numbered `id` lands: the widget its element stands
    /// for and the accessibility action to perform on it, at the semantic `target` the element
    /// carries. An element the page numbers for a part of a widget (a document's block, a control)
    /// is acted on through the widget it is a part of.
    ///
    /// # Errors
    /// The page numbers no such element, or `action` is the page's size rather than an action on
    /// an element.
    pub fn semantic_target(&self, id: u32, action: PageAction) -> Result<(&str, Action), String> {
        let path = self
            .path(id)
            .ok_or_else(|| format!("the page numbers no element {id}"))?;
        let widget = path.split_once('#').map_or(path, |(widget, _)| widget);
        let action = semantic(action)
            .ok_or_else(|| "a page's size is laid out, not acted on an element".to_owned())?;
        Ok((widget, action))
    }

    /// What the last render or patch showed other than as the browser's own elements.
    #[must_use]
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// Answer the whole page next time it is patched, numbered afresh: what a page asks for when a
    /// press named something the frame it came from no longer shows.
    pub fn fresh(&mut self) {
        self.last = None;
    }

    /// The whole page body for `composition`, which [`Self::patch`] later
    /// answers changes to.
    pub fn render(&mut self, composition: &Composition) -> String {
        let body = self.build(composition);
        let html = body.html();
        self.last = Some(body);
        html
    }

    /// What changed on the page since the last render: each element to replace, put in or take
    /// out, outermost first. With nothing rendered before, it is the whole body.
    pub fn patch(&mut self, composition: &Composition) -> Vec<Patch> {
        let body = self.build(composition);
        let mut patches = Vec::new();
        let whole = match &self.last {
            Some(old) => !body.diff(old, &mut patches),
            None => true,
        };
        if whole {
            patches = vec![Patch::Replace {
                id: body.id.unwrap_or_default(),
                html: body.html(),
            }];
        }
        self.last = Some(body);
        patches
    }

    fn build(&mut self, composition: &Composition) -> Element {
        self.shown = Shown::default();
        let mut body = Element::new("div");
        body.id = Some(self.id(""));
        body.attr("class", "tilo-view");
        let mut root = self.node(&composition.root, Place::Flow, Context::Plain);
        root.attr("data-root", "");
        body.children.push(root);
        for (index, layer) in composition.layers.iter().enumerate() {
            let mut over = Element::new("div");
            over.id = Some(self.id(&format!("#layer:{index}:{}", layer.path)));
            over.attr("data-layer", "");
            over.attr("style", &appear_style(layer));
            over.children
                .push(self.node(layer, Place::Over, Context::Plain));
            body.children.push(over);
        }
        if !composition.presence.is_empty() {
            let mut layer = Element::new("div");
            layer.id = Some(self.id("#presence"));
            layer.attr("class", "tilo-presence-layer");
            layer.attr("aria-hidden", "true");
            for (index, mark) in composition.presence.iter().enumerate() {
                let [x, y, w, h] = mark.rect;
                let [r, g, b] = mark.color;
                let mut item = Element::new("div");
                item.id = Some(self.id(&format!(
                    "#presence:{}:{}:{index}",
                    if mark.selection { "sel" } else { "caret" },
                    mark.id
                )));
                if mark.selection {
                    item.attr("class", "tilo-presence-sel");
                    item.attr(
                        "style",
                        &format!(
                            "left:{x:.1}px;top:{y:.1}px;width:{w:.1}px;height:{h:.1}px;--peer:rgb({r},{g},{b});"
                        ),
                    );
                } else {
                    item.attr("class", "tilo-presence-caret");
                    item.attr(
                        "style",
                        &format!(
                            "left:{x:.1}px;top:{y:.1}px;height:{h:.1}px;--peer:rgb({r},{g},{b});"
                        ),
                    );
                    if !mark.name.is_empty() {
                        let mut pill = Element::new("span");
                        pill.attr("class", "tilo-presence-pill");
                        pill.own.push_str(&escape(&mark.name));
                        item.children.push(pill);
                    }
                }
                layer.children.push(item);
            }
            body.children.push(layer);
        }
        if let Some(focus) = &composition.focus {
            let id = self.id(focus);
            body.attr("data-focus", &id.to_string());
        }
        body
    }

    /// A widget's element: its role's, laid out as its node is, holding its children or what it
    /// shows of its own.
    fn node(&mut self, node: &Composed, place: Place, context: Context) -> Element {
        let semantics = node.semantics.as_ref();
        let leaf = node.children.is_empty();
        let shows = if node.live.is_some() {
            // The host decodes the picture where the widget stands: the page carries the stream,
            // never a still of it.
            Shows::Call
        } else if leaf {
            // A timeline can describe its days and events before a host
            // paints the grid. Overlays alone would leave the page blank.
            if node.paint_html.is_some()
                || node
                    .picture
                    .as_ref()
                    .is_some_and(|picture| picture.data.is_some() || node.widget != "Timeline")
            {
                Shows::Paint
            } else {
                match shows(semantics, Some(node.rect[2])) {
                    // An icon-only button or glyph widget renders as an inline vector SVG rather
                    // than a raster PNG, so it stays `Shows::Paint` even without `node.picture`.
                    Shows::Paint
                        if node.glyph.is_some() || semantics.is_some_and(|s| s.icon.is_some()) =>
                    {
                        Shows::Paint
                    }
                    // A widget the walk did not picture (one with no area) shows nothing.
                    Shows::Paint => Shows::Structure,
                    other => other,
                }
            }
        } else if semantics.and_then(well_place).is_some() {
            Shows::Well
        } else {
            Shows::Structure
        };
        let context = if semantics.is_some_and(|node| node.role == Role::Document) {
            Context::Document
        } else {
            context
        };
        let mut element = match (semantics, shows) {
            (Some(access), Shows::Field) => field(access, context),
            (Some(access), _) => Element::new(tag_of(access, shows, leaf)),
            (None, _) => Element::new("div"),
        };
        element.id = Some(self.id(&node.path));
        if node.follow_end {
            element.attr("data-follow-end", "true");
        }
        element.attr("data-w", &node.widget);
        if let Some(role) = node.button_role {
            element.attr("data-role", role);
        }
        if let Some(level) = node.surface_level {
            element.attr("data-surface", level);
        }
        let mut css = String::new();
        if let Some(layout) = &node.layout {
            if leaf {
                let text_sized = shows == Shows::Words
                    && !matches!(node.widget.as_str(), "Spacer")
                    && !(semantics.is_some_and(|s| s.icon.is_some())
                        && matches!(
                            semantics.map(|s| s.role),
                            Some(Role::Button | Role::ToggleButton)
                        )
                        && node.rect[2] > 0.0
                        && node.rect[2] <= 48.0);
                css.push_str(&sizing(layout, text_sized));
            } else {
                css.push_str(layout);
            }
        } else if !leaf {
            css.push_str("display:flex;flex-direction:column;");
        }
        if let Some(access) = semantics
            && access.role == Role::Slider
            && let Some([min, max, _, val]) = access.numeric_range
        {
            let span = (max - min).abs();
            let pct = if span > 0.0 {
                (((val - min) / span) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            let _ = write!(css, "--tilo-slider-pct:{pct:.2}%;");
        }
        css.push_str("min-width:0;");
        match place {
            // A surface over the window whose rows the page draws itself (a menu, a list to pick
            // from) is as wide as its widest row set in the face the page draws, never narrower
            // than the app laid it out, and as tall as its rows: a width measured in another
            // renderer would cut its labels short.
            Place::Over if leaf && shows == Shows::Structure => {
                // It keeps the window's margin (`floating_surface::viewport_margin`, the menu's
                // inset) at the right edge, as the app places it.
                let [at_x, at_y, width, _] = node.rect;
                let _ = write!(
                    css,
                    "position:absolute;left:{at_x}px;top:{at_y}px;width:max-content;\
                     min-width:{width}px;max-width:calc(100% - {at_x}px - var(--tilo-menu-inset));\
                     margin:0;flex:none;",
                );
            }
            Place::At(_) | Place::Over => {
                let [x, y] = match place {
                    Place::At(corner) => corner,
                    _ => [0.0, 0.0],
                };
                let [at_x, at_y, width, height] = node.rect;
                let _ = write!(
                    css,
                    "position:absolute;left:{}px;top:{}px;width:{width}px;height:{height}px;\
                     margin:0;min-height:0;max-width:none;max-height:none;flex:none;",
                    at_x - x,
                    at_y - y,
                );
            }
            Place::Flow => {}
        }
        let places = !leaf && !node.flows;
        for (counts, held) in [
            (&mut self.shown.painted, shows == Shows::Paint),
            (&mut self.shown.placed, places),
        ] {
            if held {
                let count = counts.entry(node.widget.clone()).or_default();
                *count = count.saturating_add(1);
            }
        }
        let overlaid = shows == Shows::Paint && semantics.is_some_and(acts_within);
        if (places || overlaid) && matches!(place, Place::Flow) {
            css.push_str("position:relative;");
        }
        // What it places stands at points of its own, past its edges too: the box scrolls to
        // them.
        if places {
            css.push_str("overflow:auto;");
        } else if node.scroll.is_some() {
            css.push_str("overflow-y:auto;overflow-x:hidden;overscroll-behavior:contain;");
        } else if node.clip.is_some() {
            css.push_str("overflow:clip;");
        }
        if places || shows == Shows::Paint {
            // What it places stands at its own size, which a flow around it does not give it.
            let _ = write!(css, "min-height:{}px;", node.rect[3]);
        }
        // A field that publishes nodes of its own (an autocomplete's open list, the chips that
        // narrow it) holds them after its input, which holds nothing: a box stands where the field
        // does, its input as tall as the field is laid out, and the rest flows under it.
        // A field's default submit action (`SUBMIT_TARGET`) is drawn nowhere: Enter runs it, never
        // a visible button underneath the field.
        let is_submit = |child: &AccessNode| {
            child.action_target.as_deref() == Some(tilo_ui_base::accesskit_bridge::SUBMIT_TARGET)
        };
        if shows == Shows::Field
            && matches!(element.tag, "input" | "textarea")
            && semantics.is_some_and(|access| access.children.iter().any(is_submit))
        {
            element.attr("data-submit", tilo_ui_base::accesskit_bridge::SUBMIT_TARGET);
        }
        let parts = shows == Shows::Field
            && matches!(element.tag, "input" | "textarea")
            && semantics
                .is_some_and(|access| access.children.iter().any(|child| !is_submit(child)));
        let holder = parts.then(|| {
            let mut holder = Element::new("div");
            holder.id = Some(self.id(&format!("{}#parts", node.path)));
            holder.attr(
                "style",
                &format!("display:flex;flex-direction:column;{}", grown(&css)),
            );
            holder
        });
        if holder.is_some() {
            let height = node.rect[3];
            element.attr(
                "style",
                &format!("width:100%;height:{height}px;min-width:0;flex:none;"),
            );
        } else if !css.is_empty() {
            element.attr("style", &css);
        }
        if let Some(access) = semantics {
            self.semantics_attrs(&mut element, access, shows, false);
            if shows != Shows::Field && pressable(access) && !followed(&element, access) {
                act(
                    &mut element,
                    press_of(access),
                    access.action_target.as_deref(),
                );
                pressed_call(&mut element, access);
            }
        }
        match (shows, semantics) {
            (Shows::Well, Some(access)) => {
                if let Some(place) = well_place(access) {
                    element.attr("data-well", place);
                    if let Some(shown) = self.wells.get(place) {
                        element.own.clone_from(shown);
                    }
                }
            }
            (Shows::Words, Some(access)) => {
                let compact_icon_btn = access.icon.is_some()
                    && matches!(access.role, Role::Button | Role::ToggleButton)
                    && node.rect[2] > 0.0
                    && node.rect[2] <= 48.0;
                if let Some(icon) = access.icon {
                    element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                }
                if compact_icon_btn {
                    element.flag("data-icon-only");
                    if let Some(name) = access.name.as_deref().filter(|s| !s.is_empty()) {
                        element.attr("aria-label", name);
                        element.attr("title", name);
                    }
                } else {
                    words_into(&mut element, access);
                    // A labelled button that opens a menu ends in its down chevron, as the app paints
                    // it: it reads as a choice, not an action.
                    if access.role == Role::Button && access.state.expanded.is_some() {
                        // Marked on the button: its words are a text node, which no selector sees, so
                        // the chevron cannot be told from an icon-only button's glyph by its place.
                        element.flag("data-chevron");
                        element.own.push_str(&tilo_ui_base::icons::glyph_svg(
                            tilo_ui_base::icons::Icon::ChevronDown,
                        ));
                    }
                }
            }
            (Shows::Call, _) => call_into(&mut element, node),
            (Shows::Paint, _) => {
                let mut rendered_semantic_controls = false;
                if let Some(html) = node.paint_html.as_deref() {
                    element.own.push_str(html);
                } else if let Some(data) = node
                    .picture
                    .as_ref()
                    .and_then(|picture| picture.data.clone())
                {
                    let mut picture = Element::new("img");
                    picture.attr("class", "tilo-paint");
                    picture.attr("src", &data);
                    picture.attr("alt", "");
                    if node.rect[2] > 0.0 && node.rect[3] > 0.0 {
                        picture.attr("width", &format!("{}", node.rect[2].round() as u32));
                        picture.attr("height", &format!("{}", node.rect[3].round() as u32));
                    }
                    element.children.push(picture);
                    if let Some(access) = semantics
                        && let Some(datetime) = time_of(access)
                    {
                        let mut time = Element::new("time");
                        time.attr("datetime", datetime);
                        if let Some(words) = node_words(access) {
                            time.own.push_str(&escape(&words.title));
                        }
                        element.children.push(time);
                    }
                } else if node.widget != "EmptyState"
                    && let Some(icon) = node
                        .glyph
                        .as_deref()
                        .and_then(tilo_ui_base::icons::Icon::from_name)
                        .or_else(|| semantics.and_then(|s| s.icon))
                {
                    // A glyph is a vector: stroked from the icon set's own sources where the host
                    // drew no picture of it.
                    element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                } else if let Some(access) = semantics
                    && matches!(
                        node.widget.as_str(),
                        "ToggleGroup" | "Toolbar" | "ColorSwatchPicker"
                    )
                    && !access.children.is_empty()
                {
                    // Without a Vello paint bitmap, segmented controls, toolbars and swatch pickers
                    // render their child controls as real visible HTML buttons rather than invisible
                    // overlays over a caption.
                    for (index, child) in access.children.iter().enumerate() {
                        let key = format!("{}#{}", node.path, synthetic_key(child, index));
                        element.children.push(self.synthetic(&key, child, context));
                    }
                    rendered_semantic_controls = true;
                } else if let Some(access) = semantics {
                    // Nothing drew its paint: what it says of itself is what the page shows.
                    caption_into(&mut element, access, node.widget == "EmptyState");
                }
                // What acts in what it paints stands over the picture where it is.
                if !rendered_semantic_controls && let Some(access) = semantics {
                    let corner = [node.rect[0], node.rect[1]];
                    let mut index = 0;
                    self.overlays(&mut element, &node.path, access, corner, &mut index);
                }
            }
            (Shows::Structure, Some(access)) if leaf || access.role == Role::Document => {
                // What its paint says above what it publishes, its words say on the page.
                // A `Role::Document` (e.g. `BlockEditor`) publishes its editable blocks as
                // synthetic `AccessNode` children even when it holds internal layout spacers.
                // Segmented controls, toolbars and swatch pickers carry their label in `aria-label`
                // rather than an inner visible `<header>`.
                if !matches!(
                    node.widget.as_str(),
                    "ToggleGroup" | "Toolbar" | "ColorSwatchPicker"
                ) {
                    caption_into(&mut element, access, node.widget == "EmptyState");
                }
                if access.role == Role::Document {
                    self.document_children(&mut element, &format!("{}#", node.path), access);
                } else if matches!(access.role, Role::ListItem | Role::TreeItem)
                    && node_words(access).is_some()
                    && access.children.iter().any(|c| c.role == Role::Checkbox)
                {
                    // A `ListRow` with synthetic controls (e.g. a leading `Checkbox` in Tasks,
                    // or trailing action buttons) puts its leading checkbox first, then its own
                    // title/detail, then any trailing controls.
                    for (index, child) in access.children.iter().enumerate() {
                        if child.role == Role::Checkbox {
                            let key = format!("{}#{}", node.path, synthetic_key(child, index));
                            element.children.push(self.synthetic(&key, child, context));
                        }
                    }
                    let mut label_slot = Element::new("span");
                    row_label_into(&mut label_slot, access);
                    element.children.push(label_slot);
                    for (index, child) in access.children.iter().enumerate() {
                        if child.role != Role::Checkbox {
                            let key = format!("{}#{}", node.path, synthetic_key(child, index));
                            element.children.push(self.synthetic(&key, child, context));
                        }
                    }
                } else {
                    for (index, child) in access.children.iter().enumerate() {
                        let key = format!("{}#{}", node.path, synthetic_key(child, index));
                        element.children.push(self.synthetic(&key, child, context));
                    }
                }
            }
            _ => {}
        }
        if !leaf && !semantics.is_some_and(|access| access.role == Role::Document) {
            let flows = node.flows;
            let mut corner = [node.rect[0], node.rect[1]];
            if let Some([offset, _, _]) = node.scroll {
                // Its children stand where its content scrolled them; the page scrolls its own.
                corner[1] -= offset;
            }
            for child in &node.children {
                if child.rect[2] <= 0.0 || child.rect[3] <= 0.0 {
                    continue;
                }
                let place = if flows {
                    Place::Flow
                } else {
                    Place::At(corner)
                };
                element.children.push(self.node(child, place, context));
            }
            // Keep the way back outside the scrolling history. Its own stable
            // number lets a streaming patch replace a row without replacing it.
            if node.widget == "Docked" && node.children.first().is_some_and(follows_end) {
                let jump = crate::widget::jump::Jump::Present;
                let mut button = Element::new("button");
                button.id = Some(self.id(&format!("{}#latest", node.path)));
                button.attr("type", "button");
                button.attr("class", "tilo-jump-latest");
                button.flag("inert");
                let _ = write!(
                    button.own,
                    "{}<span>{}</span>",
                    tilo_ui_base::icons::glyph_svg(jump.icon()),
                    escape(&jump.label()),
                );
                element.children.push(button);
            }
            // A `ListRow` with trailing controls (e.g. Settings rows) reserves an anonymous
            // leading band slot for its natively-painted title and secondary copy; populate that
            // slot from the row's semantics so the label and description always show on web.
            if node.widget == "ListRow"
                && let Some(access) = semantics
                && node.children.first().is_some_and(|first| {
                    first.widget.is_empty()
                        && first.semantics.is_none()
                        && first.children.is_empty()
                })
                && let Some(slot) = element.children.first_mut()
            {
                row_label_into(slot, access);
            }
            // A `Field` whose label `Text` called `.naming_its_control()` hides that `Text` from
            // assistive technology so screen readers don't announce it twice; recover the visible
            // label from the control's accessible name inside `FieldBody`.
            if node.widget == "Field"
                && node
                    .children
                    .first()
                    .is_some_and(|first| first.widget == "FieldLabel")
                && let Some(body) = node
                    .children
                    .get(1)
                    .filter(|second| second.widget == "FieldBody")
                && let Some(label_text) = element
                    .children
                    .first_mut()
                    .and_then(|label| label.children.first_mut())
                && label_text.own.is_empty()
                && label_text.children.is_empty()
                && let Some(name) = first_semantic_name(body)
            {
                let _ = write!(
                    label_text.own,
                    "<span class=\"tilo-title\">{}</span>",
                    escape(name)
                );
            }
        }
        match (holder, semantics) {
            (Some(mut holder), Some(access)) => {
                holder.children.push(element);
                for (index, child) in access.children.iter().enumerate() {
                    if is_submit(child) {
                        continue;
                    }
                    let key = format!("{}#{}", node.path, synthetic_key(child, index));
                    holder.children.push(self.synthetic(&key, child, context));
                }
                holder
            }
            _ => element,
        }
    }

    /// A node a widget publishes with no widget of its own (a list's row, a document's block), at
    /// `key` under the widget's path, as the element its role names.
    fn synthetic(&mut self, key: &str, node: &AccessNode, context: Context) -> Element {
        if node
            .action_target
            .as_deref()
            .is_some_and(|target| target.starts_with("swatch:"))
            && let Some(color) = node.value.as_deref().filter(|value| {
                value.starts_with('#') || value.starts_with("rgba(") || *value == "transparent"
            })
        {
            let mut swatch = Element::new("button");
            swatch.id = Some(match &node.action_target {
                Some(target) => self.id_targeted(key, target),
                None => self.id(key),
            });
            swatch.attr("type", "button");
            swatch.attr("role", "radio");
            swatch.attr("data-color", color);
            if color != "transparent" {
                swatch.attr("style", &format!("background:{color};"));
            }
            let selected = node.state.selected || node.state.checked == Some(true);
            swatch.attr("aria-checked", if selected { "true" } else { "false" });
            if selected {
                swatch.attr("aria-selected", "true");
            }
            if let Some(name) = node.name.as_deref().filter(|name| !name.trim().is_empty()) {
                swatch.attr("aria-label", name);
                swatch.attr("title", name);
            }
            if node.state.disabled {
                swatch.attr("aria-disabled", "true");
            } else {
                act(&mut swatch, "activate", node.action_target.as_deref());
                pressed_call(&mut swatch, node);
            }
            return swatch;
        }
        // A read-only paragraph has no edit action. Its exact contents
        // (including code indentation) still belong to the document.
        if context == Context::Document
            && node.state.read_only
            && !node.state.protected
            && matches!(node.role, Role::MultilineTextInput | Role::TextInput)
        {
            let mut line = Element::new("div");
            line.id = Some(self.id(key));
            line.attr("class", "tilo-block");
            line.own = self.paragraph_words(key, node);
            return line;
        }
        let shows = shows(Some(node), None);
        let context = if node.role == Role::Document {
            Context::Document
        } else {
            context
        };
        let reading = context == Context::Document && reading_row(node);
        let mut element = if shows == Shows::Field {
            field(node, context)
        } else {
            Element::new(tag_of(node, shows, node.children.is_empty()))
        };
        element.id = Some(match &node.action_target {
            // A part that acts names what it acts on: a press on its element alone presses it.
            Some(target) if !reading && shows != Shows::Field && pressable(node) => {
                self.id_targeted(key, target)
            }
            _ => self.id(key),
        });
        self.semantics_attrs(&mut element, node, shows, reading);
        if context == Context::Document && node.role == Role::ListItem {
            document_row(&mut element, node);
        }
        if !reading
            && shows != Shows::Field
            && pressable(node)
            && node.action_target.is_some()
            && !followed(&element, node)
        {
            act(&mut element, press_of(node), node.action_target.as_deref());
            pressed_call(&mut element, node);
        }
        if shows == Shows::Field {
            if let Some(target) = &node.action_target {
                element.attr("data-t", target);
            }
        } else if node.block_face == Some(tilo_ui_base::a11y::BlockFace::Divider) {
            // The rule itself is the content, even with no editing controls.
        } else if node.children.is_empty() || matches!(element.tag, "button" | "a") {
            if let Some(drawn) = &node.drawn {
                drawn_into(&mut element, node, drawn);
            } else {
                let compact_icon_btn = matches!(element.tag, "button" | "a")
                    && node.icon.is_some()
                    && node.bounds.is_some_and(|b| {
                        let w = b.x1 - b.x0;
                        w > 0.0 && w <= 48.0
                    });
                if let Some(icon) = node.icon {
                    // Its glyph stands before its words, as the app paints the row.
                    element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                }
                if compact_icon_btn {
                    element.flag("data-icon-only");
                    if let Some(name) = node.name.as_deref().filter(|s| !s.is_empty()) {
                        element.attr("aria-label", name);
                        element.attr("title", name);
                    }
                } else {
                    words_into(&mut element, node);
                }
            }
        }
        if !matches!(element.tag, "button" | "a" | "input" | "textarea") {
            if !node.children.is_empty() {
                caption_into(&mut element, node, false);
            }
            if node.role == Role::Document {
                self.document_children(&mut element, &format!("{key}/"), node);
                return element;
            }
            for (index, child) in node.children.iter().enumerate() {
                if reading
                    && child.role == Role::Link
                    && matches!(
                        node.children
                            .first()
                            .and_then(|line| line.block_face.as_ref()),
                        Some(tilo_ui_base::a11y::BlockFace::Inline(_))
                    )
                {
                    continue;
                }
                let key = format!("{key}/{}", synthetic_key(child, index));
                element.children.push(self.synthetic(&key, child, context));
            }
        }
        element
    }

    /// Every node under `node` that acts, with where it stands, as a button over the picture of
    /// the widget that paints it.
    fn overlays(
        &mut self,
        element: &mut Element,
        path: &str,
        node: &AccessNode,
        corner: [f64; 2],
        index: &mut usize,
    ) {
        for child in &node.children {
            if let (Some(target), Some(bounds)) = (&child.action_target, child.bounds)
                && bounds.x1 > bounds.x0
                && bounds.y1 > bounds.y0
            {
                *index = index.saturating_add(1);
                let mut over = Element::new("button");
                over.id = Some(self.id_targeted(&format!("{path}#over:{target}"), target));
                over.attr("type", "button");
                over.attr("class", "tilo-over");
                over.attr(
                    "style",
                    &format!(
                        "left:{}px;top:{}px;width:{}px;height:{}px;",
                        bounds.x0 - corner[0],
                        bounds.y0 - corner[1],
                        bounds.x1 - bounds.x0,
                        bounds.y1 - bounds.y0
                    ),
                );
                self.semantics_attrs(&mut over, child, Shows::Paint, false);
                if !child.state.disabled {
                    act(&mut over, press_of(child), Some(target));
                    pressed_call(&mut over, child);
                }
                element.children.push(over);
            }
            self.overlays(element, path, child, corner, index);
        }
    }

    /// The element's role, name and state, for assistive technology and for the
    /// page's own find, focus and selection.
    #[allow(
        clippy::unused_self,
        reason = "the page's own attributes, beside the ones it numbers"
    )]
    fn semantics_attrs(
        &self,
        element: &mut Element,
        access: &AccessNode,
        shows: Shows,
        reading: bool,
    ) {
        // A menu row that is on or off is a menu checkbox, the role whose state is checked.
        let role = match access.role {
            Role::MenuItem if access.state.checked.is_some() => Some("menuitemcheckbox"),
            role => aria_role(role),
        }
        .filter(|role| !native(element.tag, role));
        let live = access.live.map(|live| match live {
            tilo_ui_base::a11y::Politeness::Assertive => "alert",
            tilo_ui_base::a11y::Politeness::Polite => "status",
        });
        let role = match (live, role) {
            (Some(live), None | Some("group")) => Some(live),
            (_, role) => role,
        };
        if let Some(role) = role
            && !matches!(element.tag, "input" | "textarea")
        {
            element.attr("role", role);
        }
        // A name the element does not show is told.
        let shown = shows == Shows::Words || matches!(element.tag, "input" | "textarea");
        if let Some(name) = &access.name
            && (!shown || matches!(element.tag, "input" | "textarea"))
            && !name.trim().is_empty()
        {
            element.attr("aria-label", name);
        }
        // What a picture says beside its name (an empty state's quote, the thing's own words of
        // why) is told too: a picture's words are read by nobody else.
        if shows == Shows::Paint
            && let Some(description) = access
                .description
                .as_deref()
                .filter(|description| !description.trim().is_empty())
            && access.name.as_deref() != Some(description)
            && !element.attrs.contains(" aria-description=")
        {
            element.attr("aria-description", description);
        }
        if let Some(description) = access.role_description.as_deref() {
            element.attr("aria-roledescription", description);
        }
        let state = &access.state;
        if state.selected {
            element.attr("aria-selected", "true");
        }
        match access.role {
            Role::ToggleButton => element.attr(
                "aria-pressed",
                if state.checked == Some(true) {
                    "true"
                } else {
                    "false"
                },
            ),
            Role::MenuItem | Role::Checkbox | Role::Switch | Role::RadioButton
                if element.tag != "input" =>
            {
                if state.mixed {
                    element.attr("aria-checked", "mixed");
                } else if let Some(checked) = state.checked {
                    element.attr("aria-checked", if checked { "true" } else { "false" });
                }
            }
            Role::Slider | Role::ProgressBar | Role::SpinButton => {
                if let Some(value) = &access.value {
                    element.attr("aria-valuetext", value);
                }
            }
            Role::Heading { level } if !element.tag.starts_with('h') => {
                element.attr("aria-level", &level.to_string());
            }
            _ => {}
        }
        if let Some(expanded) = state.expanded {
            element.attr("aria-expanded", if expanded { "true" } else { "false" });
        }
        if state.disabled {
            element.attr("aria-disabled", "true");
            if matches!(element.tag, "input" | "textarea") {
                element.flag("disabled");
            }
        }
        if state.busy {
            element.attr("aria-busy", "true");
        }
        if access.role == Role::Dialog && state.modal {
            element.attr("aria-modal", "true");
        }
        if let (Some(position), Some(size)) = (access.pos_in_set, access.set_size) {
            element.attr("aria-posinset", &position.to_string());
            element.attr("aria-setsize", &size.to_string());
        }
        if let Some(level) = access.level
            && matches!(access.role, Role::TreeItem | Role::ListItem | Role::Row)
        {
            element.attr("aria-level", &level.to_string());
        }
        if (state.focusable || pressable(access))
            && !reading
            && !state.disabled
            && !matches!(element.tag, "button" | "a" | "input" | "textarea")
        {
            element.attr("tabindex", "0");
        }
        if element.tag == "button" {
            element.attr("type", "button");
        }
        // A link goes where its address names, as any link on the web does.
        if element.tag == "a" {
            if let Some(address) = address(access) {
                element.attr("href", address);
            } else if let Some(item) = resource_link(access) {
                // Only the serving page knows the workspace of this view.
                element.attr("data-resource", item);
            }
        }
    }
}

/// The key a node published without a widget stands at under its parent: its own key where it has
/// one, its place among its siblings otherwise.
fn synthetic_key(node: &AccessNode, index: usize) -> String {
    node.semantic_key
        .clone()
        .or_else(|| node.key.map(|key| format!("k{key:x}")))
        .unwrap_or_else(|| index.to_string())
}

/// Text in a reply is selectable. Only its actual links and controls need
/// a tab stop or an activation target.
fn reading_row(node: &AccessNode) -> bool {
    node.role == Role::ListItem
        && node.children.first().is_some_and(|child| {
            child.state.read_only
                && matches!(child.role, Role::TextInput | Role::MultilineTextInput)
        })
}

/// Presentation stays on the row so list markers never enter the editable
/// text or the offsets the browser sends back to the document.
fn document_row(row: &mut Element, node: &AccessNode) {
    use tilo_ui_base::a11y::BlockFace;
    if let Some(depth) = node.level.and_then(|level| level.checked_sub(1))
        && depth > 0
    {
        row.attr("style", &format!("--tilo-depth:{depth}"));
    }
    let Some(face) = &node.block_face else { return };
    let style = match face {
        BlockFace::Heading(1) => "h1",
        BlockFace::Heading(2) => "h2",
        BlockFace::Heading(_) => "h3",
        BlockFace::Numbered { ordinal, depth } => {
            let marker = tilo_ui_base::richtext::list_marker::ordinal_label(*ordinal, *depth);
            row.attr("data-marker", &marker);
            "numbered"
        }
        BlockFace::Bullet => {
            row.attr("data-marker", "•");
            "bullet"
        }
        BlockFace::Quote => "quote",
        BlockFace::Callout => "callout",
        BlockFace::Code { .. } => "code",
        BlockFace::Divider => "divider",
        BlockFace::Inline(_) => return,
    };
    row.attr("data-paragraph", style);
}

/// The editable field a text node is: an `<input>`, a `<textarea>`, or in a document a block a
/// person edits in place.
fn field(access: &AccessNode, context: Context) -> Element {
    if access.role == Role::Slider {
        let mut slider = Element::new("input");
        slider.attr("type", "range");
        slider.attr("class", "tilo-slider");
        slider.attr("data-a", "value");
        let [min, max, step, val] = access.numeric_range.unwrap_or([0.0, 1.0, 0.01, 0.5]);
        slider.attr("min", &format!("{min}"));
        slider.attr("max", &format!("{max}"));
        slider.attr("step", &format!("{step}"));
        slider.attr("value", &format!("{val}"));
        if let Some(name) = &access.name {
            slider.attr("aria-label", name);
        }
        return slider;
    }
    let value = access.value.clone().unwrap_or_default();
    let multiline = access.state.multiline || access.role == Role::MultilineTextInput;
    if context == Context::Document && !access.state.protected {
        let mut block = Element::new("div");
        block.attr("class", "tilo-block");
        block.attr("data-a", "edit");
        if let Some(name) = &access.name {
            block.attr("aria-label", name);
        }
        block.attr("role", "textbox");
        block.attr("aria-multiline", "true");
        block.own = if value.is_empty() {
            "<br>".to_owned()
        } else {
            escape(&value)
        };
        return block;
    }
    let mut element = Element::new(if multiline { "textarea" } else { "input" });
    if access.state.protected {
        element.attr("type", "password");
    } else if !multiline {
        element.attr("type", "text");
    }
    if access.role == Role::SpinButton {
        element.attr("inputmode", "decimal");
        element.attr("role", "spinbutton");
    }
    if let Some(autofill) = access.state.autofill {
        element.attr("autocomplete", autocomplete(autofill));
    }
    if let Some(name) = &access.name {
        element.attr("aria-label", name);
    }
    let placeholder = if value.is_empty() {
        access.description.as_ref().or(access.name.as_ref())
    } else {
        None
    };
    if let Some(placeholder) = placeholder {
        element.attr("placeholder", placeholder);
    }
    element.attr("class", "tilo-field");
    element.attr("data-a", "value");
    if access.state.read_only {
        element.flag("readonly");
    }
    if element.tag == "textarea" {
        element.attr("rows", "1");
        element.own = escape(&value);
    } else if !access.state.protected {
        element.attr("value", &value);
    } else if let Some(length) = access.value_length {
        element.attr("data-length", &length.to_string());
    }
    element
}

fn autocomplete(autofill: Autofill) -> &'static str {
    match autofill {
        Autofill::Username => "username",
        Autofill::Email => "email",
        Autofill::CurrentPassword => "current-password",
        Autofill::NewPassword => "new-password",
        Autofill::OneTimeCode => "one-time-code",
        Autofill::Name => "name",
        Autofill::Tel => "tel",
        #[expect(
            clippy::unreachable,
            reason = "the base marks it non_exhaustive for crates outside the toolkit, and every variant it has is matched above"
        )]
        other => unreachable!("an autofill no page names: {other:?}"),
    }
}

/// A node's words in its element: its title, and what it says after it, dimmer.
fn words_into(element: &mut Element, access: &AccessNode) {
    let Some(words) = node_words(access) else {
        return;
    };
    if matches!(
        access.role,
        Role::Checkbox | Role::Switch | Role::RadioButton
    ) && element.tag == "label"
    {
        let _ = write!(
            element.own,
            "<input type=\"{}\"{}{} tabindex=\"-1\" aria-hidden=\"true\">",
            if access.role == Role::RadioButton {
                "radio"
            } else {
                "checkbox"
            },
            if access.role == Role::Switch {
                " role=\"switch\""
            } else {
                ""
            },
            if access.state.checked == Some(true) {
                " checked"
            } else {
                ""
            },
        );
    }
    let time = time_of(access);
    let detail = if element.tag == "button" && access.state.disabled {
        if let Some(reason) = &words.detail {
            element.attr("title", reason);
        }
        None
    } else {
        words
            .detail
            .filter(|_| !matches!(element.tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"))
    };
    // The time a node stands for is told on the words that say it: what it says after its title
    // (an event's hours), or its title (a day).
    let (title, detail) = match detail {
        Some(detail) => (escape(&words.title), Some(timed(&detail, time))),
        None => (timed(&words.title, time), None),
    };
    match detail {
        Some(detail)
            if access.icon.is_some() && matches!(access.role, Role::ListItem | Role::TreeItem) =>
        {
            let _ = write!(
                element.own,
                "<span class=\"tilo-stack\"><span class=\"tilo-title\">{title}</span><span class=\"tilo-detail\">{detail}</span></span>"
            );
        }
        Some(detail) => {
            let _ = write!(
                element.own,
                "<span class=\"tilo-title\">{title}</span><span class=\"tilo-detail\">{detail}</span>"
            );
        }
        None if element.own.is_empty() => element.own = title,
        None => {
            let _ = write!(element.own, "<span class=\"tilo-title\">{title}</span>");
        }
    }
}

/// What a row draws ([`AccessNode::drawn`]): its label as shown and its trailing text, with what
/// it is called and what it says told to assistive technology alone, never drawn.
fn drawn_into(element: &mut Element, access: &AccessNode, drawn: &tilo_ui_base::a11y::Drawn) {
    if matches!(
        access.role,
        Role::Checkbox | Role::Switch | Role::RadioButton
    ) && element.tag == "label"
    {
        let _ = write!(
            element.own,
            "<input type=\"{}\"{}{} tabindex=\"-1\" aria-hidden=\"true\">",
            if access.role == Role::RadioButton {
                "radio"
            } else {
                "checkbox"
            },
            if access.role == Role::Switch {
                " role=\"switch\""
            } else {
                ""
            },
            if access.state.checked == Some(true) {
                " checked"
            } else {
                ""
            },
        );
    } else {
        // Its leading column, as the app paints the row: a toggle's check when it is on (its state,
        // not its glyph), its glyph, or nothing, kept so its label starts with the menu's others.
        let lead = match access.state.checked {
            Some(on) => on.then_some(tilo_ui_base::icons::Icon::Check),
            None => access.icon,
        };
        match lead {
            Some(icon) => element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon)),
            None if drawn.gutter => element
                .own
                .push_str("<span class=\"tilo-glyph\" aria-hidden=\"true\"></span>"),
            None => {}
        }
    }
    if drawn.danger {
        element.attr("data-danger", "");
    }
    if !drawn.label.is_empty() {
        let _ = write!(
            element.own,
            "<span class=\"tilo-title\">{}</span>",
            escape(&drawn.label)
        );
    }
    // A row that opens a nested menu ends in its chevron, in place of its trailing text.
    if access.state.expanded.is_some() {
        element.own.push_str(&tilo_ui_base::icons::glyph_svg(
            tilo_ui_base::icons::Icon::ChevronRight,
        ));
    } else if let Some(trailing) = drawn.trailing.as_deref().filter(|text| !text.is_empty()) {
        let _ = write!(
            element.own,
            "<span class=\"tilo-detail\">{}</span>",
            escape(trailing)
        );
    }
    if let Some(name) = access
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        && !element.attrs.contains(" aria-label=")
    {
        element.attr("aria-label", name);
    }
    if let Some(description) = access
        .description
        .as_deref()
        .filter(|description| !description.trim().is_empty())
        && !element.attrs.contains(" aria-description=")
    {
        element.attr("aria-description", description);
    }
}

/// The ISO 8601 time a node's value stands for: a date, a date and time, or a span of two of them
/// (`2026-11-23T09:00/2026-11-23T09:30`).
fn time_of(access: &AccessNode) -> Option<&str> {
    access.value.as_deref().filter(|value| is_iso_time(value))
}

/// `words`, escaped, in a `<time>` that tells the browser, a reader and a script the time `time`
/// they say, when they say one.
fn timed(words: &str, time: Option<&str>) -> String {
    match time {
        Some(time) => format!(
            "<time datetime=\"{}\">{}</time>",
            escape(time),
            escape(words)
        ),
        None => escape(words),
    }
}

/// Whether `value` is an ISO 8601 date or date and time (`2026-11-23`, `2026-11-23T09:30`,
/// `2026-11-23T09:30:00Z`), or a span of two of them.
fn is_iso_time(value: &str) -> bool {
    let mut ends = value.split('/');
    let (Some(first), second, None) = (ends.next(), ends.next(), ends.next()) else {
        return false;
    };
    is_iso_instant(first) && second.is_none_or(is_iso_instant)
}

/// Whether `value` is one ISO 8601 date, or date and time with an optional offset.
fn is_iso_instant(value: &str) -> bool {
    let digits = |text: &str, count: usize| {
        text.len() == count && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let (date, time) = value
        .split_once('T')
        .map_or((value, None), |(date, time)| (date, Some(time)));
    let mut parts = date.split('-');
    let dated = matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(year), Some(month), Some(day), None)
            if digits(year, 4) && digits(month, 2) && digits(day, 2)
    );
    let Some(time) = time else {
        return dated;
    };
    // The offset, if any: `Z`, or a sign and hours and minutes.
    let clock = time
        .strip_suffix('Z')
        .or_else(|| {
            let at = time.rfind(['+', '-'])?;
            let (clock, offset) = time.split_at(at);
            let (hours, minutes) = offset.get(1..)?.split_once(':')?;
            (digits(hours, 2) && digits(minutes, 2)).then_some(clock)
        })
        .unwrap_or(time);
    let (whole, fraction) = clock
        .split_once('.')
        .map_or((clock, None), |(whole, fraction)| (whole, Some(fraction)));
    let mut fields = whole.split(':');
    let timed = match (fields.next(), fields.next(), fields.next(), fields.next()) {
        (Some(hours), Some(minutes), seconds, None) => {
            digits(hours, 2)
                && digits(minutes, 2)
                && seconds.is_none_or(|seconds| digits(seconds, 2))
                && fraction.is_none_or(|fraction| {
                    seconds.is_some()
                        && !fraction.is_empty()
                        && fraction.bytes().all(|byte| byte.is_ascii_digit())
                })
        }
        _ => false,
    };
    dated && timed
}

/// The words of a named section or dialog, said above what it holds: its icon, heading and
/// what it says after it, as the widget that publishes it paints them.
fn caption_into(element: &mut Element, access: &AccessNode, empty_state: bool) {
    if !matches!(access.role, Role::Group | Role::Dialog) {
        return;
    }
    let Some(words) = node_words(access) else {
        return;
    };
    let time = time_of(access);
    element.own.push_str("<header class=\"tilo-caption\">");
    if let Some(icon) = access.icon {
        if empty_state {
            element
                .own
                .push_str("<span class=\"tilo-empty-icon\" aria-hidden=\"true\">");
            element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon));
            element.own.push_str("</span>");
        } else {
            element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon));
        }
    }
    let _ = write!(
        element.own,
        "<span class=\"tilo-title\">{}</span>",
        timed(&words.title, time.filter(|_| words.detail.is_none()))
    );
    if let Some(detail) = &words.detail {
        let _ = write!(
            element.own,
            "<span class=\"tilo-detail\">{}</span>",
            timed(detail, time)
        );
    }
    element.own.push_str("</header>");
}

/// Populate a `ListRow`'s anonymous leading band slot with its title, secondary description and
/// optional leading glyph.
fn row_label_into(element: &mut Element, access: &AccessNode) {
    let Some(words) = node_words(access) else {
        return;
    };
    element.attr("class", "tilo-row-label");
    if let Some(icon) = access.icon {
        element.own.push_str(&tilo_ui_base::icons::glyph_svg(icon));
    }
    let time = time_of(access);
    element.own.push_str("<span class=\"tilo-stack\">");
    let _ = write!(
        element.own,
        "<span class=\"tilo-title\">{}</span>",
        timed(&words.title, time.filter(|_| words.detail.is_none()))
    );
    if let Some(detail) = &words.detail {
        let _ = write!(
            element.own,
            "<span class=\"tilo-detail\">{}</span>",
            timed(detail, time)
        );
    }
    element.own.push_str("</span>");
}

fn first_semantic_name(node: &Composed) -> Option<&str> {
    if let Some(name) = node
        .semantics
        .as_ref()
        .and_then(|access| access.name.as_deref())
        .filter(|name| !name.trim().is_empty())
    {
        return Some(name);
    }
    node.children.iter().find_map(first_semantic_name)
}

fn follows_end(node: &Composed) -> bool {
    node.follow_end || (node.widget != "Docked" && node.children.iter().any(follows_end))
}

/// Whether a node publishes something under it that acts where it stands.
fn acts_within(node: &AccessNode) -> bool {
    node.children
        .iter()
        .any(|child| child.action_target.is_some() && child.bounds.is_some() || acts_within(child))
}

/// Whether a press on a node's element is its action: a button, a row, a link, a tab, a box.
fn pressable(access: &AccessNode) -> bool {
    !access.state.disabled
        && (access.action_target.is_some() && !matches!(access.role, Role::Window)
            || tilo_ui_base::a11y::activation_role(access.role)
            || matches!(access.role, Role::Slider | Role::ComboBox))
}

/// Only a link declares navigation. A list item or drag handle can name
/// the same record and perform a different action.
fn resource_link(access: &AccessNode) -> Option<&str> {
    access.item.as_deref().filter(|item| {
        access.role == Role::Link && !access.state.disabled && item.starts_with("tl:")
    })
}

/// The web address a link node goes to: its value, when it is one.
fn address(access: &AccessNode) -> Option<&str> {
    access.value.as_deref().filter(|value| {
        ["https://", "http://", "mailto:"]
            .iter()
            .any(|scheme| value.starts_with(scheme))
    })
}

/// Whether a press on `element` is the browser following its link, not the node's action.
fn followed(element: &Element, access: &AccessNode) -> bool {
    element.tag == "a" && address(access).is_some()
}

/// The action a press on a node is.
fn press_of(access: &AccessNode) -> &'static str {
    match access.role {
        Role::Checkbox | Role::Switch | Role::RadioButton => "toggle",
        Role::Slider => "slider",
        _ => "activate",
    }
}

/// `element` carries the one call a press of `access` makes, where it says one: the call the
/// person's browser signs with their press, which the device then lets the press make and no
/// other. It comes from the host that laid the view out (the system's tilolang interpreter reads
/// the address and arguments from the view it runs), never from anything the app's own code
/// writes; the device trusts it only for a window that runs no code of the app's.
fn pressed_call(element: &mut Element, access: &AccessNode) {
    if let Some(call) = &access.press {
        element.attr("data-c", call);
    }
}

/// `element` carries the semantic action `action` on `target`.
fn act(element: &mut Element, action: &str, target: Option<&str>) {
    element.attr("data-a", action);
    if let Some(target) = target {
        element.attr("data-t", target);
    }
}

/// The element a node is.
fn tag_of(access: &AccessNode, shows: Shows, leaf: bool) -> &'static str {
    if shows == Shows::Paint && acts_within(access) {
        // HTML5 forbids nested <button> elements; a painted surface with clickable overlays
        // (such as DatePicker or a calendar grid) must be a <div> container.
        return "div";
    }
    match (access.role, shows) {
        (Role::Heading { level }, Shows::Words) => match level {
            0 | 1 => "h1",
            2 => "h2",
            3 => "h3",
            4 => "h4",
            5 => "h5",
            _ => "h6",
        },
        (Role::Paragraph, Shows::Words) => "p",
        (Role::StaticText | Role::Label | Role::Tooltip, _) => "span",
        (Role::Checkbox | Role::Switch | Role::RadioButton, Shows::Words) => "label",
        (
            Role::Button
            | Role::ToggleButton
            | Role::Tab
            | Role::MenuItem
            | Role::ListBoxOption
            | Role::ComboBox
            | Role::Checkbox
            | Role::Switch
            | Role::RadioButton,
            Shows::Words | Shows::Paint,
        ) if leaf => "button",
        (Role::Link, Shows::Structure) if resource_link(access).is_some() => "a",
        (Role::Link, Shows::Words) => "a",
        (Role::Document, _) => "article",
        (Role::Dialog, _) => "dialog",
        (Role::Separator, Shows::Words) => "hr",
        (Role::Group, Shows::Structure) if access.name.is_some() => "section",
        _ => "div",
    }
}

fn native(tag: &str, role: &str) -> bool {
    matches!(
        (tag, role),
        ("button", "button")
            | ("a", "link")
            | ("dialog", "dialog")
            | ("hr", "separator")
            | ("article", "document")
    )
}

fn aria_role(role: Role) -> Option<&'static str> {
    Some(match role {
        Role::Toolbar => "toolbar",
        Role::TabBar => "tablist",
        Role::Tab => "tab",
        Role::TabPanel => "tabpanel",
        Role::List => "list",
        Role::ListItem => "listitem",
        Role::Table => "table",
        Role::Row => "row",
        Role::Cell => "cell",
        Role::Tree => "tree",
        Role::TreeItem => "treeitem",
        Role::Menu => "menu",
        Role::MenuItem => "menuitem",
        Role::ListBox => "listbox",
        Role::ListBoxOption => "option",
        Role::Checkbox => "checkbox",
        Role::RadioButton => "radio",
        Role::Switch => "switch",
        Role::Slider => "slider",
        Role::Separator => "separator",
        Role::ComboBox => "combobox",
        Role::ProgressBar | Role::Spinner => "progressbar",
        Role::Tooltip => "tooltip",
        Role::Image | Role::Canvas => "img",
        Role::Dialog => "dialog",
        Role::Button | Role::ToggleButton => "button",
        Role::Link => "link",
        Role::Heading { .. } => "heading",
        Role::Document => "document",
        Role::Group => "group",
        _ => return None,
    })
}

/// A leaf's own size from its layout node's style: what it asks of its parent,
/// never how the parent lays it out (a leaf has nothing to lay out).
/// `css` for a box that holds more than its laid-out height: its fixed height the least it is.
fn grown(css: &str) -> String {
    css.split(';')
        .filter(|declaration| !declaration.is_empty())
        .map(|declaration| match declaration.split_once(':') {
            Some(("height", value)) => format!("min-height:{value};"),
            _ => format!("{declaration};"),
        })
        .collect()
}

fn sizing(layout: &str, omit_fixed_px_width: bool) -> String {
    layout
        .split(';')
        .filter(|declaration| {
            let (name, value) = declaration.split_once(':').unwrap_or((declaration, ""));
            if omit_fixed_px_width && name == "width" && value.trim().ends_with("px") {
                return false;
            }
            matches!(
                name,
                "width"
                    | "height"
                    | "min-width"
                    | "min-height"
                    | "max-width"
                    | "max-height"
                    | "flex-grow"
                    | "flex-shrink"
                    | "flex-basis"
                    | "flex"
                    | "margin"
                    | "margin-top"
                    | "margin-right"
                    | "margin-bottom"
                    | "margin-left"
                    | "align-self"
                    | "justify-self"
                    | "grid-row"
                    | "grid-column"
                    | "padding"
            )
        })
        .map(|declaration| format!("{declaration};"))
        .collect()
}

/// Where a surface over the window starts arriving, as the layer's style: about the point of it
/// nearest the control that summoned it (its own centre when nothing did), smaller and a few
/// pixels toward that control, as [`tilo_ui_base::motion::Appear`] starts it natively. The page's
/// stylesheet runs it to rest (`@starting-style`) on the theme's appear timing.
fn appear_style(layer: &Composed) -> String {
    use tilo_ui_base::{motion::Appear, motion::Direction};
    use vello::kurbo::{Point, Rect};
    fn summoned(node: &Composed) -> Option<(&Composed, [f64; 2])> {
        node.appears_from
            .map(|point| (node, point))
            .or_else(|| node.children.iter().find_map(summoned))
    }
    let (surface, anchor) = summoned(layer).unwrap_or_else(|| {
        let [x, y, width, height] = layer.rect;
        (layer, [x + width / 2.0, y + height / 2.0])
    });
    let [x, y, width, height] = surface.rect;
    let surface = Rect::new(x, y, x + width, y + height);
    let anchor = Point::new(anchor[0], anchor[1]);
    let origin = Appear::origin(surface, anchor);
    // The tokens' own motion, never reduced: the stylesheet decides whether it moves.
    let moving =
        tilo_ui_base::tokens::EffectiveMotion::new(tilo_ui_base::tokens::Motion::default(), false);
    let start = Appear::coming(0.0, Direction::Enter, surface, anchor, moving);
    format!(
        "transform-origin:{:.1}px {:.1}px;--tilo-appear-from:translate({:.1}px,{:.1}px) scale({:.3});",
        origin.x, origin.y, start.offset.x, start.offset.y, start.scale
    )
}

/// A whole page: `title`, the theme's properties and the page's stylesheet in
/// its head, `body` (what [`Page::render`] answered) and `tail` (its script) in
/// its body.
#[must_use]
pub fn document(title: &str, theme: &tilo_ui_base::Theme, body: &str, tail: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{}{PAGE_CSS}</style></head><body>{body}{tail}</body></html>",
        escape(title),
        theme_css(theme),
    )
}

/// The compositions the page tests draw, shared with the app runner's tests above the toolkit.
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

#[cfg(test)]
mod tests;
