//! Pages: a readable column on the window's leading edge that scrolls, with an optional
//! footer of actions pinned under it.
use std::cell::Cell;
use std::rc::Rc;

use super::{
    Actions, Effective, Element, Form, FormSection, HashMap, LayoutInfo, LayoutOrigin, NodeId,
    PageLayout, Parts, Point, Scrollable, TaffyTree, Text, TextRenderer, TextRole, Theme, Widget,
    column_style, fr, length, minmax, percent, spacing,
};
use tilo_ui_base::component::{Component, Described, Event};
use tilo_ui_base::tokens::Rhythm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lead {
    None,
    Related,
    Section,
    Group,
}

/// The readable column itself: the gutter on every side, at most the
/// readable width wide, on the leading edge.
struct PageBody {
    parts: Parts,
    leads: Vec<Lead>,
    name: &'static str,
    max_width: Option<f32>,
    full_width: bool,
    effective: Rc<Cell<Option<PageLayout>>>,
}

impl PageBody {
    fn new(name: &'static str, effective: Rc<Cell<Option<PageLayout>>>) -> Self {
        Self {
            parts: Parts::new(Vec::new()),
            leads: Vec::new(),
            name,
            max_width: None,
            full_width: false,
            effective,
        }
    }

    fn push(&mut self, item: Element, lead: Lead) {
        self.parts.children.push(item);
        self.leads.push(lead);
    }

    fn insert(&mut self, index: usize, item: Element, lead: Lead) {
        let index = index.min(self.parts.children.len());
        self.parts.children.insert(index, item);
        self.leads.insert(index, lead);
    }

    fn readable_measure(&self, theme: &Theme) -> (Effective<f32>, f32) {
        let gutter = theme.tokens.spacing.rhythm.group;
        let width = self.max_width.map_or_else(
            || Effective::new(theme.tokens.metrics.readable_width, LayoutOrigin::Pattern),
            |value| Effective::new(value, LayoutOrigin::Page),
        );
        (width, gutter)
    }
}

impl Widget for PageBody {
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
    tilo_ui_base::retained_parts!(lifecycle: parts);
    fn name(&self) -> &'static str {
        self.name
    }
    /// The column asks for layout only for what its parts ask: a page with no sections yet has
    /// nothing to lay out again once it stands.
    fn is_layout_dirty(&self) -> bool {
        self.parts
            .children
            .iter()
            .any(|child| child.is_layout_dirty())
    }
    fn build_layout(
        &mut self,
        tree: &mut TaffyTree<()>,
        theme: &Theme,
        map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let (width, gutter) = self.readable_measure(theme);
        self.effective.set(Some(PageLayout {
            max_content_width: width,
            gutter: Effective::new(gutter, LayoutOrigin::Theme),
        }));
        let mut style = column_style(0.0);
        if !self.full_width {
            style.max_size.width = length(width.value + gutter * 2.0);
        }
        style.padding = taffy::Rect {
            left: length(gutter),
            right: length(gutter),
            top: length(gutter),
            bottom: length(gutter),
        };
        let node = self.parts.build(style, tree, theme, map);
        let rhythm = theme.tokens.spacing.rhythm;
        for (&child, &lead) in self.parts.nodes.iter().zip(&self.leads) {
            let gap = match lead {
                Lead::None => 0.0,
                Lead::Related => rhythm.get(Rhythm::Related),
                Lead::Section => rhythm.get(Rhythm::Section),
                Lead::Group => rhythm.get(Rhythm::Group),
            };
            if let Ok(current) = tree.style(child) {
                let mut style = current.clone();
                style.margin.top = length(gap);
                let _ = tree.set_style(child, style);
            }
        }
        map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }
    /// The forms of the page's sections line their labels up in one column.
    fn size_before_solve(
        &mut self,
        tree: &mut TaffyTree<()>,
        _node: NodeId,
        text: &mut TextRenderer,
    ) {
        let mut parts: Vec<&mut (dyn Widget + '_)> = self
            .parts
            .children
            .iter_mut()
            .map(|child| &mut **child as &mut dyn Widget)
            .collect();
        FormSection::share_label_column(&mut parts, tree, text);
    }
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.parts.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text,
            theme,
            env.clone(),
        ));
    }
}

