//! The pieces of a conversation as described components, over the widgets native Chat already uses: the
//! reactions on a message (`ui.Reactions`, the [`ReactionStripWidget`]) and a button that opens the
//! emoji picker (`ui.EmojiPicker`, the shared [`EmojiPicker`] in a popover).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use tilo_actions::reaction::{ReactionGroup, Reactor};
use vello::Scene;
use vello::kurbo::{Affine, Rect};
use winit::event::WindowEvent;

use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Person,
    component::Value,
};

use crate::widget::ReactionStripWidget;
use tilo_ui::{widget::EmojiPicker, widget::PickerEvent};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{text_render::TextRenderer, text_render::TextStyle, text_render::TextWeight};
use tilo_ui_base::{widget::Decorator, widget::EventCtx, widget::Widget};
use tilo_ui_controls::{widget::Button, widget::Popover};

/// The reactions on something: a pill per emoji with how many reacted, yours drawn on; pressing one
/// adds or takes back your reaction, and the add button opens the emoji picker for another.
#[derive(Component, Default)]
#[component(name = "Reactions", role = "Toolbar")]
pub struct ReactionsProps {
    /// Who reacted, by emoji: the reactions as the message holds them (`Map<Text, Set<Actor>>`).
    pub reactions: BTreeMap<String, BTreeSet<Person>>,
    /// The emoji reacted with, in the order they were first used: the older form, with `by`, read while
    /// `reactions` is not given.
    #[component(positional)]
    #[component(data)]
    pub emoji: Vec<String>,
    /// Who reacted with each of `emoji`, in the same order.
    pub by: Vec<Vec<Person>>,
    /// Who reacted with it somewhere else, under a name of their own (a bridged account), each
    /// entry its emoji and that name, a tab between them. They stand on the pill of their emoji,
    /// counted with the members' reactions, and read as one more name in its tooltip.
    pub relayed: Vec<String>,
    /// Whether the person may react; they may unless it says not.
    pub can_react: Option<bool>,
    /// An emoji was pressed or picked: carries it.
    #[component(event(value = String))]
    pub toggle: Event,
    /// The face of someone who reacted was chosen: carries who they are, for the view to say
    /// more of them (their card).
    #[component(event(value = Person))]
    pub person: Event,
}

impl ReactionsProps {
    pub(crate) fn relayed_names(relayed: Vec<String>) -> Vec<(String, Vec<String>)> {
        // Each given elsewhere under a name of its own, by the emoji it was given with.
        let mut elsewhere: Vec<(String, Vec<String>)> = Vec::new();
        for entry in relayed {
            let Some((emoji, name)) = entry.split_once('\t') else {
                continue;
            };
            let name = name.trim();
            if emoji.is_empty() || name.is_empty() {
                continue;
            }
            match elsewhere.iter_mut().find(|(with, _)| with == emoji) {
                Some((_, names)) => names.push(name.to_owned()),
                None => elsewhere.push((emoji.to_owned(), vec![name.to_owned()])),
            }
        }
        elsewhere
    }

    /// Each emoji with who reacted with it, in the order shown: the map's, else the older form's.
    pub fn groups(
        reactions: BTreeMap<String, BTreeSet<Person>>,
        emoji: Vec<String>,
        by: Vec<Vec<Person>>,
    ) -> Vec<(String, Vec<Person>)> {
        if reactions.is_empty() {
            let mut by = by.into_iter();
            emoji
                .into_iter()
                .map(|emoji| (emoji, by.next().unwrap_or_default()))
                .collect()
        } else {
            reactions
                .into_iter()
                .map(|(emoji, people)| (emoji, people.into_iter().collect()))
                .collect()
        }
    }
}

impl Described for ReactionStripWidget {
    type Props = ReactionsProps;

    fn from_props(key: &str, props: ReactionsProps) -> Self {
        let chosen = props.person.clone();
        let (groups, people, relayed, can_react, toggle) = said(props);
        Self::new(groups, None)
            .with_names(named_by(&people))
            .on_person(choosing(&people, chosen))
            .with_people(people)
            .with_relayed(relayed)
            .can_react(can_react)
            .on_toggle(move |picked| toggle.fire(Some(Value::Text(picked.emoji))))
            .with_id(key)
    }

