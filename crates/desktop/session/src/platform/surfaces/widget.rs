//! A toolkit widget shown on a rectangle of the desktop: a surface that is
//! a widget tree of its own rather than an app (a part of the tilolang shell,
//! setup, a panel a role places). The toolkit's headless harness runs it (input
//! in, frames out) and the frame is drawn as an app's is.

use tilo_session_core::surface::{
    LayerPose, Scroll, ShellSurface, SurfaceIme, SurfaceLayer, SurfaceTextInput,
};

use tilo_ui_render::retained_raster::{Repaint, RetainedFrames, TargetKey};
use ui::headless::Driver;
use vello::kurbo::{Affine, Rect};
use vello::peniko::Color;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, WindowEvent};

use std::rc::Rc;
use std::time::{Duration, Instant};

use tilo_session_core::surface::SurfaceKey;
use winit::event::Modifiers;
use winit::keyboard::ModifiersState;

use super::Placement;
use super::app_process::{ime_event, key_event, mouse_input};
use super::frames::Frames;

/// The colour a widget tree draws on: nothing, so the desktop shows through
/// wherever it painted nothing.
const TRANSPARENT: Color = Color::TRANSPARENT;

/// The display's frame grid: when the next frame of what only moves is due,
/// locked to the cadence the displays run at rather than to the loop's turns.
#[derive(Clone, Copy, Debug)]
struct Cadence {
    /// How long the displays hold a frame; nil until one says, when every turn
    /// is a frame, as a tree with no display under it drew before.
    interval: Duration,
    /// When the next frame is due, once one was drawn.
    next: Option<Instant>,
}

impl Cadence {
    /// Every turn is a frame until a display says how long it holds one.
    const fn new() -> Self {
        Self {
            interval: Duration::ZERO,
            next: None,
        }
    }

    /// The displays hold each frame for `interval`.
    fn set_interval(&mut self, interval: Duration) {
        self.interval = interval;
    }

    /// Whether a turn at `now` comes before the grid: a frame it drew of what
    /// only moves would show nothing the last one did not.
    fn early(&self, now: Instant) -> bool {
        self.next.is_some_and(|next| now < next)
    }

    /// When a frame of what only moves is next due: the grid while it holds,
    /// and now once it has passed.
    fn due(&self, now: Instant) -> Instant {
        self.next.unwrap_or(now).max(now)
    }

    /// A frame was drawn at `now`: the grid moves on one display frame. A
    /// frame drawn late skips the deadlines it missed instead of queueing
    /// frames to catch up.
    fn drawn(&mut self, now: Instant) {
        let from = match self.next {
            Some(next) if now < next => next,
            _ => now,
        };
        self.next = Some(from.checked_add(self.interval).unwrap_or(from));
    }
}

/// What a widget tree's next frame is for.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Owed {
    /// Nothing moved: the tree draws no frame.
    #[default]
    Nothing,
    /// Input arrived, the placement or the theme changed, or the tree queued
    /// work of its own.
    Frame,
    /// Blurred backdrops arrived: the tree draws its material again, so the
    /// images replace the placeholders its last frame baked in.
    Material,
}

/// A part of the tree the compositor poses ([`ui::lift`]): drawn at rest into frames of its own,
/// so while it only fades, grows or moves it is not drawn again. A part that went is kept, not
/// shown: when it comes back (the overview opened again) it shows what it drew, drawing only what
/// changed meanwhile.
struct LiftedLayer {
    key: tilo_ui_base::scene_parts::PartKey,
    /// The last frame lifted the part.
    shown: bool,
    /// Where it stands at rest, in the tree's logical pixels: `(x, y)` and its size.
    rect: ((i32, i32), (u32, u32)),
    pose: LayerPose,
    frames: Frames,
    retained: RetainedFrames,
    /// Its scene in the frames' pixels.
    scene: vello::Scene,
    /// It stands over the windows, even when the rest of the tree is drawn under them.
    over_windows: bool,
}

impl LiftedLayer {
    /// Bring the layer up to `lifted`, drawn at `scale`: its pose taken, and what of it changed
    /// drawn again. Whether it shows anything other than it did.
    fn update(&mut self, lifted: &ui::lift::Lifted, scale: f64, generation: u64) -> bool {
        let ((x, y), (width, height)) = self.rect;
        let (x, y) = (f64::from(x), f64::from(y));
        let (width, height) = (f64::from(width), f64::from(height));
        // The part's own scene is drawn in the frame's device pixels, at its bounds there; its
        // pose is read from it the same way, and kept in the logical pixels a layer is posed in.
        let pose = LayerPose {
            scale: lifted.pose.scale,
            opacity: lifted.pose.opacity,
            anchor: (
                (lifted.pose.pivot.x / scale - x) / width,
                (lifted.pose.pivot.y / scale - y) / height,
            ),
            offset: (lifted.pose.offset.x / scale, lifted.pose.offset.y / scale),
        };
        let posed = pose != self.pose;
        self.pose = pose;
        let to_device = Affine::translate((-x * scale, -y * scale));
        self.scene.reset();
        self.scene.append(&lifted.scene, Some(to_device));
        let size = self.frames.size();
        let key = TargetKey {
            width: size.0,
            height: size.1,
            to_device,
            base_color: TRANSPARENT,
            generation,
        };
        let parts = lifted.parts.as_ref();
        let damage = match self.retained.repaint(&self.scene, parts, key) {
            Repaint::Regions(changed) if changed.is_empty() => return posed,
            Repaint::Regions(changed) => Some(changed),
            Repaint::Full(_) => None,
        };
        self.retained.presented(&self.scene, parts, key);
        self.frames.present(&self.scene, damage.as_deref());
        true
    }
}

/// Where `bounds` (logical) stands in whole pixels inside a tree of `size`: `None` when nothing of
/// it does.
fn whole_pixels(bounds: vello::kurbo::Rect, size: (u32, u32)) -> Option<((i32, i32), (u32, u32))> {
    let inside = bounds.expand().intersect(vello::kurbo::Rect::new(
        0.0,
        0.0,
        f64::from(size.0),
        f64::from(size.1),
    ));
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "whole pixels inside a surface on a screen"
    )]
    let rect = (
        (inside.x0 as i32, inside.y0 as i32),
        (inside.width() as u32, inside.height() as u32),
    );
    (rect.1.0 > 0 && rect.1.1 > 0).then_some(rect)
}

/// A tree is drawn on one side of the windows, except for a desktop that
/// lifts its banner cards above them while the rest stays behind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowOrder {
    Above,
    Below,
    BannersAbove,
}