struct PinnedActions {
    parts: Parts,
    gutter_probe: Rc<Cell<f32>>,
    gutter: f32,
}

impl Widget for PinnedActions {
    tilo_ui_base::retained_parts!(lifecycle: parts);
    fn name(&self) -> &'static str {
        "PinnedActions"
    }
    fn build_layout(
        &mut self,
        tree: &mut TaffyTree<()>,
        theme: &Theme,
        map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let rhythm = theme.tokens.spacing.rhythm;
        self.gutter = rhythm.group;
        let readable = theme.tokens.metrics.readable_width;
        let mut style = column_style(0.0);
        style.padding = taffy::Rect {
            left: length(self.gutter),
            right: length(self.gutter + self.gutter_probe.get()),
            top: length(rhythm.section),
            bottom: length(rhythm.section),
        };
        let node = self.parts.build(style, tree, theme, map);
        if let Some(&actions) = self.parts.nodes.first()
            && let Ok(current) = tree.style(actions)
        {
            let mut style = current.clone();
            style.size.width = percent(1.0_f32);
            style.max_size.width = length(readable);
            let _ = tree.set_style(actions, style);
        }
        map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }
    fn adjust_layout_style(
        &mut self,
        tree: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> bool {
        let right = length(self.gutter + self.gutter_probe.get());
        match tree.style(node) {
            Ok(current) if current.padding.right != right => {
                let mut style = current.clone();
                style.padding.right = right;
                tree.set_style(node, style).is_ok()
            }
            _ => false,
        }
    }
    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let rect = self.parts.rect;
        tilo_ui_base::surface::separator(
            scene,
            transform,
            rect.x0,
            rect.x1,
            rect.y0 + 0.5,
            0.0,
            theme.tokens.colors.surfaces.content,
        );
        self.parts.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text,
            theme,
            env.clone(),
        ));
    }
}

struct Frame {
    parts: Parts,
    gutter_probe: Rc<Cell<f32>>,
    has_footer: bool,
}

impl Frame {
    fn new(body: PageBody, reveal_focus: bool) -> Self {
        let gutter_probe = Rc::new(Cell::new(0.0));
        let scroller = Scrollable::new_vertical()
            .with_gutter_probe(Rc::clone(&gutter_probe))
            .with_child(Box::new(body));
        let scroller = if reveal_focus {
            scroller.with_focus_reveal()
        } else {
            scroller
        };
        Self {
            parts: Parts::new(vec![Box::new(scroller)]),
            gutter_probe,
            has_footer: false,
        }
    }

    fn scroller(&mut self) -> Option<&mut Scrollable> {
        self.parts
            .children
            .first_mut()?
            .as_any_mut()?
            .downcast_mut::<Scrollable>()
    }

    fn body(&mut self) -> Option<&mut PageBody> {
        self.parts
            .children
            .first_mut()?
            .children_mut()
            .into_iter()
            .next()?
            .as_any_mut()?
            .downcast_mut::<PageBody>()
    }

    fn pin(&mut self, footer: Element) {
        let footer: Element = Box::new(PinnedActions {
            parts: Parts::new(vec![footer]),
            gutter_probe: Rc::clone(&self.gutter_probe),
            gutter: 0.0,
        });
        if self.has_footer {
            if let Some(slot) = self.parts.children.get_mut(1) {
                *slot = footer;
            }
        } else {
            self.parts.children.push(footer);
            self.has_footer = true;
        }
    }

    fn build(
        &mut self,
        tree: &mut TaffyTree<()>,
        theme: &Theme,
        map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let mut style = column_style(0.0);
        style.size.height = percent(1.0_f32);
        style.grid_template_rows = vec![minmax(length(0.0_f32), fr(1.0_f32))];
        style.grid_auto_rows = vec![taffy::style_helpers::auto()];
        style.min_size.height = length(0.0_f32);
        self.parts.build(style, tree, theme, map)
    }
}

