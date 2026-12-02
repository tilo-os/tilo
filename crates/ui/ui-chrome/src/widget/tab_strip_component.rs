//! [`TabStrip`] as a described component: a frame's row of tabs, the shell's
//! own strip ([`super::TabBar`]).
//!
//! A strip's pills are the window bar's pills: each as wide as its title, the
//! chosen one lifted off the strip's ground as a selector, presence on each
//! and a close chip on the one under the pointer or the one in front. The
//! strip squeezes them to fit however narrow its frame is, so a frame with
//! many tabs shows every title it can and paints no pill over another.
//!
//! What the pills report comes back as the shell's own actions: choosing a
//! pill, closing one, dropping one at a new place in the strip, and letting
//! one go outside it — that last with where, so the shell moves the tab to the
//! frame under the pointer or makes one.

use std::collections::HashMap;

use crate::widget::{TabBar, TabDescriptor, TabFaceSpec, TabMark};
use tilo_ui_base::icons::Icon;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Person,
    component::ResourceId, component::Value,
};

tilo_ui_base::part_type!(TabItemProps);

/// One tab of a frame: the resource it shows, and what its pill says.
#[derive(Component, Default, Clone)]
#[component(name = "TabItem", role = "Tab", label = "title")]
pub struct TabItemProps {
    /// Its stable key.
    #[component(key)]
    pub key: String,
    /// The resource the tab shows: what choosing the pill reports, and which
    /// tab its close chip closes.
    #[component(positional)]
    pub item: Option<ResourceId>,
    /// What the pill says, from the resource's title.
    pub title: Option<String>,
    /// What the tab itself is called, where the pill says its window's name instead: a window
    /// named for its title and app (`Groceries — Notes`) whose tab is the one showing `Groceries`.
    /// A reader hears the pill as its title, and a caller finds this tab here by its own name.
    pub name: Option<String>,
    /// A glyph before the title, from the resource's type.
    pub icon: Option<Icon>,
    /// The frame is waiting for the person on this tab: a dot at the pill's
    /// trailing edge.
    pub attention: bool,
    /// Its content has unsaved changes: the close chip stands as the mark.
    pub modified: bool,
    /// The content is loading: the pill's leading glyph turns.
    pub busy: bool,
    /// Who else has this resource open now, drawn on the pill: their faces, from the
    /// resource's lenses.
    #[component(part(default))]
    pub presence: Vec<PresenceFaceProps>,
    /// Who opened the window, when someone else did: their face leads the pill's faces. Pointing
    /// at a person's tab names them; an agent's face is its mark, which names the agent and its
    /// step, is a stop for the keyboard, and opens what the agent did.
    #[component(part)]
    pub author: Option<TabAuthorProps>,
}

/// Who opened a tab's window, when it was not the person here: another member, or an agent.
#[derive(Component, Default, Clone, PartialEq)]
#[component(name = "TabAuthor", role = "Image", label = "name")]
pub struct TabAuthorProps {
    /// What they are called here.
    #[component(positional)]
    pub name: Option<String>,
    /// The colour they wear everywhere, as `#rrggbb`.
    pub colour: Option<String>,
    /// An agent opened it, on its person's behalf.
    pub agent: bool,
    /// The agent's run that opened it, as History groups its changes.
    pub run: Option<String>,
    /// What the agent called the step that opened it.
    pub step: Option<String>,
}

tilo_ui_base::part_type!(TabAuthorProps);

impl TabAuthorProps {
    fn name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    fn rgb(&self) -> (u8, u8, u8) {
        self.colour.as_deref().and_then(hex_rgb).unwrap_or_else(|| {
            tilo_ui_base::presence::identity_rgb(tilo_ui_base::tokens::PresenceHue::Violet)
        })
    }

    /// The mark of the agent that opened the window, when one did.
    fn agent_mark(&self) -> Option<crate::widget::AgentMark> {
        let label = self.name().filter(|_| self.agent)?.to_owned();
        Some(crate::widget::AgentMark {
            run: self.run.clone().unwrap_or_default(),
            label,
            title: self.step.clone().unwrap_or_default(),
            rgb: self.rgb(),
        })
    }