/// One widget tree shown on a rectangle of the desktop.
pub struct WidgetSurface {
    host: Driver,
    placement: Placement,
    frames: Frames,
    /// Why the next frame repaints the surface whole: the target holds pixels of a frame other
    /// than the last one drawn (a new size, its material), so the damage the frames before took
    /// describes nothing of it.
    whole: Option<&'static str>,
    /// The parts the compositor poses, below the rest of the tree.
    lifted: Vec<LiftedLayer>,
    /// Moves whenever the layer may show pixels of another frame entirely.
    generation: u64,
    order: WindowOrder,
    /// Set by the tree while keys should come to it rather than to the
    /// focused window (an open menu or field).
    keyboard: Option<Rc<dyn Fn() -> bool>>,
    /// What the surface's owner answers for [`ShellSurface::wants_keyboard`], when this tree is
    /// one surface of an owner that decides (a part view): [`Self::hold_keyboard`] says it.
    held: Option<bool>,
    /// The modifiers the tree last heard of.
    modifiers: ModifiersState,
    /// The tree covers the outputs' bounding box, following them.
    covers: bool,
    /// The regions the tree drew translucent material in last frame, in its
    /// physical pixels: bounds, blur deviation, texel size.
    backdrops: Vec<(vello::kurbo::Rect, f64, (u32, u32))>,
    /// The blurred backdrops the compositor made, by region.
    provided: Vec<Option<ui::peniko::ImageData>>,
    /// What the next frame is for, if the tree owes one.
    owed: Owed,
    /// Moves with every frame the tree drew and every action run on it: what
    /// it publishes changes only with those, so a reader of its resources
    /// reads them again only when this moved.
    revision: u64,
    /// The wells the tree's places report to as it lays them out: shared
    /// with the window policy placing the windows they stand for
    /// ([`crate::platform::surfaces::WellPolicy`]).
    wells: Option<ui::widget::Wells>,
    /// The previews the tree's views report to as it lays them out: shared
    /// with what names the windows it pictures to the compositor.
    previews: Option<tilo_ui_window_widgets::Previews>,
    /// Where the windows the tree draws itself hand what they drew: shared with what renders
    /// their pictures.
    drawn: Option<tilo_ui_window_widgets::DrawnWindows>,
    /// The controls the last frame this tree drew showed: what the session lists while the tree
    /// holds a change no frame drew.
    drawn_controls: Option<Vec<ui::window_targets::WindowControl>>,
    /// What an assistive technology knows the tree's window by.
    name: Option<String>,
    /// Something outside the tree asked for its next pass without holding the
    /// host to ask (a command queued on the shell's handle): the frame that
    /// answers it.
    asked: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The toolkit's drag bus as the tree last ran with it ([`ui::widget::drag_bus::revision`]):
    /// a drag that moved since, with no input of this tree's, asks for its next pass too.
    drag_seen: u64,
    /// The display's grid: what the tree moves through is drawn once per
    /// display frame, so the screens show as many frames as they run at.
    cadence: Cadence,
    /// A finger on the tree reaches it as a finger, not as the pointer ([`Self::with_fingers`]).
    fingers: bool,
    /// The frame schedule the tree was last asked for, while nothing changed it: a turn reads
    /// what the tree asks of its next frame several times (whether it wants one, when one is
    /// due), and each answer walks the whole tree. Anything that changes the tree forgets it.
    schedule: std::cell::Cell<Option<ui::headless::FrameSchedule>>,
}

impl WidgetSurface {
    /// Show `root` at `placement`, above the windows or (`below`) under
    /// them. Nothing is drawn before the first
    /// [`ShellSurface::prepare_frame`].
    ///
    /// # Panics
    /// Never: the placement's scale is a positive output scale.
    #[must_use]
    pub fn new(root: Box<dyn tilo_ui_base::Widget>, placement: Placement, below: bool) -> Self {
        let mut host = Driver::new_with_controlled_inputs(
            ui::state::State::new(),
            root,
            placement.size,
            tilo_ui_base::Theme::dark(),
            tilo_ui_base::TextRenderer::new(),
            tilo_ui_base::permissions::MemberId::person(String::new()),
        );
        // This host presents on its own frame clock, the compositor's, as a
        // browser page does on animation frames: a word typed, a drag or a
        // wheel arrives faster than frames, so the key down, the text and the
        // key up of one keystroke reach the tree's next frame instead of
        // three of their own. Each event still reaches the widgets at once,
        // against the layout the person saw.
        host.set_coalesce_input_frames(true);
        // What only fades, grows or moves is posed by the compositor rather than drawn again.
        host.lift_parts(true);
        // The frames are presented over the pixels of the last one ([`Frames`]): a frame draws
        // what it changed alone, and the target is repainted where it changed. A frame whose
        // draws the damage parts record cannot be drawn for its damage, so nothing here asks
        // for them.
        host.draws_only_damage(true);
        let _ = host.set_input_scale(placement.scale);
        // A surface the session draws starts without the keyboard: a window of its own starts
        // focused, but the compositor decides which of these is over the desktop, and it says so
        // on the first frame ([`ShellSurface::wants_keyboard`]). Starting held would make that
        // first answer no change, and the app behind the surface would never hear it had taken
        // the keyboard: a field the view focused on arrival would hold no key.
        host.set_keyboard_held(false);
        let size = placement.physical_size();
        Self {
            host,
            placement,
            frames: Frames::new(size),
            whole: Some("a target nothing was drawn on"),
            lifted: Vec::new(),
            generation: 0,
            order: if below {
                WindowOrder::Below
            } else {
                WindowOrder::Above
            },
            keyboard: None,
            held: None,
            backdrops: Vec::new(),
            provided: Vec::new(),
            modifiers: ModifiersState::empty(),
            covers: false,
            owed: Owed::Frame,
            revision: 0,
            wells: None,
            previews: None,
            drawn: None,
            drawn_controls: None,
            name: None,
            asked: std::sync::Arc::default(),
            drag_seen: ui::widget::drag_bus::revision(),
            cadence: Cadence::new(),
            fingers: false,
            schedule: std::cell::Cell::new(None),
        }
    }

    /// What the tree asks of its next frame, asked at most once until something changes it: the
    /// asks of one turn — whether it wants a frame, whether the display's grid is early, when its
    /// next frame is due — read one schedule rather than walking the whole tree for each.
    fn schedule(&self) -> ui::headless::FrameSchedule {
        if let Some(schedule) = self.schedule.get() {
            return schedule;
        }
        let schedule = self.host.frame_schedule();
        self.schedule.set(Some(schedule));
        schedule
    }

    /// Forget the schedule read before: the tree changed, so what it asks may have.
    fn forget_schedule(&self) {
        self.schedule.set(None);
    }

    /// The flag something outside the tree sets to ask for its next pass: what
    /// wakes the host holding a shell another surface commands, without holding
    /// the host to ask.
    #[must_use]
    pub fn asking(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        std::sync::Arc::clone(&self.asked)
    }

    /// Report the wells of a tree's places ([`ui::widget::WindowWell`]) to
    /// `wells` as it lays them out: the same handle the window policy
    /// placing the windows they stand for reads.
    pub fn install_wells(&mut self, wells: Option<ui::widget::Wells>) {
        self.wells = wells;
    }