/// A page of sections: optional head items (a summary, a filter), then
/// sections spaced `rhythm.group` apart, on a readable column aligned to
/// the leading edge of the column it fills, scrolling vertically. It has
/// no title of its own: the shell's header titles the page. Actions that
/// must stay reachable while it scrolls are pinned under it with
/// [`Page::with_pinned_actions`].
pub struct Page {
    frame: Frame,
    effective: Rc<Cell<Option<PageLayout>>>,
    sections: usize,
}

impl Default for Page {
    fn default() -> Self {
        Self::new()
    }
}

impl Page {
    pub fn new() -> Self {
        let effective = Rc::new(Cell::new(None));
        Self {
            frame: Frame::new(PageBody::new("PageContent", Rc::clone(&effective)), false),
            effective,
            sections: 0,
        }
    }
    /// An item above the sections (a summary, a filter, a banner).
    #[must_use]
    pub fn head(mut self, item: Element) -> Self {
        if let Some(body) = self.frame.body() {
            let heads = body.parts.children.len() - self.sections;
            let lead = if heads == 0 {
                Lead::None
            } else {
                Lead::Section
            };
            body.insert(heads, item, lead);
            if self.sections > 0
                && let Some(first_section) = body.leads.get_mut(heads + 1)
            {
                *first_section = Lead::Group;
            }
        }
        self
    }
    /// The next section: a `Section`, a `FormSection`, a `Form`, a `PropertyList`, a
    /// `CardGrid`.
    #[must_use]
    pub fn section(mut self, section: Element) -> Self {
        if let Some(body) = self.frame.body() {
            let lead = if body.parts.children.is_empty() {
                Lead::None
            } else {
                Lead::Group
            };
            body.push(section, lead);
            self.sections += 1;
        }
        self
    }
    /// Keep the scroll position in `cell` across rebuilds, restored and
    /// clamped to the content on the first layout.
    #[must_use]
    pub fn with_persisted_offset(mut self, cell: Rc<Cell<(f32, f32)>>) -> Self {
        if let Some(scroller) = self.frame.scroller() {
            scroller.set_persisted_offset(cell);
        }
        self
    }
    /// Pin `actions` under the scroller ("Save", "Cancel"), on the page's measure and
    /// gutter with a hairline above them, instead of at the end of a long form.
    #[must_use]
    pub fn with_pinned_actions(mut self, actions: Actions) -> Self {
        self.frame.pin(Box::new(actions));
        self
    }
    /// [`Self::with_pinned_actions`] for a footer that says more than its actions: the
    /// outcome of the last operation above the buttons that start one (a `ModelView` of a
    /// status and an `Actions`).
    #[must_use]
    pub fn with_pinned(mut self, footer: Element) -> Self {
        self.frame.pin(footer);
        self
    }
    /// Give the page's scroll group a stable semantic key, so the fields keep durable
    /// identities (`Scrollable::with_semantic_key`).
    #[must_use]
    pub fn with_semantic_key(mut self, key: impl Into<String>) -> Self {
        if let Some(scroller) = self.frame.scroller() {
            scroller.set_semantic_key(key);
        }
        self
    }
    /// Seed the pointer position when the page is rebuilt every frame
    /// (`Scrollable::with_cursor`).
    #[must_use]
    pub fn with_cursor(mut self, cursor: Point) -> Self {
        if let Some(scroller) = self.frame.scroller() {
            scroller.set_cursor(cursor);
        }
        self
    }
    /// Override the readable width; `None` restores `metrics.readable_width`.
    #[must_use]
    pub fn with_max_content_width(mut self, value: Option<f32>) -> Self {
        if let Some(body) = self.frame.body() {
            body.max_width = spacing(value);
        }
        self
    }
    /// A page of objects (a dashboard of cards, a grid of media) that reflows across the
    /// whole column instead of keeping the readable width; the gutter stays.
    #[must_use]
    pub fn full_width(mut self) -> Self {
        if let Some(body) = self.frame.body() {
            body.full_width = true;
        }
        self
    }
    pub fn effective_layout(&self) -> Option<PageLayout> {
        self.effective.get()
    }
}

