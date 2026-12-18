//! The app's window-bar parts in a row of the window's own, outside a Tilo session. An
//! app declares its toolbar once, as parts in the window's bar
//! ([`crate::window_toolbar`]); in a Tilo session the shell draws them in the one bar
//! per window. A window whose own header row is its bar keeps its parts there, and the
//! row holds only the notice's card over the app.

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Point, Rect};
use winit::event::{ElementState, MouseButton, WindowEvent};

use crate::widget::tabs::{NEW_TAB_TARGET, TOOLBAR_ROW_HEIGHT};
use crate::widget::window_controls::{
    CONTROL_GAP, CONTROL_PX, ControlsState, WindowControl, WindowControls,
};
use crate::widget::window_toolbar_row::ToolbarRow;
use crate::{widget::WindowSearch, widget::WindowSearchRequest};
use tilo_ui::{history_api::HistoryControl, widget::InPlace};
use tilo_ui::{
    window_toolbar::SearchOpening, window_toolbar::ToolbarAction, window_toolbar::ToolbarEvent,
    window_toolbar::WindowToolbar,
};
use tilo_ui_base::tokens::MotionSource;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::widget::search_request::SearchRequest;

/// What a press on the window's own part of the bar asked of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Move,
    ToggleMaximize,
    Minimize,
    Close,
}

/// Within this, a second press on the bar's ground is a double press.
const DOUBLE_PRESS: std::time::Duration = std::time::Duration::from_millis(400);

const WINDOW: u64 = 0;

/// The window's History part, the row's own: a press runs the History API and never
/// reaches the app.
pub const HISTORY: &str = "tilo.window.history";

/// The app's parts with the window's History added to the row's menu.
pub(crate) fn with_history(
    mut toolbar: WindowToolbar,
    history: Option<HistoryControl>,
) -> WindowToolbar {
    if let Some(control) = history {
        let name = if control.is_open() {
            "host-history-hide"
        } else {
            "history-mode-title"
        };
        toolbar.actions.push(
            ToolbarAction::new(
                HISTORY,
                "history",
                tilo_ui_base::i18n::I18nManager::lookup_plain(name),
            )
            .on(control.is_open())
            .in_menu(),
        );
    }
    toolbar
}

/// The app a [`PartRow`] serves, as its host lends it.
pub trait PartRowHost {
    /// The app's widgets, where the window's search finds.
    fn search_root(&mut self) -> &mut dyn Widget;
    /// What the app offers the window's search in place.
    fn search_offer(&mut self) -> InPlace;
    /// Open the app's own search of everything it publishes, for an app with nothing to
    /// search in place.
    fn open_app_search(&mut self, request: SearchRequest);
    /// The search changed what the app shows: it lays out and is read again.
    fn search_drove(&mut self);
    /// Whether the window's search, rather than the app, takes the Find (or Find and
    /// Replace) chord now.
    fn takes_search(&mut self, opening: SearchOpening) -> bool;
    /// The window's History control, none while the app has no History.
    fn history_control(&self) -> Option<HistoryControl>;
    /// Run the window's History control on the app's History API.
    fn press_history(&mut self, control: HistoryControl);
    /// Hand the app what the person did in its parts, as the shell's bar hands it over.
    fn deliver(&mut self, event: ToolbarEvent);
    /// The parts ran something: the app syncs and lays out again.
    fn parts_acted(&mut self);
}

/// Where the row stands: across the top of a window `window` (logical) in size, inside
/// the host's frame `left`, `top` and `right`, for the app `app_name` (the open search
/// names it).
pub struct RowPlace<'a> {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub window: (f64, f64),
    pub app_name: &'a str,
}

/// What an event is read with: the window's scale, the keyboard's modifiers and the
/// platform's conventions.
pub struct RowInput<'a> {
    pub scale: f64,
    pub modifiers: &'a winit::event::Modifiers,
    pub platform: tilo_ui_base::platform::PlatformConventions,
}

/// The toolbar and the search are boxed: each is tens of kilobytes, and a row held by value put
/// both on the stack of every frame that built or moved it.
pub struct PartRow {
    row: Box<ToolbarRow>,
    shown: Option<(WindowToolbar, Rect)>,
    tree: TaffyTree<()>,
    node: Option<NodeId>,
    scratch: automerge::AutoCommit,
    pointer: Point,
    repaint: bool,
    painted_strip: Option<(Rect, f64)>,
    search: Box<WindowSearch>,
    controls: WindowControls,
    controls_state: ControlsState,
    control_lifts: [tilo_ui_base::motion::Feedback; 3],
    window_controls: bool,
    /// The window's controls stand in a row of the app's that holds the bar, not in this row:
    /// this row is hidden, and serves them alone ([`Self::hold_controls`]).
    held: bool,
    /// Where the bar's new-tab control stands when the app's row holds the bar: the row serves
    /// its press and its accessibility node there ([`Self::hold_new_tab`]).
    held_new_tab: Rect,
    /// The pointer rests on that control.
    new_tab_hovered: bool,
    /// The pointer pressed that control, and has not let go.
    new_tab_pressed: bool,
    window_actions: Vec<WindowAction>,
    last_ground_press: Option<tilo_process_services::time::Instant>,
    /// The row's parts were measured again under this frame's theme: the room they need changed
    /// without the window's frame changing, so the row is presented again from what it measured.
    measure_changed: bool,
}

/// The widest the notice strip stands, logical pixels: a line a person reads at a glance,
/// not a band across a wide window.
const NOTICE_STRIP_MAX_WIDTH: f64 = 480.0;

impl Default for PartRow {
    fn default() -> Self {
        Self::new()
    }
}

