//! Input a person gives before the window's content has arrived. A window can stand before what it
//! shows is there: the page reserved while the workspace's holdings arrive, a tilolang window
//! waiting for its app's first view, the loading window of a launch whose record is on its way.
//! Nothing in it can take a key then, and a key it does not take is gone: Ctrl+N pressed as Notes
//! opens would make no note, and say nothing. So the keys, and the text an input method commits,
//! wait in order, each with the modifiers held when it was pressed, until the content stands; the
//! frame that first lays it out hands them on, as if they had just been typed. Later, a key waits
//! only while an operation a press of the person's own made is unanswered, for what that press
//! opens: a call the window, a timer or an agent makes holds no typing behind it.
//!
//! A key something in the window takes (a chord the window's framework answers, Tab moving the
//! keyboard) is not held: only what nothing took waits. A press of the pointer is not held for
//! content: what it lands on is what the person sees, and over a placeholder that is nothing a
//! press could mean. It does wait while the tree holds a change no frame has drawn, and what it
//! waits with: once a pointer's press waits, its release, moves and the wheel after it wait in
//! the same order, so the click lands where the frame that draws the change put it. Keys queued
//! before a press are the person typing: a press that follows them waits behind them, so a Save
//! clicked after typing sees the typed text.

use std::collections::VecDeque;