    fn set_props(&mut self, props: ReactionsProps) -> bool {
        let chosen = props.person.clone();
        let (groups, people, relayed, can_react, toggle) = said(props);
        self.set_on_person(choosing(&people, chosen));
        self.set_groups(groups);
        self.set_relayed(relayed);
        self.set_can_react(can_react);
        self.set_names(named_by(&people));
        self.set_people(people);
        self.set_on_toggle(move |picked| {
            toggle.fire(Some(Value::Text(picked.emoji)));
        });
        true
    }
}

/// What choosing the face of a member among `people` reports to `chosen`: who they are, as the
/// view gave them. A face the view named nobody for reports nothing.
fn choosing(
    people: &std::collections::HashMap<tilo_member_types::MemberId, Person>,
    chosen: Event,
) -> impl FnMut(&tilo_member_types::MemberId) + 'static {
    let people = people.clone();
    move |who: &tilo_member_types::MemberId| {
        if let Some(person) = people.get(who) {
            chosen.fire(Some(Value::Actor {
                identity: person.identity.clone(),
                name: person.name.clone(),
                hue: None,
                picture: person.picture.clone(),
            }));
        }
    }
}

/// How a reactor is named in a pill's tooltip: their name among `people`, else their id.
fn named_by(
    people: &std::collections::HashMap<tilo_member_types::MemberId, Person>,
) -> impl Fn(&Reactor) -> String + 'static {
    let names: std::collections::HashMap<tilo_member_types::MemberId, String> = people
        .iter()
        .map(|(id, person)| (id.clone(), person.name.clone()))
        .collect();
    move |reactor: &Reactor| {
        names
            .get(&reactor.by)
            .map_or_else(|| reactor.by.id().to_owned(), Clone::clone)
    }
}

/// The reactions `props` say, as the strip shows them: each emoji with who reacted, who those
/// people are (their names in a tooltip, their faces on the pill), whether the person may react,
/// and what a press reports.
fn said(
    props: ReactionsProps,
) -> (
    Vec<ReactionGroup>,
    std::collections::HashMap<tilo_member_types::MemberId, Person>,
    Vec<(String, Vec<String>)>,
    bool,
    Event,
) {
    let ReactionsProps {
        reactions,
        emoji,
        by,
        relayed,
        can_react,
        toggle,
        person: _,
    } = props;
    let mut known = std::collections::HashMap::new();
    let groups = ReactionsProps::groups(reactions, emoji, by)
        .into_iter()
        .enumerate()
        .map(|(at, (emoji, people))| ReactionGroup {
            emoji,
            reactors: people
                .into_iter()
                .filter_map(|person| {
                    let by = person.identity.member_id()?.clone();
                    known.insert(by.clone(), person);
                    Some(Reactor {
                        by,
                        persona: None,
                        name: None,
                    })
                })
                .collect(),
            first_at: i64::try_from(at).unwrap_or(i64::MAX),
        })
        .collect();
    let elsewhere = ReactionsProps::relayed_names(relayed);
    (groups, known, elsewhere, can_react.unwrap_or(true), toggle)
}

/// A button that opens the emoji picker beside it; the emoji picked is reported (`on pick(e)`).
#[derive(Component, Default)]
#[component(name = "EmojiPicker", role = "Button", label = "label")]
pub struct EmojiPickerProps {
    /// What the button is called; "Add reaction" unless it says.
    pub label: Option<String>,
    /// An emoji was picked: carries it.
    #[component(event(value = String))]
    pub pick: Event,
}

pub struct EmojiPickerButton {
    key: String,
    button: Button,
    picker: Popover<EmojiPicker>,
    pressed: Rc<Cell<bool>>,
    pick: Event,
}

impl EmojiPickerButton {
    /// The button `key`, called `label`, reporting each pick to `pick`.
    #[must_use]
    pub fn new(key: &str, label: &str, pick: Event) -> Self {
        let pressed = Rc::new(Cell::new(false));
        let press = Rc::clone(&pressed);
        let button = Button::icon_only(key, tilo_ui_base::icons::Icon::SmilePlus, label)
            .on_open(move || press.set(true));
        Self {
            key: key.to_owned(),
            button,
            picker: Popover::with_content(EmojiPicker::new()).with_label(
                tilo_ui_base::i18n::widget_format("emoji-chooser-title", &[]),
            ),
            pressed,
            pick,
        }
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.picker.is_open()
    }
}

impl Described for EmojiPickerButton {
    type Props = EmojiPickerProps;

    fn from_props(key: &str, props: EmojiPickerProps) -> Self {
        let (label, pick) = labelled(props);
        Self::new(key, &label, pick)
    }

