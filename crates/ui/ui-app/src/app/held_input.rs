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
//! done, one at a time, and stops again where one of them makes the window wait once more. No
//! clock hands it on: what waits for an answer waits until the answer comes, or the call fails,
//! or the app is gone, since a slow app's next view is still the one the person typed for. What
//! waits longer than the person can be thought to still mean it
//! ([`tilo_ui_base::interaction::HELD_INPUT_CEILING`]) is let go, never handed on, and the window
//! says so.
//!
//! A click is the person's press of what they saw under the pointer: when it goes on, it lands on
//! that control wherever the frame drawn since has moved it, and on nothing once that control is
//! gone, cannot be told from its namesakes, or has something drawn over it. A click that reached
//! no control (a gap, words, a control that took no press then) goes where it was made, and only
//! while no control stands there. Once a press went on, the rest of it (its drag, its release)
//! goes on with it, so nothing is left held down.
//!
//! Each window keeps its own queue: what the person does in one window never waits on another.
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
    /// Input the person gave, with the modifiers held as they gave it, the serial of the press
    /// it makes ([`press_of`]), and whether what the person did in the bar went on ahead of it
    /// (a search the bar opened): it is the app's, never the chrome's.
    Input(WindowEvent, Modifiers, Option<u32>, bool),
    /// A press, move or release of the pointer, or a finger's touch, and where it was made.
    Gesture(Gesture),
    /// A press the shell made in the window.
    #[cfg(feature = "native")]
    Press(super::HeldPress),
    /// An action an assistive technology asked of the window.
    #[cfg(feature = "native")]
    Action(super::HeldAction),
    /// What the person did in the window's bar, after the input with the serial it names, and the
    /// press serial that made it: an invocation it runs names that press, never whatever the
    /// window handled last.
    #[cfg(any(feature = "native", test))]
    Bar(
        Option<u32>,
        Option<u32>,
        crate::window_toolbar::ToolbarEvent,
    ),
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
    /// What the person did in the bar went on ahead of it: it waits while the chrome has them.
    overtaken: bool,
}

/// A press of a button or a finger that waited, and what became of it: what follows it (the
/// pointer's moves, its release, the finger's moves and lift) goes where it went.
#[derive(Debug)]
struct Stroke {
    /// Which stroke it is: a button pressed twice before either went on makes two.
    id: u64,
    pointer: Pointer,
    /// The control the press was aimed at: none when it reached no control.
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
    /// Where the person's pointer is, as the last move they made put it: none once it left the
    /// window.
    pointer_at: Option<PhysicalPosition<f64>>,
    /// The pointer left the window, and has not come back.
    left: bool,
    /// The keys whose press waits, each with its serial: its release is that press too.
    keys: Vec<(KeyId, Option<u32>)>,
    /// The keys whose press the window let go before it went on: their release goes with it,
    /// never handed on alone for an app that saw nothing down.
    dropped_keys: Vec<KeyId>,
    /// The buttons and touches whose press the window let go likewise: their release goes with
    /// the press, never handed on alone.
    dropped_pointers: Vec<Pointer>,
    /// How many of what waits the shell sent (a press, an assistive technology's action, what was
    /// done in the bar): while none waits, input takes its place at the end of the queue.
    shells: usize,
    /// When the queue began to hold, or last handed something on: what still waits
    /// [`tilo_ui_base::interaction::HELD_INPUT_CEILING`] from then is let go.
    since: Option<tilo_process_services::time::Instant>,
    /// When the window last looked at what waits: a deadline that came due before then was
    /// served, and wakes the window no more.
    looked: Option<tilo_process_services::time::Instant>,
}

/// The id the next stroke takes: one per process, so a press handed on from the window that stood
/// in for an app is never taken for one made since.
static NEXT_STROKE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// What a window that stood in for an app held, for the app that takes its place: what waits,
/// and the presses and keys what waits belongs to.
#[derive(Debug, Default)]
#[cfg(feature = "native")]
pub(crate) struct Handed {
    queue: VecDeque<Held>,
    strokes: Vec<Stroke>,
    keys: Vec<(KeyId, Option<u32>)>,
    dropped_keys: Vec<KeyId>,
    dropped_pointers: Vec<Pointer>,
}