use winit::event::{Ime, Modifiers, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::widget::AwaitsContent;
use tilo_ui_base::{widget::Widget, widget::capability::capability};

/// The input waiting for the window's content, and whether that content arrived once.
#[derive(Debug, Default)]
pub(crate) struct HeldInput {
    queue: VecDeque<(WindowEvent, Modifiers)>,
    /// The window's app still answers a press it took: what that press made is drawn when the
    /// answer lands, so the keys typed after it wait for that frame.
    owed: bool,
    /// The content stood once: nothing is held from then on.
    arrived: bool,
    /// The window stands in for an app still on its way to it (a launch's loading window): it holds
    /// everything until it gives its place, and hands what it holds to the app that takes it.
    stands_in: bool,
    /// The window is handing on what it held, as if it had just been typed: a key handed on is
    /// never held again, whatever the window still owes for it.
    handing_input: bool,
}

impl HeldInput {
    /// Whether `event` is input that may wait for the content: a key that is more than a modifier
    /// (the modifiers held go with the key they modify), or what an input method commits or
    /// composes.
    fn waits(event: &WindowEvent) -> bool {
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

    /// Queue `event`, pressed with `modifiers`, whatever it is: a press of the pointer given
    /// while the tree holds a change no frame has drawn waits for that frame, so it lands on what
    /// the person sees rather than on what has not been drawn yet.
    pub(crate) fn queue(&mut self, event: WindowEvent, modifiers: Modifiers) {
        self.queue.push_back((event, modifiers));
    }

    /// Whether `event` takes its place behind input already waiting, or behind the frame the
    /// app's answer to a press it took is drawn on: it may not overtake either.
    pub(crate) fn behind(&self, event: &WindowEvent) -> bool {
        let waiting = self.owed || !self.queue.is_empty();
        waiting && (Self::waits(event) || Self::pointer(event))
    }

    /// Whether `event` is the pointer's: its press, the release, a move, the wheel or a touch, all
    /// of which follow a press that waits, so the click keeps the order the person gave.
    fn pointer(event: &WindowEvent) -> bool {
        matches!(
            event,
            WindowEvent::MouseInput { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::Touch(_)
        )
    }

    /// The app still answers a press it took: what that press made is drawn when the answer
    /// lands, and the keys typed after it wait for that frame.
    pub(crate) fn owe_frame(&mut self) {
        self.owed = true;
    }

    /// Whether the window is handing on what it held ([`Self::release_held_input`]): a key it is
    /// giving the tree is not held again for a frame the window still owes.
    pub(crate) fn handing_on(&self) -> bool {
        self.handing_input
    }

    /// Queue `event`, pressed with `modifiers`: behind what waits already, or because nothing in
    /// the window `root` took it while its content is on its way. Whether it was queued.
    pub(crate) fn keep(
        &mut self,
        root: &dyn Widget,
        event: WindowEvent,
        modifiers: Modifiers,
    ) -> bool {
        // A key let go starts nothing: it waits only behind its own press.
        let released = matches!(&event, WindowEvent::KeyboardInput { event, .. }
            if event.state == winit::event::ElementState::Released);
        if self.owed || !self.queue.is_empty() || (!released && self.holding(root)) {
            self.queue.push_back((event, modifiers));
            return true;
        }
        false
    }

    /// Whether the window holds input now: it stands in for an app, or its content has not arrived
    /// yet. Looking settles the second for good once the content stands.
    pub(super) fn holding(&mut self, root: &dyn Widget) -> bool {
        if self.stands_in {
            return true;
        }
        if !self.arrived {
            if awaits(root, |widget| widget.awaits_content()) {
                return true;
            }
            self.arrived = true;
        }
        awaits(root, |widget| widget.awaits_answer())
    }

    /// What waited, in order, once the content of `root` stands and the app's answer to the
    /// press it took is drawn; nothing while either does not.
    pub(crate) fn release(
        &mut self,
        root: &dyn Widget,
        owes_frame: bool,
    ) -> Vec<(WindowEvent, Modifiers)> {
        if self.queue.is_empty() || self.holding(root) || (self.owed && owes_frame) {
            return Vec::new();
        }
        self.owed = false;
        self.queue.drain(..).collect()
    }

    #[cfg(feature = "native")]
    /// The window stands in for an app on its way ([`Self::stands_in`]).
    #[cfg(feature = "host")]
    pub(crate) fn stand_in(&mut self) {
        self.stands_in = true;
    }

    #[cfg(feature = "native")]
    /// What the window that stood in held, for the app that takes its place.
    pub(crate) fn hand_on(&mut self) -> VecDeque<(WindowEvent, Modifiers)> {
        std::mem::take(&mut self.queue)
    }

    #[cfg(feature = "native")]
    /// Take what the window that stood in for this app held, ahead of anything typed since.
    pub(crate) fn take_over(&mut self, mut held: VecDeque<(WindowEvent, Modifiers)>) {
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
    /// Queue `event` behind input already waiting for the window's content, handing it back when
    /// nothing waits ([`HeldInput`]).
    pub(super) fn queue_behind_held_input(&mut self, event: WindowEvent) -> Option<WindowEvent> {
        // A press the window took changes what it shows — the box a Text press made takes the
        // keyboard — and that change is drawn once the app answers the press: a key typed in
        // between waits for that answer, so it reaches the box rather than the tree it left.
        // A press the window sent its app and the app has not answered holds the keys after it,
        // whether the window queued the press itself or handed it to its app as that action's
        // call: both answer with what they opened, and the keys typed meanwhile are its field's.
        // What the window is handing on was typed before the frame it waited for: it reaches the
        // tree now, never behind another frame.
        if self.input.held.handing_on() {
            return Some(event);
        }
        // A press of the pointer while the tree holds a change no frame has drawn waits for that
        // frame, as a press by name is held: it lands on the frame the person sees. Only a change
        // of the tree the frame draws holds it: a model change (a control's queued call, an
        // answer on its way) leaves the controls where they stand, and the press acts at once.
        if matches!(
            &event,
            WindowEvent::MouseInput {
                state: winit::event::ElementState::Pressed,
                ..
            }
        ) && self.layout.structure_dirty
        {
            let modifiers = self.input.modifiers;
            self.input.held.queue(event, modifiers);
            return None;
        }
        let awaited = self.press_awaits_answer()
            || awaits(self.root_widget.as_ref(), |widget| widget.awaits_answer());
        if HeldInput::waits(&event) && awaited {
            self.input.held.owe_frame();
        }
        if !self.input.held.behind(&event) {
            return Some(event);
        }
        let modifiers = self.input.modifiers;
        self.input
            .held
            .keep(self.root_widget.as_ref(), event, modifiers);
        None
    }

    /// Whether a press the window took still asks for a frame before the person sees what it
    /// made: the invocation a press of the person's own queued has not run, the app's answer to
    /// a call is still on its way, or the tree that answer builds has not been laid out.
    fn press_awaits_answer(&self) -> bool {
        if self.layout.structure_dirty
            || tilo_ui_base::widget::controls::has_pending_pressed_control_invocation(
                self.root_widget.as_ref(),
            )
            // The window sent a press to its app and the app has not answered it: what that
            // press opens (a text box, a sheet) is drawn by the frame its answer lands on, and a
            // key typed before it belongs to what it opens, never to the tree the press left.
            || awaits(self.root_widget.as_ref(), |widget| widget.awaits_answer())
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

    /// A copy of `event` to keep if nothing takes it while the window's content is on its way.
    pub(super) fn held_input_candidate(event: &WindowEvent) -> Option<WindowEvent> {
        HeldInput::waits(event).then(|| event.clone())
    }

    /// Keep `event`, which nothing in the window took, when the window's content is still on its
    /// way. Whether it was kept.
    pub(super) fn keep_unhandled_input(&mut self, event: WindowEvent) -> bool {
        // What the window is handing on is typed now: a key nothing takes in the frame it is
        // given goes, as the person's would, rather than waiting for the frame after.
        if self.input.held.handing_on() {
            return false;
        }
        let modifiers = self.input.modifiers;
        self.input
            .held
            .keep(self.root_widget.as_ref(), event, modifiers)
    }

    /// Hand the input that waited for the window's content to it, in order, once it stands, each
    /// with the modifiers held as it was pressed. Whether anything was handed on: the surface draws
    /// again for it.
    pub(crate) fn release_held_input(&mut self, surface: &dyn super::AppSurface) -> bool {
        // A press the shell sent while the app had not taken the one before it goes now that it
        // has, before the keys: what the press opens is where the keys typed after it belong.
        #[cfg(feature = "native")]
        let pressed = self.deliver_held_presses();
        #[cfg(not(feature = "native"))]
        let pressed = false;
        // A press held on a control the frame did not draw waits for the page that draws it.
        // What the app sent since is taken in now, and the frame that will show it is asked
        // for, so the press runs there rather than sitting until some other work wakes the
        // window.
        #[cfg(feature = "native")]
        let waiting = !self.floating.held_presses.is_empty();
        #[cfg(not(feature = "native"))]
        let waiting = false;
        if pressed {
            // What the press queued for the app goes to it on the next frame's sync.
            self.needs_sync = true;
        }
        if waiting && self.sync_model(true) {
            self.needs_sync = true;
            surface.request_redraw();
        }
        let owes = self.press_awaits_answer();
        let held = self.input.held.release(self.root_widget.as_ref(), owes);
        if held.is_empty() {
            if pressed {
                surface.request_redraw();
            }
            return pressed;
        }
        let now = self.input.modifiers;
        self.input.held.handing_input = true;
        for (event, modifiers) in held {
            self.input.modifiers = modifiers;
            self.surface_input(surface, event, false);
        }
        self.input.held.handing_input = false;
        self.input.modifiers = now;
        surface.request_redraw();
        true
    }

    /// Whether the window's content stands and its app has taken every press it ran: what the
    /// shell presses waits while it has not, as a key typed after an unanswered press does.
    pub(super) fn content_awaits_answer(&mut self) -> bool {
        self.input.held.holding(self.root_widget.as_ref())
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
    pub(crate) fn hand_on_held_input(&mut self) -> VecDeque<(WindowEvent, Modifiers)> {
        self.input.held.hand_on()
    }

    /// Take what the window that stood in for this app held.
    #[cfg(feature = "native")]
    pub(crate) fn take_over_held_input(&mut self, held: VecDeque<(WindowEvent, Modifiers)>) {
        self.input.held.take_over(held);
    }
}