    /// The offsets the person's wheel or fingers asked of a scroll bound to this tree's host pan,
    /// oldest first, leaving the queue empty: what the host presents as the pan it owns.
    pub fn take_pan_asks(&mut self) -> Vec<f64> {
        let mut asked = Vec::new();
        self.host.change_root(|root| {
            if let Some(window) = root
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<tilo_app_window::AppWindow>())
            {
                asked = window.take_pan_asks();
            }
            false
        });
        asked
    }

    /// Report the previews of a tree's windows ([`tilo_ui_window_widgets::WindowPreview`])
    /// to `previews` as it lays them out: the same handle the pictures the
    /// host hands the compositor are read from.
    pub fn install_previews(&mut self, previews: Option<tilo_ui_window_widgets::Previews>) {
        self.previews = previews;
    }

    /// Hand what each window the tree draws itself ([`tilo_ui_window_widgets::DrawnWindow`])
    /// draws to `drawn`: the same handle its pictures are rendered from.
    pub fn install_drawn(&mut self, drawn: Option<tilo_ui_window_widgets::DrawnWindows>) {
        self.drawn = drawn;
    }

    /// What the tree shows as a host that writes it as semantic HTML reads it
    /// ([`ui::composition`]): each widget an element, what it shows of its own,
    /// and where its children stand.
    #[must_use]
    pub fn composition(&self) -> ui::composition::Composition {
        self.host.composition()
    }

    /// The scene the last drawn frame encoded: the surface's own pixels before any host
    /// draws them, which a display with no working GPU replays on the CPU
    /// (`tilo_cpu_raster`).
    #[must_use]
    pub fn scene(&self) -> &vello::Scene {
        self.host.scene()
    }

    /// Lay the tree out with the wells and the previews in effect, as `work`
    /// runs it: a placement made then reports to them, so a policy reading
    /// them in the same frame sees the windows where the tree just laid them
    /// out. What `work` draws, it draws over this tree's own backdrops.
    fn with_reports<T>(&mut self, work: impl FnOnce(&mut Driver) -> T) -> T {
        // What `work` lays out or draws changes the tree, so what it asked of its next frame
        // before is no answer to what it asks now.
        self.forget_schedule();
        let _placed = self.placed();
        let (x, y) = self.placement.origin;
        let _wells = self
            .wells
            .as_ref()
            .map(|wells| wells.at(vello::kurbo::Vec2::new(f64::from(x), f64::from(y))))
            .map(ui::widget::window_well::install);
        let _previews = self
            .previews
            .clone()
            .map(tilo_ui_window_widgets::window_preview::install);
        let _drawn = self
            .drawn
            .clone()
            .map(tilo_ui_window_widgets::drawn_window::install);
        // Translucent material records what lies below it; the compositor
        // blurs that and hands it back (`set_backdrops`). The images are
        // this tree's, and the toolkit holds one tree's at a time: every
        // pass that may draw provides them first, a layout asked for
        // between frames as much as a frame. A pass that drew without them
        // drew its material over the stand-in, and kept it: the compositor
        // hands a backdrop over again only when what lies below changes.
        tilo_ui_base::part_paint::backdrop::provide_backdrops(
            self.provided
                .iter()
                .enumerate()
                .filter_map(|(slot, image)| Some((slot, image.clone()?)))
                .collect(),
        );
        // An incoming view patch or input can draw a complete frame before the
        // compositor's next poll. All three paths must lift the same cards.
        if self.order == WindowOrder::BannersAbove {
            tilo_ui_base::lift::with_banners_over_windows(|| work(&mut self.host))
        } else {
            work(&mut self.host)
        }
    }

    /// A shell raised over the windows draws its banners in their ordinary order,
    /// behind its own menus. Only a shell under the windows needs to lift them.
    pub(crate) fn lift_banners(&mut self, lift: bool) {
        if self.below_windows() {
            self.order = if lift {
                WindowOrder::BannersAbove
            } else {
                WindowOrder::Below
            };
        }
    }

    /// Cover every output, following them as they come and go: chrome
    /// over the whole desktop.
    #[must_use]
    pub const fn covering_outputs(mut self) -> Self {
        self.covers = true;
        self
    }

    /// Name the tree's window for assistive technology: what a screen reader
    /// says the person reached.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Tell the tree whether the surface drawing it holds the keyboard, as its owner answers
    /// ([`ShellSurface::wants_keyboard`]): a part view is one surface of the session's, and it,
    /// never the tree, knows whether the compositor gave that surface the keys. What the tree
    /// draws and what the app behind it hears of the focus follow the answer.
    pub fn hold_keyboard(&mut self, held: bool) {
        self.held = Some(held);
    }

    /// Read the surface's accessibility tree under `role` rather than a window's: a screen's
    /// surface ([`tilo_ui_base::accesskit_bridge::SCREEN_ROLE`]), which fills a display with no
    /// app-window frame.
    #[must_use]
    pub fn with_root_role(mut self, role: ui::accesskit::Role) -> Self {
        self.host.set_root_role(role);
        self
    }

    /// Take keys from the focused window while `wants` holds: the tree
    /// sets it while a menu or field of its own is open.
    #[must_use]
    pub fn with_keyboard(mut self, wants: Rc<dyn Fn() -> bool>) -> Self {
        self.keyboard = Some(wants);
        self
    }

    /// Take a finger as a finger of its own wherever the tree draws, rather than as the
    /// pointer's press: a tree that tells two thumbs apart (the on-screen keyboard's keys).
    #[must_use]
    pub fn with_fingers(mut self) -> Self {
        self.fingers = true;
        self
    }

    /// The toolkit's host of the widget tree, to drive it directly.
    pub fn host_mut(&mut self) -> &mut Driver {
        self.forget_schedule();
        &mut self.host
    }

    /// The toolkit's host of the widget tree, to read what it says of itself without
    /// changing it.
    #[must_use]
    pub const fn host(&self) -> &Driver {
        &self.host
    }

    /// Where the control assistive technology names `name` stands, in the desktop's logical
    /// layout `(x, y, width, height)`: what a test or a tool presses it by.
    ///
    /// A name may also be a line of text: a question names the action it asks about above the
    /// answer that runs it, and the two say the same words. Pressing by that name is pressing
    /// the control, so the pressable node is the one answered where there is one.
    pub fn control_bounds(&mut self, name: &str) -> Option<(f64, f64, f64, f64)> {
        let named: Vec<ui::accesskit::Node> = self
            .host
            .a11y_nodes_named(name)
            .into_iter()
            .filter_map(|id| self.host.a11y_node(id))
            .collect();
        let node = named
            .iter()
            .find(|node| ui::a11y::pressable_role(node.role()))
            .or_else(|| named.first())?;
        let rect = node.bounds()?;
        let (ox, oy) = self.placement.origin;
        Some((
            f64::from(ox) + rect.x0,
            f64::from(oy) + rect.y0,
            rect.width(),
            rect.height(),
        ))
    }

    /// Where the bar of the window frame named `name` stands, in the desktop's logical layout
    /// `(x, y, width, height)`: a gesture carrying the strip under that window aims there, and
    /// finds it from the tree the layout placed, without building the accessibility tree.
    pub fn bar_bounds(&mut self, name: &str) -> Option<(f64, f64, f64, f64)> {
        let rect = self.host.window_bar(name)?;
        let (ox, oy) = self.placement.origin;
        Some((
            f64::from(ox) + rect.x0,
            f64::from(oy) + rect.y0,
            rect.width(),
            rect.height(),
        ))
    }

    /// Where what the tree publishes stands: it may have changed only when
    /// this moved since it was last read.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the tree has a frame to draw by what a live host draws for: input, a new
    /// placement or layout ([`Self::relayout`]), queued work (a wake, an invocation), a motion
    /// or a deadline that came due. A widget reporting itself dirty is not a reason on its own:
    /// leaves report so by default (a text field always does), so a host that drew for it would
    /// draw every frame while one is shown. A tree fed only through these (a tilolang view's
    /// patches arrive as a relayout) asks this before [`ShellSurface::prepare_frame`].
    pub fn wants_frame(&mut self) -> bool {
        if self.owed != Owed::Nothing || self.asked() {
            return true;
        }
        let schedule = self.schedule();
        schedule.queued_work
            || self
                .deadline_of(&schedule)
                .is_some_and(|deadline| deadline <= Instant::now())
    }

    /// When the tree's next frame is due by `schedule`: at the display's next frame while it
    /// moves, else at the soonest deadline it set.
    fn deadline_of(&self, schedule: &ui::headless::FrameSchedule) -> Option<Instant> {
        if schedule.needs_animation_frame {
            return Some(self.cadence.due(Instant::now()));
        }
        schedule.next_wake_deadline
    }

    /// Where the tree is shown.
    pub const fn placement(&self) -> Placement {
        self.placement
    }

    /// A frame is owed for what just moved, unless the tree already owes one
    /// of its material: that frame draws what moved as well.
    pub(crate) fn owe(&mut self) {
        self.forget_schedule();
        if self.owed == Owed::Nothing {
            self.owed = Owed::Frame;
        }
    }

    /// Show the tree on another rectangle or at another scale.
    pub fn set_placement(&mut self, placement: Placement) {
        if placement == self.placement {
            return;
        }
        let before = std::mem::replace(&mut self.placement, placement);
        // The tree lays itself out for its new rectangle where that rectangle stands, so its
        // wells report where they are now.
        if placement.size != before.size {
            let _ = self.with_reports(|host| host.resize(placement.size));
        }
        let _ = self.with_reports(|host| host.set_input_scale(placement.scale));
        let size = placement.physical_size();
        if size != before.physical_size() {
            self.frames.resize(size);
            // What the tree drew for the old size says nothing of this one: the next frame
            // draws whole, and the target is repainted all of it.
            self.generation = self.generation.wrapping_add(1);
            self.whole = Some("another size");
        }
        self.owe();
    }

    /// The theme the tree is drawn with.
    #[must_use]
    pub fn theme(&self) -> &tilo_ui_base::Theme {
        self.host.theme()
    }

    /// Draw the tree with `theme`: the person's palette, tokens and fonts,
    /// as the session's presentation settings hand them to every surface.
    pub fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        // The frame that takes the theme up lays the tree out afresh: its wells report where
        // they stand, or the windows they hold would leave the screen until the next pass.
        self.with_reports(|host| host.set_theme(theme));
        self.owe();
    }

    /// Lay the tree out and draw it now, whether or not a frame is due:
    /// what a caller reading its layout needs first.
    pub fn relayout(&mut self) {
        // The caller changed the tree past the framework, which marked no widget dirty: no damage
        // says where it changed, so the frame is drawn again whole.
        self.host.repaint_whole();
        self.with_reports(ui::headless::Driver::relayout);
        self.owe();
    }

    /// Lay out and draw what the tree's own updates changed, now: the widgets a patch reached say
    /// they are dirty, and only those are laid out and drawn again. Unlike [`Self::relayout`] it
    /// syncs no widget and runs no component pass that nothing asked for.
    pub fn draw_changes(&mut self) {
        if self.with_reports(|host| host.poll_frame().unwrap_or(false)) {
            self.owe();
        }
    }

    /// A rectangle of the tree's own logical pixels, as the desktop's
    /// logical `(x, y, w, h)`: the tree lays itself out in logical pixels
    /// whatever scale it is drawn at, so only where the surface stands is
    /// added. Dividing by the display's scale as well would halve every
    /// control on a 2 display, and a press at its centre would land past it.
    /// Whether `rect`, in the tree's own coordinates, stands on the screen the tree covers.
    fn on_screen(&self, rect: vello::kurbo::Rect) -> bool {
        let (width, height) = self.placement.size;
        rect.area() > 0.0
            && !rect
                .intersect(vello::kurbo::Rect::new(
                    0.0,
                    0.0,
                    f64::from(width),
                    f64::from(height),
                ))
                .is_zero_area()
    }

    fn logical(&self, rect: vello::kurbo::Rect) -> (f64, f64, f64, f64) {
        let (ox, oy) = self.placement.origin;
        (
            f64::from(ox) + rect.x0,
            f64::from(oy) + rect.y0,
            rect.width(),
            rect.height(),
        )
    }

    /// A logical point of the desktop in the tree's physical pixels.
    fn local(&self, x: f64, y: f64) -> (f64, f64) {
        let (ox, oy) = self.placement.origin;
        (
            (x - f64::from(ox)) * self.placement.scale,
            (y - f64::from(oy)) * self.placement.scale,
        )
    }

    /// The same clipped, transformed cards that left the shell's last frame.
    /// Their shadows let a press through to the window underneath.
    pub(crate) fn banner_at(&self, x: f64, y: f64) -> bool {
        let point = self.local(x, y);
        // The compositor clips the layer to this output. The edge of an arriving
        // banner outside it cannot take a point on a neighbouring display.
        let (width, height) = self.frames.size();
        if !(0.0..f64::from(width)).contains(&point.0)
            || !(0.0..f64::from(height)).contains(&point.1)
        {
            return false;
        }
        self.host.lifted().iter().any(|layer| {
            layer.pose.opacity > 0.0 && layer.pointer.is_some_and(|rect| rect.contains(point))
        })
    }

    /// Give the keyboard up: no widget of the tree holds it. What a host asks
    /// of a field it drew when the person went elsewhere (a press in another
    /// surface, a window brought forward), so the field stops taking keys.
    pub fn clear_focus(&mut self) {
        self.with_reports(Driver::clear_focus);
        self.owe();
    }

    /// Whether a control of the tree has the keyboard and answers it: a field the person put the
    /// caret in, a canvas their press put it in so the arrow keys pan it, or a drag of its own in
    /// flight (a panel taken by its header), which Escape calls off. What a part of the shell asks
    /// before taking the keys from the window in front.
    pub fn takes_keys(&self) -> bool {
        self.host.focused().is_some() || self.host.root_widget().wants_pointer_capture()
    }

    /// Whether something outside the tree asked for its next pass: the flag [`Self::asking`]
    /// hands out, or a drag on the toolkit's drag bus that moved since the tree last ran, which
    /// the drop targets it shows read.
    fn asked(&self) -> bool {
        self.asked.load(std::sync::atomic::Ordering::Acquire)
            || ui::widget::drag_bus::revision() != self.drag_seen
    }

    /// [`Self::asked`], answered by the pass about to run. What asked is outside the tree, so the
    /// tree's app is woken for it, as a window hands its app a wake: the pass then syncs and
    /// updates, taking up what changed, rather than drawing what the tree last read.
    fn take_asked(&mut self) -> bool {
        let drag = ui::widget::drag_bus::revision();
        let moved = std::mem::replace(&mut self.drag_seen, drag) != drag;
        let asked = self.asked.swap(false, std::sync::atomic::Ordering::AcqRel) | moved;
        if asked {
            self.host.wake_handle().wake();
        }
        asked
    }

    /// Where the tree stands among the desktop's trees, while it runs: a drag on the toolkit's
    /// drag bus is in the desktop's logical pixels, and the tree sees it in its own.
    fn placed(&self) -> ui::widget::drag_bus::Placed {
        let (x, y) = self.placement.origin;
        ui::widget::drag_bus::placed_at(vello::kurbo::Point::new(f64::from(x), f64::from(y)))
    }

    /// Hand `event` to the tree, and say whether the tree took it: what a host of the tree
    /// answers a key its views left over with (a shell handing the focus to a window).
    fn input(&mut self, event: &WindowEvent) -> bool {
        // What a confirmation asks depends on the modifiers the person holds: the toolkit's one
        // rule skips a question Shift was held for, where Undo takes the action back.
        ui::widget::context_menu::note_input(event);
        // The input may lay the tree out (a frame it made due runs first), which reports its
        // wells like any other pass.
        let handled = self.with_reports(|host| host.send_handled(event));
        self.owe();
        handled
    }

    /// Hand `key` to the tree as a keyboard event, and say whether the tree took it. A host whose
    /// views are only one focus surface of its own answers the keys the tree left over (a shell's
    /// direction leaving its bar for a window).
    pub fn key_input(&mut self, key: &SurfaceKey) -> bool {
        let modifiers = key.modifiers.state();
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            self.input(&WindowEvent::ModifiersChanged(Modifiers::from(modifiers)));
        }
        self.input(&key_event(key))
    }

    /// Bring the lifted layers up to the parts the last frame lifted: a layer for each, posed as
    /// the part says, drawn again only where what it shows changed. Whether any of them shows
    /// anything other than it did.
    fn update_lifted(&mut self) -> bool {
        let scale = self.placement.scale;
        let size = self.placement.size;
        let mut kept = Vec::with_capacity(self.host.lifted().len());
        let mut changed = false;
        for lifted in self.host.lifted() {
            // The part's bounds are in the frame's device pixels; the layer is placed in the
            // logical ones the compositor poses it in.
            let bounds = Rect::new(
                lifted.bounds.x0 / scale,
                lifted.bounds.y0 / scale,
                lifted.bounds.x1 / scale,
                lifted.bounds.y1 / scale,
            );
            let Some(rect) = whole_pixels(bounds, size) else {
                continue;
            };
            let physical = Placement {
                origin: rect.0,
                size: rect.1,
                scale,
            }
            .physical_size();
            let found = self.lifted.iter().position(|layer| layer.key == lifted.key);
            let mut layer = if let Some(found) = found {
                self.lifted.swap_remove(found)
            } else {
                changed = true;
                LiftedLayer {
                    key: lifted.key,
                    shown: true,
                    rect,
                    pose: LayerPose::SETTLED,
                    frames: Frames::new(physical),
                    retained: RetainedFrames::default(),
                    scene: vello::Scene::new(),
                    over_windows: lifted.over_windows,
                }
            };
            layer.over_windows = lifted.over_windows;
            if layer.frames.size() != physical {
                layer.frames.resize(physical);
                layer.retained.forget();
            }
            changed |= layer.rect != rect || !layer.shown;
            layer.rect = rect;
            layer.shown = true;
            changed |= layer.update(lifted, scale, self.generation);
            kept.push(layer);
        }
        for gone in &mut self.lifted {
            changed |= std::mem::take(&mut gone.shown);
        }
        kept.append(&mut self.lifted);
        self.lifted = kept;
        changed
    }
}

