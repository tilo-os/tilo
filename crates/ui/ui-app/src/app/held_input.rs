//! What a person, or the shell for them, does in a window that cannot take it yet, held in the
//! order it was done. A window can stand before what it shows is there: the page reserved while
//! the workspace's holdings arrive, a tilolang window waiting for its app's first view, the loading
//! window of a launch whose record is on its way. Later, what it shows is about to change: a press
//! the window's app has not answered (a control the app runs in this process, or in a process of
//! its own), or one the window ran itself (Ctrl+K opening search) whose frame is not drawn yet.
//! What the person does then belongs to what the window will show, never to what it is leaving:
//! Ctrl+N pressed as Notes opens would make no note, and Enter typed after Add would press Add a
//! second time. Only what a press of the person's own made holds what they do after it: a call the
//! window, a timer or an agent makes holds nothing behind it.
//!
//! So it all waits, in one queue, in the order it was done: keys and the text an input method
//! commits, each with the modifiers held as it was made; a click or a touch in the window made
//! after something waits, or while the tree holds widgets no frame has laid out, with where it was
//! made; a press the shell made in the window, an action
//! an assistive technology asked of it, and what the person did in its bar, each also after the
//! input the shell had sent before it. Once nothing is awaited, the frame hands it on as if just
//! done, one at a time, and stops again where one of them makes the window wait once more. An app
//! that never answers is waited for no longer than one may leave a press unanswered
//! ([`tilo_ui_base::interaction::APP_UNANSWERED`]).
//!
//! What the window's own chrome takes (its search, History, the dialog that closes it) is not
//! held: the person reaches it whatever the app is doing. What the shell's bar and an assistive
//! technology asked for waits only for the input before it, and what was done before it.

use std::collections::VecDeque;

use winit::event::{ElementState, Ime, Modifiers, MouseButton, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::widget::AwaitsContent;
use tilo_ui_base::{widget::Widget, widget::capability::capability};

/// One thing the window holds.
#[derive(Debug)]
pub(crate) enum Held {
    /// Input the person gave, with the modifiers held as they gave it.
    Input(WindowEvent, Modifiers),
    /// A press the shell made in the window.
    #[cfg(feature = "native")]
    Press(super::HeldPress),
    /// An action an assistive technology asked of the window.
    #[cfg(feature = "native")]
    Action(super::HeldAction),
    /// What the person did in the window's bar, after the input with the serial it names.
    Bar(Option<u32>, crate::window_toolbar::ToolbarEvent),
}

/// What the window holds, and what it knows about its content and the pointer.
#[derive(Debug, Default)]
pub(crate) struct HeldInput {
    queue: VecDeque<Held>,
    /// The content stood once: nothing waits for it from then on.
    arrived: bool,
    /// The window stands in for an app still on its way to it (a launch's loading window): it holds
    /// what is typed until it gives its place, and hands it to the app that takes it.
    stands_in: bool,
    /// The buttons, and the touches, whose press went on: their release goes on with it, never
    /// held behind what came after the press.
    pressed: Vec<Pointer>,
    /// The queue is being handed on: what it gives is not held again on its way.
    giving: bool,
    /// When the queue began to hold, or last handed something on: what waits on the window's own
    /// work (a call still running, a frame not drawn yet) waits no longer than an app may leave a
    /// press unanswered from then.
    since: Option<tilo_process_services::time::Instant>,
    /// When the window last looked at what waits: a deadline that came due before then was
    /// served, and wakes the window no more.
    looked: Option<tilo_process_services::time::Instant>,
}

/// A button of the pointer, or one touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointer {
    Button(MouseButton),
    Touch(u64),
}

impl HeldInput {
    /// Whether `event` is input that may wait: a key that is more than a modifier (the modifiers
    /// held go with the key they modify), or what an input method commits or composes.
    fn types(event: &WindowEvent) -> bool {
        match event {
            WindowEvent::KeyboardInput { event, .. } => !matches!(
                event.logical_key,
                Key::Named(
                    NamedKey::Control
                        | NamedKey::Shift
                        | NamedKey::Alt
                        | NamedKey::Super
                        | NamedKey::Meta
                        | NamedKey::Hyper
                        | NamedKey::AltGraph
                )
            ),
            WindowEvent::Ime(Ime::Commit(_) | Ime::Preedit(..)) => true,
            _ => false,
        }
    }

