//! The one place a device says its presence in one workspace: the daemon's, over the live
//! session it holds.
//!
//! What the device says is put together from the parts that know it: the person's shell, while
//! a desktop session runs, says who they are, where they point and the caret in their screen
//! ([`Speaker::set_shell`]); the device's own apps say what they do in their records
//! ([`Speaker::set_app_word`]); a call the device joined says the channel it is in
//! ([`Speaker::set_joined`]); and a bridge says the people it carries in from another service
//! ([`Speaker::set_bridged`]). A device says a word only while a person is there: their shell
//! runs, or one of its apps took them into a call, which the device then says from its
//! certificate. A device nobody is at, a server that only keeps the workspace, says nothing and
//! is never listed as here. The board diffs the whole word against what it said last and publishes only what
//! moved, on its one schedule, with the keepalives that keep the device listed
//! ([`crate::presence::Board::due`]).
//!
//! What everyone else says is heard here too: their words in their apps are handed on to this
//! device's apps as they change ([`Speaker::on_heard`]), and the calls they are in read off the
//! same board ([`Speaker::calls`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use collab_types::MemberId;
use collab_types::presence::{Payload, Persona, Presence, PresenceKey, ShellPresence};
use tilo_lock::MutexRecover as _;

use crate::live::Track;
use crate::live_session::{Heard, LiveSession};
use crate::presence::{Board, BridgedMember, Call, Device, LiveCall, Own, Present};

/// How long the schedule waits at most between two looks at what is due: a word set from
/// elsewhere wakes it at once.
const IDLE: Duration = Duration::from_secs(1);

/// What hears every other member's word in an app as it changes: who said it, the persona it is
/// when an app's persona said it, and the frame.
pub type Heard2Apps = Arc<dyn Fn(&MemberId, Option<&Persona>, &Presence) + Send + Sync>;

/// One member's word in one app under one key, as it was last handed on.
type Word = (MemberId, String, PresenceKey);

/// One workspace's presence as this device says and hears it.
pub struct Speaker {
    session: Arc<LiveSession>,
    state: Mutex<State>,
    moved: tokio::sync::Notify,
    heard: Mutex<Option<Heard2Apps>>,
    /// Told when who is here may have changed: a word heard, or a run this device speaks for
    /// arriving or leaving. What a page drawing the people waits on.
    here: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

struct State {
    board: Board,
    workspace: String,
    /// What the device says of itself in a call with no person's shell running: its name and its
    /// person.
    base: Own,
    shell: Option<Own>,
    /// The runs this device executes, each said as a member of its own:
    /// `(session, member, face)`.
    agents: Vec<(String, String, ShellPresence)>,
    apps: Vec<Presence>,
    joined: Option<Call>,
    bridged: Vec<BridgedMember>,
    /// The personas this device's apps speak as, each carried in as a call bridge carries a
    /// person, with its words in its app.
    personas: Vec<BridgedMember>,
    /// Every other member's words in their apps, as last handed on, with the persona each is.
    handed: HashMap<Word, (Option<Persona>, Payload)>,
    /// The person and the name of each device the workspace admits, as its certificate names
    /// them: what makes a device's word its person's ([`Speaker::certify`]).
    certified: HashMap<Device, (String, String)>,
}

impl State {
    /// Name `device` on the board as the person its certificate names, if it is one the
    /// workspace admits and the board heard: a word from a device nobody named is nobody's, and
    /// no app is handed it. Whether that changed what the board knows.
    fn name(&mut self, device: Device) -> bool {
        let Some((person, name)) = self.certified.get(&device).cloned() else {
            return false;
        };
        self.board.present(device).is_some() && self.board.certify(device, person, &name)
    }

    /// The device's word: none while nobody is there, neither a person's shell, a call one of
    /// its apps joined, nor a run it speaks for — an agent working here is someone at it.
    fn own(&self) -> Option<Own> {
        let mut own = match (&self.shell, &self.joined) {
            (Some(shell), _) => shell.clone(),
            (None, Some(_)) => self.base.clone(),
            (None, None) if !self.personas.is_empty() || !self.agents.is_empty() => {
                self.base.clone()
            }
            (None, None) => return None,
        };
        own.apps.extend(self.apps.iter().cloned());
        if own.call.is_none() {
            own.call.clone_from(&self.joined);
        }
        if !self.bridged.is_empty() || !self.personas.is_empty() {
            own.bridged = self.bridged.iter().chain(&self.personas).cloned().collect();
        }
        Some(own)
    }