impl tilo_session_core::surfaces::Published for WidgetSurface {
    fn resources(&mut self) -> Vec<ui::tilo_actions::ResourceSpec> {
        self.host.resources()
    }

    fn revision(&self) -> Option<u64> {
        Some(self.revision)
    }

    fn invoke(
        &mut self,
        address: &ui::tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<tilo_ui_base::host_operation::ResourceOperationStart, ui::tilo_actions::ApiError>
    {
        let started = self.with_reports(|host| {
            host.invoke_published(&address.resource, &address.action, arguments)
        });
        self.revision = self.revision.wrapping_add(1);
        self.owe();
        started
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        Some(self.host.a11y_tree_update_at(self.placement.scale))
    }

    fn a11y_name(&self) -> Option<String> {
        self.name.clone()
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        let acted = self.with_reports(|host| host.perform_a11y_action(target, action).is_ok());
        self.revision = self.revision.wrapping_add(1);
        self.owe();
        acted
    }

    fn wants_keyboard(&self) -> bool {
        ShellSurface::wants_keyboard(self)
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        self.host
            .a11y_nodes()
            .into_iter()
            .flat_map(|(_, node)| {
                // A live region is heard by what it says, which it carries
                // as its value: a confirmation has no name of its own. One
                // whose name is the same words is heard once.
                let words = if node.live().is_some() {
                    node.value()
                        .filter(|words| node.label() != Some(*words))
                        .map(str::to_owned)
                } else {
                    None
                };
                node.label().map(str::to_owned).into_iter().chain(words)
            })
            .filter(|words| !words.is_empty())
            .collect()
    }

    /// The tree's controls: the widgets addressed by a target (a place's
    /// switch, a tab's pill, an onboarding step) and the elements it names
    /// in its accessibility tree, each where it stands on the desktop, and
    /// by what it does where it does something the app publishes.
    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        type WindowControl = ui::window_targets::WindowControl;
        // A tree with a change no frame drew says nothing of what the person sees. An animation
        // in flight is no such change: the controls the last frame laid out are the ones it shows,
        // so a row a list takes in is listed with the frame that draws it.
        if self.host.app().holds_undrawn_change()
            && let Some(drawn) = &self.drawn_controls
        {
            return drawn.clone();
        }
        // The widgets addressed on purpose: a place's switch, a tab's pill, an onboarding step.
        // The structural path every laid-out widget has names no control a person reads.
        let mut named: Vec<(String, vello::kurbo::Rect)> =
            self.host.affordances().into_iter().collect();
        // The controls of an app the tree shows as its own (setup's steps),
        // by the ids the app names them with: the tree's targets stop at it.
        each_embedded_app(self.host.root_widget_mut(), &mut |app| {
            named.extend(app.named_controls());
        });
        let mut shown: Vec<WindowControl> = Vec::with_capacity(named.len());
        for (name, rect) in named {
            shown.push(WindowControl {
                name,
                identity: None,
                rect: self.logical(rect),
                shown: Some(self.logical(rect)),
                level: None,
                selected: false,
                pressable: true,
            });
        }
        for (_, node) in self.host.a11y_nodes() {
            // A hidden node stands nowhere the person can reach.
            if node.is_hidden() {
                continue;
            }
            // What the control does, as the window publishes it: the action it runs (or the field
            // it edits), read from the same `author_id` the app's own window hands the desktop.
            let identity = node
                .author_id()
                .map(str::trim)
                .filter(|identity| !identity.is_empty())
                .map(str::to_owned);
            // A control is known by its name, or — where it runs an app action and the toolkit
            // gives it no words of its own — by what it does.
            let name = node.label().map(str::to_owned);
            if name.is_none() && identity.is_none() {
                continue;
            }
            let Some(bounds) = node.bounds() else {
                continue;
            };
            shown.push(WindowControl {
                name: name.unwrap_or_default(),
                identity,
                rect: self.logical(vello::kurbo::Rect::new(
                    bounds.x0, bounds.y0, bounds.x1, bounds.y1,
                )),
                shown: Some(self.logical(vello::kurbo::Rect::new(
                    bounds.x0, bounds.y0, bounds.x1, bounds.y1,
                ))),
                level: node.level(),
                // A chosen strip segment (toggled) and a chosen swatch (selected) mean the same.
                selected: node.is_selected().unwrap_or(false)
                    || matches!(node.toggled(), Some(ui::accesskit::Toggled::True)),
                // A node that answers a press says so; a heading or a sentence answers
                // nothing.
                pressable: node.supports_action(ui::accesskit::Action::Click),
            });
        }
        // Two controls of one name — the sidebar toggle of each window, each window's "More
        // actions" — are each listed where they stand, as the API lists them; a control named
        // both by a target and by its node is listed once, and the node's answer wins.
        let mut unique: Vec<WindowControl> = Vec::with_capacity(shown.len());
        for control in shown {
            if let Some(seen) = unique
                .iter_mut()
                .find(|seen| seen.name == control.name && seen.rect == control.rect)
            {
                if seen.identity.is_none() && control.identity.is_some() {
                    *seen = control;
                }
                continue;
            }
            unique.push(control);
        }
        // What an embedded app was handed may have changed it.
        self.forget_schedule();
        self.drawn_controls = Some(unique.clone());
        unique
    }

