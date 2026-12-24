//! `DisclosureRow`: a list row whose trailing chevron turns and whose body opens in place
//! (`docs/design-language.md`, "Primitives").

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use taffy::{NodeId, Style, TaffyTree};
use vello::kurbo::{Affine, Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use tilo_ui_base::icons::Icon;
use tilo_ui_base::motion::{Disclose, Feedback, Presence, frame_now};
use tilo_ui_base::paint::PaintCtx;

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::EffectiveMotion;
use tilo_ui_base::{widget::Element, widget::TaffyTreeExt, widget::Widget};

use super::TextStackFace;

#[path = "disclosure_row_component.rs"]
mod component;
pub use component::DisclosureRowProps;

/// Whether a disclosure row is open, its reveal and its body's open height:
/// what outlives the row when the view that owns it rebuilds it. Clones
/// share one state.
#[derive(Clone, Debug, Default)]
pub struct DisclosureState(Rc<RefCell<Openness>>);

#[derive(Clone, Copy, Debug, Default)]
struct Openness {
    open: bool,
    reveal: Presence,
    body_height: f64,
    /// Opened or closed since it was made: a first-build default
    /// ([`DisclosureRow::opened`]) no longer applies.
    touched: bool,
    /// The motion the person allows, as the row last laid out under it: an
    /// open or close the view asks for (an agent's action) keeps reduced
    /// motion as the row's own press does.
    motion: EffectiveMotion,
}

impl DisclosureState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn opened() -> Self {
        Self(Rc::new(RefCell::new(Openness {
            open: true,
            reveal: Presence::opened(),
            body_height: 0.0,
            touched: false,
            motion: EffectiveMotion::default(),
        })))
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.0.borrow().open
    }

    /// Open or close a lone row's state from the view, on the disclose
    /// motion as the person allows it; a keyed row opens through its group
    /// ([`DisclosureGroup::open`]).
    pub fn set_open(&self, open: bool) {
        self.show(open, self.motion());
    }

    fn motion(&self) -> EffectiveMotion {
        self.0.borrow().motion
    }

    fn set_motion(&self, motion: EffectiveMotion) {
        self.0.borrow_mut().motion = motion;
    }

    fn show(&self, open: bool, motion: EffectiveMotion) -> bool {
        let mut state = self.0.borrow_mut();
        if state.open == open {
            return false;
        }
        state.open = open;
        state.touched = true;
        state.reveal.show(
            open,
            Disclose::SPEC,
            motion,
            tilo_ui_base::motion::input_source(),
            tilo_ui_base::motion::frame_now(),
        );
        if let Some(until) = state.reveal.settles_at() {
            tilo_ui_base::motion::want_frames_until(until);
        }
        true
    }

    fn progress(&self) -> f64 {
        self.0
            .borrow()
            .reveal
            .progress(tilo_ui_base::motion::frame_now())
    }

    fn is_moving(&self) -> bool {
        self.0
            .borrow()
            .reveal
            .is_moving(tilo_ui_base::motion::frame_now())
    }

    fn body_height(&self) -> f64 {
        self.0.borrow().body_height
    }

    /// Record the body's open height; returns whether it changed.
    fn set_body_height(&self, height: f64) -> bool {
        let mut state = self.0.borrow_mut();
        if (height - state.body_height).abs() > 0.5 {
            state.body_height = height;
            true
        } else {
            false
        }
    }

    fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Who a member of a group is: a row numbered as it joined, or a row
/// keyed by the view so that it survives rebuilds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Member {
    Joined(u64),
    Key(String),
}

/// Rows that keep one open at a time. Clone it into every row of the group;
/// a view that rebuilds its rows keeps the group and keys the rows
/// ([`DisclosureRow::keyed`]).
#[derive(Clone, Debug, Default)]
pub struct DisclosureGroup {
    open: Rc<RefCell<Option<Member>>>,
    next: Rc<Cell<u64>>,
    keyed: Rc<RefCell<HashMap<String, DisclosureState>>>,
}