    /// The pointer `event` presses (`Some(true)`) or lets go of (`Some(false)`), if it does either.
    fn points(event: &WindowEvent) -> Option<(Pointer, bool)> {
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
                Some((Pointer::Button(*button), *state == ElementState::Pressed))
            }
            WindowEvent::Touch(touch) => match touch.phase {
                TouchPhase::Started => Some((Pointer::Touch(touch.id), true)),
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    Some((Pointer::Touch(touch.id), false))
                }
                TouchPhase::Moved => None,
            },
            _ => None,
        }
    }

    /// Whether something done in the window's bar waits, so the next one waits behind it.
    pub(crate) fn holds_bar_event(&self) -> bool {
        self.queue.iter().any(|held| matches!(held, Held::Bar(..)))
    }

    /// A frame is owed to look at what waits, at `now`: what came due by then wakes nothing more.
    pub(crate) fn looked_at(&mut self, now: tilo_process_services::time::Instant) {
        self.looked = Some(now);
    }

    /// Whether anything waits.
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Hold `held` behind what waits already.
    pub(crate) fn hold(&mut self, held: Held) {
        self.began();
        self.queue.push_back(held);
    }

    /// Hold `held`, input the window reads now, at `place` ([`super::App::input_place`]).
    fn hold_at(&mut self, place: usize, held: Held) {
        self.began();
        self.queue.insert(place, held);
    }

    /// Note when the queue begins to hold, if it held nothing.
    fn began(&mut self) {
        if self.queue.is_empty() {
            self.since = Some(tilo_process_services::time::now());
        }
    }

    /// Note that the queue may have emptied.
    fn settle(&mut self) {
        if self.queue.is_empty() {
            self.since = None;
        }
    }

    /// Put `held` back first, where it was taken from.
    pub(crate) fn push_front(&mut self, held: Held) {
        self.queue.push_front(held);
    }

    /// Whether the window holds input for its content now: it stands in for an app, or its content
    /// has not arrived yet. Looking settles the second for good once the content stands.
    pub(super) fn awaits_content(&mut self, root: &dyn Widget) -> bool {
        if self.stands_in {
            return true;
        }
        if !self.arrived {
            if awaits(root, |widget| widget.awaits_content()) {
                return true;
            }
            self.arrived = true;
        }
        false
    }

    #[cfg(feature = "native")]
    /// The window stands in for an app on its way ([`Self::stands_in`]).
    #[cfg(feature = "host")]
    pub(crate) fn stand_in(&mut self) {
        self.stands_in = true;
    }

    #[cfg(feature = "native")]
    /// What the window that stood in held, for the app that takes its place.
    pub(crate) fn hand_on(&mut self) -> VecDeque<Held> {
        self.since = None;
        std::mem::take(&mut self.queue)
    }

    #[cfg(feature = "native")]
    /// Take what the window that stood in for this app held, ahead of anything done since.
    pub(crate) fn take_over(&mut self, mut held: VecDeque<Held>) {
        if !held.is_empty() {
            self.began();
        }
        held.append(&mut self.queue);
        self.queue = held;
    }
}

/// Whether `widget`, or a widget under it, `waits` ([`AwaitsContent`]).
fn awaits(widget: &dyn Widget, waits: fn(&dyn AwaitsContent) -> bool) -> bool {
    if capability::<dyn AwaitsContent>(widget).is_some_and(waits) {
        return true;
    }
    let mut found = false;
    widget.for_each_child(&mut |child| {
        found = found || awaits(child, waits);
    });
    found
}

