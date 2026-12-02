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
//! made and the control the person aimed at there; a press the shell made in the window, an action
//! an assistive technology asked of it, and what the person did in its bar, each also after the
//! input the shell had sent before it. Once nothing is awaited, the frame hands it on as if just
//! done, one at a time, and stops again where one of them makes the window wait once more. An app
//! that never answers is waited for no longer than one may leave a press unanswered
//! ([`tilo_ui_base::interaction::APP_UNANSWERED`]).
//!
//! A click is the person's press of what they saw under the pointer: when it goes on, it lands on
//! that control wherever the frame drawn since has moved it, and on nothing once that control is
//! gone. Only a click that no control stood under goes where it was made.
//!
//! What the window's own chrome takes (its search, History, the dialog that closes it) is not
//! held: the person reaches it whatever the app is doing. What the shell's bar and an assistive
//! technology asked for waits only for the input before it, and what was done before it.

use std::collections::VecDeque;

use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, Ime, Modifiers, MouseButton, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::widget::AwaitsContent;
use tilo_ui_base::{widget::Widget, widget::capability::capability};

/// One thing the window holds.
#[derive(Debug)]
pub(crate) enum Held {
    /// Input the person gave, with the modifiers held as they gave it and the serial of the press
    /// it makes ([`press_of`]).
    Input(WindowEvent, Modifiers, Option<u32>),
    /// A press, move or release of the pointer, or a finger's touch, and where it was made.
    Gesture(Gesture),
    /// A press the shell made in the window.
    #[cfg(feature = "native")]
    Press(super::HeldPress),
    /// An action an assistive technology asked of the window.
    #[cfg(feature = "native")]
    Action(super::HeldAction),
    /// What the person did in the window's bar, after the input with the serial it names.
    Bar(Option<u32>, crate::window_toolbar::ToolbarEvent),
}

/// A press, move or release of the pointer, or a finger's touch, that waits.
#[derive(Debug)]
pub(crate) struct Gesture {
    event: WindowEvent,
    modifiers: Modifiers,
    /// Where it was made, in the window's pixels.
    at: Option<PhysicalPosition<f64>>,
    /// The serial of the press it belongs to: a release, which a button answers, is that press
    /// too.
    press: Option<u32>,
    /// The stroke it makes or belongs to ([`Stroke::id`]).
    stroke: Option<u64>,
    /// The host made it of a finger's touch.
    synthesized_touch: bool,
}

/// A press of a button or a finger that waited, and what became of it: what follows it (the
/// pointer's moves, its release, the finger's moves and lift) goes where it went.
#[derive(Debug)]
struct Stroke {
    /// Which stroke it is: a button pressed twice before either went on makes two.
    id: u64,
    pointer: Pointer,
    /// The control the press was aimed at.
    aim: Option<Aim>,
    press: Option<u32>,
    /// Its release, or the finger's lift, came.
    released: bool,
    went: Went,
}

/// What became of a press that waited.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Went {
    /// It waits still.
    Waiting,
    /// It went on this far from where it was made, in the window's pixels, onto the control it
    /// was aimed at; what follows it is moved as far.
    By(f64, f64),
    /// The control it was aimed at was gone, or covered: it reached nothing, and neither does what
    /// follows it.
    Nowhere,
}

/// A control a press was aimed at, as the window showed it then: what it is known by, which of the
/// controls known so it was in reading order and how many there were, where it stood, and where
/// in it the pointer stood.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    not(feature = "native"),
    expect(dead_code, reason = "a window without controls to list aims at none")
)]
pub(crate) struct Aim {
    pub(super) role: String,
    pub(super) name: String,
    pub(super) identity: Option<String>,
    pub(super) nth: usize,
    pub(super) namesakes: usize,
    /// Where it stood, in logical pixels.
    pub(super) rect: [f64; 4],
    /// Where in the control, as a share of its width and height.
    pub(super) within: (f64, f64),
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
    /// The presses of a button or a finger that waited, until what follows them has gone too.
    strokes: Vec<Stroke>,
    /// The id the next stroke takes.
    next_stroke: u64,
    /// Where the person's pointer is, as the last move they made put it.
    pointer_at: Option<PhysicalPosition<f64>>,
    /// The keys whose press waits, each with its serial: its release is that press too.
    keys: Vec<(KeyId, Option<u32>)>,
    /// The controls the frame on the screen shows, with the layout it was drawn at, kept while
    /// what the person does may wait: a press is aimed at what they saw, though the tree has
    /// changed since and no frame has laid it out.
    #[cfg(feature = "native")]
    drawn: Option<(u64, Vec<super::Pointable>)>,
    /// When the queue began to hold, or last handed something on: what waits on the window's own
    /// work (a call still running, a frame not drawn yet) waits no longer than an app may leave a
    /// press unanswered from then.
    since: Option<tilo_process_services::time::Instant>,
    /// When the window last looked at what waits: a deadline that came due before then was
    /// served, and wakes the window no more.
    looked: Option<tilo_process_services::time::Instant>,
}