impl DisclosureGroup {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn join(&self) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        id
    }

    /// The state of the row keyed `key`, kept for as long as the group is.
    #[must_use]
    pub fn state(&self, key: &str) -> DisclosureState {
        self.keyed
            .borrow_mut()
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    /// Open the row keyed `key` from the view (an agent asked for its
    /// details), closing the group's other rows, on the disclose motion.
    pub fn open(&self, key: &str) {
        let state = self.state(key);
        let motion = state.motion();
        state.show(true, motion);
        self.opened(Member::Key(key.to_owned()), &state, motion);
    }

    pub fn close(&self, key: &str) {
        let member = Member::Key(key.to_owned());
        let state = self.state(key);
        state.show(false, state.motion());
        self.closed(&member);
    }

    #[must_use]
    pub fn open_key(&self) -> Option<String> {
        match &*self.open.borrow() {
            Some(Member::Key(key)) => Some(key.clone()),
            _ => None,
        }
    }

    /// Forget the kept states of keys not in `keys` (things that are gone).
    pub fn retain(&self, keys: &[&str]) {
        self.keyed
            .borrow_mut()
            .retain(|key, _| keys.contains(&key.as_str()));
        let stale =
            matches!(&*self.open.borrow(), Some(Member::Key(key)) if !keys.contains(&key.as_str()));
        if stale {
            *self.open.borrow_mut() = None;
        }
    }

    /// `member` opened: close every other keyed row on the motion.
    fn opened(&self, member: Member, own: &DisclosureState, motion: EffectiveMotion) {
        *self.open.borrow_mut() = Some(member);
        for state in self.keyed.borrow().values() {
            if !state.same(own) {
                state.show(false, motion);
            }
        }
    }

    fn closed(&self, member: &Member) {
        let mut open = self.open.borrow_mut();
        if open.as_ref() == Some(member) {
            *open = None;
        }
    }

    fn is_open(&self, member: &Member) -> bool {
        self.open.borrow().as_ref() == Some(member)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Leading {
    Icon(Icon),
    Signal(crate::widget::SignalLevel),
    Avatar { name: String, identity: String },
}

pub struct DisclosureRow {
    id: Option<String>,
    title: String,
    secondary: String,
    /// A third line under the secondary one: a second fact about the row's
    /// thing, never joined into the first.
    tertiary: String,
    /// A quiet line at the far end of the title's line (who and when), so
    /// the title keeps the width of its own words.
    side: String,
    leading: Option<Leading>,
    /// One control on the header's trailing edge, before the chevron (a
    /// device's Connect): it acts without opening the row.
    trailing: Option<Element>,
    trailing_rect: Rect,
    body: Box<dyn Widget>,
    state: DisclosureState,
    group: Option<(DisclosureGroup, Member)>,
    /// Told which way the row was opened or closed, so a view that keeps
    /// which rows are open can agree with it.
    on_open_toggle: Option<Box<dyn FnMut(bool)>>,
    hovered: bool,
    pressed: bool,
    release: Option<Box<Feedback>>,
    focused: bool,
    /// An inset rule under the row: a row of its list follows
    /// ([`crate::widget::Section`] sets it).
    separator: bool,
    /// A dense row: one quiet line at the caption's size and ink, as tall as that line and its
    /// inset, the chevron small beside its words (design-language, "A dense row"). What an
    /// answer's steps fold under, among content rather than in a list.
    dense: bool,
    /// How the person points: a finger's coarse press needs a header a finger can hit, however
    /// few lines it has.
    environment: tilo_ui_base::interaction::InteractionEnvironment,
    rect: Rect,
    header: Rect,
    header_px: f64,
    /// The row's height and whether its body was shut away, as the last
    /// layout laid them out ([`Self::reveal_layout`]).
    laid_reveal: (f32, bool),
    body_display: taffy::Display,
    dirty: bool,
    layout_dirty: bool,
    motion: EffectiveMotion,
    feel: tilo_ui_base::motion::Feel,
}

impl DisclosureRow {
    /// A closed row titled `title` over `body`.
    #[must_use]
    pub fn new(title: impl Into<String>, body: Box<dyn Widget>) -> Self {
        Self {
            id: None,
            title: title.into(),
            secondary: String::new(),
            tertiary: String::new(),
            side: String::new(),
            leading: None,
            trailing: None,
            trailing_rect: Rect::ZERO,
            body,
            state: DisclosureState::new(),
            group: None,
            on_open_toggle: None,
            hovered: false,
            pressed: false,
            release: None,
            focused: false,
            separator: false,
            dense: false,
            environment: tilo_ui_base::interaction::InteractionEnvironment::default(),
            rect: Rect::ZERO,
            header: Rect::ZERO,
            header_px: 0.0,
            laid_reveal: (0.0, true),
            body_display: taffy::Display::default(),
            dirty: true,
            layout_dirty: true,
            motion: EffectiveMotion::default(),
            feel: tilo_ui_base::motion::Feel::Standard,
        }
    }

    /// A row of `group` keyed `key`: its openness is the group's state for
    /// `key`, so a row rebuilt with the same key is open where the last one
    /// was. One keyed row of the group is open at a time.
    #[must_use]
    pub fn keyed(
        title: impl Into<String>,
        body: Box<dyn Widget>,
        group: &DisclosureGroup,
        key: &str,
    ) -> Self {
        let mut row = Self::new(title, body);
        row.state = group.state(key);
        row.group = Some((group.clone(), Member::Key(key.to_owned())));
        row
    }

    /// Show and change `state`, which the view keeps across rebuilds.
    #[must_use]
    pub fn with_state(mut self, state: &DisclosureState) -> Self {
        self.state = state.clone();
        self
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    #[must_use]
    pub fn secondary(mut self, text: impl Into<String>) -> Self {
        self.secondary = text.into();
        self
    }

    /// A third line under the secondary one: a second fact, on a line of its
    /// own (when it was last used under what it is).
    #[must_use]
    pub fn tertiary(mut self, text: impl Into<String>) -> Self {
        self.tertiary = text.into();
        self
    }

    /// One quiet line among content: the caption's size and ink, as tall as that line and its
    /// inset (design-language, "A dense row").
    #[must_use]
    pub fn dense(mut self) -> Self {
        self.dense = true;
        self
    }

    /// Whether it is a dense row ([`Self::dense`]).
    #[must_use]
    pub fn is_dense(&self) -> bool {
        self.dense
    }

    /// A quiet line at the far end of the title's line: who did the work and
    /// when, read after the title.
    #[must_use]
    pub fn secondary_side(mut self, side: impl Into<String>) -> Self {
        self.side = side.into();
        self
    }

    #[must_use]
    pub fn avatar(mut self, name: impl Into<String>, identity: impl Into<String>) -> Self {
        self.leading = Some(Leading::Avatar {
            name: name.into(),
            identity: identity.into(),
        });
        self
    }

    #[must_use]
    pub fn icon(mut self, icon: Icon) -> Self {
        self.leading = Some(Leading::Icon(icon));
        self
    }

    /// A leading signal meter ([`crate::widget::SignalMeter`]): the row is
    /// a radio network, led by how strong it is, as its list row is.
    #[must_use]
    pub fn signal(mut self, level: crate::widget::SignalLevel) -> Self {
        self.leading = Some(Leading::Signal(level));
        self
    }

    /// One control on the header's trailing edge, before the chevron: a
    /// [`crate::widget::Button`] or a [`crate::widget::Toggle`] that acts on
    /// the row's thing without opening it.
    #[must_use]
    pub fn trailing(mut self, control: Element) -> Self {
        self.trailing = Some(control);
        self
    }

    /// Run with the openness the row just took, whenever the row itself opens or closes (a
    /// press on its header, Enter or Space, an assistive action).
    #[must_use]
    pub fn on_open_toggle(mut self, told: impl FnMut(bool) + 'static) -> Self {
        self.on_open_toggle = Some(Box::new(told));
        self
    }

    /// Start open, at rest. A keyed row or one with a kept state opens only
    /// the first time, while its state has never been changed.
    #[must_use]
    pub fn opened(self) -> Self {
        let fresh = {
            let state = self.state.0.borrow();
            !state.open && !state.touched
        };
        if fresh {
            let motion = self.state.motion();
            *self.state.0.borrow_mut() = Openness {
                open: true,
                reveal: Presence::opened(),
                body_height: 0.0,
                touched: false,
                motion,
            };
            if let Some((group, member)) = &self.group {
                *group.open.borrow_mut() = Some(member.clone());
            }
        }
        self
    }

    /// Keep one row of `group` open at a time.
    #[must_use]
    pub fn in_group(mut self, group: &DisclosureGroup) -> Self {
        let member = Member::Joined(group.join());
        if self.state.is_open() {
            *group.open.borrow_mut() = Some(member.clone());
        }
        self.group = Some((group.clone(), member));
        self
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.state.is_open()
    }

    pub fn set_open(&mut self, open: bool) {
        if !self.state.show(open, self.motion) {
            return;
        }
        if let Some((group, member)) = &self.group {
            if open {
                group.opened(member.clone(), &self.state, self.motion);
            } else {
                group.closed(member);
            }
        }
        if let Some(told) = &mut self.on_open_toggle {
            told(open);
        }
        self.dirty = true;
        self.layout_dirty = true;
    }

    fn follow_group(&mut self) {
        let other_opened = self
            .group
            .as_ref()
            .is_some_and(|(group, member)| self.state.is_open() && !group.is_open(member));
        if other_opened {
            self.set_open(false);
        }
    }

    fn header_height(&self, theme: &Theme) -> f64 {
        let own = if self.dense {
            let line = f64::from(theme.text(tilo_ui_base::TextRole::Caption).line_height_px());
            line + 2.0 * f64::from(theme.tokens.spacing.rhythm.tight)
        } else {
            let m = &theme.tokens.metrics;
            f64::from(match self.face().lines() {
                1 => m.row_single,
                2 => m.row_double,
                _ => m.row_double + (m.row_double - m.row_single),
            })
        };
        if self.trailing.is_some() {
            own.max(f64::from(self.environment.minimum_target()))
                .max(tilo_ui_controls::widget::ControlSize::Small.height(theme))
        } else {
            own.max(f64::from(self.environment.minimum_collection_row()))
        }
    }

    fn progress(&self) -> f64 {
        self.state.progress()
    }

    /// What the reveal lays out at this frame: the row's height, its header
    /// and as much of its body as the reveal shows, and whether the body is
    /// shut away (closed and at rest), taking up nothing and no place.
    fn reveal_layout(&self) -> (f32, bool) {
        let shut = !self.state.is_open() && !self.state.is_moving();
        let revealed = Disclose::reveal(self.progress(), self.state.body_height()).height;
        (
            tilo_ui_base::num::f32_of_f64(self.header_px + revealed),
            shut,
        )
    }

    fn reveal_unlaid(&self) -> bool {
        self.laid_reveal != self.reveal_layout()
    }

    /// Whether the body stands under the row: a row that is closed and at rest lays it out hidden,
    /// so what walks what a row shows — assistive technology, a query, a press — never reaches the
    /// rows under it.
    fn body_shown(&self) -> bool {
        !self.reveal_layout().1
    }

    fn face(&self) -> TextStackFace<'_> {
        TextStackFace::new(&self.title)
            .secondary(&self.secondary)
            .tertiary(&self.tertiary)
    }

    /// Where the title's text column starts from the row's leading edge:
    /// past the icon and its gap. The open body lines up with it too.
    fn text_inset(leading: Option<&Leading>, theme: &Theme) -> f64 {
        leading.map_or(0.0, |_| {
            f64::from(theme.tokens.metrics.icon_control)
                + f64::from(theme.tokens.spacing.rhythm.sibling)
        })
    }

    /// How much of a title line of `line` width the side line may take: its
    /// own natural `wanted` width, up to two fifths of the line.
    fn side_width(wanted: f64, line: f64) -> f64 {
        wanted.min((line * 0.4).max(0.0))
    }

    // Presses land immediately. Ease back to the current hover tint without
    // leaving a trail when the pointer simply crosses several headers.
    fn release_press(&mut self) {
        if !std::mem::take(&mut self.pressed) {
            return;
        }
        self.dirty = true;
        if !self.motion.reduced() && !self.motion.still() {
            let now = frame_now();
            let mut release = Feedback::default();
            release.set(true, self.motion, now);
            release.set(false, self.motion, now);
            self.release = Some(Box::new(release));
        }
    }

    fn header_lift(&self) -> f32 {
        let hover = if self.hovered && self.environment.supports_hover() {
            0.5
        } else {
            0.0
        };
        if self.pressed {
            1.0
        } else if let Some(release) = &self.release {
            let now = frame_now();
            if self.motion.reduced() || self.motion.still() || !release.is_moving(now) {
                hover
            } else {
                hover + (1.0 - hover) * release.level(now)
            }
        } else {
            hover
        }
    }

    fn paint_header(&self, ctx: &mut PaintCtx<'_>) {
        let theme = ctx.theme;
        let colors = &theme.tokens.colors;
        let radius = f64::from(theme.tokens.radii.item);
        let bleed = tilo_ui_base::chrome::row_bleed(theme);
        let outer = self.header.inflate(bleed, 0.0);
        let lift = self.header_lift();
        if lift > 0.0 {
            let fill = colors.lift_on(colors.surfaces.content, lift);
            ctx.scene.fill(
                vello::peniko::Fill::NonZero,
                ctx.transform,
                fill,
                None,
                &vello::kurbo::RoundedRect::from_rect(outer, radius),
            );
        }
        let m = &theme.tokens.metrics;
        let icon = f64::from(m.icon_control);
        let gap = f64::from(theme.tokens.spacing.rhythm.sibling);
        let cy = self.header.center().y;
        let x = self.header.x0 + Self::text_inset(self.leading.as_ref(), theme);
        let end = if self.trailing.is_some() && self.trailing_rect.width() > 0.0 {
            self.trailing_rect.x0
        } else {
            self.header.x1
        };
        let text_end = if self.dense {
            end - icon
        } else {
            end.min(self.header.x1 - icon)
        };
        let mut text = Rect::new(x, self.header.y0, text_end - gap, self.header.y1);
        if !self.side.is_empty() {
            let style = theme.text(tilo_ui_base::TextRole::Caption);
            let natural = f64::from(ctx.text.measure_style(&self.side, None, &style).0);
            let spare = Self::side_width(natural, text.width());
            let start = text.x1 - spare;
            let shown = ctx.text.elide_to_width_style(
                &self.side,
                tilo_ui_base::num::f32_of_f64(spare),
                &style,
            );
            let top = self.face().title_top(text, ctx.text, theme);
            ctx.text.draw_style(
                ctx.scene,
                &shown,
                colors.text_dim,
                ctx.transform.pre_translate((start, top).into()),
                None,
                &style,
            );
            text.x1 = start - gap;
        }
        if let Some(leading) = self.leading.as_ref() {
            let icon_cy = if self.face().lines() == 1 {
                cy
            } else {
                self.face().title_centre(text, ctx.text, theme)
            };
            let x0 = self.header.x0;
            let slot = Rect::new(x0, icon_cy - icon / 2.0, x0 + icon, icon_cy + icon / 2.0);
            match leading {
                Leading::Icon(glyph) => {
                    glyph.draw(ctx.scene, ctx.transform, slot, colors.text_dim);
                }
                Leading::Signal(level) => level.paint(ctx.scene, ctx.transform, theme, slot),
                Leading::Avatar { name, identity } => {
                    tilo_ui_base::widget::AvatarFace::new(name, identity)
                        .ringed_on(colors.surfaces.content)
                        .paint(ctx, slot)
                }
            }
        }
        let (left, size) = if self.dense {
            let style = theme.text(tilo_ui_base::TextRole::Caption);
            let shown = ctx.text.elide_to_width_style(
                &self.title,
                tilo_ui_base::num::f32_of_f64(text.width().max(0.0)),
                &style,
            );
            let (w, h) = ctx.text.measure_style(&shown, None, &style);
            ctx.text.draw_style(
                ctx.scene,
                &shown,
                colors.text_dim,
                ctx.transform
                    .pre_translate((text.x0, cy - f64::from(h) / 2.0).into()),
                None,
                &style,
            );
            // The painted text already starts past any leading icon or avatar.
            let after = text.x0 + f64::from(w) + f64::from(theme.tokens.spacing.rhythm.tight);
            (after, (icon * 0.75).round())
        } else {
            self.face().paint(ctx, text);
            (self.header.x1 - icon, icon)
        };
        let chevron = Rect::new(left, cy - size / 2.0, left + size, cy + size / 2.0);
        let turn = Disclose::reveal(self.progress(), 1.0).turn;
        let centre = chevron.center();
        let rotated = ctx.transform
            * Affine::translate(centre.to_vec2())
            * Affine::rotate(turn * std::f64::consts::FRAC_PI_2)
            * Affine::translate(-centre.to_vec2());
        Icon::ChevronRight.draw(ctx.scene, rotated, chevron, colors.text_dim);
        if self.focused {
            tilo_ui_controls::widget::paint_focus_ring(
                ctx.scene,
                ctx.transform,
                outer,
                radius,
                theme,
            );
        }
    }

    /// Play the row's reveal at `feel` rather than the theme's pace.
    #[must_use]
    pub fn with_feel(mut self, feel: tilo_ui_base::motion::Feel) -> Self {
        self.feel = feel;
        self
    }

    /// [`Self::with_feel`] on a row already built.
    pub fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel) {
        self.feel = feel;
    }

    fn paint_separator(&self, ctx: &mut PaintCtx<'_>) {
        if !self.separator {
            return;
        }
        let theme = ctx.theme;
        let x0 = self.header.x0 + Self::text_inset(self.leading.as_ref(), theme);
        tilo_ui_base::surface::separator(
            ctx.scene,
            ctx.transform,
            x0,
            self.rect.x1,
            self.rect.y1 - 0.5,
            0.0,
            theme.tokens.colors.surfaces.content,
        );
    }

    fn over_trailing(&self, point: Point) -> bool {
        self.trailing.is_some() && self.trailing_rect.contains(point)
    }
}

impl Widget for DisclosureRow {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.motion = self.feel.over(theme.motion());
        self.state.set_motion(self.motion);
        self.follow_group();
        let icon = f64::from(theme.tokens.metrics.icon_control);
        let gap = f64::from(theme.tokens.spacing.rhythm.sibling);
        let header = self.header_height(theme);
        // The row's own node holds the body and the trailing control, in the order `children`
        // names them, so every walk that pairs widgets with layout nodes meets each where it
        // is.
        self.header_px = header;
        self.laid_reveal = self.reveal_layout();
        let (height, shut) = self.laid_reveal;
        let body = self.body.build_layout(taffy, theme, node_map);
        if let Ok(style) = taffy.style(body) {
            self.body_display = style.display;
            if shut {
                let mut style = style.clone();
                style.display = taffy::Display::None;
                let _ = taffy.set_style(body, style);
            }
        }
        let mut children = vec![body];
        if let Some(control) = &mut self.trailing {
            let node = control.build_layout(taffy, theme, node_map);
            if let Ok(style) = taffy.style(node) {
                let mut style = style.clone();
                // A view around a button normally fills its parent. In a
                // header it must take only its content's intrinsic width.
                if style.size.width == taffy::Dimension::percent(1.0) {
                    style.size.width = taffy::Dimension::auto();
                }
                style.position = taffy::Position::Absolute;
                style.inset = taffy::Rect {
                    left: taffy::LengthPercentageAuto::auto(),
                    right: taffy::LengthPercentageAuto::length(tilo_ui_base::num::f32_of_f64(
                        if self.dense { 0.0 } else { icon + gap },
                    )),
                    top: taffy::LengthPercentageAuto::length(0.0),
                    bottom: taffy::LengthPercentageAuto::auto(),
                };
                style.flex_shrink = 0.0;
                let _ = taffy.set_style(node, style);
            }
            children.push(node);
        }
        let style = Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Column,
            flex_shrink: 0.0,
            size: taffy::Size {
                width: taffy::Dimension::percent(1.0),
                height: taffy::Dimension::length(height),
            },
            padding: taffy::Rect {
                left: taffy::LengthPercentage::length(tilo_ui_base::num::f32_of_f64(
                    Self::text_inset(self.leading.as_ref(), theme),
                )),
                right: taffy::LengthPercentage::length(0.0),
                top: taffy::LengthPercentage::length(tilo_ui_base::num::f32_of_f64(header)),
                bottom: taffy::LengthPercentage::length(0.0),
            },
            overflow: taffy::Point {
                x: taffy::Overflow::Visible,
                y: taffy::Overflow::Hidden,
            },
            ..Default::default()
        };
        taffy.widget_node(style, &children, node_map, self)
    }

    /// Each frame of the reveal is laid out at its height, and the body
    /// shut away once the row has closed, without building the row again.
    ///
    /// What it sets is read from the tree it is handed, never from what the
    /// row last laid out: a region measures its children in a copy of the
    /// window's tree first (`ManualContext::measure_child`), and the row,
    /// told the reveal there, must still lay it out in the window's own.
    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        self.laid_reveal = self.reveal_layout();
        let (height, shut) = self.laid_reveal;
        let mut changed = false;
        if let Ok(style) = taffy.style(node) {
            let height = taffy::Dimension::length(height);
            if style.size.height != height {
                let mut style = style.clone();
                style.size.height = height;
                changed |= taffy.set_style(node, style).is_ok();
            }
        }
        let body = taffy
            .children(node)
            .ok()
            .and_then(|nodes| nodes.first().copied());
        if let Some(body) = body
            && let Ok(style) = taffy.style(body)
        {
            let display = if shut {
                taffy::Display::None
            } else {
                self.body_display
            };
            if style.display != display {
                let mut style = style.clone();
                style.display = display;
                changed |= taffy.set_style(body, style).is_ok();
            }
        }
        changed
    }

    /// The reveal's next height is solved again; the body's own needs are
    /// its own.
    fn layout_needs_measure(&self) -> bool {
        self.reveal_unlaid()
            || tilo_ui_base::widget::defaults::layout_needs_measure(&|visit| {
                self.for_each_child(visit)
            })
            .unwrap_or(false)
    }

    /// A reveal in progress moves what the row lays out: the window is laid
    /// out again on each of its frames.
    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        if self.reveal_unlaid() {
            tilo_ui_base::widget::note_layout_moved();
        }
        tilo_ui_base::widget::defaults::update(self.children_mut(), state, path)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.layout_dirty = false;
        self.header = Rect::new(
            self.rect.x0,
            self.rect.y0,
            self.rect.x1,
            self.rect.y0 + self.header_px,
        );
        let children = taffy.children(node).unwrap_or_default();
        let row_origin = self.rect.origin();
        if let Some(&body) = children.first() {
            self.body.apply_layout(taffy, body, row_origin);
            let shown = taffy
                .style(body)
                .is_ok_and(|style| style.display != taffy::Display::None);
            if shown && self.state.set_body_height(self.body.get_rect().height()) {
                self.dirty = true;
            }
        }
        if let Some(control) = &mut self.trailing
            && let Some(&node) = children.get(1)
        {
            let height = f64::from(taffy.layout(node).map_or(0.0, |layout| layout.size.height));
            // An odd number of spare device pixels cannot be split evenly.
            // Keep the button and its hit area on the same grid as the row.
            let inset = tilo_ui_base::widget::layout::snap_to_device_pixels(
                ((self.header_px - height) / 2.0).max(0.0),
            );
            let centre = Point::new(row_origin.x, row_origin.y + inset);
            control.apply_layout(taffy, node, centre);
            self.trailing_rect = control.get_rect();
        }
        if self.state.is_moving() {
            tilo_ui_base::widget::note_layout_moved();
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        let mut ctx = PaintCtx::new(scene, transform, text_renderer, theme);
        self.paint_header(&mut ctx);
        self.paint_separator(&mut ctx);
        if let Some(control) = &mut self.trailing {
            tilo_ui_base::widget::draw_child(
                control.as_mut(),
                scene,
                transform,
                text_renderer,
                theme,
                &env,
            );
        }
        let progress = self.progress();
        if progress <= 0.0 {
            return;
        }
        let reveal = Disclose::reveal(progress, self.state.body_height());
        let clip = Rect::new(
            self.rect.x0 - tilo_ui_base::chrome::row_bleed(theme),
            self.header.y1,
            self.rect.x1 + tilo_ui_base::chrome::row_bleed(theme),
            self.header.y1 + reveal.height,
        );
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            vello::peniko::BlendMode::default(),
            reveal.opacity,
            transform,
            &clip,
        );
        tilo_ui_base::widget::draw_child(
            self.body.as_mut(),
            scene,
            transform,
            text_renderer,
            theme,
            &env,
        );
        scene.pop_layer();
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let children = ctx.taffy.children(ctx.node_id).unwrap_or_default();
        // A trailing button may consume the move. Disarm the header first
        // so returning from the button cannot complete an abandoned press.
        let over = match event {
            WindowEvent::CursorMoved { position, .. } => {
                let p = Point::new(position.x / ctx.scale_factor, position.y / ctx.scale_factor);
                Some(self.header.contains(p) && !self.over_trailing(p))
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => Some(false),
            _ => None,
        };
        if let Some(over) = over {
            self.dirty |= self.hovered != over;
            self.hovered = over;
            if !over {
                self.release_press();
            }
        }
        if let Some(control) = &mut self.trailing
            && let Some(&node) = children.get(1)
        {
            control.handle_event(event, &mut ctx.reborrow(ctx.path, node));
            if *ctx.handled {
                self.dirty = true;
                return;
            }
        }
        match event {
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } if self.hovered => {
                match state {
                    ElementState::Pressed => {
                        self.release = None;
                        self.pressed = true;
                    }
                    ElementState::Released if self.pressed => {
                        self.release_press();
                        self.set_open(!self.is_open());
                    }
                    ElementState::Released => {}
                }
                self.dirty = true;
                *ctx.handled = true;
                return;
            }
            WindowEvent::KeyboardInput { event, .. }
                if self.focused && event.state == ElementState::Pressed =>
            {
                let toggle = match &event.logical_key {
                    Key::Named(NamedKey::Enter | NamedKey::Space) => Some(!self.is_open()),
                    Key::Named(NamedKey::ArrowRight) => Some(true),
                    Key::Named(NamedKey::ArrowLeft) => Some(false),
                    _ => None,
                };
                if let Some(open) = toggle {
                    self.set_open(open);
                    *ctx.handled = true;
                    return;
                }
            }
            _ => {}
        }
        if self.is_open()
            && let Some(&body) = children.first()
        {
            self.body
                .handle_event(event, &mut ctx.reborrow(ctx.path, body));
        }
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        _key_path: &[u64],
        _state: &mut tilo_ui_base::widget::Edits<'_>,
        _path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        use tilo_ui_base::a11y::Action;
        let open = match action {
            Action::Activate => !self.is_open(),
            Action::Expand => true,
            Action::Collapse => false,
            _ => return false,
        };
        self.set_open(open);
        true
    }

    fn is_focusable(&self) -> bool {
        true
    }

    fn set_focus(&mut self, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.dirty = true;
        }
    }

    fn is_focused(&self) -> bool {
        self.focused
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        (self.header.contains(point) && !self.over_trailing(point))
            .then_some(winit::window::CursorIcon::Pointer)
    }

    fn needs_animation_frame(&self) -> bool {
        self.release
            .as_ref()
            .is_some_and(|fade| fade.is_moving(frame_now()))
            || self.state.is_moving()
            || self.reveal_unlaid()
            || self.body.needs_animation_frame()
            || self
                .trailing
                .as_ref()
                .is_some_and(|control| control.needs_animation_frame())
    }

    fn is_layout_dirty(&self) -> bool {
        self.layout_dirty
            || self.state.is_moving()
            || self.body.is_layout_dirty()
            || self
                .trailing
                .as_ref()
                .is_some_and(|control| control.is_layout_dirty())
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
            || self.release.is_some()
            || self.state.is_moving()
            || (self.body.needs_redraw() || self.body.needs_animation_frame())
            || self
                .trailing
                .as_ref()
                .is_some_and(|control| control.needs_redraw() || control.needs_animation_frame())
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        if let Some(release) = &self.release
            && (self.motion.reduced() || self.motion.still() || !release.is_moving(frame_now()))
        {
            self.release = None;
        }
        self.body.mark_drawn();
        if let Some(control) = &mut self.trailing {
            control.mark_drawn();
        }
    }

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        if self.environment != environment {
            self.environment = environment;
            self.dirty = true;
            self.layout_dirty = true;
        }
        for child in self.children_mut() {
            child.set_interaction_environment(environment);
        }
    }

    // In the order of the row's layout nodes: the body, then the control. A shut row keeps its
    // body laid out hidden to reopen at its height, but names it to no walk: what a row shows is
    // what a person and a reader meet.
    fn children(&self) -> Vec<&dyn Widget> {
        let mut children: Vec<&dyn Widget> = Vec::new();
        if self.body_shown() {
            children.push(self.body.as_ref());
        }
        if let Some(control) = &self.trailing {
            children.push(control.as_ref());
        }
        children
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if self.body_shown() {
            visitor(self.body.as_ref());
        }
        if let Some(control) = &self.trailing {
            visitor(control.as_ref());
        }
    }

    /// Its body is laid out whether it shows or not, so a shut row reopens at the height it had:
    /// the layout walk meets it, while what walks what a row shows does not.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        visitor(self.body.as_ref());
        if let Some(control) = &self.trailing {
            visitor(control.as_ref());
        }
        true
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        let mut children: Vec<&mut (dyn Widget + '_)> = vec![self.body.as_mut()];
        if let Some(control) = &mut self.trailing {
            children.push(control.as_mut());
        }
        children
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if self.needs_redraw() || self.needs_animation_frame() {
            regions.push(self.rect);
        } else {
            self.body.collect_damage(regions);
            if let Some(control) = &self.trailing {
                control.collect_damage(regions);
            }
        }
    }

    fn take_structure_dirty(&mut self) -> bool {
        let control = self
            .trailing
            .as_mut()
            .is_some_and(|control| control.take_structure_dirty());
        self.body.take_structure_dirty() | control
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &'static str {
        "DisclosureRow"
    }

    fn test_id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        Some(
            AccessNode::new(Role::Button)
                .with_name(self.face().spoken())
                .with_bounds(self.header)
                .with_state(
                    AccessState::new()
                        .focusable(true)
                        .focused(self.focused)
                        .expanded(self.is_open()),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_header_action_leaves_the_title_and_body_reachable() {
        use crate::widget::arrange::Stack;
        use tilo_ui_controls::widget::{Button, ControlSize};

        let action =
            Button::icon_only("add", Icon::Plus, "New sub-note").control_size(ControlSize::Small);
        let wrapper = Stack::stack().fill_width().push(Box::new(action));
        let row = DisclosureRow::new(
            "Sub-notes",
            Box::new(tilo_ui_base::widget::Spacer::fixed(40.0)),
        )
        .dense()
        .trailing(Box::new(wrapper));
        let laid = crate::test_support::Laid::of(row, 560.0, 160.0);
        let row = &laid.widget;
        let action = row.trailing_rect;
        assert!(action.width() > 0.0 && action.x0 > row.header.center().x);
        assert!(action.x1 <= row.header.x1 && action.y1 <= row.header.y1);
    }

    tilo_test_env::scenario! {
        fn a_disclosure_row_opens_alone_and_keeps_its_state_across_rebuilds;

        phase one_row_of_a_group_is_open_at_a_time;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let group = DisclosureGroup::new();
            let body = || Box::new(tilo_ui_base::widget::Spacer::fixed(40.0)) as Box<dyn Widget>;
            let mut a = DisclosureRow::new("Wi-Fi", body()).in_group(&group);
            let mut b = DisclosureRow::new("Bluetooth", body()).in_group(&group);
            a.set_open(true);
            assert!(a.is_open());
            b.set_open(true);
            a.follow_group();
            assert!(b.is_open() && !a.is_open(), "opening one closes the other");
            b.set_open(false);
            assert!(group.open.borrow().is_none());
        }

        // A view that reads its devices every two seconds rebuilds their rows
        // each time; the row the person opened is open in every rebuild, at
        // the height its body had, until they close it.
        phase a_keyed_row_rebuilt_from_fresh_data_stays_open_at_its_height;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let group = DisclosureGroup::new();
            let body = || Box::new(tilo_ui_base::widget::Spacer::fixed(40.0)) as Box<dyn Widget>;
            let mut first = DisclosureRow::keyed("Headphones", body(), &group, "AA:01");
            first.set_open(true);
            assert!(first.state.set_body_height(40.0));
            drop(first);

            let rebuilt = DisclosureRow::keyed("Headphones", body(), &group, "AA:01");
            assert!(rebuilt.is_open(), "the rebuilt row is still open");
            assert!((rebuilt.state.body_height() - 40.0).abs() < 1e-6);
            assert!(
                (rebuilt.progress() - 1.0).abs() < 1e-6,
                "at rest, not reopening"
            );
            assert_eq!(group.open_key().as_deref(), Some("AA:01"));
            let other = DisclosureRow::keyed("Keyboard", body(), &group, "AA:02");
            assert!(!other.is_open());
        }

        phase opening_a_keyed_row_closes_the_open_one_across_rebuilds;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let group = DisclosureGroup::new();
            let body = || Box::new(tilo_ui_base::widget::Spacer::fixed(40.0)) as Box<dyn Widget>;
            DisclosureRow::keyed("Headphones", body(), &group, "AA:01").set_open(true);
            DisclosureRow::keyed("Keyboard", body(), &group, "AA:02").set_open(true);
            assert!(!DisclosureRow::keyed("Headphones", body(), &group, "AA:01").is_open());
            assert!(DisclosureRow::keyed("Keyboard", body(), &group, "AA:02").is_open());
            // `opened` is a first-build default, never a reopening.
            DisclosureRow::keyed("Keyboard", body(), &group, "AA:02").set_open(false);
            let again = DisclosureRow::keyed("Keyboard", body(), &group, "AA:02").opened();
            assert!(!again.is_open(), "a row the person closed stays closed");
            group.retain(&["AA:01"]);
            assert!(group.open_key().is_none());
        }

        phase a_lone_row_shows_the_state_its_view_keeps;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let state = DisclosureState::new();
            let body = || Box::new(tilo_ui_base::widget::Spacer::fixed(40.0)) as Box<dyn Widget>;
            DisclosureRow::new("Details", body())
                .with_state(&state)
                .set_open(true);
            assert!(state.is_open());
            assert!(
                DisclosureRow::new("Details", body())
                    .with_state(&state)
                    .is_open()
            );
        }

        // A shut row lays its body out hidden: what walks what it shows — a reader, a query, a
        // press — meets nothing under it, and meets the body again when it opens.
        phase a_shut_row_shows_nothing_under_it;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let body = || Box::new(tilo_ui_base::widget::Spacer::fixed(40.0)) as Box<dyn Widget>;
            let mut row = DisclosureRow::new("Fieldwork", body());
            let walk = |row: &DisclosureRow| {
                let mut seen: Vec<String> = Vec::new();
                row.for_each_child(&mut |child| seen.push(child.name().to_owned()));
                seen
            };
            assert!(walk(&row).is_empty(), "a shut row shows nothing under it");
            row.set_open(true);
            assert_eq!(walk(&row), vec!["Spacer"], "an open row shows its body");
        }
    }
}