/// A form under its title, on a page: the title in `LargeTitle` (or none,
/// [`FormPage::untitled`]) with an optional header action, an optional
/// description, then the form, on the readable column aligned to the
/// leading edge, scrolling vertically, with optional pinned actions.
/// `with_max_content_width(None)` resets only the readable-width override.
pub struct FormPage {
    frame: Frame,
    effective: Rc<Cell<Option<PageLayout>>>,
    title: Option<String>,
    has_description: bool,
}

impl FormPage {
    pub fn new(title: impl Into<String>, form: Form) -> Self {
        let title = title.into();
        let mut page = Self::untitled(form);
        if let Some(body) = page.frame.body() {
            body.insert(0, title_text(&title), Lead::None);
            if let Some(lead) = body.leads.get_mut(1) {
                *lead = Lead::Group;
            }
        }
        page.title = Some(title);
        page
    }
    /// The form alone, for a page the shell's header already titles.
    pub fn untitled(form: Form) -> Self {
        let effective = Rc::new(Cell::new(None));
        let mut body = PageBody::new("FormPageContent", Rc::clone(&effective));
        body.push(Box::new(form), Lead::None);
        Self {
            // Keyboard and assistive-technology focus must reveal a form field
            // even when its measured row starts beyond the current viewport.
            frame: Frame::new(body, true),
            effective,
            title: None,
            has_description: false,
        }
    }
    /// One action beside the title ("Add account", "Reset"), on its trailing edge.
    #[must_use]
    pub fn with_header_action(mut self, action: tilo_ui_controls::widget::Button) -> Self {
        let Some(title) = self.title.clone() else {
            return self;
        };
        if let Some(body) = self.frame.body()
            && let Some(slot) = body.parts.children.first_mut()
        {
            *slot = Box::new(
                tilo_ui_controls::widget::Row::new()
                    .no_wrap()
                    .with_justify(taffy::JustifyContent::SpaceBetween)
                    .with_rhythm(Rhythm::Related)
                    .push(title_text(&title))
                    .push(Box::new(action)),
            );
        }
        self
    }
    #[must_use]
    pub fn with_description(mut self, text: impl Into<String>) -> Self {
        let has_title = self.title.is_some();
        let has_description = self.has_description;
        let Some(body) = self.frame.body() else {
            return self;
        };
        let text: Element = Box::new(Text::new(&text.into()).with_role(TextRole::Body));
        let index = usize::from(has_title);
        if has_description {
            if let Some(slot) = body.parts.children.get_mut(index) {
                *slot = text;
            }
        } else {
            let lead = if has_title { Lead::Related } else { Lead::None };
            body.insert(index, text, lead);
            if let Some(next) = body.leads.get_mut(index + 1) {
                *next = Lead::Group;
            }
            self.has_description = true;
        }
        self
    }
    /// Override the readable width; `None` restores `metrics.readable_width`.
    #[must_use]
    pub fn with_max_content_width(mut self, value: Option<f32>) -> Self {
        if let Some(body) = self.frame.body() {
            body.max_width = spacing(value);
        }
        self
    }
    /// Keep the scroll position in `cell` across rebuilds, restored and
    /// clamped to the content on the first layout.
    #[must_use]
    pub fn with_persisted_offset(mut self, cell: Rc<Cell<(f32, f32)>>) -> Self {
        if let Some(scroller) = self.frame.scroller() {
            scroller.set_persisted_offset(cell);
        }
        self
    }
    /// Give the page's scroll group a stable semantic key, so the fields keep durable
    /// identities (`Scrollable::with_semantic_key`).
    #[must_use]
    pub fn with_semantic_key(mut self, key: impl Into<String>) -> Self {
        if let Some(scroller) = self.frame.scroller() {
            scroller.set_semantic_key(key);
        }
        self
    }
    /// Pin `actions` under the scroller ("Save", "Cancel"), on the page's measure and
    /// gutter with a hairline above them, instead of at the end of a long form.
    #[must_use]
    pub fn with_pinned_actions(mut self, actions: Actions) -> Self {
        self.frame.pin(Box::new(actions));
        self
    }
    /// [`Self::with_pinned_actions`] for a footer that says more than its actions: the
    /// outcome of the last operation above the buttons that start one (a `ModelView` of a
    /// status and an `Actions`).
    #[must_use]
    pub fn with_pinned(mut self, footer: Element) -> Self {
        self.frame.pin(footer);
        self
    }
    pub fn effective_layout(&self) -> Option<PageLayout> {
        self.effective.get()
    }
}