    /// What the button is called and what a pick reports change where the button stands, so the picker
    /// it opened stays open.
    fn set_props(&mut self, props: EmojiPickerProps) -> bool {
        let (label, pick) = labelled(props);
        self.pick = pick;
        self.button.take_words(&Button::icon_only(
            &self.key,
            tilo_ui_base::icons::Icon::SmilePlus,
            &label,
        ))
    }
}

/// What the picker's button is called, and what it reports: the props' label, "Add reaction" unless
/// they name it.
fn labelled(props: EmojiPickerProps) -> (String, Event) {
    (
        props.label.unwrap_or_else(|| {
            tilo_ui_base::i18n::I18nManager::lookup_plain("emoji-picker-add-reaction")
        }),
        props.pick,
    )
}

impl Decorator for EmojiPickerButton {
    type Inner = Button;

    fn inner(&self) -> &Button {
        &self.button
    }

    fn inner_mut(&mut self) -> &mut Button {
        &mut self.button
    }

    fn name(&self) -> &'static str {
        "EmojiPicker"
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut EventCtx<'_>) {
        if self.picker.is_open() {
            self.picker.handle_event(event, ctx);
            for happened in self.picker.content_mut().take_events() {
                if let PickerEvent::Picked(emoji) = happened {
                    self.pick.fire(Some(Value::Text(emoji)));
                }
                self.picker.close();
            }
            if !self.picker.content().is_open() {
                self.picker.close();
            }
            return;
        }
        self.button.handle_event(event, ctx);
        // The button publishes its press; this widget hosts it, so the
        // press is answered here, before the picker is opened from it.
        let path = ctx.path;
        tilo_ui_controls::widget::resources::start_pending_control_invocations(
            &mut self.button,
            &mut ctx.edits(),
            path,
        );
        if self.pressed.replace(false) {
            let anchor: Rect = self.button.get_rect();
            self.picker.set_anchor(anchor);
            self.picker.content_mut().reopen();
            self.picker.set_open(true);
        }
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.button
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
        self.picker
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    fn modal_capture(&self) -> Option<Rect> {
        self.picker.modal_capture()
    }

    fn needs_animation_frame(&self) -> bool {
        self.button.needs_animation_frame() || self.picker.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.button.needs_redraw()
            || self.button.needs_animation_frame()
            || (self.picker.needs_redraw() || self.picker.needs_animation_frame())
    }

    fn mark_drawn(&mut self) {
        self.button.mark_drawn();
        self.picker.mark_drawn();
    }
}

/// A message quoted where another answers it, or in the reply banner over the composer: a rule at its
/// leading edge, who wrote it and the start of what it says.
#[derive(Component, Default)]
#[component(name = "Quote", role = "Group", label = "excerpt")]
pub struct QuoteProps {
    /// The start of what the quoted message says.
    #[component(required, positional)]
    pub excerpt: String,
    /// Who wrote it.
    pub author: Option<Person>,
    /// What the quote is to the message (`Replying to`), shown before the author.
    pub caption: Option<String>,
    /// The close button was pressed.
    #[component(event)]
    pub dismiss: Event,
    /// The quote was pressed: show the message it quotes, or the run of it it names, where that
    /// message stands. Without it the quote is read, not pressed.
    #[component(event)]
    pub activate: Event,
}

pub struct Quote {
    key: String,
    row: tilo_ui::widget::arrange::Row,
    /// The press on the quote's own body: reveal what it quotes. `None` when the quote is
    /// read, not pressed.
    activation: tilo_ui_controls::widget::activation::Activation,
}

impl Described for Quote {
    type Props = QuoteProps;

    fn from_props(key: &str, props: QuoteProps) -> Self {
        use tilo_ui::{widget::arrange::Fit, widget::arrange::Row};
        use tilo_ui_base::tokens::Rhythm;
        let QuoteProps {
            excerpt,
            author,
            caption,
            dismiss,
            activate,
        } = props;
        let said = QuoteLines {
            caption,
            author: author.as_ref().map(|author| author.name.clone()),
            excerpt,
            rect: Rect::ZERO,
            dirty: true,
            layout_dirty: true,
            layout_theme: Theme::dark(),
            interaction: tilo_ui_controls::widget::activation::Interaction::default(),
        };
        let mut row = Row::row()
            .gap(Rhythm::Related)
            .push_fit(Box::new(said), Fit::fill(1.0));
        if let Some(close) = dismiss.handler() {
            let mut close = close;
            let label = tilo_ui_base::i18n::I18nManager::lookup_plain("quote-dismiss");
            row = row.push(Box::new(
                tilo_ui_controls::widget::Button::icon_only(
                    &format!("{key}/dismiss"),
                    tilo_ui_base::icons::Icon::X,
                    &label,
                )
                .on_click(move || close()),
            ));
        }
        let mut activation =
            tilo_ui_controls::widget::activation::Activation::new(format!("{key}/quote"));
        activation.set_event(activate);
        let row = row.with_id(key);
        Self {
            key: key.to_owned(),
            row,
            activation,
        }
    }