/// A key as its press and its release both name it: where it is on the keyboard, or what it
/// types where the keyboard does not say.
#[derive(Clone, Debug, PartialEq)]
enum KeyId {
    Physical(winit::keyboard::PhysicalKey),
    Logical(Key),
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

    /// Whether `event` follows a press that reached nothing, its control gone: it goes nowhere
    /// either. Its release ends it.
    fn misses(&mut self, event: &WindowEvent) -> bool {
        // A new press starts afresh: what an earlier press of the same button that went became is
        // over. One that waits still goes on in its turn.
        if let Some((pointer, true)) = Self::points(event) {
            self.strokes
                .retain(|stroke| stroke.pointer != pointer || stroke.went == Went::Waiting);
            return false;
        }
        let stroke = match event {
            WindowEvent::MouseInput { button, .. } => self.stroke(Pointer::Button(*button)),
            WindowEvent::Touch(touch) => self.stroke(Pointer::Touch(touch.id)),
            WindowEvent::CursorMoved { .. } => self.open_button(),
            _ => None,
        };
        let Some(stroke) = stroke else {
            return false;
        };
        if self.strokes[stroke].went != Went::Nowhere {
            return false;
        }
        if Self::points(event).is_some_and(|(_, pressed)| !pressed) {
            self.strokes.remove(stroke);
        }
        true
    }

    /// The newest stroke of `pointer`: the one what it does now belongs to.
    fn stroke(&self, pointer: Pointer) -> Option<usize> {
        self.strokes
            .iter()
            .rposition(|stroke| stroke.pointer == pointer)
    }

    /// The stroke `id`.
    fn stroke_of(&self, id: Option<u64>) -> Option<usize> {
        self.strokes.iter().position(|stroke| Some(stroke.id) == id)
    }

    /// The newest stroke of a button not let go of yet: the one the pointer's moves belong to.
    fn open_button(&self) -> Option<usize> {
        self.strokes
            .iter()
            .rposition(|stroke| matches!(stroke.pointer, Pointer::Button(_)) && !stroke.released)
    }

    /// Whether the pointer's moves wait: a button's press waits, not let go of yet, so they are the
    /// drag it makes.
    fn drags(&self) -> bool {
        self.open_button()
            .is_some_and(|stroke| self.strokes[stroke].went == Went::Waiting)
    }