impl super::App {
    /// Hold `event` when the window cannot take it yet, handing it back when it can. What the
    /// window's own chrome takes is never held, and neither is what the queue is handing on.
    pub(super) fn hold_input(&mut self, event: WindowEvent) -> Option<WindowEvent> {
        if self.input.held.giving {
            self.note_pointer(&event);
            return Some(event);
        }
        let place = self.input_place();
        let held = if HeldInput::types(&event) {
            self.holds_typing(&event, place)
        } else if let Some((pointer, pressed)) = HeldInput::points(&event) {
            self.holds_pointing(pointer, pressed, place)
        } else if let WindowEvent::Touch(touch) = &event {
            // A finger that moves goes with its touch: after its start, wherever that waits.
            !self.input.held.pressed.contains(&Pointer::Touch(touch.id)) && place > 0
        } else if matches!(event, WindowEvent::MouseWheel { .. }) {
            // The wheel turns what the frame after a waiting click shows.
            place > 0 && !self.chrome_takes_input()
        } else {
            false
        };
        if !held {
            self.note_pointer(&event);
            return Some(event);
        }
        // A click goes where it was made, wherever the pointer is by the time it goes on.
        let mut place = place;
        if let WindowEvent::MouseInput { device_id, .. } = &event
            && let Some(position) = self.input.pointer_replay.position()
        {
            self.input.held.hold_at(
                place,
                Held::Input(
                    WindowEvent::CursorMoved {
                        device_id: *device_id,
                        position,
                    },
                    self.input.modifiers,
                ),
            );
            place += 1;
        }
        self.input
            .held
            .hold_at(place, Held::Input(event, self.input.modifiers));
        None
    }

    /// Where input the window reads now takes its place in what waits: before what the shell
    /// sent after input the window had not read yet (a press, an assistive technology's action,
    /// what was done in the bar), since this is that input or input made before it.
    fn input_place(&self) -> usize {
        self.input
            .held
            .queue
            .iter()
            .position(|held| {
                let after = match held {
                    Held::Input(..) => None,
                    #[cfg(feature = "native")]
                    Held::Press(press) => press.after,
                    #[cfg(feature = "native")]
                    Held::Action(action) => action.after,
                    Held::Bar(after, _) => *after,
                };
                after.is_some_and(|serial| !self.floating.window_bar.handled(serial))
            })
            .unwrap_or(self.input.held.queue.len())
    }

    /// Whether a key, or what an input method gives, waits: behind what waits already; while a
    /// press the window ran has not drawn what it made; or while its app has not answered a press
    /// and the keyboard is in what the app shows, for the keys the app's view says wait
    /// ([`Widget::keeps_input`]): a letter it can place in the field the answer opens goes there.
    fn holds_typing(&mut self, event: &WindowEvent, place: usize) -> bool {
        // What the person types into the window's own chrome is the chrome's, whatever waits
        // for the app: the dialog that closes an app that hangs answers its keys at once.
        if self.chrome_takes_input() {
            return false;
        }
        if place > 0 || self.window_work_awaited() {
            return true;
        }
        awaits(self.root_widget.as_ref(), |widget| widget.awaits_answer())
            && self.root_widget.keeps_input(event, self.input.modifiers)
    }

    /// Whether a press or release of the pointer waits: a press made after something that waits
    /// goes after it, outside the window's own chrome; a release goes with its press.
    fn holds_pointing(&mut self, pointer: Pointer, pressed: bool, place: usize) -> bool {
        if !pressed {
            return !self.input.held.pressed.contains(&pointer) && place > 0;
        }
        // While the tree holds widgets no frame has laid out, the press waits for that frame: it
        // lands on what the person sees.
        (place > 0 || self.layout.structure_dirty) && !self.chrome_takes_input()
    }

    /// The press or release `event` makes went on: its release goes on with it.
    fn note_pointer(&mut self, event: &WindowEvent) {
        let Some((pointer, pressed)) = HeldInput::points(event) else {
            return;
        };
        let pressed_now = &mut self.input.held.pressed;
        pressed_now.retain(|held| *held != pointer);
        if pressed {
            pressed_now.push(pointer);
        }
    }

    /// Whether the window's own chrome has the person now (its search, its History, a report's
    /// pointing, the box around a window with no menu, the dialog that closes it): what they do
    /// there is the chrome's, whatever the app is doing.
    fn chrome_takes_input(&self) -> bool {
        #[cfg(all(feature = "native", not(target_os = "android")))]
        let history = self.history_open();
        #[cfg(not(all(feature = "native", not(target_os = "android"))))]
        let history = false;
        history
            || self.palette_open()
            || self.close_admission.dialog.is_some()
            || self.window_box.is_open()
            || self.report_pointing.is_some()
    }