    /// Act on the control that does `identity`, found in the tree by what it does and activated
    /// through the same assistive technology path a person's press takes.
    fn press_identity(
        &mut self,
        identity: &str,
        action: ui::window_targets::TargetAction,
        _by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        let verb = match action {
            ui::window_targets::TargetAction::Activate => tilo_ui_base::a11y::Action::Activate,
            ui::window_targets::TargetAction::ShowContextMenu => {
                tilo_ui_base::a11y::Action::ShowContextMenu
            }
        };
        let wanted = tilo_ui_base::accesskit_bridge::map_action(&verb);
        // Every node that says it runs this control's action: a control's box and the button
        // drawn in it say the same thing, so the press reaches the one that takes it.
        let nodes: Vec<_> = self
            .host
            .a11y_nodes()
            .into_iter()
            .filter(|(_, node)| !node.is_hidden() && node.author_id() == Some(identity))
            .collect();
        if nodes.is_empty() {
            return Err(format!("no control runs {identity}"));
        }
        let Some((node, _)) = nodes
            .iter()
            .find(|(_, described)| described.supports_action(wanted))
        else {
            return Err(format!(
                "the control that runs {identity} takes no {action:?}"
            ));
        };
        let node = *node;
        if tilo_session_core::surfaces::Published::a11y_action(self, node, &verb) {
            Ok(())
        } else {
            Err(format!(
                "the control that runs {identity} refused {action:?}"
            ))
        }
    }