impl PartRow {
    pub fn new() -> Self {
        let mut tree = TaffyTree::new();
        let node = tree.new_leaf(taffy::Style::default()).ok();
        Self {
            row: Box::new(ToolbarRow::new()),
            shown: None,
            tree,
            node,
            scratch: automerge::AutoCommit::new(),
            pointer: Point::ORIGIN,
            repaint: false,
            painted_strip: None,
            search: Box::new(WindowSearch::new()),
            controls: WindowControls::default(),
            controls_state: ControlsState::default(),
            control_lifts: [
                tilo_ui_base::motion::Feedback::default(),
                tilo_ui_base::motion::Feedback::default(),
                tilo_ui_base::motion::Feedback::default(),
            ],
            window_controls: false,
            held: false,
            held_new_tab: Rect::ZERO,
            new_tab_hovered: false,
            new_tab_pressed: false,
            window_actions: Vec::new(),
            last_ground_press: None,
            measure_changed: false,
        }
    }

    /// The window's own controls stand in this row, at its trailing end, and its empty
    /// ground moves the window: a host whose window leaves its frame to the app turns
    /// this on.
    pub fn set_window_controls(&mut self, on: bool) {
        if self.window_controls == on {
            return;
        }
        self.window_controls = on;
        self.repaint = true;
        if let Some((_, rect)) = self.shown.as_ref() {
            let rect = *rect;
            let spare = self.place_controls(rect);
            self.row.lay_out(spare);
            self.place_search(rect, spare);
        }
    }

    /// Whether the window's controls stand in this row, or in the app's row holding the bar.
    pub fn shows_window_controls(&self) -> bool {
        self.window_controls && (self.shown.is_some() || self.held)
    }

    /// The window's own controls stand at `controls` in a row of the app's that holds the
    /// window's bar (none: they do not): while this row is hidden it presses, names and lifts
    /// them as it does its own, so the app's row needs no second copy of them.
    pub fn hold_controls(&mut self, controls: Option<WindowControls>) {
        if self.shown.is_some() {
            self.held = false;
            return;
        }
        let held = controls.is_some();
        let controls = controls.filter(|_| self.window_controls);
        let controls = controls.unwrap_or_default();
        if self.held != held || self.controls != controls {
            self.held = held;
            self.controls = controls;
            if !held {
                self.controls_state.hovered = None;
                self.controls_state.pressed = None;
            }
            self.repaint = true;
        }
    }

    /// The bar's new-tab control stands in a row of the app's that holds the bar: this row serves
    /// its press and its accessibility node there, whether or not the row also holds the window's
    /// own controls. None while the row itself holds the bar, which draws and serves its own.
    pub fn hold_new_tab(&mut self, rect: Rect) {
        if self.held_new_tab == rect {
            return;
        }
        self.held_new_tab = rect;
        if rect.area() <= 0.0 {
            self.new_tab_hovered = false;
            self.new_tab_pressed = false;
        }
        self.repaint = true;
    }

    /// Whether the pointer rests on the held new-tab control, as the row paints it.
    #[must_use]
    pub fn new_tab_hovered(&self) -> bool {
        self.new_tab_hovered
    }