    /// Take what the device says now onto the board: its word, or that nobody is there.
    fn say(&mut self) {
        match self.own() {
            Some(own) => self.board.say(&own),
            None => self.board.quiet(),
        }
    }

    /// What every other member said in their apps that moved since it was last handed on, and
    /// each word nobody says any more, as `Left`.
    fn moved_words(&mut self) -> Vec<(MemberId, Option<Persona>, Presence)> {
        let mut now: HashMap<Word, (Option<Persona>, Payload)> = HashMap::new();
        for (who, persona, app, key, payload) in self.board.app_words() {
            now.insert((who, app, key), (persona, payload));
        }
        let mut moved = Vec::new();
        for ((who, app, key), (persona, _)) in self
            .handed
            .iter()
            .filter(|(word, _)| !now.contains_key(*word))
        {
            moved.push((
                who.clone(),
                persona.clone(),
                Presence::app(app.clone(), &self.workspace, key.clone(), Payload::Left),
            ));
        }
        for ((who, app, key), (persona, payload)) in &now {
            if self
                .handed
                .get(&(who.clone(), app.clone(), key.clone()))
                .map(|(_, held)| held)
                != Some(payload)
            {
                moved.push((
                    who.clone(),
                    persona.clone(),
                    Presence::app(app.clone(), &self.workspace, key.clone(), payload.clone()),
                ));
            }
        }
        self.handed = now;
        moved
    }
}

impl Speaker {
    /// Speak in `workspace` on `session` as `device` from now on, saying `base` whenever one of
    /// its apps takes the device into a call with no person's shell running, and hear everyone
    /// else there. Says nothing until a person is there. Runs on the current tokio runtime until
    /// the speaker or the session goes.
    #[must_use]
    pub fn start(
        session: &Arc<LiveSession>,
        workspace: impl Into<String>,
        device: [u8; 32],
        base: Own,
    ) -> Arc<Self> {
        let workspace = workspace.into();
        let board = Board::new(workspace.clone(), device);
        let speaker = Arc::new(Self {
            session: Arc::clone(session),
            state: Mutex::new(State {
                board,
                workspace,
                base,
                shell: None,
                agents: Vec::new(),
                apps: Vec::new(),
                joined: None,
                bridged: Vec::new(),
                personas: Vec::new(),
                handed: HashMap::new(),
                certified: HashMap::new(),
            }),
            moved: tokio::sync::Notify::new(),
            heard: Mutex::new(None),
            here: Mutex::new(None),
        });
        let weak = Arc::downgrade(&speaker);
        session.tap(
            Track::Presence,
            Arc::new(move |heard: &Heard| {
                weak.upgrade().map(|speaker| speaker.hear(heard)).is_some()
            }),
        );
        tokio::spawn(run(Arc::downgrade(&speaker)));
        speaker
    }

    /// Hand every other member's word in an app to `heard` as it changes.
    pub fn on_heard(&self, heard: Heard2Apps) {
        *self.heard.lock_recover() = Some(heard);
    }

    /// Tell `changed` when who is here may have changed: a member arrived or left, said a new
    /// name or activity, or a run this device speaks for came or went. A pointer moving over a
    /// tile is no news of who is here, and wakes nobody.
    pub fn on_here_changed(&self, changed: Arc<dyn Fn() + Send + Sync>) {
        *self.here.lock_recover() = Some(changed);
    }

    /// The devices the workspace admits now, each with the person and the name its certificate
    /// names (`(device, person, name)`): what each says here, and in its apps, is that person's.
    /// Every device already heard is named at once; one heard later is named by its first word.
    pub fn certify(&self, devices: impl IntoIterator<Item = (Device, String, String)>) {
        let moved = {
            let mut state = self.state.lock_recover();
            state.certified = devices
                .into_iter()
                .map(|(device, person, name)| (device, (person, name)))
                .collect();
            let heard: Vec<Device> = state.certified.keys().copied().collect();
            let mut named = false;
            for device in heard {
                named |= state.name(device);
            }
            if !named {
                return;
            }
            state.moved_words()
        };
        self.here_may_have_moved();
        self.hand(&moved);
    }

    /// Everyone here now, as the board heard them: the names they go by, the members they are,
    /// and what each is doing. This device's own word is not among them: the board keeps the
    /// people it heard.
    #[must_use]
    pub fn present(&self) -> Vec<Present> {
        self.state.lock_recover().board.here().cloned().collect()
    }