    /// The name `controls` showed, pressed: a widget addressed by its own
    /// name or test id, else an element of the accessibility tree — a chip, a
    /// window bar's pill — activated as assistive technology activates it.
    fn press(&mut self, name: &str) -> Result<(), String> {
        if let Err(named) = self
            .with_reports(|host| host.perform_named(name, &tilo_ui_base::a11y::Action::Activate))
        {
            // A control of an app the tree shows as its own, by the id it
            // names it with, else an element of the accessibility tree.
            let mut pressed = false;
            each_embedded_app(self.host.root_widget_mut(), &mut |app| {
                pressed = pressed || app.press_named(name);
            });
            if !pressed {
                // The one the person sees, as `controls` lists it.
                let named_so: Vec<_> = self
                    .host
                    .a11y_nodes()
                    .into_iter()
                    .filter(|(_, node)| node.label() == Some(name))
                    .collect();
                let Some(node) = named_so
                    .iter()
                    .find(|(_, node)| {
                        node.bounds().is_some_and(|b| {
                            self.on_screen(vello::kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1))
                        })
                    })
                    .or_else(|| named_so.first())
                    .map(|(node, _)| *node)
                else {
                    // Nothing of that name stands on the layer: the tree's own refusal says so.
                    return Err(named);
                };
                self.with_reports(|host| {
                    host.perform_a11y_action(node, &tilo_ui_base::a11y::Action::Activate)
                })?;
            }
        }
        self.owe();
        Ok(())
    }

    /// The control `name` that stands inside `area`, pressed as assistive technology presses it:
    /// for a name more than one control goes by — each window's menu — the one the area holds.
    fn press_inside(&mut self, name: &str, area: (f64, f64, f64, f64)) -> Result<(), String> {
        let inside = |node: &ui::accesskit::Node| {
            node.bounds().is_some_and(|b| {
                let (x, y, w, h) = self.logical(vello::kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1));
                let (across, down) = (x + w / 2.0, y + h / 2.0);
                across >= area.0
                    && across <= area.0 + area.2
                    && down >= area.1
                    && down <= area.1 + area.3
            })
        };
        let node = self
            .host
            .a11y_nodes()
            .into_iter()
            .filter(|(_, node)| !node.is_hidden() && node.label() == Some(name))
            .find(|(_, node)| inside(node))
            .map(|(node, _)| node)
            .ok_or_else(|| format!("no control named {name} stands there"))?;
        self.with_reports(|host| {
            host.perform_a11y_action(node, &tilo_ui_base::a11y::Action::Activate)
        })?;
        self.owe();
        Ok(())
    }
}