fn title_text(title: &str) -> Element {
    Box::new(
        Text::new(title)
            .with_role(TextRole::LargeTitle)
            .with_heading_level(1),
    )
}

macro_rules! framed_page {
    ($ty:ty, $name:literal) => {
        impl Widget for $ty {
            tilo_ui_base::described!();
            fn layout_info(&self) -> Option<LayoutInfo> {
                self.effective_layout().map(LayoutInfo::Page)
            }
            tilo_ui_base::retained_parts!(lifecycle: frame.parts);
            fn name(&self) -> &'static str {
                $name
            }
            fn build_layout(
                &mut self,
                tree: &mut TaffyTree<()>,
                theme: &Theme,
                map: &mut HashMap<NodeId, *mut dyn Widget>,
            ) -> NodeId {
                let node = self.frame.build(tree, theme, map);
                map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
                node
            }
            fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(unused_variables, unused_mut, reason = "a draw binds only the parts it uses")]
        let (scene, transform, text, theme, mut env) = ctx.parts();
                self.frame
                    .parts
                    .draw(&mut tilo_ui_base::draw::DrawCtx::new(scene, transform, text, theme, env.clone()));
            }
        }
    };
}

framed_page!(Page, "Page");
framed_page!(FormPage, "FormPage");

/// A page of sections: what it holds stands on the readable column at the leading edge of the
/// column it fills, a group apart, scrolling when it is taller than the room. The shell's header
/// titles it, so the page carries no title of its own.
#[derive(Component, Default)]
#[component(
    name = "Page",
    role = "Group",
    not_in_gallery = "a page is a window's whole content column, which the gallery's own content column already fills: a page inside it counts the page's gutter twice"
)]
pub struct PageProps {
    /// What the page holds, in order: a `Section`, a group of rows, a card grid. The first stands
    /// at the page's top and each one after it a group under the one over it.
    #[component(part(default))]
    pub content: Vec<Element>,
    /// The place of the page to show: a section, or an item of one, that names itself so
    /// (`Widget::kept_in_view`), as a link to it names it. The page opens a collapsed section
    /// that holds it and scrolls to it once; from there the content is the person's. None, or
    /// an empty name, lets go of the place.
    #[component(data)]
    pub keep: Option<String>,
    /// The place `keep` names was shown: the view lets go of it, so a window opened later
    /// starts where a page starts, and the same link followed again shows it again.
    #[component(event)]
    pub shown: Event,
}

impl Described for Page {
    type Props = PageProps;

    fn from_props(_key: &str, props: PageProps) -> Self {
        let PageProps {
            content,
            keep,
            shown,
        } = props;
        let mut page = content.into_iter().fold(Self::new(), Self::section);
        page.keep_in_view(keep, shown);
        page
    }

    /// Its sections are set when it is built: they are its part, which the host changes by
    /// building the page again. The place it shows changes where it stands.
    fn set_props(&mut self, props: PageProps) -> bool {
        self.keep_in_view(props.keep, props.shown);
        true
    }
}

impl Page {
    /// Show the place `keep` names ([`Widget::kept_in_view`]): a section, or an item of one, that
    /// names itself so, as a link to it names it.
    #[must_use]
    pub fn keeping(mut self, keep: impl Into<String>) -> Self {
        self.keep_in_view(Some(keep.into()), Event::None);
        self
    }

    /// Show the place `keep` names once, and tell `shown` when it is. A page is built with its
    /// place, so one built with none, or an empty name, keeps nothing: the view lets go of a place
    /// by building the page without it.
    fn keep_in_view(&mut self, keep: Option<String>, shown: Event) {
        let Some(scroller) = self.frame.scroller() else {
            return;
        };
        scroller.when_shown(shown);
        if let Some(keep) = keep.filter(|keep| !keep.is_empty()) {
            scroller.keep_in_view_once(keep);
        }
    }
}