    /// Tell what listens that who is here may have changed.
    fn here_may_have_moved(&self) {
        let changed = self.here.lock_recover().clone();
        if let Some(changed) = changed {
            changed();
        }
    }

    /// The person's shell says `own` here now, or nothing (`None`): with no shell running the
    /// device says only a call one of its apps joined, and nothing at all outside one.
    pub fn set_shell(&self, own: Option<Own>) {
        self.change(|state| {
            let moved = state.shell != own;
            state.shell = own;
            moved
        });
    }

    /// Speak for `agents`, the runs this device executes here, each `(session, member, face)`.
    pub fn set_agents(&self, agents: Vec<(String, String, ShellPresence)>) {
        let moved = {
            let mut state = self.state.lock_recover();
            let moved = state.agents != agents;
            if moved {
                state.agents = agents;
                // A device that speaks for a run is at it: it says it is here before it says
                // the run, so a member's board takes the run from a device it knows is here.
                state.say();
                let agents = std::mem::take(&mut state.agents);
                state.board.speak_for(&agents);
                state.agents = agents;
            }
            moved
        };
        if moved {
            self.moved.notify_one();
            // The runs this device speaks for are members here: the people drawing them hear
            // of one coming or going at once.
            self.here_may_have_moved();
        }
    }

    /// One of this device's apps said `payload` under `key` in its own app `app`, of its person
    /// or as its persona `persona`: kept as its last word there, and taken back with `Left`. A
    /// persona is a stand-in of its own, carried in as a call bridge carries a person, and leaves
    /// once it says nothing.
    pub fn set_app_word(
        &self,
        app: &str,
        persona: Option<&Persona>,
        key: PresenceKey,
        payload: Option<Payload>,
    ) {
        let payload = payload.filter(|payload| *payload != Payload::Left);
        self.change(|state| {
            if let Some(persona) = persona {
                let was = state.personas.clone();
                let session = persona.session(app);
                if !state
                    .personas
                    .iter()
                    .any(|member| member.session == session)
                {
                    state.personas.push(BridgedMember {
                        session: session.clone(),
                        name: String::new(),
                        bridged: collab_types::presence::Bridged {
                            service: persona.service.clone(),
                            account: persona.account.clone(),
                            name: String::new(),
                            avatar: None,
                            linked: None,
                        },
                        call: None,
                        words: Vec::new(),
                    });
                }
                for member in state
                    .personas
                    .iter_mut()
                    .filter(|member| member.session == session)
                {
                    member.name.clone_from(&persona.name);
                    member.bridged.name.clone_from(&persona.name);
                    member.words.retain(|(_, held, _)| *held != key);
                    if let Some(payload) = payload.clone() {
                        member.words.push((app.to_owned(), key.clone(), payload));
                    }
                }
                state.personas.retain(|member| !member.words.is_empty());
                return state.personas != was;
            }
            let at = state
                .apps
                .iter()
                .position(|frame| frame.app == app && frame.key == key);
            let Some(payload) = payload else {
                return at.map(|at| state.apps.remove(at)).is_some();
            };
            let frame = Presence::app(app, &state.workspace, key, payload);
            match at.and_then(|at| state.apps.get_mut(at)) {
                Some(held) if *held == frame => false,
                Some(held) => {
                    *held = frame;
                    true
                }
                None => {
                    state.apps.push(frame);
                    true
                }
            }
        });
    }

    /// The device joined `call`, or left the one it was in (`None`). Said at once, so the live
    /// session holds the device to that call's media from this moment.
    pub fn set_joined(&self, call: Option<Call>) {
        self.change(|state| {
            let moved = state.joined != call;
            state.joined = call;
            moved
        });
        self.say_now();
    }

    /// The call the device says it is in now, as everyone here reads it.
    #[must_use]
    pub fn call(&self) -> Option<Call> {
        self.state.lock_recover().own().and_then(|own| own.call)
    }

    /// The whole word this device says in the workspace now, as everyone there reads it: none
    /// while nobody is there.
    #[must_use]
    pub fn word(&self) -> Option<Own> {
        self.state.lock_recover().own()
    }

    /// The agent sessions this device speaks for in the workspace now: each its session, its
    /// agent and its face ([`Self::set_agents`]).
    #[must_use]
    pub fn agents(&self) -> Vec<(String, String, ShellPresence)> {
        self.state.lock_recover().agents.clone()
    }