    fn set_props(&mut self, props: QuoteProps) -> bool {
        let key = self.key.clone();
        let mut quote = Self::from_props(&key, props);
        quote.activation = std::mem::take(&mut self.activation);
        *self = quote;
        true
    }
}

struct QuoteLines {
    caption: Option<String>,
    author: Option<String>,
    excerpt: String,
    rect: Rect,
    dirty: bool,
    layout_dirty: bool,
    layout_theme: Theme,
    /// How the person is reaching the quote: hovered and pressed, when it can be pressed
    /// ([`Quote::lines_mut`]).
    interaction: tilo_ui_controls::widget::activation::Interaction,
}

impl QuoteLines {
    fn rule(theme: &Theme) -> f64 {
        f64::from(theme.tokens.spacing.rhythm.tight) / 2.0
    }

    fn inset(theme: &Theme) -> f64 {
        Self::rule(theme) + f64::from(theme.tokens.spacing.rhythm.related)
    }

    fn gap(theme: &Theme) -> f64 {
        f64::from(theme.tokens.spacing.rhythm.tight)
    }

    fn styles(theme: &Theme) -> (TextStyle, TextStyle) {
        (
            theme
                .text(TextRole::Caption)
                .with_weight(TextWeight::Medium),
            theme.text(TextRole::Caption),
        )
    }

    fn head(&self) -> Option<String> {
        match (&self.caption, &self.author) {
            (Some(caption), Some(author)) => Some(format!("{caption} {author}")),
            (Some(caption), None) => Some(caption.clone()),
            (None, Some(author)) => Some(author.clone()),
            (None, None) => None,
        }
    }

    fn stacked(&self, width: f64, natural: f64) -> bool {
        // When the two cannot share a line give each the full measure.
        // A long display name must never crowd out the whole excerpt.
        self.caption.is_some() || (self.author.is_some() && width + 0.5 < natural)
    }

    fn line(text: &mut TextRenderer, theme: &Theme) -> f64 {
        f64::from(text.measure_style("Ag", None, &Self::styles(theme).1).1)
    }

    fn height(text: &mut TextRenderer, theme: &Theme, stacked: bool) -> f64 {
        let line = Self::line(text, theme);
        if stacked {
            line * 2.0 + Self::gap(theme)
        } else {
            line
        }
    }

    fn natural_width(&self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        let (strong, plain) = Self::styles(theme);
        let head = self.head().map_or(0.0, |head| {
            f64::from(text.measure_style(&head, None, &strong).0)
        });
        let excerpt = f64::from(text.measure_style(&self.excerpt, None, &plain).0);
        let lines = if self.caption.is_some() {
            head.max(excerpt)
        } else if head > 0.0 {
            head + Self::gap(theme) + excerpt
        } else {
            excerpt
        };
        (Self::inset(theme) + lines).ceil()
    }