    /// The held new-tab control's press, as the person makes it: a control of the bar the app's
    /// own row holds. Whether the row took the event.
    fn route_held_new_tab(&mut self, event: &WindowEvent) -> Option<(bool, bool)> {
        if self.held_new_tab.area() <= 0.0 {
            return None;
        }
        match event {
            WindowEvent::CursorMoved { .. } => {
                let over = self.held_new_tab.contains(self.pointer);
                if over == self.new_tab_hovered {
                    return over.then_some((false, false));
                }
                self.new_tab_hovered = over;
                self.repaint = true;
                over.then_some((false, true))
            }
            WindowEvent::CursorLeft { .. } => {
                if !self.new_tab_hovered && !self.new_tab_pressed {
                    return None;
                }
                self.new_tab_hovered = false;
                self.repaint = true;
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.held_new_tab.contains(self.pointer) => {
                self.new_tab_pressed = true;
                Some((true, true))
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } if self.new_tab_pressed => {
                self.new_tab_pressed = false;
                if self.held_new_tab.contains(self.pointer) {
                    // Another window of this app, right after this one: the shell's tab model in a
                    // session, another instance of the app where no shell hosts it.
                    tilo_ui::shell_tabs::open_beside(None, false);
                }
                Some((true, true))
            }
            _ => None,
        }
    }

    /// How the window's controls stand now: hovered, pressed and how far each has lifted.
    pub fn controls_state(&mut self, theme: &tilo_ui_base::theme::Theme) -> ControlsState {
        let now = tilo_ui_base::motion::frame_now();
        let motion = theme.motion();
        for (control, _) in self.controls.iter() {
            let on = self.controls_state.hovered == Some(control)
                || self.controls_state.pressed == Some(control);
            self.control_lifts[control.index()].set(on, motion, now);
        }
        ControlsState {
            lifts: [
                self.control_lifts[0].level(now),
                self.control_lifts[1].level(now),
                self.control_lifts[2].level(now),
            ],
            ..self.controls_state
        }
    }

    /// The window is maximized: its maximize control shows restore.
    pub fn set_maximized(&mut self, maximized: bool) {
        let resize = crate::widget::window_controls::Resize::of(maximized, false);
        if self.controls_state.resize != resize {
            self.controls_state.resize = resize;
            self.repaint = true;
        }
    }

    /// The window's self actions a press in this row asked for, oldest first: the host
    /// applies them to its window.
    pub fn take_window_actions(&mut self) -> Vec<WindowAction> {
        std::mem::take(&mut self.window_actions)
    }

    /// The row must be painted again in full.
    pub fn mark_repaint(&mut self) {
        self.repaint = true;
    }

    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// Keep the row current: shown at `place` (none: hidden), with the app's parts, its
    /// notice and the window's `history` control.
    pub fn refresh(
        &mut self,
        theme: &tilo_ui_base::theme::Theme,
        place: Option<RowPlace<'_>>,
        history: Option<HistoryControl>,
    ) -> f64 {
        let Some(place) = place else {
            if self.shown.take().is_some() {
                self.row.show(
                    WINDOW,
                    None,
                    theme.motion(),
                    tilo_ui_base::motion::frame_now(),
                );
                self.search.close(MotionSource::Pointer);
                self.search.place(Rect::ZERO, 0.0);
                self.repaint = true;
            }
            return 0.0;
        };
        let shown = tilo_ui::window_toolbar::shown().unwrap_or_default();
        let toolbar = with_history(shown, history);
        let (width, window_height) = place.window;
        let inset = f64::from(theme.tokens.spacing.s2);
        let rect = Rect::new(
            place.left + inset,
            place.top,
            (width - place.right - inset).max(place.left + inset),
            place.top + TOOLBAR_ROW_HEIGHT,
        );
        if self.shown.as_ref() != Some(&(toolbar.clone(), rect)) || self.measure_changed {
            // Present the row as the room it gets holds it: what the toolbar declares in the
            // row, the notice inline in the location's place, every action and view where it
            // was asked for. Only a row whose parts do not all fit folds to its compact
            // presentation, the notice in a strip under the row and one reaction pill, so a
            // window with room keeps its parts unfolded whatever its own width is.
            self.row.set_compact(false);
            self.row.show(
                WINDOW,
                Some(&toolbar),
                theme.motion(),
                tilo_ui_base::motion::frame_now(),
            );
            self.row
                .set_popup_area(Rect::new(0.0, 0.0, width, window_height));
            let spare = self.place_controls(rect);
            self.row.lay_out(spare);
            let _ = self.row.measure_views(theme);
            if self.row.folds() {
                self.row.set_compact(true);
                self.row.show(
                    WINDOW,
                    Some(&toolbar),
                    theme.motion(),
                    tilo_ui_base::motion::frame_now(),
                );
                self.row.lay_out(spare);
                let _ = self.row.measure_views(theme);
            }
            self.place_search(rect, spare);
            self.shown = Some((toolbar, rect));
            self.repaint = true;
        }
        self.place_notice(theme, rect, window_height);
        self.search.set_app_name(place.app_name);
        let measured = self.row.measure_views(theme);
        self.repaint |= measured;
        self.measure_changed = measured;
        TOOLBAR_ROW_HEIGHT
    }

    /// A merged header owns the title and actions. Its window still owns the
    /// notice strip, including its action buttons and accessibility targets.
    pub fn refresh_held_notice(&mut self, theme: &tilo_ui_base::theme::Theme, bounds: Rect) {
        // Keep the row mounted for the whole time the app holds the header,
        // including the last frame of a departing notice.
        let toolbar = tilo_ui::window_toolbar::WindowToolbar {
            notice: tilo_ui::window_toolbar::notice(),
            ..Default::default()
        };
        self.row.set_compact(true);
        self.row.show(
            WINDOW,
            Some(&toolbar),
            theme.motion(),
            tilo_ui_base::motion::frame_now(),
        );
        self.row.lay_out(Rect::ZERO);
        self.place_notice(theme, bounds, bounds.height());
    }

    fn place_notice(&mut self, theme: &tilo_ui_base::theme::Theme, rect: Rect, window_height: f64) {
        let pad = f64::from(theme.tokens.spacing.s3);
        // Leave a gutter outside the card as well as padding inside it.
        let across = (rect.width() - 4.0 * pad).clamp(0.0, NOTICE_STRIP_MAX_WIDTH);
        self.repaint |= self.row.measure_strip(theme, across, true);
        let across = self.row.fitted_strip_width().min(across);
        let strip = self.row.strip_height();
        let foot = rect.y0 + window_height - pad;
        let x0 = rect.center().x - across / 2.0;
        self.row.place_strip(if strip > 0.0 {
            Rect::new(x0, foot - strip, x0 + across, foot)
        } else {
            Rect::ZERO
        });
    }

    fn place_controls(&mut self, rect: Rect) -> Rect {
        self.controls = if self.window_controls {
            WindowControls::lay_out_own_window(rect)
        } else {
            WindowControls::default()
        };
        // The row's content stops an edge inset before the cap that ends it — the window's
        // controls' pill, or the bar's own cap where no controls stand before it.
        let limit = self.controls.content_limit(rect);
        search_area(rect, limit)
    }

    fn place_search(&mut self, rect: Rect, row: Rect) {
        let x0 = row.x1 + CONTROL_GAP;
        let y0 = rect.center().y - CONTROL_PX / 2.0;
        let location = self.row.parts().location;
        let reach = if location.area() > 0.0 {
            location.x0
        } else {
            row.x0
        };
        self.search.place_trailing(
            Rect::new(x0, y0, x0 + CONTROL_PX, y0 + CONTROL_PX),
            reach.min(x0),
            row.x0.min(x0),
        );
    }

    /// What the app asked of its bar: its Find (open the search), its Ctrl+L (edit the
    /// location).
    pub fn serve_app_requests(&mut self, host: &mut dyn PartRowHost) {
        if let Some(opening) = tilo_ui::window_toolbar::take_search_request() {
            self.open_search(host, MotionSource::Keyboard, opening);
        }
        if tilo_ui::window_toolbar::take_edit_request() && self.row.begin_edit() {
            self.repaint = true;
        }
    }

    /// Open the search in place on what the app offers, or give the open one the keyboard
    /// (for the replace chord, the replacement).
    pub fn open_search(
        &mut self,
        host: &mut dyn PartRowHost,
        source: MotionSource,
        opening: SearchOpening,
    ) {
        if self.search.is_open() {
            match opening {
                SearchOpening::Find => self.search.take_keyboard(),
                SearchOpening::Replace => self.search.focus_replacement(),
            }
        } else {
            let in_place = host.search_offer();
            if in_place == InPlace::Nothing {
                host.open_app_search(SearchRequest::this_app());
            } else {
                self.search.open_as(in_place, source, opening);
                self.drive_search(host);
            }
        }
        self.repaint = true;
    }

    fn serve_search(&mut self, host: &mut dyn PartRowHost) -> bool {
        let requests = self.search.take_requests();
        let acted = !requests.is_empty();
        for request in requests {
            match request {
                WindowSearchRequest::Open => {
                    self.open_search(host, MotionSource::Pointer, SearchOpening::Find);
                }
                WindowSearchRequest::Close => {
                    self.search.close(tilo_ui_base::motion::input_source())
                }
                WindowSearchRequest::Widen(_) => {
                    let query = self.search.query().to_owned();
                    self.search.close(tilo_ui_base::motion::input_source());
                    host.open_app_search(SearchRequest::this_app().with_query(query));
                }
            }
        }
        acted
    }

    /// Carry the search to the app's widgets, once a frame: what it found shows in the
    /// frame being built.
    pub fn drive_search(&mut self, host: &mut dyn PartRowHost) {
        if self.search.wants_drive() && self.search.drive(host.search_root()) {
            host.search_drove();
            self.repaint = true;
        }
    }

    fn search_visible(&self) -> bool {
        self.shown.is_some() || (self.held && self.search.anchor().area() > 0.0)
    }

    /// The input evidence of the window's search, beside the app's own: what the field
    /// holds and where the control stands, while the row shows.
    pub fn with_search_evidence(
        &self,
        snapshot: Option<serde_json::Value>,
    ) -> Option<serde_json::Value> {
        let mut snapshot = snapshot?;
        if self.search_visible()
            && let Some(fields) = snapshot.as_object_mut()
        {
            let anchor = self.search.anchor();
            fields.insert(
                "window_search".into(),
                serde_json::json!({
                    "open": self.search.is_open(),
                    "focused": self.search.has_keyboard(),
                    "text": self.search.query(),
                    "caret_byte": self.search.caret_byte(),
                    "rect": [anchor.x0, anchor.y0, anchor.x1, anchor.y1],
                }),
            );
        }
        Some(snapshot)
    }

    /// Whether the row changed since the last frame, which must then repaint the whole
    /// window rather than only the app's own damage.
    pub fn take_repaint(&mut self) -> bool {
        std::mem::take(&mut self.repaint)
    }

    /// Whether the row needs another frame: a menu arriving, the field's caret.
    pub fn needs_frame(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        let lifting = self.control_lifts.iter().any(|lift| lift.is_moving(now));
        (self.shown.is_some() && self.row.needs_animation_frame())
            || ((self.shown.is_some() || self.held)
                && (lifting || self.search.needs_animation_frame()))
            || self.row.strip_moving()
    }

    /// The band the row paints, from the host's frame at `left` to the window's end
    /// (zero: hidden).
    pub fn band(&self, left: f64, theme: &tilo_ui_base::theme::Theme) -> Rect {
        let Some((_, rect)) = self.shown.as_ref() else {
            return Rect::ZERO;
        };
        Rect::new(
            left,
            rect.y0,
            rect.x1 + f64::from(theme.tokens.spacing.s2),
            rect.y1,
        )
    }

    /// Paint the row from the host's frame at `left`: its band, its parts and the search,
    /// then their menus and the search's options over the app.
    pub fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>, left: f64) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        // The overlay paints outside the app's damage, even on a frame
        // where only the opacity changed or the strip disappeared.
        let strip = self
            .row
            .painted_strip_band()
            .map(|rect| (rect, self.row.strip_opacity()));
        self.repaint |= self.painted_strip != strip;
        self.painted_strip = strip;
        if self.shown.is_none() && strip.is_none() {
            return;
        }
        let band = self.band(left, theme);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            theme.tokens.colors.surfaces.content,
            None,
            &band,
        );
        // On a strip card the row and its controls take the ink that ground gives, the one a
        // disabled glyph is measured on, so every mark reads on the pill it stands on.
        let on = if strip.is_some() {
            theme.on_ground(theme.tokens.colors.surfaces.raised)
        } else {
            theme.clone()
        };
        self.row.paint(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text,
            &on,
            env.clone(),
        ));
        if self.shown.is_none() {
            return;
        }
        self.search.set_ground(theme.tokens.colors.surfaces.content);
        self.search.draw_child(scene, transform, text, &on, &env);
        let controls = self.controls;
        let state = self.controls_state(&on);
        controls.paint(scene, transform, &on, state);
        self.row.paint_popups(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text,
            theme,
            env.clone(),
        ));
        self.search
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
    }

    /// Hand `event` to the row when it is the row's: a pointer over a part, over one of
    /// its menus, or anything while its location is edited. Returns whether the row took
    /// it, and whether the window must draw again; what the person did reaches the app as
    /// the shell's bar delivers it.
    pub fn route(
        &mut self,
        host: &mut dyn PartRowHost,
        event: &WindowEvent,
        input: &RowInput<'_>,
    ) -> (bool, bool) {
        let Some(node) = self.node else {
            return (false, false);
        };
        if self.shown.is_none() && !self.held && self.held_new_tab.area() <= 0.0 {
            return (false, false);
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.pointer = Point::new(position.x / input.scale, position.y / input.scale);
        }

        let mut handled = false;
        let mut focus = None;
        // A result control can take focus without ending Find. Dismiss
        // Find before the document interprets Escape as Back, while leaving
        // the search field's options and any app dialog their own Escape.
        if let WindowEvent::KeyboardInput { event: key, .. } = event
            && key.state == ElementState::Pressed
            && key.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
            && self.search.is_open()
            && !self.search.has_keyboard()
            && host.search_root().modal_capture().is_none()
        {
            self.search.close(MotionSource::Keyboard);
            self.repaint = true;
            return (true, true);
        }
        if let Some(opening) = crate::widget::window_search::search_chord(
            event,
            input.modifiers.state(),
            input.platform,
        ) && !self.search.has_keyboard()
            && host.takes_search(opening)
        {
            self.open_search(host, MotionSource::Keyboard, opening);
            return (true, true);
        }
        let root = automerge::ROOT;
        let searched = {
            let mut ctx = tilo_ui_base::widget::EventCtx {
                scale_factor: input.scale,
                modifiers: input.modifiers,
                state: tilo_ui_base::widget::Edits::lend(&mut self.scratch),
                path: &root,
                handled: &mut handled,
                focus_target: &mut focus,
                node_id: node,
                taffy: &self.tree,
            };
            self.search.route(event, &mut ctx)
        };
        let mut redraw = false;
        if self.serve_search(host) || searched {
            self.repaint = true;
            redraw = true;
        }
        if searched {
            return (true, redraw);
        }
        // A merged header has the same search field as a separate toolbar.
        // Route it first so an expanded field owns the controls it covers.
        if self.shown.is_none() {
            if let Some(routed) = self.route_held_new_tab(event) {
                if routed.0 || routed.1 {
                    self.repaint = true;
                }
                return routed;
            }
            if self.row.strip_band().is_some() && self.route_parts(event, Rect::ZERO) {
                self.deliver_row_events(host);
                self.repaint = true;
                return (true, true);
            }
        }
        // The window's own controls and the bar's empty ground: a press on a control runs
        // it, one on the ground moves the window (a double press maximizes it), and the
        // app's parts never see either.
        if let Some((took, redraw)) = self.route_window_controls(event) {
            if took || redraw {
                self.repaint = true;
            }
            return (took, redraw);
        }
        let Some((_, rect)) = &self.shown else {
            return (false, redraw);
        };
        let rect = *rect;
        let mut ctx = tilo_ui_base::widget::EventCtx {
            scale_factor: input.scale,
            modifiers: input.modifiers,
            state: tilo_ui_base::widget::Edits::lend(&mut self.scratch),
            path: &root,
            handled: &mut handled,
            focus_target: &mut focus,
            node_id: node,
            taffy: &self.tree,
        };
        let took = if (self.row.popup_open() && self.row.popup_event(event, &mut ctx))
            || (self.row.is_editing()
                && (!matches!(
                    event,
                    WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
                ) || self.row.location_hit(self.pointer))
                && self.row.field_event(event, &mut ctx))
        {
            true
        } else {
            self.route_parts(event, rect)
        };
        let acted = self.deliver_row_events(host);
        if took || acted {
            self.repaint = true;
            redraw = true;
        }
        (took, redraw)
    }

    fn route_parts(&mut self, event: &WindowEvent, rect: Rect) -> bool {
        let over = rect.contains(self.pointer)
            || self
                .row
                .strip_band()
                .is_some_and(|band| band.contains(self.pointer));
        match event {
            WindowEvent::CursorMoved { .. } if over => {
                self.row.pointer_moved(self.pointer);
                true
            }
            WindowEvent::CursorMoved { .. } | WindowEvent::CursorLeft { .. } => {
                self.repaint |= self.row.pointer_left();
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let took = self.row.press(self.pointer, false);
                if !took && self.window_controls && rect.contains(self.pointer) {
                    self.press_bar_ground();
                }
                took
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => self.row.release(self.pointer),
            _ => false,
        }
    }

    /// A press on the bar's ground that no part took: the window moves, or a second press
    /// on it maximizes the window.
    fn press_bar_ground(&mut self) {
        let now = tilo_process_services::time::now();
        let double = self
            .last_ground_press
            .is_some_and(|last| now.duration_since(last) <= DOUBLE_PRESS);
        self.last_ground_press = Some(now);
        self.window_actions.push(if double {
            WindowAction::ToggleMaximize
        } else {
            WindowAction::Move
        });
    }

    fn route_window_controls(&mut self, event: &WindowEvent) -> Option<(bool, bool)> {
        if !self.window_controls {
            return None;
        }
        match event {
            WindowEvent::CursorMoved { .. } => {
                let hovered = self.controls.hit(self.pointer);
                if hovered == self.controls_state.hovered {
                    return self
                        .controls
                        .on_pill(self.pointer)
                        .then_some((false, false));
                }
                self.controls_state.hovered = hovered;
                if hovered.is_none() {
                    self.repaint = true;
                    return None;
                }
                let left = self.row.pointer_left();
                Some((false, left))
            }
            WindowEvent::CursorLeft { .. } => {
                if self.controls_state.hovered.is_none() && self.controls_state.pressed.is_none() {
                    return None;
                }
                self.controls_state.hovered = None;
                self.controls_state.pressed = None;
                self.repaint = true;
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(control) = self.controls.hit(self.pointer) {
                    self.controls_state.pressed = Some(control);
                    return Some((true, true));
                }
                if self.controls.on_pill(self.pointer) {
                    return Some((true, false));
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let pressed = self.controls_state.pressed.take()?;
                if self.controls.hit(self.pointer) == Some(pressed) {
                    self.window_actions.push(match pressed {
                        WindowControl::Minimize => WindowAction::Minimize,
                        WindowControl::Maximize => WindowAction::ToggleMaximize,
                        WindowControl::Close => WindowAction::Close,
                    });
                }
                Some((true, true))
            }
            _ => None,
        }
    }

    fn deliver_row_events(&mut self, host: &mut dyn PartRowHost) -> bool {
        let events = self.row.take_events();
        let drafts = self.row.take_drafts();
        let acted = !events.is_empty() || !drafts.is_empty();
        for (_, event) in events.into_iter().chain(drafts) {
            match event {
                ToolbarEvent::Action { id } if id == HISTORY => {
                    if let Some(control) = host.history_control() {
                        host.press_history(control);
                    }
                }
                event => host.deliver(event),
            }
        }
        if acted {
            host.parts_acted();
        }
        acted
    }

    /// The row's own toolbar row: where the notice it shows stands, as a driver reads its
    /// geometry.
    pub fn toolbar_row(&self) -> &ToolbarRow {
        &self.row
    }

    /// The row as assistive technology and automation reach it: the app's parts, the
    /// window's History in the row's menu, the search, and the window's own controls in
    /// their pill.
    pub fn accessibility(&self) -> Vec<tilo_ui_base::a11y::AccessNode> {
        let mut nodes = Vec::new();
        if self.shown.is_some() || self.row.strip_band().is_some() {
            nodes.extend(self.row.accessibility());
        }
        if self.search_visible() {
            nodes.extend(self.search.accessibility());
        } else if !self.held && self.held_new_tab.area() <= 0.0 {
            return nodes;
        }
        // The bar's new-tab control, where the app's own row holds the bar: named for what it
        // opens, never a bare glyph.
        if self.held_new_tab.area() > 0.0 {
            nodes.push(
                tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Button)
                    .with_name(crate::widget::new_tab_name())
                    .with_action_target(NEW_TAB_TARGET)
                    .with_bounds(self.held_new_tab)
                    .with_state(tilo_ui_base::a11y::AccessState {
                        focusable: true,
                        ..Default::default()
                    }),
            );
        }
        for (control, rect) in self.controls.iter() {
            nodes.push(
                tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Button)
                    .with_name(tilo_ui_base::i18n::I18nManager::lookup_plain(
                        control.name_key(self.controls_state.resize),
                    ))
                    .with_action_target(control.target())
                    .with_bounds(rect)
                    .with_state(tilo_ui_base::a11y::AccessState {
                        focusable: true,
                        ..Default::default()
                    }),
            );
        }
        nodes
    }

    /// Perform `action` on the part of the row `target` names (a `window-toolbar-*` part,
    /// a `window-search-*` part, or one of the window's own controls), as assistive
    /// technology and automation do; what it runs reaches the app as a press does, and a
    /// control's press reaches the host as the window's own.
    pub fn perform(
        &mut self,
        host: &mut dyn PartRowHost,
        target: &str,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        if self.shown.is_none() && !self.held && self.held_new_tab.area() <= 0.0 {
            return false;
        }
        if self.held_new_tab.area() > 0.0 && target == NEW_TAB_TARGET {
            if !matches!(action, tilo_ui_base::a11y::Action::Activate) {
                return false;
            }
            tilo_ui::shell_tabs::open_beside(None, false);
            self.repaint = true;
            return true;
        }
        if let Some(control) = WindowControl::of_target(target) {
            if self.controls.iter().all(|(shown, _)| shown != control) {
                return false;
            }
            if !matches!(action, tilo_ui_base::a11y::Action::Activate) {
                return false;
            }
            self.window_actions.push(match control {
                WindowControl::Minimize => WindowAction::Minimize,
                WindowControl::Maximize => WindowAction::ToggleMaximize,
                WindowControl::Close => WindowAction::Close,
            });
            self.repaint = true;
            return true;
        }
        if self.search_visible() && target.starts_with("window-search-") {
            let root = automerge::ROOT;
            let handled = self.search.perform_semantic_action(
                target,
                action,
                &mut tilo_ui_base::widget::Edits::lend(&mut self.scratch),
                &root,
            );
            let served = self.serve_search(host);
            if handled || served {
                self.drive_search(host);
                self.repaint = true;
            }
            return handled;
        }
        if self.shown.is_none() && self.row.strip_band().is_none() {
            return false;
        }
        if !matches!(action, tilo_ui_base::a11y::Action::Activate) || !self.row.perform(target) {
            return false;
        }
        self.deliver_row_events(host);
        self.repaint = true;
        true
    }

    /// The row's search.
    pub fn search(&self) -> &WindowSearch {
        &self.search
    }

    /// The row's search, for a host to drive as the person would.
    pub fn search_mut(&mut self) -> &mut WindowSearch {
        &mut self.search
    }

    /// Lay the row out across `rect` without a host's frame, for a test.
    #[cfg(any(test, feature = "test-support"))]
    pub fn show(&mut self, rect: Rect) {
        let spare = self.place_controls(rect);
        self.row.lay_out(spare);
        self.place_search(rect, spare);
        self.shown = Some((WindowToolbar::default(), rect));
    }

    /// Type `text` into the open search, key by key, for a test.
    #[cfg(any(test, feature = "test-support"))]
    #[expect(
        clippy::expect_used,
        reason = "a test types only into a row that is laid out"
    )]
    pub fn type_into_search(&mut self, text: &str) {
        let node = self.node.expect("the row's event node");
        let modifiers = winit::event::Modifiers::default();
        let root = automerge::ROOT;
        for character in text.chars() {
            let key = winit::keyboard::Key::Character(character.to_string().into());
            let event = tilo_ui_base::synthetic_input::key_input(&key, ElementState::Pressed);
            let (mut handled, mut focus) = (false, None);
            let mut ctx = tilo_ui_base::widget::EventCtx {
                scale_factor: 1.0,
                modifiers: &modifiers,
                state: tilo_ui_base::widget::Edits::lend(&mut self.scratch),
                path: &root,
                handled: &mut handled,
                focus_target: &mut focus,
                node_id: node,
                taffy: &self.tree,
            };
            assert!(
                self.search.route(&event, &mut ctx),
                "the field takes the key"
            );
        }
    }
}