impl ShellSurface for WidgetSurface {
    fn settle_name(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| "a widget surface".to_owned())
    }

    /// The lifted parts, posed, then the rest of the tree over them, then the parts that stand
    /// over the windows.
    fn layers(&self) -> Vec<SurfaceLayer> {
        let (ox, oy) = self.placement.origin;
        let side = |side: u32| i32::try_from(side).unwrap_or(i32::MAX);
        let lifted = |over: bool| {
            self.lifted
                .iter()
                .filter(move |layer| layer.shown && layer.over_windows == over)
                .map(move |layer| {
                    let ((x, y), (width, height)) = layer.rect;
                    SurfaceLayer {
                        location: (ox.saturating_add(x), oy.saturating_add(y)),
                        size: (side(width), side(height)),
                        frame: layer.frames.frame(),
                        pose: layer.pose,
                        over_windows: over,
                    }
                })
        };
        lifted(false)
            .chain(std::iter::once(SurfaceLayer {
                location: self.placement.origin,
                size: (side(self.placement.size.0), side(self.placement.size.1)),
                frame: self.frames.frame(),
                pose: LayerPose::SETTLED,
                over_windows: false,
            }))
            .chain(lifted(true))
            .collect()
    }

    fn withholds_captures(&self) -> bool {
        self.host.capture_protected()
    }

    fn below_windows(&self) -> bool {
        self.order != WindowOrder::Above
    }

    fn backdrops(&self) -> Vec<tilo_session_core::surface::BackdropRequest> {
        let (ox, oy) = self.placement.origin;
        let scale = self.placement.scale;
        self.backdrops
            .iter()
            .map(
                |(bounds, blur_px, texels)| tilo_session_core::surface::BackdropRequest {
                    rect: (
                        f64::from(ox) + bounds.x0 / scale,
                        f64::from(oy) + bounds.y0 / scale,
                        bounds.width() / scale,
                        bounds.height() / scale,
                    ),
                    texels: *texels,
                    blur: blur_px * f64::from(texels.0) / bounds.width().max(1.0),
                },
            )
            .collect()
    }

    fn set_backdrops(&mut self, images: Vec<Option<tilo_session_core::surface::BackdropImage>>) {
        self.provided.resize(images.len(), None);
        self.provided.truncate(images.len());
        let mut updated = false;
        for (slot, image) in images.into_iter().enumerate() {
            if let (Some(image), Some(provided)) = (image, self.provided.get_mut(slot)) {
                *provided = Some(ui::raster::rgba8_premultiplied(
                    image.rgba,
                    image.texels.0,
                    image.texels.1,
                ));
                self.owed = Owed::Material;
                // Its material is drawn again where it lies, not only where a widget changed:
                // the frame that takes the images draws whole.
                self.whole = Some("its material");
                updated = true;
            }
        }
        if updated {
            self.owe();
        }
    }

    fn accepts_pointer(&self, x: f64, y: f64) -> bool {
        let (lx, ly) = self.local(x, y);
        if lx < 0.0 || ly < 0.0 {
            return false;
        }
        if self.below_windows() {
            // The desktop under the windows takes the pointer wherever the
            // compositor offers it: there is nothing beneath it.
            let (width, height) = self.frames.size();
            return lx < f64::from(width) && ly < f64::from(height);
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a non-negative point inside a surface on a screen"
        )]
        let (px, py) = (lx as u32, ly as u32);
        let scale = self.placement.scale;
        let point = vello::kurbo::Point::new(lx / scale, ly / scale);
        self.frames.covers(px, py)
            // A modal's controls are available as soon as layout publishes them.
            // Keep presses inside it while the raster is still arriving.
            || self
                .host
                .root_widget()
                .modal_capture()
                .is_some_and(|bounds| bounds.contains(point))
            || self.lifted.iter().filter(|layer| layer.shown).any(|layer| {
                let ((x, y), _) = layer.rect;
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a point inside a surface on a screen"
                )]
                let at = |point: f64, from: i32| {
                    let local = point - f64::from(from) * scale;
                    (local >= 0.0).then_some(local as u32)
                };
                at(lx, x)
                    .zip(at(ly, y))
                    .is_some_and(|(px, py)| layer.frames.covers(px, py))
            })
    }

    fn pointer_motion(&mut self, x: f64, y: f64) {
        // A drag in flight belongs to the desktop, not to the tree it was lifted from: this tree,
        // under the pointer now, reads where it is and shows where it would land.
        ui::widget::drag_bus::carried_to(vello::kurbo::Point::new(x, y));
        let (lx, ly) = self.local(x, y);
        self.input(&WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(lx, ly),
        });
    }

    fn pointer_leave(&mut self) {
        self.input(&WindowEvent::CursorLeft {
            device_id: DeviceId::dummy(),
        });
    }

    fn pointer_button(&mut self, button: u32, pressed: bool) {
        self.input(&mouse_input(button, pressed));
        if !pressed {
            // A drag let go over a tree its source is not in is no widget of this tree's to end:
            // it is let go here, so whatever target of this tree holds the pointer takes it.
            ui::widget::drag_bus::let_go_here();
        }
    }

    fn takes_fingers(&self, x: f64, y: f64) -> bool {
        self.fingers && self.accepts_pointer(x, y)
    }

    fn finger(
        &mut self,
        slot: u32,
        phase: tilo_session_core::surface::FingerPhase,
        x: f64,
        y: f64,
    ) {
        use tilo_session_core::surface::FingerPhase;
        let (lx, ly) = self.local(x, y);
        let phase = match phase {
            FingerPhase::Down => winit::event::TouchPhase::Started,
            FingerPhase::Moved => winit::event::TouchPhase::Moved,
            FingerPhase::Up => winit::event::TouchPhase::Ended,
            FingerPhase::Cancelled => winit::event::TouchPhase::Cancelled,
        };
        self.with_reports(|host| host.send_touch(u64::from(slot), phase, lx, ly));
        self.owe();
    }

    fn pointer_modifiers(&mut self, held: tilo_session_core::surface::KeyModifiers) {
        let modifiers = held.state();
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            self.input(&WindowEvent::ModifiersChanged(Modifiers::from(modifiers)));
        }
    }

    fn pointer_axis(&mut self, scroll: Scroll) {
        self.input(&super::app_process::mouse_wheel(
            scroll,
            self.placement.scale,
        ));
    }

    fn outputs_changed(&mut self, outputs: &[tilo_session_core::surface::SurfaceOutput]) {
        if !self.covers {
            return;
        }
        let Some((x0, y0, x1, y1)) = outputs
            .iter()
            .map(|output| {
                let (x, y, w, h) = output.rect;
                (x, y, x.saturating_add(w), y.saturating_add(h))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        else {
            return;
        };
        let (Ok(width), Ok(height)) = (
            u32::try_from(x1.saturating_sub(x0)),
            u32::try_from(y1.saturating_sub(y0)),
        ) else {
            return;
        };
        // The scale of the output the surface stands on, so what it paints
        // has the pixels that output shows rather than being stretched over
        // them: a bar on a 2 display is drawn at 2.
        let scale = tilo_session_core::surface::SurfaceOutput::scale_at(
            outputs,
            (
                f64::from(x0) + f64::from(width) / 2.0,
                f64::from(y0) + f64::from(height) / 2.0,
            ),
        );
        self.set_placement(Placement {
            origin: (x0, y0),
            size: (width.max(1), height.max(1)),
            scale,
        });
    }

    fn wants_keyboard(&self) -> bool {
        // A palette the tree presents is over everything it draws, whatever
        // the tree's own state says: the palette takes the keys a person
        // types, not the window the tree stands under. Without this the
        // session's keys went to the window behind `tilo.host:search`'s
        // palette, and nothing reached its field.
        self.host.palette_shown() || self.keyboard.as_ref().is_some_and(|wants| wants())
    }

    fn key(&mut self, key: &SurfaceKey) {
        let _ = self.key_input(key);
    }

    /// The field the toolkit keeps the focus in, if it takes typing: an input
    /// method composes into it as into a client's field, its candidate window
    /// under the caret.
    fn text_input(&self) -> Option<SurfaceTextInput> {
        let field = self.host.ime_window()?;
        let (hint, purpose) = field.content.wayland();
        let (x, y, width, height) = self.logical(vello::kurbo::Rect::new(
            f64::from(field.x),
            f64::from(field.y),
            f64::from(field.x.saturating_add(field.width)),
            f64::from(field.y.saturating_add(field.height)),
        ));
        Some(SurfaceTextInput {
            hint,
            purpose,
            x,
            y,
            width,
            height,
        })
    }

    fn ime(&mut self, event: SurfaceIme) {
        self.input(&WindowEvent::Ime(ime_event(event)));
    }

    /// A frame is due now for a change it owes the compositor; what only
    /// moves is due on the display's grid, one frame per refresh; else the
    /// earliest deadline the tree sets.
    fn next_deadline(&self) -> Option<std::time::Instant> {
        if self.owed != Owed::Nothing || self.asked() {
            return Some(Instant::now());
        }
        self.deadline_of(&self.schedule())
    }

    fn set_frame_interval(&mut self, interval: Duration) {
        self.cadence.set_interval(interval);
    }

    fn phase(&self) -> &'static str {
        "a widget surface"
    }

    fn prepare_frame(&mut self) -> bool {
        // The tree draws carets only while this surface holds the keyboard: the same answer that
        // decides whether keys reach it ([`ShellSurface::wants_keyboard`]), from the owner that
        // decides it where one draws this tree ([`Self::hold_keyboard`]). A surface that just lost
        // or took the keyboard draws again, so the caret goes with it.
        let held = self.held.unwrap_or_else(|| self.wants_keyboard());
        if self.host.set_keyboard_held(held) {
            self.owe();
        }
        if self.take_asked() {
            // What asked for this pass is outside the tree and needs the tree
            // to have taken it: a widget that reads something the host holds
            // (the overlays the chrome draws, a model an action wrote) hears of
            // it in its update, which a redraw of what it last showed never
            // runs. The frame below then draws what the pass settled.
            self.with_reports(ui::headless::Driver::relayout);
            self.owe();
        }
        let now = Instant::now();
        // What only moves draws on the display's grid: a turn that comes
        // before the next display frame has nothing new to show, and drawing
        // it would put more frames on the screen than it runs at.
        if self.owed == Owed::Nothing
            && self.cadence.early(now)
            && self.schedule().needs_animation_frame
        {
            return false;
        }
        // The tree lays out with the wells in effect, so a placement made
        // now reports to them, and a policy reading them in the same frame
        // sees the windows where the tree just laid them out.
        // What was owed is consumed by this frame whether or not the tree drew anything of
        // its own.
        let owed = std::mem::take(&mut self.owed);
        // This turn takes the display frame whether or not it changes a pixel: an animation whose
        // frame came out the same waits for the next display frame too, rather than asking for
        // the next turn of the loop at once and keeping the loop busy until it ends.
        self.cadence.drawn(now);
        // The target's pixels are not the ones the frames before painted (a new size, its
        // material): this frame draws the whole tree again, and the target is repainted all of
        // it.
        if self.whole.take().is_some() {
            self.host.repaint_whole();
        }
        // A surface draws its material with the image it has when it draws:
        // new backdrops ask the tree for a frame of its own, even when
        // nothing else in it moved.
        let drew = if owed == Owed::Material {
            self.with_reports(ui::headless::Driver::relayout);
            true
        } else {
            self.with_reports(|host| host.poll_frame().unwrap_or(false))
        };
        // A view patch may already have drawn its frame in `draw_changes`. In that
        // case this poll finds a settled tree. Its pending scene still has to reach
        // the compositor, even if the person gives this surface no further input.
        let painted = self.host.take_painted_damage();
        if !drew && matches!(painted, ui::headless::Painted::Nothing) {
            return false;
        }
        self.revision = self.revision.wrapping_add(1);
        self.backdrops = self
            .host
            .backdrops()
            .regions
            .iter()
            .map(|region| (region.rect, region.blur_px, region.texels()))
            .collect();
        let lifted = self.update_lifted();
        // What the frame drew, where it changed: the host keeps the pixels it presented, so a
        // frame draws only its damage and the target is repainted where it changed
        // ([`ui::headless::Driver::draws_only_damage`]). A target that no frame met since the
        // last look, or one whose frame repainted the surface whole, is repainted all of.
        let size = self.frames.size();
        let mut damage = match painted {
            // Nothing of what it shows changed: there is nothing to draw.
            ui::headless::Painted::Nothing => return lifted,
            // A region of no area changes no pixel: a frame of an animation that moved nothing.
            ui::headless::Painted::Damage(changed)
                if changed.iter().all(vello::kurbo::Rect::is_zero_area) =>
            {
                return lifted;
            }
            ui::headless::Painted::Whole => None,
            ui::headless::Painted::Damage(changed) => Some(changed),
        };
        // A damage too large to paint alone is painted as the whole surface, which would clear
        // what this frame left out: the frame is drawn again, all of it.
        if damage.as_deref().is_some_and(|changed| {
            !tilo_ui_render::render_thread::renders_damage_alone(size.0, size.1, changed)
        }) {
            self.host.repaint_whole();
            self.with_reports(|host| host.poll_frame().unwrap_or(false));
            // The whole of it is presented here; the next frame starts from it.
            let _ = self.host.take_painted_damage();
            damage = None;
        }
        self.frames.present(self.host.scene(), damage.as_deref());
        true
    }
}