    /// The people this device carries into its call from another service, each a member of it
    /// of their own.
    pub fn set_bridged(&self, bridged: Vec<BridgedMember>) {
        self.change(|state| {
            let moved = state.bridged != bridged;
            state.bridged = bridged;
            moved
        });
    }

    /// The people this device says it carries into its call from another service.
    #[must_use]
    pub fn bridged(&self) -> Vec<BridgedMember> {
        self.state
            .lock_recover()
            .own()
            .map(|own| own.bridged)
            .unwrap_or_default()
    }

    /// The calls in progress here, as those in them say.
    #[must_use]
    pub fn calls(&self) -> Vec<LiveCall> {
        self.state.lock_recover().board.calls()
    }

    /// The live session this speaker says its word on.
    #[must_use]
    pub fn session(&self) -> &Arc<LiveSession> {
        &self.session
    }

    fn change(&self, change: impl FnOnce(&mut State) -> bool) {
        let moved = {
            let mut state = self.state.lock_recover();
            let moved = change(&mut state);
            if moved {
                state.say();
            }
            moved
        };
        if moved {
            self.moved.notify_one();
        }
    }

    /// Say everything that is owed now, past the rate ceiling.
    fn say_now(&self) {
        let frames = self.state.lock_recover().board.flush(now_ms());
        self.publish(&frames);
    }

    /// Say what is due now.
    fn pump(&self) -> Option<Duration> {
        let now = now_ms();
        let (frames, next, moved) = {
            let mut state = self.state.lock_recover();
            let revision = state.board.revision();
            let frames = state.board.due(now);
            let next = state.board.next_due(now);
            (frames, next, state.board.revision() != revision)
        };
        if let Some(frames) = frames {
            self.publish(&frames);
        }
        // A pass forgets a member silent too long: they left who is here.
        if moved {
            self.here_may_have_moved();
        }
        next.map(|at| Duration::from_secs_f64(((at - now) / 1_000.0).max(0.0)))
    }

    fn publish(&self, frames: &[(u32, Presence)]) {
        if frames.is_empty() {
            return;
        }
        // A word the session did not carry is not kept: presence is ephemeral, and the next
        // word, or the keepalive, says where the device is again.
        let _ = crate::presence::say(&self.session, frames);
    }

    fn hear(&self, heard: &Heard) {
        let moved = {
            let mut state = self.state.lock_recover();
            let took = state.board.heard(heard.sender, &heard.body, now_ms());
            // A device heard for the first time, or again after it left, is its person's from
            // its first word: the certificate named them before it spoke.
            let named = state.name(heard.sender);
            if !took && !named {
                return;
            }
            state.moved_words()
        };
        // Who is here is drawn from the desk's word: a name, an activity, an arrival or a
        // leave. An app's word, and a pointer moving over a tile, say nothing of who is here.
        let left = heard.body.is_empty();
        if left
            || crate::presence::decode(&heard.body).is_some_and(|frame| {
                frame.app == collab_types::presence::DESKTOP_APP
                    && !matches!(frame.key, PresenceKey::Pointer { .. })
            })
        {
            self.here_may_have_moved();
        }
        self.hand(&moved);
    }

    /// Hand `moved`, what other members said in their apps that changed, to this device's apps.
    fn hand(&self, moved: &[(MemberId, Option<Persona>, Presence)]) {
        if moved.is_empty() {
            return;
        }
        let hand = self.heard.lock_recover().clone();
        if let Some(hand) = hand {
            for (who, persona, frame) in moved {
                hand(who, persona.as_ref(), frame);
            }
        }
    }
}

/// Say what `speaker` owes, as it comes due, until the speaker or its session goes.
async fn run(speaker: Weak<Speaker>) {
    loop {
        let Some(held) = speaker.upgrade() else {
            return;
        };
        if held.session.ended() {
            return;
        }
        let notified = held.moved.notified();
        let wait = held.pump().unwrap_or(IDLE).min(IDLE);
        // Held at most one idle wait past its last owner: the next pass lets go.
        tokio::select! {
            () = notified => {}
            () = tokio::time::sleep(wait) => {}
        }
        drop(held);
    }
}

/// The wall clock, in milliseconds, as presence is stamped.
#[expect(
    clippy::cast_precision_loss,
    reason = "milliseconds since the epoch are exact in an f64"
)]
fn now_ms() -> f64 {
    tilo_clock::unix_now_ms() as f64
}