    /// Whether a press the window took still asks for a frame before the person sees what it
    /// made: the invocation a press of the person's own queued has not run, the app's answer to
    /// a call is still on its way, or the tree that answer builds has not been laid out.
    fn press_awaits_answer(&self) -> bool {
        if self.layout.structure_dirty
            || tilo_ui_base::widget::controls::has_pending_pressed_control_invocation(
                self.root_widget.as_ref(),
            )
        {
            return true;
        }
        #[cfg(feature = "model")]
        {
            // Only an operation a press of the person's own made holds the input typed after
            // it: a call the window, a timer or an agent made names no press, and what it
            // produces never stands where the person's typing goes.
            self.actions
                .local_invocations
                .values()
                .any(|local| local.press.is_some())
        }
        #[cfg(not(feature = "model"))]
        {
            false
        }
    }

    /// Whether what waits first in the queue waits on: the person's `input` by the rule a key
    /// made now is held by, as the window answers it now ([`Widget::keeps_input`]); anything else
    /// while the window awaits anything.
    fn still_waits(&mut self, input: Option<&(WindowEvent, Modifiers)>) -> bool {
        if self.input.held.awaits_content(self.root_widget.as_ref()) || self.window_work_awaited() {
            return true;
        }
        if !awaits(self.root_widget.as_ref(), |widget| widget.awaits_answer()) {
            return false;
        }
        match input {
            Some((event, modifiers)) if HeldInput::types(event) => {
                self.root_widget.keeps_input(event, *modifiers)
            }
            _ => true,
        }
    }

    /// Whether a press the window took still asks for a frame ([`Self::press_awaits_answer`]),
    /// and what waits for it has waited less than an app may leave a press unanswered: a call
    /// that runs on, or a frame that never comes, keeps nobody's typing or clicks.
    fn window_work_awaited(&self) -> bool {
        self.press_awaits_answer()
            && self.input.held.since.is_none_or(|since| {
                tilo_process_services::time::now()
                    < since
                        .checked_add(tilo_ui_base::interaction::APP_UNANSWERED)
                        .unwrap_or(since)
            })
    }