    /// The person who opened the window, when a person did.
    fn holder(&self) -> Option<crate::widget::TabHolder> {
        let name = self.name().filter(|_| !self.agent)?.to_owned();
        Some(crate::widget::TabHolder {
            name,
            rgb: self.rgb(),
            keeps: false,
        })
    }

    /// Their face, leading the pill's faces: a person's initials or an agent's mark, in the
    /// colour they wear.
    fn face(&self) -> Option<TabFaceSpec> {
        Some(TabFaceSpec {
            name: self.name()?.to_owned(),
            hue: tilo_ui_base::tokens::PresenceHue::Violet,
            agent: self.agent,
            rgb: Some(self.rgb()),
        })
    }
}

/// One face on a tab: who is at the tab's resource now.
///
/// The strip draws their initials in their presence colour, the same faces a window bar's pills
/// carry, so a person sees at a glance who else is in a frame with them.
#[derive(Component, Default, Clone)]
#[component(name = "TabFace", role = "Image", label = "name")]
pub struct PresenceFaceProps {
    /// Its stable key.
    #[component(key)]
    pub key: String,
    /// Who it is: a person or an agent.
    #[component(positional)]
    pub who: Option<Person>,
    /// What the workspace calls them, when it differs from their name here.
    pub name: Option<String>,
    /// The colour the face wears, as `#rrggbb`, where the view knows it without a person: who
    /// else is at a window, from presence. Without it, the hue their identity gives them.
    pub colour: Option<String>,
}

tilo_ui_base::part_type!(PresenceFaceProps);

impl TabItemProps {
    /// The pill as the strip takes it: its title, and the glyph its type names.
    fn descriptor(&self) -> TabDescriptor {
        TabDescriptor {
            id: id_of(&self.key),
            title: self.title.clone().unwrap_or_default(),
            app_kind: self
                .icon
                .and_then(|icon| Icon::from_name(icon.name()))
                .map(crate::widget::AppKind::App),
            icon: None,
            attention: self.attention,
            named: false,
            app_name: None,
            name: self.name.clone(),
        }
    }

    /// The same props again: a strip remembers the tabs it was built with, to
    /// tell a change of them from a frame of the window.
    fn again(&self) -> Self {
        Self {
            key: self.key.clone(),
            item: self.item.clone(),
            title: self.title.clone(),
            name: self.name.clone(),
            icon: self.icon,
            attention: self.attention,
            modified: self.modified,
            busy: self.busy,
            presence: self.presence.clone(),
            author: self.author.clone(),
        }
    }
}

/// A frame's tabs, in one row above its content: the shell's tab strip.
///
/// The chosen tab stands lifted off the strip's ground, and every pill says
/// who is at its resource now. Choosing a pill activates that tab; a pill's
/// close chip closes it; dragging one within the strip reorders it, and
/// letting one go outside the strip hands it to the frame under the pointer.
#[derive(Component, Default)]
#[component(name = "TabStrip", role = "TabList")]
pub struct TabStripProps {
    /// Its stable key.
    #[component(key)]
    pub key: String,
    /// The window group whose tabs these are, by its id: a tab is found by its title and this
    /// group too, so two windows carrying one title are told apart.
    pub group: Option<String>,
    /// The tabs, in order.
    #[component(part(default))]
    pub tabs: Vec<TabItemProps>,
    /// The resource whose tab shows: the tab in front.
    #[component(positional)]
    pub active: Option<ResourceId>,
    /// Whether this frame has the keyboard: its tab strip says so.
    pub focused: bool,
    /// Told a tab was chosen: carries the resource of the pill chosen.
    #[component(event(value = ResourceId))]
    pub activate: Event,
    /// Told a tab's close chip was pressed: carries that tab's resource.
    #[component(event(value = ResourceId))]
    pub close: Event,
    /// Told a pill was dropped at a new place in the strip: carries the tab
    /// moved and its place among the strip's, from 0.
    #[component(event(value = ResourceId, at = i64))]
    pub reorder: Event,
    /// Told a pill was dragged out of the strip and let go: carries the tab
    /// and where it was let go, as [`pack_point`] packs the window's
    /// coordinates. The shell puts the tab in the frame there, or makes one.
    #[component(event(value = ResourceId, at = i64))]
    pub detach: Event,
    /// Told the mark of the agent that opened the tab in front was pressed: carries that tab's
    /// resource. The shell shows what the agent did there in History.
    #[component(event(value = ResourceId))]
    pub opened_by: Event,
}