/// Whether what the person did in the window's bar is a part of the app's own (its action, its
/// location field): it goes to the app behind what the person did before it, as a press in the
/// window does. The bar's search, History and the rest are the window's chrome, reached whatever
/// the app is doing.
#[cfg(any(feature = "native", test))]
pub(super) fn for_app(event: &crate::window_toolbar::ToolbarEvent) -> bool {
    use crate::window_toolbar::ToolbarEvent;
    // Only what the window's own chrome does runs ahead of the app's input. Everything else,
    // including the bar's Back, Forward and ToggleSidebar and a search's replace, acts on the app
    // and waits in its order.
    !matches!(
        event,
        ToolbarEvent::Search { .. }
            | ToolbarEvent::SearchOptions { .. }
            | ToolbarEvent::SearchCover { .. }
            | ToolbarEvent::SearchStep { .. }
            | ToolbarEvent::SearchClose
            | ToolbarEvent::History
            | ToolbarEvent::Floating { .. }
    )
}

/// Whether `held` is what the shell sent: it waits only for the input it came after.
fn from_shell(held: &Held) -> bool {
    !matches!(held, Held::Input(..) | Held::Gesture(_))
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

    /// Whether the pointer's moves wait: a button's press waits, or its release does, so they are
    /// the drag it makes or come after it.
    fn drags(&self) -> bool {
        self.strokes.iter().any(|stroke| {
            matches!(stroke.pointer, Pointer::Button(_)) && stroke.went == Went::Waiting
        })
    }

    /// The pointer left the window, or the window lost the keyboard: a button's press that went
    /// on and whose release never came is over, so the moves after it are the person's own.
    fn lost_pointer(&mut self) {
        self.strokes.retain(|stroke| {
            !matches!(stroke.pointer, Pointer::Button(_)) || stroke.went == Went::Waiting
        });
    }

    /// The key `event` names, when it is a key.
    /// Whether `event` is the release, or a repeat, of a key whose press the window let go: it
    /// never went on, so its release is dropped rather than handed on for a key nothing pressed.
    /// A fresh press of the same key starts its own.
    fn forget_dropped_key(&mut self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return false;
        };
        let Some(id) = Self::key_of(event) else {
            return false;
        };
        if key.state == ElementState::Pressed && !key.repeat {
            self.dropped_keys.retain(|dropped| *dropped != id);
            return false;
        }
        let Some(at) = self.dropped_keys.iter().position(|dropped| *dropped == id) else {
            return false;
        };
        if key.state == ElementState::Released {
            self.dropped_keys.remove(at);
        }
        true
    }

    /// Whether `event` lets go of a button or finger whose press the window let go: it never went
    /// on, so its release is dropped rather than handed on for a press nothing made. A fresh
    /// press of the same pointer starts its own.
    fn forget_dropped_pointer(&mut self, event: &WindowEvent) -> bool {
        let Some((pointer, pressed)) = Self::points(event) else {
            return false;
        };
        if pressed {
            self.dropped_pointers.retain(|dropped| *dropped != pointer);
            return false;
        }
        let Some(at) = self
            .dropped_pointers
            .iter()
            .position(|dropped| *dropped == pointer)
        else {
            return false;
        };
        self.dropped_pointers.remove(at);
        true
    }

    fn key_of(event: &WindowEvent) -> Option<KeyId> {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return None;
        };
        Some(match key.physical_key {
            winit::keyboard::PhysicalKey::Unidentified(_) => {
                KeyId::Logical(key.logical_key.clone())
            }
            physical @ winit::keyboard::PhysicalKey::Code(_) => KeyId::Physical(physical),
        })
    }

    /// Where the release of the key `event` presses waits, while `event` is a key press: a key
    /// let go of goes with its press, never held down behind what was typed after it.
    fn release_of(&self, event: &WindowEvent) -> Option<usize> {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return None;
        };
        if key.state != ElementState::Pressed || key.repeat {
            return None;
        }
        let id = Self::key_of(event);
        self.queue.iter().position(|held| {
            matches!(held, Held::Input(release @ WindowEvent::KeyboardInput { event: up, .. }, ..)
                if up.state == ElementState::Released && Self::key_of(release) == id)
        })
    }

    /// Whether `event` lets go of a key whose press does not wait: its press went on (or was
    /// never held), so the release goes with it, now, whatever the window waits for.
    fn release_without_waiting_press(&self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return false;
        };
        if key.state != ElementState::Released {
            return false;
        }
        let id = Self::key_of(event);
        !self.queue.iter().any(|held| {
            matches!(held, Held::Input(press @ WindowEvent::KeyboardInput { event: down, .. }, ..)
                if !down.repeat && down.state == ElementState::Pressed && Self::key_of(press) == id)
        })
    }

    /// Whether `event` repeats a key held down whose press, or an earlier repeat, still waits: a
    /// key held while the window waits repeats once when it goes on, not in a burst.
    fn repeats_waiting(&self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return false;
        };
        if !key.repeat {
            return false;
        }
        let id = Self::key_of(event);
        self.queue.iter().any(|held| {
            matches!(held, Held::Input(waiting @ WindowEvent::KeyboardInput { event: down, .. }, ..)
                if down.state == ElementState::Pressed && Self::key_of(waiting) == id)
        })
    }

    /// The serial of the press the key `event` makes or lets go of: its own as it is pressed,
    /// kept for its release. A key held down that repeats is still the press it began as.
    fn key_press(&mut self, event: &WindowEvent) -> Option<u32> {
        let Some(id) = Self::key_of(event) else {
            return press_of(event);
        };
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return press_of(event);
        };
        if key.repeat
            && let Some((_, press)) = self.keys.iter().find(|(held, _)| *held == id)
        {
            return *press;
        }
        if key.state == ElementState::Pressed {
            let press = press_of(event);
            self.keys.retain(|(held, _)| *held != id);
            self.keys.push((id, press));
            return press;
        }
        let held = self.keys.iter().position(|(held, _)| *held == id)?;
        self.keys.remove(held).1
    }

    /// Whether anything but what was done in the bar waits.
    #[cfg(test)]
    pub(crate) fn holds_more_than_bar_events(&self) -> bool {
        self.queue.iter().any(|held| !matches!(held, Held::Bar(..)))
    }

    /// A key `event` lets go of: the repeats it made while held, still waiting behind the
    /// window's work, would press it again with nothing to let it go.
    fn let_go_of_repeats(&mut self, event: &WindowEvent) {
        let WindowEvent::KeyboardInput { event: key, .. } = event else {
            return;
        };
        if key.state != ElementState::Released {
            return;
        }
        let id = Self::key_of(event);
        self.queue.retain(|held| match held {
            Held::Input(repeat @ WindowEvent::KeyboardInput { event, .. }, ..) => {
                !(event.repeat && Self::key_of(repeat) == id)
            }
            _ => true,
        });
        self.shells = self.queue.iter().filter(|held| from_shell(held)).count();
    }

    /// A frame is owed to look at what waits, at `now`: what came due by then wakes nothing more.
    #[cfg(feature = "native")]
    pub(crate) fn looked_at(&mut self, now: tilo_process_services::time::Instant) {
        self.looked = Some(now);
    }

    /// Whether anything waits.
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Whether the person's own input waits: what they do in the app's part of the bar goes
    /// behind it.
    pub(crate) fn holds_person_input(&self) -> bool {
        self.queue.len() > self.shells
    }

    /// Hold `held` behind what waits already.
    #[cfg(any(feature = "native", test))]
    pub(crate) fn hold(&mut self, held: Held) {
        let place = self.queue.len();
        self.hold_at(place, held);
    }

    /// Hold `held`, input the window reads now, at `place` ([`super::App::input_place`]).
    fn hold_at(&mut self, place: usize, held: Held) {
        self.began();
        self.shells += usize::from(from_shell(&held));
        self.queue.insert(place, held);
    }

    /// Take what waits first.
    fn pop_front(&mut self) -> Option<Held> {
        let held = self.queue.pop_front()?;
        self.shells -= usize::from(from_shell(&held));
        Some(held)
    }

    /// Take the bar event at `place`: what the person did in the bar came from the shell, so the
    /// count of what waits from the shell follows it out.
    #[cfg(any(feature = "native", test))]
    fn take_bar(
        &mut self,
        place: usize,
    ) -> Option<(Option<u32>, crate::window_toolbar::ToolbarEvent)> {
        if !matches!(self.queue.get(place), Some(Held::Bar(..))) {
            return None;
        }
        let Some(Held::Bar(_, press, event)) = self.queue.remove(place) else {
            return None;
        };
        self.shells = self.shells.saturating_sub(1);
        Some((press, event))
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
    #[cfg(feature = "native")]
    pub(crate) fn push_front(&mut self, held: Held) {
        self.shells += usize::from(from_shell(&held));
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

    /// The window stands in for an app on its way ([`Self::stands_in`]).
    #[cfg(all(test, feature = "native", feature = "host"))]
    pub(crate) fn stand_in(&mut self) {
        self.stands_in = true;
    }

    #[cfg(feature = "native")]
    /// What the window that stood in held, for the app that takes its place.
    pub(crate) fn hand_on(&mut self) -> Handed {
        self.since = None;
        self.shells = 0;
        Handed {
            queue: std::mem::take(&mut self.queue),
            strokes: std::mem::take(&mut self.strokes),
            keys: std::mem::take(&mut self.keys),
            dropped_keys: std::mem::take(&mut self.dropped_keys),
            dropped_pointers: std::mem::take(&mut self.dropped_pointers),
        }
    }

    #[cfg(feature = "native")]
    /// Take what the window that stood in for this app held, ahead of anything done since.
    pub(crate) fn take_over(&mut self, handed: Handed) {
        let Handed {
            mut queue,
            mut strokes,
            mut keys,
            mut dropped_keys,
            mut dropped_pointers,
        } = handed;
        if !queue.is_empty() {
            self.began();
        }
        self.shells += queue.iter().filter(|held| from_shell(held)).count();
        queue.append(&mut self.queue);
        self.queue = queue;
        strokes.append(&mut self.strokes);
        self.strokes = strokes;
        keys.append(&mut self.keys);
        self.keys = keys;
        dropped_keys.append(&mut self.dropped_keys);
        self.dropped_keys = dropped_keys;
        dropped_pointers.append(&mut self.dropped_pointers);
        self.dropped_pointers = dropped_pointers;
    }

    /// Let go of the person's input that still waits, and of what they did in the app's part of
    /// the bar behind it: it waited longer than they can be thought to still mean it. Whether
    /// anything was let go.
    fn let_go(&mut self) -> bool {
        let before = self.queue.len();
        let mut dropped = Vec::new();
        let mut dropped_pointers = Vec::new();
        self.queue.retain(|held| match held {
            Held::Input(event, ..) => {
                // A press let go was never handed on: its release goes with it.
                if matches!(event, WindowEvent::KeyboardInput { event: key, .. }
                    if key.state == ElementState::Pressed && !key.repeat)
                    && let Some(key) = Self::key_of(event)
                {
                    dropped.push(key);
                }
                false
            }
            Held::Gesture(gesture) => {
                if let Some((pointer, true)) = Self::points(&gesture.event) {
                    dropped_pointers.push(pointer);
                }
                false
            }
            #[cfg(any(feature = "native", test))]
            Held::Bar(_, _, event) => !for_app(event),
            #[cfg(feature = "native")]
            Held::Press(_) | Held::Action(_) => true,
        });
        self.dropped_keys.extend(dropped);
        self.dropped_pointers.extend(dropped_pointers);
        self.shells = self.queue.iter().filter(|held| from_shell(held)).count();
        // A press let go never went on: nothing of it is held down.
        self.strokes.retain(|stroke| stroke.went != Went::Waiting);
        self.queue.len() != before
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

/// Whether what `root` shows waits for the person's input now: an app's answer is on its way
/// ([`Widget::awaits_answer`]) and its rule says this key belongs to what the answer opens
/// ([`Widget::keeps_input`]). One rule for a key made now and for one already waiting, so what
/// waits and what goes on are judged alike.
fn waits_answer(root: &mut dyn Widget, event: &WindowEvent, modifiers: Modifiers) -> bool {
    awaits(root, |widget| widget.awaits_answer()) && root.keeps_input(event, modifiers)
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
        if self.input.held.forget_dropped_key(&event)
            || self.input.held.forget_dropped_pointer(&event)
        {
            return None;
        }
        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                self.input.held.pointer_at = Some(*position);
                self.input.held.left = false;
            }
            WindowEvent::CursorEntered { .. } => self.input.held.left = false,
            WindowEvent::CursorLeft { .. } => {
                self.input.held.pointer_at = None;
                self.input.held.left = true;
                self.input.held.lost_pointer();
            }
            WindowEvent::Focused(false) => self.input.held.lost_pointer(),
            _ => {}
        }
        if self.input.held.misses(&event) || self.input.held.repeats_waiting(&event) {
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
        } else if matches!(
            event,
            WindowEvent::Focused(_)
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::Ime(Ime::Enabled | Ime::Disabled)
        ) {
            // The window gaining or losing the keyboard, the pointer leaving it and an input
            // method starting or ending come after what the person did before them.
            place > 0
        } else {
            false
        };
        if !held {
            let event = self.follow_stroke(event);
            self.note_pointer(&event);
            self.input.held.let_go_of_repeats(&event);
            return Some(event);
        }
        let modifiers = self.input.modifiers;
        let held = match self.gesture(event, scale, synthesized_touch) {
            Ok(gesture) => Held::Gesture(gesture),
            Err(event) => {
                let press = self.input.held.key_press(&event);
                Held::Input(event, modifiers, press, false)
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
            let id = NEXT_STROKE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
            overtaken: false,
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
        clippy::needless_pass_by_ref_mut,
        reason = "a window without controls to list aims at none; the native build's takes the window mutably"
    )]
    fn aim_at(&mut self, _: winit::dpi::PhysicalPosition<f64>, _: f64) -> Option<Aim> {
        None
    }

    /// Where the control `aim` names stands now, in the window's pixels at `scale`.
    #[cfg(not(feature = "native"))]
    #[expect(
        clippy::unused_self,
        clippy::needless_pass_by_ref_mut,
        reason = "a window without controls to list aims at none; the native build's takes the window mutably"
    )]
    fn aimed_at(&mut self, _: &Aim, _: f64) -> Option<winit::dpi::PhysicalPosition<f64>> {
        None
    }

    /// Whether a press at a place reaches no control now.
    #[cfg(not(feature = "native"))]
    #[expect(
        clippy::unused_self,
        clippy::needless_pass_by_ref_mut,
        reason = "a window without controls to list reaches none; the native build's takes the window mutably"
    )]
    fn reaches_none(&mut self, _: winit::dpi::PhysicalPosition<f64>, _: f64) -> bool {
        true
    }

    /// Where input the window reads now takes its place in what waits: before what the shell
    /// sent after input the window had not read yet (a press, an assistive technology's action,
    /// what was done in the bar), since this is that input or input made before it.
    fn input_place(&self) -> usize {
        if self.input.held.shells == 0 {
            return self.input.held.queue.len();
        }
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
                    #[cfg(any(feature = "native", test))]
                    Held::Bar(after, _, _) => *after,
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
        // A key let go whose press went on goes with it: what follows the person's holding of
        // the key never sees it down for longer than they held it.
        if self.input.held.release_without_waiting_press(event) {
            return false;
        }
        // A field that has asked for the keyboard holds every key, Enter, Escape and a chord
        // alike, until the keyboard is there: what the person types in the gap is that field's,
        // never the one the keyboard is leaving.
        if self.focus_awaiting() {
            return true;
        }
        if place > 0 || self.press_awaits_answer() {
            return true;
        }
        waits_answer(self.root_widget.as_mut(), event, self.input.modifiers)
    }

    /// Whether a field in the window has asked for the keyboard and does not have it yet
    /// ([`Widget::wants_focus`]), or a request it made waits for a control the layout has not
    /// drawn: what the person types waits for the frame that places it, or the ceiling.
    fn focus_awaiting(&self) -> bool {
        let pending = self
            .pending_focus
            .as_deref()
            .filter(|id| !id.is_empty())
            .is_some_and(|id| {
                tilo_ui_base::widget::find_test_id(self.root_widget.as_ref(), id)
                    .is_none_or(|widget| !widget.is_focused())
            });
        pending || tilo_ui_base::widget::waits_for_focus(self.root_widget.as_ref())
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
            || self.window_box.is_open()
            || self.window_search_open()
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
    fn still_waits(&mut self, input: Option<&(WindowEvent, Modifiers)>, overtaken: bool) -> bool {
        // A key let go whose press went on goes with it, whatever the window still waits for:
        // nothing of the person's is left held down behind the window's work.
        if let Some((event, _)) = input
            && self.input.held.release_without_waiting_press(event)
        {
            return false;
        }
        // What the bar went on ahead of is the app's, never the chrome's: it waits while the
        // chrome has the person (the search the bar opened).
        if overtaken && self.chrome_takes_input() {
            return true;
        }
        if self.input.held.awaits_content(self.root_widget.as_ref())
            || self.press_awaits_answer()
            || self.focus_awaiting()
        {
            return true;
        }
        match input {
            Some((event, modifiers)) if HeldInput::types(event) => {
                waits_answer(self.root_widget.as_mut(), event, *modifiers)
            }
            _ => awaits(self.root_widget.as_ref(), |widget| widget.awaits_answer()),
        }
    }

    /// When the window must look at what waits again with nothing else to wake it: when what
    /// the person did has waited too long to still be meant ([`Self::let_go_of_stale_input`]),
    /// and the patience of a press of the shell's whose control is not drawn yet.
    pub(crate) fn held_input_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let work = self
            .input
            .held
            .since
            .filter(|_| self.input.held.holds_person_input())
            .and_then(|since| since.checked_add(tilo_ui_base::interaction::HELD_INPUT_CEILING));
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
            self.input.held.let_go_of_repeats(&event);
            return false;
        }
        let place = self.input_place();
        let press = self.input.held.key_press(&event);
        self.input.held.hold_at(
            place,
            Held::Input(event, self.input.modifiers, press, false),
        );
        true
    }

    /// The app the window shows owes work it will never answer: its connection or its instance
    /// ended. Every press and call it owed ends now, rather than holding the person's input until
    /// the ceiling, what waited for it is let go, and the window says why.
    pub(crate) fn end_unanswered_work(&mut self) {
        let owed = self
            .actions
            .local_invocations
            .values()
            .any(|local| local.press.is_some());
        self.actions
            .local_invocations
            .retain(|_, local| local.press.is_none());
        self.actions.directed_invocations.clear();
        #[cfg(feature = "native")]
        {
            // A press the shell made on a control the app never drew has nobody to take it now.
            self.input
                .held
                .queue
                .retain(|held| !matches!(held, Held::Press(_)));
        }
        let let_go = self.input.held.let_go();
        self.input.held.settle();
        if owed || let_go {
            #[cfg(feature = "native")]
            let name = self
                .window
                .shown_title
                .clone()
                .or_else(|| self.window.title.clone());
            #[cfg(not(feature = "native"))]
            let name = self.window.title.clone();
            let said = match name.filter(|name| !name.trim().is_empty()) {
                Some(app) => tilo_ui_base::i18n::widget_format(
                    "held-input-app-ended",
                    &[("app", app.into())],
                ),
                None => tilo_ui_base::i18n::widget_format("held-input-app-ended-unnamed", &[]),
            };
            crate::control_notice::say_in_window(&said);
        }
        self.needs_sync = true;
    }

    /// Let go of what the person did that has waited [`tilo_ui_base::interaction::HELD_INPUT_CEILING`]
    /// for the window: never handed on into a view they stopped expecting, and said in the
    /// window, so they know to do it again.
    fn let_go_of_stale_input(&mut self) {
        let Some(since) = self.input.held.since else {
            return;
        };
        let due = since
            .checked_add(tilo_ui_base::interaction::HELD_INPUT_CEILING)
            .unwrap_or(since);
        if tilo_process_services::time::now() < due || !self.input.held.let_go() {
            return;
        }
        self.input.held.since = Some(tilo_process_services::time::now());
        self.input.held.settle();
        #[cfg(feature = "native")]
        let name = self
            .window
            .shown_title
            .clone()
            .or_else(|| self.window.title.clone());
        #[cfg(not(feature = "native"))]
        let name = self.window.title.clone();
        let said = match name.filter(|name| !name.trim().is_empty()) {
            Some(app) => tilo_ui_base::i18n::widget_format(
                "held-input-not-delivered",
                &[("app", app.into())],
            ),
            None => tilo_ui_base::i18n::widget_format("held-input-not-delivered-unnamed", &[]),
        };
        crate::control_notice::say_in_window(&said);
    }

    /// Hand on what waits, in order, while nothing is awaited, each input with the modifiers held
    /// as it was made; stop where one of them makes the window wait again. Input goes only to a
    /// `surface`: without one, the queue stops at the first input. Whether anything went.
    pub(crate) fn give_held(&mut self, surface: Option<&dyn super::AppSurface>) -> bool {
        self.let_go_of_stale_input();
        let mut gave = false;
        // Where the pointer is now: a click that waited goes where it was made, and the pointer is
        // back here once it has, so what it rests over learns it.
        let pointer_now = self.input.pointer_replay.position();
        let mut clicked = false;
        while let Some(next) = self.input.held.queue.front() {
            // Reflow can temporarily leave a control without bounds even when
            // the tree kept its structure. Resolve a press aimed at a control
            // after layout, without delaying unrelated pointer input.
            if self.layout.layout_dirty
                && let Held::Gesture(gesture) = next
                && matches!(HeldInput::points(&gesture.event), Some((_, true)))
                && let Some(index) = self.input.held.stroke_of(gesture.stroke)
                && self.input.held.strokes[index].aim.is_some()
            {
                break;
            }
            // The serial of the shell's input it comes after, and whether it waits for what the
            // window is about to show: the person's input and the shell's presses do, what the
            // bar and an assistive technology ask of the chrome does not.
            let (after, for_content, overtaken) = match next {
                Held::Input(.., overtaken) => (None, true, *overtaken),
                Held::Gesture(gesture) => (None, true, gesture.overtaken),
                #[cfg(feature = "native")]
                Held::Press(press) => (press.after, true, false),
                #[cfg(feature = "native")]
                Held::Action(action) => (action.after, false, false),
                #[cfg(any(feature = "native", test))]
                Held::Bar(after, _, event) => (*after, for_app(event), false),
            };
            let input = match next {
                Held::Input(event, modifiers, ..)
                | Held::Gesture(Gesture {
                    event, modifiers, ..
                }) => Some((event.clone(), *modifiers)),
                #[cfg(any(feature = "native", test))]
                _ => None,
            };
            if after.is_some_and(|serial| !self.floating.window_bar.handled(serial))
                || (input.is_some() && surface.is_none())
                || (for_content && self.still_waits(input.as_ref(), overtaken))
            {
                break;
            }
            match self.input.held.pop_front() {
                // Input waits above for a surface to go to.
                Some(Held::Input(event, modifiers, press, _)) => {
                    if let Some(surface) = surface {
                        // A key let go of whose press goes on goes with it, wherever the release
                        // waits: nothing of the person's is held down behind what was typed
                        // after it.
                        let release = self.input.held.release_of(&event);
                        self.give_input(surface, event, modifiers, press, false);
                        if let Some(at) = release
                            && let Some(Held::Input(up, modifiers, press, _)) =
                                self.input.held.queue.remove(at)
                        {
                            self.input.held.let_go_of_repeats(&up);
                            self.give_input(surface, up, modifiers, press, false);
                        }
                    }
                }
                Some(Held::Gesture(gesture)) => {
                    if let Some(surface) = surface {
                        clicked |= matches!(gesture.event, WindowEvent::MouseInput { .. });
                        let pressed = HeldInput::points(&gesture.event)
                            .is_some_and(|(_, pressed)| pressed)
                            .then_some(gesture.stroke)
                            .flatten();
                        self.give_gesture(surface, gesture);
                        if let Some(stroke) = pressed {
                            self.give_rest_of_stroke(surface, stroke);
                        }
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
                #[cfg(any(feature = "native", test))]
                Some(Held::Bar(_, press, event)) => self.run_bar_event(&event, press),
                None => break,
            }
            gave = true;
            // What waits behind it waits from now on.
            self.input.held.since = Some(tilo_process_services::time::now());
        }
        // What the person did in the bar is the window's: a ready bar action runs ahead of what
        // waits for the app, in its place in the bar, stopping at the first that waits.
        #[cfg(any(feature = "native", test))]
        self.run_bar_events_behind_app_answer();
        self.input.held.settle();
        self.input.held.looked = Some(tilo_process_services::time::now());
        // Once a click has gone, and no press it made is still held down, the pointer is back where
        // the person has it, so what it rests over learns it.
        let pointer = self
            .input
            .held
            .pointer_at
            .or(pointer_now.filter(|_| !self.input.held.left));
        if let (Some(surface), true, Some(position)) = (surface, clicked, pointer)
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

    /// What the person did in the window's bar behind what waits for the app goes on now, as its
    /// chrome: the bar is the window's, never the app's, and waits only for the input the shell
    /// sent before it to be read, and for what they did in the bar before. The app's own part of
    /// it (its actions, its location field) waits in its turn behind what the person did before it.
    #[cfg(any(feature = "native", test))]
    fn run_bar_events_behind_app_answer(&mut self) {
        while let Some(at) = self
            .input
            .held
            .queue
            .iter()
            .position(|held| matches!(held, Held::Bar(..)))
        {
            let Some(Held::Bar(after, _, event)) = self.input.held.queue.get(at) else {
                break;
            };
            if for_app(event)
                || after.is_some_and(|serial| !self.floating.window_bar.handled(serial))
            {
                break;
            }
            // What waits ahead of it is the app's: whatever the bar opens now, it stays the
            // app's, and waits while the chrome has the person.
            for held in self.input.held.queue.range_mut(..at) {
                match held {
                    Held::Input(.., overtaken) => *overtaken = true,
                    Held::Gesture(gesture) => gesture.overtaken = true,
                    _ => {}
                }
            }
            let Some((press, event)) = self.input.held.take_bar(at) else {
                break;
            };
            self.run_bar_event(&event, press);
        }
    }

    /// Give the window the rest of the press `stroke`, which went on (its drag, its release), now:
    /// what the press started is never left held down behind what waits for the window.
    fn give_rest_of_stroke(&mut self, surface: &dyn super::AppSurface, stroke: u64) {
        while let Some(at) = self.input.held.queue.iter().position(
            |held| matches!(held, Held::Gesture(gesture) if gesture.stroke == Some(stroke)),
        ) {
            let Some(Held::Gesture(gesture)) = self.input.held.queue.remove(at) else {
                break;
            };
            self.give_gesture(surface, gesture);
        }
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
    /// moved; nowhere when that control is gone, cannot be told from its namesakes, or has
    /// something drawn over it. A press that reached no control goes where it was made while no
    /// control stands there, else nowhere: a gap, or a control that took no press, is never
    /// another control's press once the window changed under it.
    fn press_lands(
        &mut self,
        stroke: usize,
        at: Option<PhysicalPosition<f64>>,
        scale: f64,
    ) -> Went {
        let Some(at) = at else {
            // Made where the window never learnt: it cannot be put anywhere.
            return Went::Nowhere;
        };
        match self.input.held.strokes[stroke].aim.clone() {
            Some(aim) => match self.aimed_at(&aim, scale) {
                Some(landing) => Went::By(landing.x - at.x, landing.y - at.y),
                None => Went::Nowhere,
            },
            None if self.reaches_none(at, scale) => Went::By(0.0, 0.0),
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
        // What the queue hands on waited for what the window was about to show: a letter typed
        // for the field an answer opens is its, never one the person typed at what they saw.
        tilo_ui_base::interaction::handle_waited_input(|| {
            self.surface_input(surface, event, synthesized_touch);
        });
        self.input.held.giving = false;
        match newest {
            Some(Some(newest)) => tilo_ui_base::press::note(newest),
            Some(None) => tilo_ui_base::press::unhandled(),
            None => {}
        }
        self.input.modifiers = now;
    }

    /// Whether `event` is a pointer going down somewhere, which the person sees at once.
    pub(super) fn pointer_press_before_held_keys(event: &WindowEvent) -> bool {
        matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } | WindowEvent::Touch(winit::event::Touch {
                phase: TouchPhase::Started,
                ..
            })
        )
    }

    /// A field the window's tree named took the keyboard now: what the person typed while it was
    /// on its way goes there, in order, rather than waiting for a frame that owes it nothing more.
    /// What still waits on an app's answer stays, by the same rule that holds a key made now.
    pub(super) fn hand_on_what_waited_for_focus(&mut self, surface: &dyn super::AppSurface) {
        if self.input.held.giving || !self.input.held.holds_person_input() {
            return;
        }
        let _ = self.release_held_input(surface);
    }

    /// A pointer press while keys wait for a field's keyboard: the keys were typed for that
    /// field, so they go there first, in order, and the press then puts the keyboard where the
    /// person pointed.
    pub(super) fn hand_on_keys_before_pointer(&mut self, surface: &dyn super::AppSurface) {
        if self.input.held.is_empty() || !self.focus_awaiting() {
            return;
        }
        self.apply_focus_request();
        let _ = self.release_held_input(surface);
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

    /// This window stands in for an app still on its way to it: what is typed in it waits for that
    /// app ([`Self::hand_on_held_input`]).
    #[cfg(all(test, feature = "native", feature = "host"))]
    pub(crate) fn stand_in_for_arriving_app(&mut self) {
        self.input.held.stand_in();
    }

    /// What this window held while it stood in for the app that takes its place.
    #[cfg(feature = "native")]
    pub(crate) fn hand_on_held_input(&mut self) -> Handed {
        self.input.held.hand_on()
    }

    /// Take what the window that stood in for this app held.
    #[cfg(feature = "native")]
    pub(crate) fn take_over_held_input(&mut self, held: Handed) {
        self.input.held.take_over(held);
    }
}