    /// When the window must look at what waits again with nothing else to wake it: the bound on
    /// waiting for its own work ([`Self::window_work_awaited`]), and the patience of a press of
    /// the shell's whose control is not drawn yet.
    pub(crate) fn held_input_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let work = self
            .input
            .held
            .since
            .filter(|_| self.press_awaits_answer())
            .and_then(|since| since.checked_add(tilo_ui_base::interaction::APP_UNANSWERED));
        #[cfg(feature = "native")]
        let press = match self.input.held.queue.front() {
            Some(Held::Press(press)) => press.since.checked_add(super::HeldPress::PATIENCE),
            _ => None,
        };
        #[cfg(not(feature = "native"))]
        let press = None;
        let looked = self.input.held.looked;
        work.into_iter()
            .chain(press)
            .filter(|due| looked.is_none_or(|looked| *due > looked))
            .min()
    }

    /// A copy of `event` to keep if nothing takes it while the window's content is on its way.
    pub(super) fn held_input_candidate(event: &WindowEvent) -> Option<WindowEvent> {
        HeldInput::types(event).then(|| event.clone())
    }

    /// Keep `event`, which nothing in the window took, when the window's content is still on its
    /// way. Whether it was kept.
    pub(super) fn keep_unhandled_input(&mut self, event: WindowEvent) -> bool {
        let released = matches!(&event, WindowEvent::KeyboardInput { event, .. }
            if event.state == ElementState::Released);
        // A key let go starts nothing: it waits only behind its own press. What the queue hands on
        // is typed now: a key nothing takes in the frame it is given goes, as the person's would.
        if released
            || self.input.held.giving
            || !self.input.held.awaits_content(self.root_widget.as_ref())
        {
            return false;
        }
        let place = self.input_place();
        self.input
            .held
            .hold_at(place, Held::Input(event, self.input.modifiers));
        true
    }

    /// Hand on what waits, in order, while nothing is awaited, each input with the modifiers held
    /// as it was made; stop where one of them makes the window wait again. Input goes only to a
    /// `surface`: without one, the queue stops at the first input. Whether anything went.
    pub(crate) fn give_held(&mut self, surface: Option<&dyn super::AppSurface>) -> bool {
        let mut gave = false;
        // Where the pointer is now: a click that waited goes where it was made, and the pointer is
        // back here once it has, so what it rests over learns it.
        let pointer_now = self.input.pointer_replay.position();
        let mut clicked = None;
        while let Some(next) = self.input.held.queue.front() {
            // The serial of the shell's input it comes after, and whether it waits for what the
            // window is about to show: the person's input and the shell's presses do, what the
            // bar and an assistive technology ask of the chrome does not.
            let (after, for_content) = match next {
                Held::Input(..) => (None, true),
                #[cfg(feature = "native")]
                Held::Press(press) => (press.after, true),
                #[cfg(feature = "native")]
                Held::Action(action) => (action.after, false),
                Held::Bar(after, _) => (*after, false),
            };
            let input = match next {
                Held::Input(event, modifiers) => Some((event.clone(), *modifiers)),
                _ => None,
            };
            if after.is_some_and(|serial| !self.floating.window_bar.handled(serial))
                || (input.is_some() && surface.is_none())
                || (for_content && self.still_waits(input.as_ref()))
            {
                break;
            }
            let working = self.press_awaits_answer();
            match self.input.held.queue.pop_front() {
                Some(Held::Input(event, modifiers)) => {
                    let Some(surface) = surface else {
                        unreachable!("input goes on only to a surface");
                    };
                    if let WindowEvent::MouseInput { device_id, .. } = &event {
                        clicked = Some(*device_id);
                    }
                    self.give_input(surface, event, modifiers);
                }
                #[cfg(feature = "native")]
                Some(Held::Press(press)) => {
                    if !self.give_held_press(press) {
                        break;
                    }
                }
                #[cfg(feature = "native")]
                Some(Held::Action(action)) => self.perform_accessibility_request(action.request),
                Some(Held::Bar(_, event)) => self.run_bar_event(&event),
                None => break,
            }
            gave = true;
            // What waits behind it on work this one started waits from now on.
            if !working && self.press_awaits_answer() {
                self.input.held.since = Some(tilo_process_services::time::now());
            }
        }
        self.input.held.settle();
        self.input.held.looked = Some(tilo_process_services::time::now());
        if let (Some(surface), Some(device_id), Some(position)) = (surface, clicked, pointer_now) {
            let modifiers = self.input.modifiers;
            self.give_input(
                surface,
                WindowEvent::CursorMoved {
                    device_id,
                    position,
                },
                modifiers,
            );
        }
        gave
    }

    /// Give the window `event`, which waited, as if just made, with the modifiers held as it was.
    fn give_input(
        &mut self,
        surface: &dyn super::AppSurface,
        event: WindowEvent,
        modifiers: Modifiers,
    ) {
        let now = std::mem::replace(&mut self.input.modifiers, modifiers);
        self.input.held.giving = true;
        self.surface_input(surface, event, false);
        self.input.held.giving = false;
        self.input.modifiers = now;
    }

    /// Hand on what waited, once the frame stands. Whether anything went: the surface draws again
    /// for it.
    pub(crate) fn release_held_input(&mut self, surface: &dyn super::AppSurface) -> bool {
        let gave = self.give_held(Some(surface));
        if gave {
            // What it queued for the app goes to it on the next frame's sync.
            self.needs_sync = true;
            surface.request_redraw();
        }
        // A press held on a control the frame did not draw waits for the page that draws it.
        // What the app sent since is taken in now, and the frame that will show it is asked
        // for, so the press runs there rather than sitting until some other work wakes the
        // window.
        #[cfg(feature = "native")]
        if matches!(self.input.held.queue.front(), Some(Held::Press(_))) && self.sync_model(true) {
            self.needs_sync = true;
            surface.request_redraw();
        }
        gave
    }

    #[cfg(feature = "native")]
    /// This window stands in for an app still on its way to it: what is typed in it waits for that
    /// app ([`Self::hand_on_held_input`]).
    #[cfg(feature = "host")]
    pub(crate) fn stand_in_for_arriving_app(&mut self) {
        self.input.held.stand_in();
    }

    /// What this window held while it stood in for the app that takes its place.
    #[cfg(feature = "native")]
    pub(crate) fn hand_on_held_input(&mut self) -> VecDeque<Held> {
        self.input.held.hand_on()
    }

    /// Take what the window that stood in for this app held.
    #[cfg(feature = "native")]
    pub(crate) fn take_over_held_input(&mut self, held: VecDeque<Held>) {
        self.input.held.take_over(held);
    }
}