    /// The serial of the press the key `event` makes or lets go of: its own as it is pressed,
    /// kept for its release.
    fn key_press(&mut self, event: &WindowEvent) -> Option<u32> {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return press_of(event);
        };
        let id = match key.physical_key {
            winit::keyboard::PhysicalKey::Unidentified(_) => {
                KeyId::Logical(key.logical_key.clone())
            }
            physical @ winit::keyboard::PhysicalKey::Code(_) => KeyId::Physical(physical),
        };
        if key.state == ElementState::Pressed {
            let press = press_of(event);
            self.keys.retain(|(held, _)| *held != id);
            self.keys.push((id, press));
            return press;
        }
        let held = self.keys.iter().position(|(held, _)| *held == id)?;
        self.keys.remove(held).1
    }

    /// The controls the frame on the screen shows, when it was drawn at the layout `layouts`
    /// ([`Self::drawn`]).
    #[cfg(feature = "native")]
    pub(super) fn drawn(&self, layouts: u64) -> Option<&[super::Pointable]> {
        self.drawn
            .as_ref()
            .filter(|(drawn, _)| *drawn == layouts)
            .map(|(_, controls)| controls.as_slice())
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

/// `event` moved `by` in the window's pixels: the pointer's move and a finger's place.
fn moved(event: WindowEvent, (across, down): (f64, f64)) -> WindowEvent {
    match event {
        WindowEvent::CursorMoved {
            device_id,
            position,
        } => WindowEvent::CursorMoved {
            device_id,
            position: PhysicalPosition::new(position.x + across, position.y + down),
        },
        WindowEvent::Touch(mut touch) => {
            touch.location =
                PhysicalPosition::new(touch.location.x + across, touch.location.y + down);
            WindowEvent::Touch(touch)
        }
        event => event,
    }
}

/// The serial `event` was delivered with, when it is a press (of a key, a button or a finger): the
/// press the window is handling as it arrives ([`tilo_ui_base::press`]).
fn press_of(event: &WindowEvent) -> Option<u32> {
    let pressed = match event {
        WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
        WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
        WindowEvent::Touch(touch) => touch.phase == TouchPhase::Started,
        _ => false,
    };
    pressed.then(tilo_ui_base::press::current).flatten()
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
    /// `scale` is the window's, and `synthesized_touch` says the host made `event` of a finger's
    /// touch ([`Self::surface_input`]): it goes on so when it waited.
    pub(super) fn hold_input(
        &mut self,
        event: WindowEvent,
        scale: f64,
        synthesized_touch: bool,
    ) -> Option<WindowEvent> {
        if self.input.held.giving {
            self.note_pointer(&event);
            return Some(event);
        }
        if let WindowEvent::CursorMoved { position, .. } = &event {
            self.input.held.pointer_at = Some(*position);
        }
        if self.input.held.misses(&event) {
            return None;
        }
        let place = self.input_place();
        let held = if HeldInput::types(&event) {
            self.holds_typing(&event, place)
        } else if let Some((pointer, pressed)) = HeldInput::points(&event) {
            self.holds_pointing(pointer, pressed, place)
        } else if let WindowEvent::Touch(touch) = &event {
            // A finger that moves goes with its touch: after its start, wherever that waits.
            !self.input.held.pressed.contains(&Pointer::Touch(touch.id)) && place > 0
        } else if matches!(event, WindowEvent::CursorMoved { .. }) {
            // A move while a button's press waits is the drag it makes.
            self.input.held.drags()
        } else if matches!(event, WindowEvent::MouseWheel { .. }) {
            // The wheel turns what the frame after a waiting click shows.
            place > 0 && !self.chrome_takes_input()
        } else {
            false
        };
        if !held {
            let event = self.follow_stroke(event);
            self.note_pointer(&event);
            return Some(event);
        }
        let modifiers = self.input.modifiers;
        let held = match self.gesture(event, scale, synthesized_touch) {
            Ok(gesture) => Held::Gesture(gesture),
            Err(event) => {
                let press = self.input.held.key_press(&event);
                Held::Input(event, modifiers, press)
            }
        };
        self.input.held.hold_at(place, held);
        None
    }

    /// `event` as what the pointer or a finger did, to wait: a press is aimed, at once, at the
    /// control under it, and what follows it belongs to it. Anything else is handed back.
    fn gesture(
        &mut self,
        event: WindowEvent,
        scale: f64,
        synthesized_touch: bool,
    ) -> Result<Gesture, WindowEvent> {
        let (pointer, at, pressed) = match &event {
            WindowEvent::MouseInput { state, button, .. } => (
                Some(Pointer::Button(*button)),
                self.input
                    .held
                    .pointer_at
                    .or_else(|| self.input.pointer_replay.position()),
                Some(*state == ElementState::Pressed),
            ),
            WindowEvent::CursorMoved { position, .. } => (None, Some(*position), None),
            WindowEvent::Touch(touch) => (
                Some(Pointer::Touch(touch.id)),
                Some(touch.location),
                match touch.phase {
                    TouchPhase::Started => Some(true),
                    TouchPhase::Ended | TouchPhase::Cancelled => Some(false),
                    TouchPhase::Moved => None,
                },
            ),
            _ => return Err(event),
        };
        let (press, stroke) = if let (Some(pointer), Some(true)) = (pointer, pressed) {
            let aim = at.and_then(|at| self.aim_at(at, scale));
            let press = press_of(&event);
            let held = &mut self.input.held;
            let id = held.next_stroke;
            held.next_stroke += 1;
            held.strokes.push(Stroke {
                id,
                pointer,
                aim,
                press,
                released: false,
                went: Went::Waiting,
            });
            (press, Some(id))
        } else {
            let held = &mut self.input.held;
            let stroke = pointer.map_or_else(|| held.open_button(), |pointer| held.stroke(pointer));
            stroke.map_or((None, None), |stroke| {
                let stroke = &mut held.strokes[stroke];
                stroke.released |= pressed == Some(false);
                (stroke.press, Some(stroke.id))
            })
        };
        Ok(Gesture {
            event,
            modifiers: self.input.modifiers,
            at,
            press,
            stroke,
            synthesized_touch,
        })
    }

    /// `event`, which goes on at once, where the press it follows went: a move or a release after
    /// a press that waited and went on to a control that had moved is moved as far, so a drag
    /// stays with what it pressed and a release lands where its press did.
    fn follow_stroke(&mut self, event: WindowEvent) -> WindowEvent {
        let held = &mut self.input.held;
        let stroke = match &event {
            WindowEvent::CursorMoved { .. } => held.open_button(),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button,
                ..
            } => held.stroke(Pointer::Button(*button)),
            WindowEvent::Touch(touch) if touch.phase != TouchPhase::Started => {
                held.stroke(Pointer::Touch(touch.id))
            }
            _ => None,
        };
        let Some(stroke) = stroke else {
            return event;
        };
        let Went::By(across, down) = held.strokes[stroke].went else {
            return event;
        };
        if HeldInput::points(&event).is_some_and(|(_, pressed)| !pressed) {
            held.strokes.remove(stroke);
        }
        moved(event, (across, down))
    }

    /// The control under `at`, in the window's pixels at `scale`, as the frame the person sees
    /// draws it.
    #[cfg(not(feature = "native"))]
    #[expect(
        clippy::unused_self,
        reason = "a window without controls to list aims at none"
    )]
    fn aim_at(&mut self, _: winit::dpi::PhysicalPosition<f64>, _: f64) -> Option<Aim> {
        None
    }

    /// Where the control `aim` names stands now, in the window's pixels at `scale`.
    #[cfg(not(feature = "native"))]
    #[expect(
        clippy::unused_self,
        reason = "a window without controls to list aims at none"
    )]
    fn aimed_at(&mut self, _: &Aim, _: f64) -> Option<winit::dpi::PhysicalPosition<f64>> {
        None
    }

    /// Keep the controls the frame just drawn shows while what the person does next may wait (something
    /// waits already, or the window awaits what a press made): a press made then is aimed at what
    /// they see, wherever the tree has moved it by then. A window that waits for nothing keeps
    /// none, and pays for no walk of its tree.
    #[cfg(feature = "native")]
    pub(super) fn keep_drawn_pointables(&mut self) {
        let waits = !self.input.held.is_empty()
            || self.press_awaits_answer()
            || awaits(self.root_widget.as_ref(), |widget| widget.awaits_answer());
        self.input.held.drawn = if waits {
            Some((self.layout.layouts, self.pointables()))
        } else {
            None
        };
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
                    Held::Input(..) | Held::Gesture(_) => None,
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
    fn holds_pointing(&self, pointer: Pointer, pressed: bool, place: usize) -> bool {
        if !pressed {
            return !self.input.held.pressed.contains(&pointer) && place > 0;
        }
        // While the tree holds widgets no frame has laid out, the click waits for that frame: what
        // it aimed at is found where the person sees it.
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
        let press = press_of(&event);
        self.input
            .held
            .hold_at(place, Held::Input(event, self.input.modifiers, press));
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
        let mut clicked = false;
        while let Some(next) = self.input.held.queue.front() {
            // The serial of the shell's input it comes after, and whether it waits for what the
            // window is about to show: the person's input and the shell's presses do, what the
            // bar and an assistive technology ask of the chrome does not.
            let (after, for_content) = match next {
                Held::Input(..) | Held::Gesture(_) => (None, true),
                #[cfg(feature = "native")]
                Held::Press(press) => (press.after, true),
                #[cfg(feature = "native")]
                Held::Action(action) => (action.after, false),
                Held::Bar(after, _) => (*after, false),
            };
            let input = match next {
                Held::Input(event, modifiers, _)
                | Held::Gesture(Gesture {
                    event, modifiers, ..
                }) => Some((event.clone(), *modifiers)),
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
                // Input waits above for a surface to go to.
                Some(Held::Input(event, modifiers, press)) => {
                    if let Some(surface) = surface {
                        self.give_input(surface, event, modifiers, press, false);
                    }
                }
                Some(Held::Gesture(gesture)) => {
                    if let Some(surface) = surface {
                        clicked |= matches!(gesture.event, WindowEvent::MouseInput { .. });
                        self.give_gesture(surface, gesture);
                    }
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
        // Once a click has gone, and no press it made is still held down, the pointer is back where
        // the person has it, so what it rests over learns it.
        if let (Some(surface), true, Some(position)) =
            (surface, clicked, self.input.held.pointer_at.or(pointer_now))
            && self.input.held.open_button().is_none()
        {
            let modifiers = self.input.modifiers;
            self.give_input(
                surface,
                WindowEvent::CursorMoved {
                    device_id: winit::event::DeviceId::dummy(),
                    position,
                },
                modifiers,
                None,
                false,
            );
        }
        gave
    }

    /// Give the window `gesture`, which waited: a press where the control it was aimed at stands
    /// now, or where it was made when it was aimed at none, or nowhere when that control is gone;
    /// what follows a press, where it went. Once a press went on, its release always goes on, so
    /// nothing is left held down.
    fn give_gesture(&mut self, surface: &dyn super::AppSurface, gesture: Gesture) {
        let stroke = self.input.held.stroke_of(gesture.stroke);
        let pressed = HeldInput::points(&gesture.event).map(|(_, pressed)| pressed);
        let went = match stroke {
            Some(stroke) if pressed == Some(true) => {
                let went = self.press_lands(stroke, gesture.at, surface.scale_factor());
                self.input.held.strokes[stroke].went = went;
                went
            }
            Some(stroke) => self.input.held.strokes[stroke].went,
            // What follows a press that went on at once goes where it was made.
            None => Went::By(0.0, 0.0),
        };
        if pressed == Some(false)
            && let Some(stroke) = stroke
        {
            self.input.held.strokes.remove(stroke);
        }
        let Went::By(across, down) = went else {
            return;
        };
        let at = gesture
            .at
            .map(|at| PhysicalPosition::new(at.x + across, at.y + down));
        let event = moved(gesture.event, (across, down));
        // A button acts where the pointer stands: the pointer goes where the press goes first.
        if let (WindowEvent::MouseInput { device_id, .. }, Some(position)) = (&event, at) {
            let device_id = *device_id;
            self.give_input(
                surface,
                WindowEvent::CursorMoved {
                    device_id,
                    position,
                },
                gesture.modifiers,
                None,
                gesture.synthesized_touch,
            );
        }
        self.give_input(
            surface,
            event,
            gesture.modifiers,
            gesture.press,
            gesture.synthesized_touch,
        );
    }

    /// Where the press of `stroke`, made `at`, goes on: as far as the control it was aimed at has
    /// moved, or where it was made when it was aimed at none; nowhere when that control is gone,
    /// cannot be told from its namesakes, or is covered.
    fn press_lands(
        &mut self,
        stroke: usize,
        at: Option<PhysicalPosition<f64>>,
        scale: f64,
    ) -> Went {
        let (Some(aim), Some(at)) = (self.input.held.strokes[stroke].aim.clone(), at) else {
            return Went::By(0.0, 0.0);
        };
        match self.aimed_at(&aim, scale) {
            Some(landing) => Went::By(landing.x - at.x, landing.y - at.y),
            None => Went::Nowhere,
        }
    }

    /// Give the window `event`, which waited, as if just made, with the modifiers held as it was.
    /// A press goes as the press it was: a control it reaches names the serial the person's press
    /// was delivered with, never that of the newest input, which has not been handed on yet.
    fn give_input(
        &mut self,
        surface: &dyn super::AppSurface,
        event: WindowEvent,
        modifiers: Modifiers,
        press: Option<u32>,
        synthesized_touch: bool,
    ) {
        let now = std::mem::replace(&mut self.input.modifiers, modifiers);
        let newest = press.map(|press| {
            let newest = tilo_ui_base::press::current();
            tilo_ui_base::press::note(press);
            newest
        });
        self.input.held.giving = true;
        self.surface_input(surface, event, synthesized_touch);
        self.input.held.giving = false;
        match newest {
            Some(Some(newest)) => tilo_ui_base::press::note(newest),
            Some(None) => tilo_ui_base::press::unhandled(),
            None => {}
        }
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