fn search_area(rect: Rect, limit: f64) -> Rect {
    Rect::new(
        rect.x0,
        rect.y0,
        (limit - CONTROL_PX - CONTROL_GAP).max(rect.x0),
        rect.y1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::theme::Theme;
    use tilo_ui_base::{platform::Platform, platform::PlatformConventions};
    use tilo_ui_controls::widget::Column;

    struct NoApp {
        root: Column,
    }

    impl NoApp {
        fn new() -> Self {
            Self {
                root: Column::new(),
            }
        }
    }

    impl PartRowHost for NoApp {
        fn search_root(&mut self) -> &mut dyn Widget {
            &mut self.root
        }

        fn search_offer(&mut self) -> InPlace {
            InPlace::Nothing
        }

        fn open_app_search(&mut self, _: SearchRequest) {}

        fn search_drove(&mut self) {}

        fn takes_search(&mut self, _: SearchOpening) -> bool {
            false
        }

        fn history_control(&self) -> Option<HistoryControl> {
            None
        }

        fn press_history(&mut self, _: HistoryControl) {}

        fn deliver(&mut self, _: ToolbarEvent) {}

        fn parts_acted(&mut self) {}
    }

    fn placed() -> RowPlace<'static> {
        RowPlace {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            window: (800.0, 600.0),
            app_name: "Inbox",
        }
    }

    fn press_at(row: &mut PartRow, host: &mut NoApp, point: Point) {
        let modifiers = winit::event::Modifiers::default();
        let input = RowInput {
            scale: 1.0,
            modifiers: &modifiers,
            platform: PlatformConventions::new(Platform::Linux),
        };
        row.route(
            host,
            &tilo_ui_base::synthetic_input::cursor_moved(point.x, point.y),
            &input,
        );
        row.route(host, &tilo_ui_base::synthetic_input::mouse_press(), &input);
        row.route(
            host,
            &tilo_ui_base::synthetic_input::mouse_release(),
            &input,
        );
    }

    /// The bar's new-tab control, where the app's own row holds the bar: named for what it
    /// opens, and a press on it asks for another window of the app through the shell's tab model
    /// (another instance of the app where no shell hosts it).
    #[test]
    fn a_held_new_tab_control_is_named_and_presses_to_another_window() {
        use tilo_ui::shell_tabs::TabRequest;
        let mut row = PartRow::new();
        let mut host = NoApp::new();
        let chip = Rect::new(900.0, 4.0, 928.0, 32.0);
        row.hold_new_tab(chip);
        tilo_ui::shell_tabs::take_requests();

        let node = row
            .accessibility()
            .into_iter()
            .find(|node| node.action_target.as_deref() == Some(NEW_TAB_TARGET))
            .expect("the held control is in the row's tree");
        assert_eq!(node.name.as_deref(), Some("New tab"));
        assert_eq!(
            node.bounds,
            Some(tilo_ui_base::a11y::AccessBounds::from(chip))
        );
        assert!(node.state.focusable, "a person reaches it by keyboard");

        press_at(&mut row, &mut host, chip.center());
        assert_eq!(
            tilo_ui::shell_tabs::take_requests(),
            [TabRequest::OpenBeside {
                target: None,
                background: false,
            }],
            "a press on the control opens another window of the app"
        );
    }

    #[test]
    fn the_one_bar_ends_with_the_windows_controls() {
        let mut row = PartRow::new();
        row.set_window_controls(true);
        let height = row.refresh(&Theme::dark(), Some(placed()), None);
        assert_eq!(height, TOOLBAR_ROW_HEIGHT);
        assert!(row.shows_window_controls());
        let band = row.shown.as_ref().expect("the row shows").1;
        let controls = row.controls;
        assert!(controls.pill.area() > 0.0, "the pill stands in the bar");
        assert!(
            controls.close.x1 <= band.x1 && controls.close.y1 <= band.y1,
            "the close stands inside the bar: {:?} in {band:?}",
            controls.close
        );
        assert!(
            controls.minimize.x0 < controls.maximize.x0 && controls.maximize.x0 < controls.close.x0,
            "the controls read minimize, maximize, close: {controls:?}"
        );
        assert!(
            row.search.anchor().x1 <= controls.pill.x0,
            "the search ends before the window's controls: {:?} then {:?}",
            row.search.anchor(),
            controls.pill
        );
        for part in [
            row.row.parts().sidebar,
            row.row.parts().back,
            row.row.parts().forward,
            row.row.parts().location,
            row.row.parts().overflow,
            row.row.parts().views_menu,
        ]
        .into_iter()
        .chain(row.row.parts().actions.iter().copied())
        {
            assert!(
                part.area() == 0.0 || part.x1 <= row.search.anchor().x0,
                "the app's parts keep their area before the search: {part:?}"
            );
        }
    }

    #[test]
    fn a_phone_notice_keeps_the_recovery_instruction_and_action_inside_the_window() {
        use tilo_ui::widget::toast::ToastKind;
        use tilo_ui::window_toolbar::{ToolbarNotice, notify};

        let mut row = PartRow::new();
        let theme = Theme::light();
        let bounds = Rect::new(0.0, 0.0, 320.0, 568.0);
        let notice = ToolbarNotice::new(
            "You cannot save the changes here. Ask the owner of this workspace for access.",
            ToastKind::Error,
        )
        .action(ToolbarAction::new("retry", "refresh", "Try again"));
        notify(Some(notice));
        row.refresh_held_notice(&theme, bounds);
        let (_, words, whole, buttons) = row.toolbar_row().strip_notice().expect("shown");
        assert!(whole);
        let button = buttons.first().expect("retry");
        assert!(words.x1 <= button.x0 || words.y1 <= button.y0);
        assert!(words.y0 >= bounds.y0 && button.y1 < bounds.y1);
        assert!(words.x0 > 0.0 && button.x1 < bounds.x1);
        notify(None);
        row.refresh_held_notice(&theme, bounds);
        assert!(row.toolbar_row().strip_notice().is_none());
    }

    #[test]
    fn a_recovery_shrinks_to_a_centred_confirmation_and_releases_the_action() {
        use tilo_ui::widget::toast::ToastKind;
        use tilo_ui::window_toolbar::{ToolbarNotice, notify};
        use tilo_ui_base::motion::{frame_now, pin_frame_at};

        let mut row = PartRow::new();
        let bounds = Rect::new(44.0, 18.0, 1084.0, 720.0);
        let theme = Theme::dark();
        let start = frame_now();
        let _first = pin_frame_at(start);
        notify(Some(
            ToolbarNotice::new("Not saved", ToastKind::Error).action(ToolbarAction::new(
                "retry",
                "refresh",
                "Try again",
            )),
        ));
        row.refresh_held_notice(&theme, bounds);
        let _moving = pin_frame_at(start + std::time::Duration::from_millis(30));
        let (_, _, _, buttons) = row.toolbar_row().strip_notice().expect("retry available");
        let retry = buttons.first().expect("retry button").center();
        assert!(row.row.press(retry, false));
        notify(Some(ToolbarNotice::new("Saved", ToastKind::Success)));
        row.refresh_held_notice(&theme, bounds);
        row.row.release(retry);
        assert!(row.row.take_events().is_empty(), "no retry after recovery");
        assert!(!row.row.press(retry, false), "the old retry target is gone");
        let _rest = pin_frame_at(start + std::time::Duration::from_secs(1));
        let strip = row.toolbar_row().strip_rect();
        let (_, text, whole, buttons) = row.toolbar_row().strip_notice().expect("saved");
        assert!(whole && buttons.is_empty());
        assert!(strip.width() < bounds.width() / 4.0);
        assert_eq!(strip.center().x, bounds.center().x);
        assert!(strip.contains(text.center()));
        notify(None);
        row.refresh_held_notice(&theme, bounds);
        assert!(row.row.strip_band().is_none());
    }

    #[test]
    fn a_hosted_frame_leaves_the_row_to_the_app() {
        let mut row = PartRow::new();
        row.refresh(&Theme::dark(), Some(placed()), None);
        assert!(!row.shows_window_controls());
        assert!(row.controls.pill.area() == 0.0);
        let band = row.shown.as_ref().expect("the row shows").1;
        assert!(
            (row.search.anchor().x1 - (band.x1 - crate::widget::window_controls::EDGE_INSET)).abs()
                < 1.0,
            "the search ends the row's content, one inset before the bar's cap: {:?} in {band:?}",
            row.search.anchor()
        );
    }

    /// A row folds only where the room it gets cannot hold what its toolbar declares: a window
    /// with room stands every action in its bar, and only one too narrow for them folds them
    /// into its overflow menu and takes the compact presentation. The window's own width alone
    /// never folds it.
    #[test]
    fn a_row_folds_only_where_its_parts_do_not_fit_the_room_it_gets() {
        let toolbar = tilo_ui::window_toolbar::WindowToolbar {
            location: Some(tilo_ui::window_toolbar::ToolbarLocation {
                editable: true,
                ..Default::default()
            }),
            actions: (1..=3)
                .map(|n| {
                    ToolbarAction::new(format!("action-{n}"), "refresh", format!("Action {n}"))
                })
                .collect(),
            ..tilo_ui::window_toolbar::WindowToolbar::default()
        };
        tilo_ui::window_toolbar::declare(Some(toolbar));
        for (window_width, folded) in [(1200.0, false), (160.0, true)] {
            let mut row = PartRow::new();
            row.refresh(
                &Theme::dark(),
                Some(RowPlace {
                    window: (window_width, 600.0),
                    ..placed()
                }),
                None,
            );
            let parts = row.toolbar_row().parts();
            if folded {
                assert!(
                    parts.actions.len() < 3,
                    "{window_width} px: the actions the row has no room for fold: {parts:?}"
                );
                assert!(
                    parts.overflow.area() > 0.0,
                    "{window_width} px: the folded actions wait in the row's menu: {parts:?}"
                );
            } else {
                assert_eq!(
                    parts.actions.len(),
                    3,
                    "{window_width} px: every action the toolbar declares stands in the row"
                );
                assert!(
                    parts.overflow.area() <= 0.0,
                    "{window_width} px: nothing goes into the row's menu: {parts:?}"
                );
            }
            assert_eq!(
                row.toolbar_row().is_compact(),
                folded,
                "{window_width} px: only a row that folds takes its compact presentation"
            );
        }
        tilo_ui::window_toolbar::declare(None);
    }

    #[test]
    fn the_bar_runs_the_window_it_decorates() {
        let mut row = PartRow::new();
        row.set_window_controls(true);
        row.show(Rect::new(0.0, 0.0, 800.0, TOOLBAR_ROW_HEIGHT));
        let mut host = NoApp::new();

        let close = row.controls.close.center();
        press_at(&mut row, &mut host, close);
        assert_eq!(row.take_window_actions(), [WindowAction::Close]);
        let maximize = row.controls.maximize.center();
        press_at(&mut row, &mut host, maximize);
        assert_eq!(row.take_window_actions(), [WindowAction::ToggleMaximize]);
        let minimize = row.controls.minimize.center();
        press_at(&mut row, &mut host, minimize);
        assert_eq!(row.take_window_actions(), [WindowAction::Minimize]);

        let ground = Point::new(300.0, TOOLBAR_ROW_HEIGHT / 2.0);
        press_at(&mut row, &mut host, ground);
        assert_eq!(row.take_window_actions(), [WindowAction::Move]);
        press_at(&mut row, &mut host, ground);
        assert_eq!(
            row.take_window_actions(),
            [WindowAction::ToggleMaximize],
            "a second press moves nothing: it maximizes"
        );
    }
}