    fn spoken(&self) -> String {
        [self.head(), Some(self.excerpt.clone())]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn draw_line(
    scene: &mut Scene,
    transform: Affine,
    text: &mut TextRenderer,
    (s, style, ink): (&str, &TextStyle, vello::peniko::Color),
    at: (f64, f64),
    right: f64,
) -> f64 {
    let spare = tilo_ui_base::num::f32_of_f64((right - at.0).max(0.0));
    let shown = text.elide_to_width_style(s, spare, style);
    text.draw_style(
        scene,
        &shown,
        ink,
        transform.pre_translate(at.into()),
        None,
        style,
    );
    f64::from(text.measure_style(&shown, None, style).0)
}

impl Widget for QuoteLines {
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        if self.layout_theme != *theme {
            self.layout_theme = theme.clone();
            self.dirty = true;
            self.layout_dirty = true;
        }
        let style = taffy::Style {
            size: taffy::Size::auto(),
            flex_shrink: 1.0,
            min_size: taffy::Size {
                width: taffy::Dimension::length(0.0),
                height: taffy::Dimension::auto(),
            },
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let theme = self.layout_theme.clone();
        let natural = tilo_ui_base::num::f32_of_f64(self.natural_width(text, &theme));
        let width = match available.width {
            taffy::AvailableSpace::Definite(w) => natural.min(w),
            _ => natural,
        };
        let width = known.width.unwrap_or(width);
        let stacked = self.stacked(f64::from(width), f64::from(natural));
        taffy::Size {
            width,
            height: known
                .height
                .unwrap_or(tilo_ui_base::num::f32_of_f64(Self::height(
                    text, &theme, stacked,
                ))),
        }
    }

    tilo_ui_base::rect_geometry!(measured);

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let colors = &theme.tokens.colors;
        let rect = self.rect;
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        // A quote that can be pressed says so under the pointer: its words come forward, the
        // way a link's do, so the line reads as something to open.
        let excerpt_ink = if self.interaction.hovered || self.interaction.pressed {
            colors.text_primary
        } else {
            colors.text_dim
        };
        let stacked = self.stacked(rect.width(), self.natural_width(text, theme))
            && rect.height() + 0.5 >= Self::height(text, theme, true);
        let height = Self::height(text, theme, stacked);
        let top = rect.y0 + (rect.height() - height) / 2.0;
        let rule = vello::kurbo::RoundedRect::from_rect(
            Rect::new(rect.x0, top, rect.x0 + Self::rule(theme), top + height),
            Self::rule(theme) / 2.0,
        );
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            colors.intent.accent_ink,
            None,
            &rule,
        );
        let (strong, plain) = Self::styles(theme);
        let x = rect.x0 + Self::inset(theme);
        let head = self.head();
        if stacked {
            if let Some(head) = &head {
                draw_line(
                    scene,
                    transform,
                    text,
                    (head, &strong, colors.text_primary),
                    (x, top),
                    rect.x1,
                );
            }
            let below = top + Self::line(text, theme) + Self::gap(theme);
            draw_line(
                scene,
                transform,
                text,
                (&self.excerpt, &plain, excerpt_ink),
                (x, below),
                rect.x1,
            );
        } else {
            let mut at = x;
            if let Some(head) = &head {
                at += draw_line(
                    scene,
                    transform,
                    text,
                    (head, &strong, colors.text_primary),
                    (x, top),
                    rect.x1,
                ) + Self::gap(theme);
            }
            if at < rect.x1 {
                draw_line(
                    scene,
                    transform,
                    text,
                    (&self.excerpt, &plain, excerpt_ink),
                    (at, top),
                    rect.x1,
                );
            }
        }
    }

    tilo_ui_base::redraw_flag!();

    fn name(&self) -> &'static str {
        "QuoteLines"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        Some(AccessNode::new(Role::StaticText).with_name(self.spoken()))
    }
}

impl Quote {
    /// The quote's lines, when the widget that draws them is its first slot's child: the words
    /// a press shows reaching the accent.
    fn lines_mut(&mut self) -> Option<&mut QuoteLines> {
        self.row
            .child_mut(0)?
            .as_any_mut()?
            .downcast_mut::<QuoteLines>()
    }
}

impl Decorator for Quote {
    type Inner = tilo_ui::widget::arrange::Row;

    fn inner(&self) -> &tilo_ui::widget::arrange::Row {
        &self.row
    }

    fn inner_mut(&mut self) -> &mut tilo_ui::widget::arrange::Row {
        &mut self.row
    }

    fn name(&self) -> &'static str {
        "Quote"
    }

    /// The quote's own press: the whole line (and its rule) reveals what it quotes, while the
    /// close button stands outside it and takes its own press first.
    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        Widget::handle_event(&mut self.row, event, ctx);
        if *ctx.handled || !self.activation.is_bound() {
            return;
        }
        let before = self.activation.state;
        if self
            .activation
            .handle_pointer(event, ctx, self.row.get_rect(), &[])
            && self.activation.state != before
        {
            // A hover or a press the quote shows: its words take the accent, and the host
            // repaints the line.
            let interaction = self.activation.state;
            if let Some(lines) = self.lines_mut() {
                lines.interaction = interaction;
                lines.dirty = true;
            }
        }
    }

    fn cursor_shape(&self, point: vello::kurbo::Point) -> Option<winit::window::CursorIcon> {
        if self.activation.is_bound() && self.row.get_rect().contains(point) {
            return Some(winit::window::CursorIcon::Pointer);
        }
        Widget::cursor_shape(&self.row, point)
    }
}

#[cfg(test)]
#[path = "chat_parts_tests.rs"]
mod tests;