/// A strip's tabs: [`TabItemProps`] only.

/// A tab's strip id: its key's hash, so the strip knows a tab again after its
/// view runs and the same tab keeps its pill.
fn id_of(key: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The pill showing `active`, the resource in front: the first tab of it, or the first tab
/// while nothing is in front.
fn active_id(order: &[(u64, TabItemProps)], active: Option<&str>) -> u64 {
    let front = active.and_then(|resource| {
        order
            .iter()
            .find(|(_, tab)| tab.item.as_ref().is_some_and(|item| item.0 == resource))
            .map(|(id, _)| *id)
    });
    front
        .or_else(|| order.first().map(|(id, _)| *id))
        .unwrap_or(0)
}

/// A point packed as the one number an event's `at` carries: `y` in whole
/// logical pixels above `x`, each below a million, so a window's coordinates
/// survive the round trip.
#[must_use]
pub fn pack_point(x: f64, y: f64) -> i64 {
    let clamp = |v: f64| i64::from(v.max(0.0).round() as u32).min(999_999);
    clamp(y) * 1_000_000 + clamp(x)
}

/// The point [`pack_point`] packed.
#[must_use]
pub fn unpack_point(packed: i64) -> (f64, f64) {
    (
        packed.rem_euclid(1_000_000) as f64,
        packed.div_euclid(1_000_000) as f64,
    )
}

/// One strip's tabs, as its view gave them: what a pill reports, by its
/// resource.
#[derive(Default)]
struct Tabs {
    /// Each tab's resource, by the strip's id for it.
    resources: HashMap<u64, String>,
    /// The tabs in order.
    order: Vec<(u64, TabItemProps)>,
    /// What the view last said, to tell a change of the tabs from a frame.
    props: Option<TabStripProps>,
    /// The view's actions, as this build of the strip fires them.
    events: Events,
}

/// What a strip's view gave it to run, when a pill is chosen, closed, moved
/// in the strip or let go outside it.
#[derive(Clone, Default)]
struct Events {
    /// The strip's own key, as the drag bus names what a tab drag carries.
    source: String,
    activate: Event,
    close: Event,
    reorder: Event,
    detach: Event,
    opened_by: Event,
}

impl Events {
    fn of(props: &TabStripProps) -> Self {
        Self {
            source: props.key.clone(),
            activate: props.activate.clone(),
            close: props.close.clone(),
            reorder: props.reorder.clone(),
            detach: props.detach.clone(),
            opened_by: props.opened_by.clone(),
        }
    }

    /// Tell the view what a pill did: `at` is its new place in the strip, or
    /// where a drop let it go, packed as [`pack_point`] does.
    fn fire(&self, what: &str, resource: &str, at: i64) {
        let value = |at: Option<i64>| {
            let resource = Value::Resource(resource.to_owned());
            match at {
                Some(at) => Value::List(vec![resource, Value::Int(at)]),
                None => resource,
            }
        };
        match what {
            "activate" => self.activate.fire(Some(value(None))),
            "close" => self.close.fire(Some(value(None))),
            "reorder" => self.reorder.fire(Some(value(Some(at)))),
            "detach" => self.detach.fire(Some(value(Some(at)))),
            "opened_by" => self.opened_by.fire(Some(value(None))),
            _ => {}
        }
    }
}

impl Tabs {
    /// Remember `props`: its tabs in order, each one's resource, and what the
    /// view runs when a pill is used.
    fn remember(&mut self, props: &TabStripProps) {
        self.resources.clear();
        self.order.clear();
        self.events = Events::of(props);
        for tab in &props.tabs {
            let id = id_of(&tab.key);
            if let Some(resource) = &tab.item {
                self.resources.insert(id, resource.0.clone());
            }
            self.order.push((id, tab.again()));
        }
        self.props = Some(props.again());
    }

    /// Whether `props` changes something the strip's pills are made of, so the strip is built
    /// again. The tab in front and whether the frame has the keyboard are set on the bar the strip
    /// holds ([`TabStrip::draw`]), never a reason to build it again: a press that chose a pill
    /// still holds the pointer, and the tab or window it began to carry is carried on.
    fn differs(&self, props: &TabStripProps) -> bool {
        let Some(held) = &self.props else {
            return true;
        };
        held.key != props.key
            || held.group != props.group
            || held.tabs.len() != props.tabs.len()
            || held.tabs.iter().zip(&props.tabs).any(|(a, b)| {
                a.key != b.key
                    || a.title != b.title
                    || a.name != b.name
                    || a.icon != b.icon
                    || a.item.as_ref().map(|r| &r.0) != b.item.as_ref().map(|r| &r.0)
            })
    }
}

/// One face a tab's view gave its pill: who they are, what they are called here and the colour
/// they wear. A face needs a name: its own, or the person's it stands for. A tab given no face
/// falls back to the live presence feed's people.
fn face_spec(face: &PresenceFaceProps) -> Option<TabFaceSpec> {
    let who = face.who.as_ref();
    let name = face
        .name
        .clone()
        .or_else(|| who.map(|who| who.name.clone()))?;
    if name.is_empty() {
        return None;
    }
    Some(TabFaceSpec {
        name,
        hue: who.map_or(tilo_ui_base::tokens::PresenceHue::Violet, |who| who.hue),
        agent: who.is_some_and(|who| {
            !who.identity
                .member_id()
                .is_some_and(tilo_member_types::MemberId::is_person)
        }),
        rgb: face.colour.as_deref().and_then(hex_rgb),
    })
}

/// The colour `#rrggbb` names, where it names one.
fn hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    if digits.len() != 6 {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    Some((byte(0)?, byte(2)?, byte(4)?))
}

/// How long a tab let go outside its strip waits for the frame under the pointer to take the
/// drop before the strip makes a window of it: long enough for the frame's own update to read the
/// drop the release left on the bus, short enough that a person sees their window arrive.
const DETACH_GRACE: tilo_process_services::time::Duration =
    tilo_process_services::time::Duration::from_millis(50);

/// A frame's tab strip.
///
/// It is the shell's strip ([`TabBar`]) with its view's reports turned into the view's
/// events: the strip itself draws, lays out, takes input and answers assistive technology
/// exactly as the window bar's does.
pub struct TabStrip {
    /// The shell's strip, drawing the pills.
    bar: TabBar,
    /// Its tabs, as its view gave them.
    tabs: Tabs,
    /// The tab this strip carries on the drag bus while the pointer is outside its bar: the
    /// resource it stands for, and whether it was published already.
    carried: Option<String>,
    /// A tab let go outside the bar whose drop no frame took, and the point it was let go at:
    /// the strip waits a moment for a frame under the pointer to take it, then reports the
    /// `detach` its view answers (a window of its own).
    fallback: Option<(String, i64, tilo_process_services::time::Instant)>,
    /// Where the last detach let its tab go, in the strip's coordinates: the point the drop
    /// lands at.
    detach_point: Option<vello::kurbo::Point>,
}

impl tilo_ui_base::widget::identity::concrete::Decorator for TabStrip {
    type Inner = TabBar;

    fn inner(&self) -> &TabBar {
        &self.bar
    }

    fn inner_mut(&mut self) -> &mut TabBar {
        &mut self.bar
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        tilo_ui_base::widget::Widget::handle_event(&mut self.bar, event, ctx);
        self.report();
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let handled = tilo_ui_base::widget::Widget::perform_action(
            &mut self.bar,
            action,
            key_path,
            state,
            path,
        );
        self.report();
        handled
    }

    fn perform_semantic_action(
        &mut self,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let handled = tilo_ui_base::widget::Widget::perform_semantic_action(
            &mut self.bar,
            target,
            action,
            state,
            path,
        );
        self.report();
        handled
    }

    /// A host that keeps its tree in step each frame hears what the pills reported since the
    /// last one, as one that only takes events does from [`Self::handle_event`].
    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        tilo_ui_base::widget::Widget::sync(&mut self.bar, state, path);
        self.report();
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let changed = tilo_ui_base::widget::Widget::update(&mut self.bar, state, path);
        self.report();
        changed
    }

    /// A tab let go over nothing waits a moment to find out that no frame took it: the frames
    /// that tell are the ones this asks for.
    fn needs_animation_frame(&self) -> bool {
        self.fallback.is_some() || tilo_ui_base::widget::Widget::needs_animation_frame(&self.bar)
    }

    /// When the wait a let-go tab makes comes due, so the host's next pass hears what the strip
    /// reports: a drop some frame took, or none, which gives the tab a window of its own.
    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let waiting = self
            .fallback
            .as_ref()
            .map(|(_, _, let_go)| *let_go + DETACH_GRACE);
        [
            tilo_ui_base::widget::Widget::next_wake_deadline(&self.bar),
            waiting,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The wait is due: the sync this serves reports the drop, and none taken makes the window.
    fn serve_deadline(&mut self, now: tilo_process_services::time::Instant) -> bool {
        let waiting = self
            .fallback
            .as_ref()
            .is_some_and(|(_, _, let_go)| *let_go + DETACH_GRACE <= now);
        tilo_ui_base::widget::Widget::serve_deadline(&mut self.bar, now) | waiting
    }
}

/// The strip's props again: what its view last said, its events left out.
impl TabStripProps {
    fn again(&self) -> Self {
        Self {
            key: self.key.clone(),
            group: self.group.clone(),
            tabs: self.tabs.iter().map(TabItemProps::again).collect(),
            active: self.active.clone(),
            focused: self.focused,
            activate: Event::None,
            close: Event::None,
            reorder: Event::None,
            detach: Event::None,
            opened_by: Event::None,
        }
    }
}

impl Described for TabStrip {
    type Props = TabStripProps;

    fn from_props(key: &str, props: TabStripProps) -> Self {
        let mut tabs = Tabs::default();
        tabs.remember(&props);
        let front = props.active.as_ref().map(|resource| resource.0.as_str());
        let active = active_id(&tabs.order, front);
        let mut bar = TabBar::new(
            props.group.as_deref().unwrap_or(key),
            props.tabs.iter().map(TabItemProps::descriptor).collect(),
            active,
        );
        bar = bar.without_new_tab();
        bar.set_show_maximize(false);
        let mut strip = Self {
            bar,
            tabs,
            carried: None,
            fallback: None,
            detach_point: None,
        };
        strip.draw();
        strip
    }

    fn set_props(&mut self, props: TabStripProps) -> bool {
        if self.tabs.differs(&props) {
            return false;
        }
        self.tabs.remember(&props);
        self.draw();
        true
    }
}

impl TabStrip {
    /// The window bar's strip this one is, as the window bar has it: what the strip draws,
    /// lays out and reports.
    #[must_use]
    pub fn bar(&self) -> &TabBar {
        &self.bar
    }

    /// The bar's strip, to answer a press the frame around it takes for the whole window.
    pub fn bar_mut(&mut self) -> &mut TabBar {
        &mut self.bar
    }

    /// Bring the strip in step with the tabs it remembers.
    fn draw(&mut self) {
        let Some(props) = self.tabs.props.as_ref().map(TabStripProps::again) else {
            return;
        };
        self.bar.set_closable(props.tabs.len() > 1);
        self.bar.set_group_focused(props.focused);
        self.bar.set_active(active_id(
            &self.tabs.order,
            props.active.as_ref().map(|resource| resource.0.as_str()),
        ));
        for (id, tab) in &self.tabs.order {
            self.bar.set_attention(*id, tab.attention);
            self.bar.set_mark(*id, tab.busy.then_some(TabMark::Busy));
            self.bar.set_modified(*id, tab.modified);
            // Whoever opened the window leads the tab, before its title; who else is there now
            // trails it, without the author a second time.
            let author = tab.author.as_ref();
            let opener = author.and_then(TabAuthorProps::face);
            let faces: Vec<TabFaceSpec> = tab
                .presence
                .iter()
                .filter_map(face_spec)
                .filter(|face| opener.as_ref().is_none_or(|lead| lead.name != face.name))
                .collect();
            self.bar.set_faces(*id, faces);
            self.bar.set_author(*id, opener);
            self.bar
                .set_holder(*id, author.and_then(TabAuthorProps::holder));
            self.bar
                .set_agent_mark(*id, author.and_then(TabAuthorProps::agent_mark));
        }
    }

    /// Tell the view what the pills reported since the last call, and keep the drag bus in step
    /// while a pill is carried: a tab dragged out of its strip is over the frames the pointer
    /// crosses, which say so, and the frame it is let go over takes it.
    pub fn report(&mut self) {
        let reported = self.take_reported();
        let point = self.detach_point.take();
        let mut landed_here = false;
        for (what, resource, at) in reported {
            if what == "detach"
                && let Some(carried) = self.carried.take()
            {
                if let Some(point) = point {
                    self.land(&carried, point);
                }
                // A frame under the pointer may take the drop on this frame or the next; the
                // strip gives it a moment before its own `detach` makes a window of the tab.
                self.fallback = Some((resource, at, tilo_process_services::time::now()));
                landed_here = true;
                continue;
            }
            self.tabs.events.fire(what, &resource, at);
        }
        self.carry_on_the_bus();
        if self.carried.is_some() && self.bar.carrying().is_none() && !landed_here {
            // The carry was cancelled (Escape, the window losing the pointer): nothing lands.
            self.carried = None;
            tilo_ui::widget::drag_bus::end(None);
        }
        let waited = DETACH_GRACE;
        if let Some((resource, at, let_go)) = self.fallback.take() {
            let now = tilo_process_services::time::now();
            if now.saturating_duration_since(let_go) < waited {
                self.fallback = Some((resource, at, let_go));
            } else if tilo_ui::widget::drag_bus::landed().is_some() {
                // Nothing under the pointer took the drop: the view's own `detach` gives the
                // tab a window of its own.
                tilo_ui::widget::drag_bus::end(None);
                self.tabs.events.fire("detach", &resource, at);
            }
        }
    }

    /// Publish the pill a person carries on the drag bus once it leaves the strip, so every
    /// frame under the pointer says it takes it, and move it with the pointer.
    fn carry_on_the_bus(&mut self) {
        let Some((id, point)) = self.bar.carrying() else {
            return;
        };
        let Some(resource) = self.tabs.resources.get(&id).cloned() else {
            return;
        };
        let inside = self.bar.bar_rect().contains(point);
        if self.carried.is_none() && inside {
            return;
        }
        let title = self
            .tabs
            .order
            .iter()
            .find(|(held, _)| *held == id)
            .and_then(|(_, tab)| tab.title.clone())
            .unwrap_or_default();
        let rect = self.bar.bar_rect();
        if self.carried.as_deref() == Some(resource.as_str()) {
            tilo_ui::widget::drag_bus::moved(point, (self.tabs.events.source.clone(), rect));
            return;
        }
        let payload = tilo_ui_base::dnd::DragPayload::Custom {
            kind: tilo_ui::widget::drag_source::RESOURCE_PAYLOAD.to_owned(),
            blob: resource.clone().into_bytes(),
        };
        self.carried = Some(resource);
        tilo_ui::widget::drag_bus::carry_payload(
            self.tabs.events.source.clone(),
            payload,
            title,
            point,
            rect,
        );
    }

    /// Let the carried tab go at `point`: the drop the frame there takes.
    fn land(&self, resource: &str, point: vello::kurbo::Point) {
        tilo_ui::widget::drag_bus::end(Some(tilo_ui::widget::drag_bus::Landed {
            source: self.tabs.events.source.clone(),
            payload: tilo_ui_base::dnd::DragPayload::Custom {
                kind: tilo_ui::widget::drag_source::RESOURCE_PAYLOAD.to_owned(),
                blob: resource.as_bytes().to_vec(),
            },
            pointer: point,
        }));
    }

    /// What the pills reported since the last call: the event's name, the
    /// resource it is about, and where a drop let it go.
    pub fn take_reported(&mut self) -> Vec<(&'static str, String, i64)> {
        let mut out = Vec::new();
        while let Some(id) = self.bar.take_activation() {
            if let Some(resource) = self.tabs.resources.get(&id) {
                out.push(("activate", resource.clone(), 0));
            }
        }
        while let Some(id) = self.bar.take_close() {
            if let Some(resource) = self.tabs.resources.get(&id) {
                out.push(("close", resource.clone(), 0));
            }
        }
        if let Some((from, to)) = self.bar.take_reorder()
            && let Some((id, _)) = self.tabs.order.get(from)
            && let Some(resource) = self.tabs.resources.get(id)
        {
            out.push(("reorder", resource.clone(), i64::try_from(to).unwrap_or(0)));
        }
        if let Some((id, point)) = self.bar.take_detach()
            && let Some(resource) = self.tabs.resources.get(&id)
        {
            self.detach_point = Some(point);
            out.push(("detach", resource.clone(), pack_point(point.x, point.y)));
        }
        if let Some((id, _)) = self.bar.take_opened_by_press()
            && let Some(resource) = self.tabs.resources.get(&id)
        {
            out.push(("opened_by", resource.clone(), 0));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(key: &str, title: &str) -> TabItemProps {
        TabItemProps {
            key: key.to_owned(),
            item: Some(ResourceId(format!("@notes.Note:{key}"))),
            title: Some(title.to_owned()),
            name: None,
            icon: None,
            attention: false,
            modified: false,
            busy: false,
            presence: Vec::new(),
            author: None,
        }
    }

    fn props(tabs: Vec<TabItemProps>, active: &str) -> TabStripProps {
        let active = tabs
            .iter()
            .find(|tab| {
                tab.item
                    .as_ref()
                    .is_some_and(|item| item.0.ends_with(active))
            })
            .and_then(|tab| tab.item.clone());
        TabStripProps {
            key: "frame".to_owned(),
            group: None,
            active,
            focused: true,
            activate: Event::None,
            close: Event::None,
            reorder: Event::None,
            detach: Event::None,
            opened_by: Event::None,
            tabs,
        }
    }

    /// A view choosing another of its tabs keeps the strip it gave: the bar's chosen tab moves,
    /// and the bar itself stands, so a press that activated a pill keeps the pointer it holds and
    /// the tab or window it began to carry is carried on.
    #[test]
    fn choosing_another_tab_keeps_the_bar() {
        let tabs = vec![tab("a", "A"), tab("b", "B")];
        let mut strip = TabStrip::from_props("frame", props(tabs.clone(), "a"));
        let before = strip.bar().active_id();
        let kept = strip.set_props(props(tabs, "b"));
        assert!(kept, "only the chosen tab changed: the strip stands");
        assert_ne!(
            strip.bar().active_id(),
            before,
            "the chosen tab is the bar's"
        );
        assert_eq!(strip.bar().tabs().len(), 2, "both pills stand");
    }

    /// The keyboard reaching the frame is the bar's state, never a reason to build it again.
    #[test]
    fn the_frames_focus_keeps_the_bar() {
        let tabs = vec![tab("a", "A"), tab("b", "B")];
        let mut strip = TabStrip::from_props("frame", props(tabs.clone(), "a"));
        let mut unfocused = props(tabs, "a");
        unfocused.focused = false;
        assert!(strip.set_props(unfocused), "the bar stands");
    }

    /// The strip's bar is the window group's: a caller finds it by the group holding it, not by
    /// the view key that made it.
    #[test]
    fn the_bar_is_named_by_its_window_group() {
        let mut props = props(vec![tab("a", "A")], "a");
        props.group = Some("77".to_owned());
        let strip = TabStrip::from_props("frame", props);
        assert_eq!(
            tilo_ui_base::widget::Widget::accessibility(strip.bar())
                .and_then(|node| node.semantic_key),
            Some("tabbar:77".to_owned())
        );
    }
}