/// Hand `each` every app `widget`'s tree shows as its own ([`ui::app::EmbeddedApp`]).
fn each_embedded_app(
    widget: &mut dyn tilo_ui_base::Widget,
    each: &mut dyn FnMut(&mut ui::app::EmbeddedApp),
) {
    if let Some(app) = widget
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<ui::app::EmbeddedApp>())
    {
        each(app);
        return;
    }
    for child in widget.children_mut() {
        each_embedded_app(child, each);
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::arithmetic_side_effects,
        reason = "test fixtures"
    )]

    use super::Cadence;
    use std::time::{Duration, Instant};

    const FRAME: Duration = Duration::from_micros(16_667);

    #[test]
    fn a_frame_drawn_before_the_display_poll_is_presented_once_even_on_a_quiet_tree() {
        use super::{Placement, ShellSurface as _, WidgetSurface};

        let _settled = tilo_ui_base::motion::testing::settled();
        let mut surface = WidgetSurface::new(
            Box::new(ui::widget::WindowWell::new("7")),
            Placement {
                origin: (0, 0),
                size: (160, 100),
                scale: 1.0,
            },
            true,
        );
        assert!(surface.prepare_frame(), "the initial frame");
        // A shell turn may draw a change immediately, before the display is due.
        surface.set_theme(tilo_ui_base::Theme::light());
        let ready = surface.host().frames();
        assert!(!surface.host().frame_owed(), "no further change");
        assert!(
            surface.prepare_frame(),
            "the frame made on the turn must be submitted"
        );
        assert_eq!(
            surface.host().frames(),
            ready,
            "no second draw is necessary"
        );
        assert!(!surface.prepare_frame(), "the change was consumed");
    }

    #[test]
    fn a_tree_with_no_display_under_it_draws_every_turn() {
        let cadence = Cadence::new();
        let now = Instant::now();
        assert!(!cadence.early(now), "nothing paces a tree with no display");
        assert_eq!(cadence.due(now), now, "the first frame is due at once");
    }

    #[test]
    fn one_frame_is_due_per_display_frame() {
        let mut cadence = Cadence::new();
        cadence.set_interval(FRAME);
        let drawn = Instant::now();
        cadence.drawn(drawn);
        assert!(
            cadence.early(drawn + Duration::from_millis(1)),
            "a turn before the grid shows nothing new"
        );
        assert!(
            !cadence.early(drawn + FRAME),
            "the frame is due at the grid"
        );
        assert_eq!(cadence.due(drawn), drawn + FRAME);
    }

    #[test]
    fn a_frame_drawn_late_skips_the_deadlines_it_missed() {
        let mut cadence = Cadence::new();
        cadence.set_interval(FRAME);
        let drawn = Instant::now();
        cadence.drawn(drawn);
        // Three display frames later: the grid moves on from now, it does not
        // queue the two frames that went by.
        let late = drawn + FRAME * 3;
        cadence.drawn(late);
        assert_eq!(cadence.due(late), late + FRAME);
    }

    #[test]
    fn past_the_grid_a_frame_is_due_now() {
        let mut cadence = Cadence::new();
        cadence.set_interval(FRAME);
        let drawn = Instant::now();
        cadence.drawn(drawn);
        let idle = drawn + Duration::from_secs(5);
        assert!(!cadence.early(idle));
        assert_eq!(cadence.due(idle), idle);
    }
}
