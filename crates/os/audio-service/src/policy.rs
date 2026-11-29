//! One session-lifetime owner for persistent audio transforms.
//! Settings writes intent to the shared settings store. This worker reads it,
//! observes `PipeWire` in its own process, and owns any virtual mono node and the
//! echo-cancelled microphone until the desktop session ends. It is intentionally
//! not a `DBus` service: neither operation is privileged, and one owner per
//! graphical session is the boundary. The same observation reports devices
//! arriving and leaving, for the system sounds.
//! If the output sound was going to a headset, headphones or a Bluetooth sink and
//! it disappears, playing media is paused rather than coming out of the speakers,
//! and plugging it back in never resumes; a newly connected one becomes the output.
//! Observation is event-driven: a registry watch plus the settings file watch, and
//! no timer between them. Only when `PipeWire` cannot be watched does it poll.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use media::audio::{AudioDevice, AudioGraph, GraphDelta};
use media::audio_runtime::{PersistentAudioPolicy, PersistentAudioPreferences, RealAudioRuntime};
use media::audio_watch::{AudioGraphWatch, GraphWatchEvent};

use crate::DeviceEvent;

/// Fallback only, while `PipeWire` cannot be watched: how often to shell
/// `pw-dump` while the graph is still settling.
const POLL_INTERVAL: Duration = Duration::from_millis(1200);
/// Fallback only: once the graph stays still, poll slower — but keep
/// enumerating, so hotplug is still seen within this window.
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(8);
const STABLE_POLLS_BEFORE_IDLE: u8 = 3;

fn poll_interval(stable_polls: u8) -> Duration {
    if stable_polls >= STABLE_POLLS_BEFORE_IDLE {
        IDLE_POLL_INTERVAL
    } else {
        POLL_INTERVAL
    }
}

/// Devices and hardware only. Streams (including the `pw-dump` this
/// worker shells) are not part of "the graph is still": comparing
/// [`AudioGraph::topology_signature`] kept the enumerator awake because
/// each dump is itself a playback stream.
fn idle_signature(graph: &AudioGraph) -> String {
    let names = |devices: &[AudioDevice]| {
        devices
            .iter()
            .map(|device| device.name.as_str())
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "sink[{}]|src[{}]|hw[{}]",
        names(&graph.sinks),
        names(&graph.sources),
        graph
            .hardware
            .iter()
            .map(|device| format!("{}:{}", device.id, device.profiles.len()))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn topology_unchanged(previous: Option<&str>, graph: &AudioGraph) -> bool {
    previous == Some(idle_signature(graph).as_str())
}

/// What wakes the policy worker. While `PipeWire` can be watched nothing
/// else does: there is no timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolicyEvent {
    /// The device graph, or the set of running capture streams, changed, or
    /// the watch just started (the baseline).
    GraphChanged,
    /// The watch lost `PipeWire`: poll until it can watch again.
    WatchLost,
    /// The settings file changed.
    SettingsChanged,
    /// `PipeWire`'s socket appeared or went away.
    DaemonChanged,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wake {
    Event(PolicyEvent),
    /// A fallback poll or a policy retry fell due.
    Timeout,
}

/// The worker's side effects, so the production loop is tested without
/// `PipeWire`, `MPRIS` or a settings file.
trait PolicyEnv {
    /// Read the whole graph.
    fn enumerate(&mut self) -> AudioGraph;
    fn load_preferences(&mut self) -> PersistentAudioPreferences;
    /// Pause every playing player; `false` when that failed.
    fn pause_playing_players(&mut self) -> bool;
    /// Make sink `node_id` the default output.
    fn set_default_sink(&mut self, node_id: u32) -> Result<(), String>;
    /// Apply `preferences` to `graph`.
    fn reconcile(
        &mut self,
        preferences: PersistentAudioPreferences,
        graph: &AudioGraph,
    ) -> Result<(), String>;
    /// When the policy must reconcile again although nothing changed.
    fn next_retry(&self) -> Option<Instant>;
    fn device_event(&mut self, event: DeviceEvent);
    /// The graph was read again: whatever publishes a reading of it should
    /// read it again too.
    fn reading_changed(&mut self);
    /// (Re)start the native graph watch; `false` when `PipeWire` cannot be
    /// watched.
    fn watch_graph(&mut self) -> bool;
    /// Watch for `PipeWire`'s socket appearing or going away
    /// ([`PolicyEvent::DaemonChanged`]); `false` when it cannot be watched.
    /// Starting it again keeps the running watch.
    fn watch_daemon(&mut self) -> bool;
    /// Whether `PipeWire`'s socket exists.
    fn daemon_running(&mut self) -> bool;
    /// Start the settings file watch; `false` when it cannot run.
    fn watch_settings(&mut self) -> bool;
    /// The devices the person chose to keep, by the names they know them by.
    fn remembered_devices(&mut self) -> RememberedDevices;
    /// Make source `node_id` the default input.
    fn set_default_source(&mut self, node_id: u32) -> Result<(), String>;
}

/// The devices the person chose to keep: the output they want to play
/// through and the input they want to record from, by the label each is
/// shown by. A device is put back in use at the session's start and whenever
/// it comes back, which is what a person expects after unplugging a headset
/// for a while.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RememberedDevices {
    output: Option<String>,
    input: Option<String>,
}

impl RememberedDevices {
    fn from_document(doc: &serde_json::Map<String, serde_json::Value>) -> Self {
        let label = |key: &str| {
            settings_store::str_at(doc, "audio_device", key)
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned)
        };
        Self {
            output: label("output_device"),
            input: label("input_device"),
        }
    }

    /// Whether nothing is remembered, so a graph change has nothing to put
    /// back in use.
    fn is_empty(&self) -> bool {
        self.output.is_none() && self.input.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Observation {
    /// The native watch reports every change; sleep until one arrives.
    Watching,
    /// `PipeWire` could not be watched: poll `pw-dump` instead, enumerating
    /// on every poll.
    Polling { stable_polls: u8 },
    /// `PipeWire` is not running: its socket does not exist, so neither a
    /// watch nor `pw-dump` could see a graph. The socket's watch wakes the
    /// worker when it appears; nothing else does.
    Absent,
}

struct PolicyWorker {
    observation: Observation,
    preferences: PersistentAudioPreferences,
    /// Without a settings watch, preferences are re-read with each graph
    /// change instead — still no periodic parse.
    reload_preferences_with_graph: bool,
    devices: DeviceRoster,
    last_graph: Option<AudioGraph>,
    last_error: Option<String>,
    remembered: RememberedDevices,
    /// Whether each remembered device was in the graph at the last
    /// observation: a device that is there all along must not take the sound
    /// back from the person who chose another one. `None` until the first
    /// observation, which is the session's start.
    remembered_seen: Option<(bool, bool)>,
}

impl PolicyWorker {
    fn start(env: &mut impl PolicyEnv) -> Self {
        let reload_preferences_with_graph = !env.watch_settings();
        let mut worker = Self {
            observation: Observation::Watching,
            preferences: env.load_preferences(),
            reload_preferences_with_graph,
            devices: DeviceRoster::default(),
            last_graph: None,
            last_error: None,
            remembered: env.remembered_devices(),
            remembered_seen: None,
        };
        // A running watch sends the baseline itself.
        if !env.watch_graph() {
            worker.observation = Self::unwatched(env);
            if worker.observation == (Observation::Polling { stable_polls: 0 }) {
                tracing::warn!(
                    target: "tilo::audio_policy",
                    "PipeWire cannot be watched; polling the audio graph instead"
                );
            }
            worker.observe(env);
        }
        worker
    }

    /// How to observe a graph the native watch cannot: wait for a
    /// `PipeWire` that is not running to start, or poll one that runs. The
    /// socket's watch starts before its existence is checked, so a daemon
    /// starting in between is still heard.
    fn unwatched(env: &mut impl PolicyEnv) -> Observation {
        if env.watch_daemon() && !env.daemon_running() {
            Observation::Absent
        } else {
            Observation::Polling { stable_polls: 0 }
        }
    }

    /// How long to wait for an event before acting anyway. `None` — block
    /// until an event — whenever the graph is watched and no retry is due.
    fn next_wake(&self, now: Instant, retry: Option<Instant>) -> Option<Duration> {
        let poll = match self.observation {
            Observation::Watching | Observation::Absent => None,
            Observation::Polling { stable_polls } => Some(poll_interval(stable_polls)),
        };
        // A retry already past was attempted; the next change retries again.
        let retry = retry
            .filter(|at| *at > now)
            .map(|at| at.saturating_duration_since(now));
        match (poll, retry) {
            (Some(poll), Some(retry)) => Some(poll.min(retry)),
            (poll, retry) => poll.or(retry),
        }
    }

    fn handle(&mut self, wake: Wake, env: &mut impl PolicyEnv) {
        match wake {
            Wake::Event(PolicyEvent::GraphChanged) => self.observe(env),
            Wake::Event(PolicyEvent::WatchLost) => {
                if self.observation == Observation::Watching {
                    tracing::warn!(
                        target: "tilo::audio_policy",
                        "lost the PipeWire watch; observing the audio graph another way until it is back"
                    );
                    self.observation = Self::unwatched(env);
                    self.observe(env);
                }
            }
            Wake::Event(PolicyEvent::DaemonChanged) => {
                if self.observation != Observation::Watching {
                    self.watch_again(env);
                }
            }
            Wake::Event(PolicyEvent::SettingsChanged) => {
                let preferences = env.load_preferences();
                if preferences != self.preferences {
                    self.preferences = preferences;
                    self.reconcile(env);
                }
                // A device chosen in Settings is put in use here too, so a
                // choice an agent or a script records works the same as one
                // the pane recorded after routing it.
                if let Some(graph) = self.last_graph.clone() {
                    self.reload_remembered(env);
                    self.restore_remembered(env, &graph, None);
                }
            }
            Wake::Event(PolicyEvent::Stop) => {}
            Wake::Timeout => match self.observation {
                Observation::Polling { .. } => self.watch_again(env),
                Observation::Watching | Observation::Absent => self.reconcile(env),
            },
        }
    }

    /// Without the native watch: start it if `PipeWire` lets it, else read
    /// the graph if `PipeWire` runs, else wait for it to start.
    fn watch_again(&mut self, env: &mut impl PolicyEnv) {
        if env.watch_graph() {
            tracing::info!(
                target: "tilo::audio_policy",
                "watching the PipeWire audio graph again"
            );
            self.observation = Observation::Watching;
            return;
        }
        match (self.observation, Self::unwatched(env)) {
            (Observation::Polling { .. }, Observation::Polling { .. }) => {}
            (_, unwatched) => self.observation = unwatched,
        }
        self.observe(env);
    }

    /// Read the graph and act on what changed since the last reading.
    fn observe(&mut self, env: &mut impl PolicyEnv) {
        if self.reload_preferences_with_graph {
            self.preferences = env.load_preferences();
            self.reload_remembered(env);
        }
        let graph = env.enumerate();
        if let Observation::Polling { stable_polls } = &mut self.observation {
            let previous = self.last_graph.as_ref().map(idle_signature);
            *stable_polls = if topology_unchanged(previous.as_deref(), &graph) {
                stable_polls.saturating_add(1)
            } else {
                0
            };
        }
        for event in self.devices.observe(&graph) {
            env.device_event(event);
        }
        // Both readings must have seen the graph: after a reading that did
        // not (`PipeWire` restarting, or `pw-dump` failing once), every
        // device would look as if it had just arrived, and a connected
        // headset the person had moved away from would take the sound.
        let mut arrived = None;
        if let Some(previous) = self.last_graph.as_ref()
            && enumerated(previous)
            && enumerated(&graph)
        {
            let delta = AudioGraph::diff(previous, &graph);
            if pause_on_removal(previous, &delta) && !env.pause_playing_players() {
                tracing::warn!(
                    target: "tilo::audio_policy",
                    "private output removed but players could not be paused"
                );
            }
            if let Some(arriving) = follow_on_arrival(previous, &delta) {
                arrived = Some(arriving);
                if let Err(error) = env.set_default_sink(arriving) {
                    tracing::warn!(
                        target: "tilo::audio_policy",
                        %error,
                        "a private output arrived but could not become the default"
                    );
                }
            }
        }
        // The person's own choice outranks the arrival heuristic: a device
        // they kept takes the sound back when it comes in again.
        self.restore_remembered(env, &graph, arrived);
        self.last_graph = Some(graph);
        self.reconcile(env);
        env.reading_changed();
    }

    /// Read the devices the person kept again, remembering anew where each is
    /// seen: a changed choice is put in use at the next reading, as one
    /// arriving is.
    fn reload_remembered(&mut self, env: &mut impl PolicyEnv) {
        let remembered = env.remembered_devices();
        if remembered != self.remembered {
            self.remembered = remembered;
            self.remembered_seen = None;
        }
    }

    /// Put the remembered output and input in use when one is in `graph` and
    /// was not in the last reading: the session's start, and a device the
    /// person unplugged coming back. A device that stayed in the graph never
    /// takes the sound back from another one the person chose since.
    /// `arrived` is the output the arrival rule already moved the sound to
    /// in this reading, which is not asked for twice.
    fn restore_remembered(
        &mut self,
        env: &mut impl PolicyEnv,
        graph: &AudioGraph,
        arrived: Option<u32>,
    ) {
        // A reading that saw nothing is not a graph without the devices.
        if !enumerated(graph) || self.remembered.is_empty() {
            return;
        }
        let seen = self.remembered_seen.unwrap_or((false, false));
        let mut now = (false, false);
        if let Some(label) = self.remembered.output.as_deref() {
            now.0 = graph.sinks.iter().any(|device| device.description == label);
            if now.0
                && !seen.0
                && let Some(device) = graph
                    .sinks
                    .iter()
                    .find(|device| device.description == label && !device.is_default)
                && Some(device.id) != arrived
                && let Err(error) = env.set_default_sink(device.id)
            {
                tracing::warn!(
                    target: "tilo::audio_policy",
                    %error,
                    %label,
                    "the remembered output could not be put back in use"
                );
            }
        }
        if let Some(label) = self.remembered.input.as_deref() {
            now.1 = graph
                .sources
                .iter()
                .any(|device| device.description == label);
            if now.1
                && !seen.1
                && let Some(device) = graph
                    .sources
                    .iter()
                    .find(|device| device.description == label && !device.is_default)
                && let Err(error) = env.set_default_source(device.id)
            {
                tracing::warn!(
                    target: "tilo::audio_policy",
                    %error,
                    %label,
                    "the remembered input could not be put back in use"
                );
            }
        }
        self.remembered_seen = Some(now);
    }

    fn reconcile(&mut self, env: &mut impl PolicyEnv) {
        let Some(graph) = self.last_graph.as_ref() else {
            // The baseline reconciles once it arrives.
            return;
        };
        let error = env.reconcile(self.preferences, graph).err();
        if error != self.last_error {
            match error.as_deref() {
                Some(error) => tracing::warn!(
                    target: "tilo::audio_policy",
                    %error,
                    "persistent audio preference could not be applied"
                ),
                None if self.last_error.is_some() => tracing::info!(
                    target: "tilo::audio_policy",
                    "persistent audio preference recovered"
                ),
                None => {}
            }
            self.last_error = error;
        }
    }
}

/// The worker's loop: block for the next event, or until the fallback poll
/// or a policy retry falls due.
fn run(env: &mut impl PolicyEnv, events: &Receiver<PolicyEvent>) {
    let mut worker = PolicyWorker::start(env);
    loop {
        let wake = match worker.next_wake(Instant::now(), env.next_retry()) {
            None => events
                .recv()
                .map_or(Wake::Event(PolicyEvent::Stop), Wake::Event),
            Some(after) => match events.recv_timeout(after) {
                Ok(event) => Wake::Event(event),
                Err(RecvTimeoutError::Timeout) => Wake::Timeout,
                Err(RecvTimeoutError::Disconnected) => Wake::Event(PolicyEvent::Stop),
            },
        };
        if wake == Wake::Event(PolicyEvent::Stop) {
            break;
        }
        worker.handle(wake, env);
    }
}

/// The real session: `pw-dump`, `MPRIS`, the settings store and the native
/// watches. Field order is drop order: the watches stop before the policy's
/// bounded mono session restores the physical default.
struct LiveEnv {
    graph_watch: Option<AudioGraphWatch>,
    settings_watch: Option<settings_store::watch::SettingsWatch>,
    daemon_watch: Option<settings_store::watch::SettingsWatch>,
    events: Sender<PolicyEvent>,
    device_events: Box<dyn FnMut(DeviceEvent)>,
    reading_changed: Box<dyn FnMut()>,
    pause_players: Box<dyn FnMut() -> bool>,
    policy: PersistentAudioPolicy,
}

impl PolicyEnv for LiveEnv {
    fn enumerate(&mut self) -> AudioGraph {
        media::audio::enumerate()
    }

    fn load_preferences(&mut self) -> PersistentAudioPreferences {
        load_preferences()
    }

    fn pause_playing_players(&mut self) -> bool {
        (self.pause_players)()
    }

    fn set_default_sink(&mut self, node_id: u32) -> Result<(), String> {
        media::audio::real_control().set_default_sink(node_id)
    }

    fn set_default_source(&mut self, node_id: u32) -> Result<(), String> {
        media::audio::real_control().set_default_source(node_id)
    }

    fn remembered_devices(&mut self) -> RememberedDevices {
        RememberedDevices::from_document(&settings_store::load())
    }

    fn reconcile(
        &mut self,
        preferences: PersistentAudioPreferences,
        graph: &AudioGraph,
    ) -> Result<(), String> {
        self.policy.reconcile(preferences, graph)
    }

    fn next_retry(&self) -> Option<Instant> {
        self.policy.next_retry()
    }

    fn device_event(&mut self, event: DeviceEvent) {
        (self.device_events)(event);
    }

    fn reading_changed(&mut self) {
        (self.reading_changed)();
    }

    fn watch_graph(&mut self) -> bool {
        // One watch at a time: join a lost one before connecting again.
        self.graph_watch = None;
        let events = self.events.clone();
        let changed = events.clone();
        // A capture stream starting or stopping is not a device change, but
        // it does change the reading the session shows of who is recording.
        self.graph_watch = media::audio_watch::watch_and_capture(
            move |event| {
                let _ = events.send(match event {
                    GraphWatchEvent::Changed => PolicyEvent::GraphChanged,
                    GraphWatchEvent::Lost => PolicyEvent::WatchLost,
                });
            },
            move |_running| {
                let _ = changed.send(PolicyEvent::GraphChanged);
            },
        )
        .inspect_err(
            |error| tracing::debug!(target: "tilo::audio_policy", %error, "audio graph watch"),
        )
        .ok();
        self.graph_watch.is_some()
    }

    fn watch_daemon(&mut self) -> bool {
        if self.daemon_watch.is_some() {
            return true;
        }
        let Some(socket) = media::audio_watch::pipewire_socket() else {
            return false;
        };
        let events = self.events.clone();
        // A file watch on the socket's directory, reporting only events that
        // name the socket: what the settings file's watch is.
        self.daemon_watch = settings_store::watch::watch_file_at(&socket, move || {
            let _ = events.send(PolicyEvent::DaemonChanged);
        })
        .inspect_err(
            |error| tracing::debug!(target: "tilo::audio_policy", %error, "PipeWire socket watch"),
        )
        .ok();
        self.daemon_watch.is_some()
    }

    fn daemon_running(&mut self) -> bool {
        media::audio_watch::pipewire_socket().is_some_and(|socket| socket.exists())
    }

    fn watch_settings(&mut self) -> bool {
        let events = self.events.clone();
        self.settings_watch = settings_store::watch::watch_settings(move || {
            let _ = events.send(PolicyEvent::SettingsChanged);
        })
        .inspect_err(|error| {
            tracing::warn!(
                target: "tilo::audio_policy",
                %error,
                "settings cannot be watched; re-reading them with each audio graph change"
            );
        })
        .ok();
        self.settings_watch.is_some()
    }
}

/// Run the policy until [`PolicyEvent::Stop`] arrives on `received` (the
/// other end of `events`, which the watches send on), telling `device_events` each
/// device that arrives or leaves and asking `pause_players` to pause what
/// plays when a private output goes away.
pub fn serve(
    device_events: impl FnMut(DeviceEvent) + 'static,
    reading_changed: impl FnMut() + 'static,
    pause_players: impl FnMut() -> bool + 'static,
    events: Sender<PolicyEvent>,
    received: &Receiver<PolicyEvent>,
) {
    let mut env = LiveEnv {
        graph_watch: None,
        settings_watch: None,
        daemon_watch: None,
        events,
        device_events: Box::new(device_events),
        reading_changed: Box::new(reading_changed),
        pause_players: Box::new(pause_players),
        policy: PersistentAudioPolicy::new(Arc::new(RealAudioRuntime)),
    };
    run(&mut env, received);
}

/// The audio hardware present at the last observation, by description.
///
/// Devices, not nodes: a Bluetooth headset switching between its music and
/// call profiles replaces its nodes but stays one device. The first
/// observation is the baseline, and a graph with no hardware at all is
/// treated as "the audio service could not be read" rather than every device
/// leaving at once.
#[derive(Debug, Default)]
struct DeviceRoster {
    known: Option<Vec<String>>,
}

impl DeviceRoster {
    fn observe(&mut self, graph: &media::audio::AudioGraph) -> Vec<DeviceEvent> {
        if graph.hardware.is_empty() {
            return Vec::new();
        }
        let mut now: Vec<String> = graph
            .hardware
            .iter()
            .map(|device| device.description.clone())
            .collect();
        now.sort();
        let Some(before) = self.known.replace(now.clone()) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        if multiset_difference(&now, &before) {
            events.push(DeviceEvent::Connected);
        }
        if multiset_difference(&before, &now) {
            events.push(DeviceEvent::Disconnected);
        }
        events
    }
}

/// Whether sorted `a` holds an item (counting repeats) that sorted `b` lacks.
fn multiset_difference(a: &[String], b: &[String]) -> bool {
    let mut rest = b.iter().peekable();
    for item in a {
        while rest.peek().is_some_and(|other| *other < item) {
            rest.next();
        }
        if rest.peek() == Some(&item) {
            rest.next();
        } else {
            return true;
        }
    }
    false
}

/// Whether an enumeration actually saw the graph. `pw-dump` failing reads as
/// an empty graph, which must not look like every device being unplugged.
fn enumerated(graph: &AudioGraph) -> bool {
    !graph.sinks.is_empty() || !graph.sources.is_empty()
}

/// Sound on this output reaches only the person wearing or holding it: a
/// Bluetooth sink, a headset or headphones. Losing it while playing means
/// the next output is likely a room's speakers.
pub fn private_output(device: &AudioDevice) -> bool {
    let name = device.name.to_ascii_lowercase();
    let description = device.description.to_ascii_lowercase();
    device.codec.is_some()
        || name.starts_with("bluez_output.")
        || name.starts_with("bluez_sink.")
        || ["headset", "headphone", "earphone", "earbud", "airpods"]
            .iter()
            .any(|word| name.contains(word) || description.contains(word))
}

/// The hotplug decision: pause playing media when the output that was the
/// default is gone and it was a private one. A removed speaker, a removed
/// non-default device and a device appearing never pause — and nothing here
/// ever resumes.
pub fn pause_on_removal(previous: &AudioGraph, delta: &GraphDelta) -> bool {
    let Some(default) = previous.default_sink() else {
        return false;
    };
    delta
        .removed_sinks
        .iter()
        .any(|removed| removed.name == default.name)
        && private_output(default)
}

/// The hotplug decision the other way: the output to switch to when `delta`
/// brings a private one that was not here before. One already made the
/// default needs nothing, and a node replacing one of the same device (a
/// Bluetooth headset changing profile) is not an arrival. A speaker set in
/// use keeps the sound: earbuds connecting on their own as they leave their
/// case must not silence the rooms.
pub fn follow_on_arrival(previous: &AudioGraph, delta: &GraphDelta) -> Option<u32> {
    if previous
        .default_sink()
        .is_some_and(|sink| sink.name == media::audio::SPEAKER_GROUP_SINK)
    {
        return None;
    }
    delta
        .added_sinks
        .iter()
        .find(|arrived| {
            !arrived.is_default
                && private_output(arrived)
                && !previous
                    .sinks
                    .iter()
                    .any(|before| device_stem(&before.name) == device_stem(&arrived.name))
        })
        .map(|arrived| arrived.id)
}

/// A node name without its profile suffix: `bluez_output.AA_BB.1` and
/// `bluez_output.AA_BB.headset-head-unit` are one headset.
fn device_stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

fn load_preferences() -> PersistentAudioPreferences {
    let doc = settings_store::load();
    preferences_from(&doc)
}

fn preferences_from(
    doc: &serde_json::Map<String, serde_json::Value>,
) -> PersistentAudioPreferences {
    // Clamped to 0.0..=1.0 above; f32's precision loss over that tiny
    // range is imperceptible for a pan-balance control.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "value is clamped to 0.0..=1.0 by f64_in; narrowing loses no meaningful precision"
    )]
    let balance = settings_store::f64_in(doc, "audio", "balance", 0.0..=1.0, 0.5) as f32;
    PersistentAudioPreferences {
        balance,
        mono_output: settings_store::bool_at(doc, "audio", "mono_output").unwrap_or(false),
        echo_cancellation: settings_store::bool_at(doc, "audio", "echo_cancellation")
            .unwrap_or(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc;

    fn sink(name: &str, description: &str, is_default: bool) -> AudioDevice {
        AudioDevice {
            id: 1,
            serial: 1,
            name: name.into(),
            description: description.into(),
            is_default,
            volume: None,
            muted: None,
            channels: 2,
            codec: None,
            form_factor: None,
        }
    }

    fn sinks_graph(sinks: Vec<AudioDevice>) -> AudioGraph {
        AudioGraph {
            sinks,
            ..AudioGraph::default()
        }
    }

    tilo_test_env::scenario! {
        fn a_hotplug_pauses_or_moves_the_sound_only_for_a_private_output;

        phase unplugging_the_default_private_output_pauses_and_nothing_else_does;
        {
            let speakers = || {
                sink(
                    "alsa_output.pci-0000_00_1f.3.analog-stereo",
                    "Built-in Audio Analog Stereo",
                    false,
                )
            };
            let bluetooth = |default| {
                let mut device = sink("bluez_output.AA_BB.1", "Buds", default);
                device.codec = Some("AAC".into());
                device
            };
            let headset = |default| {
                sink(
                    "alsa_output.usb-Logi_USB_Headset-00.analog-stereo",
                    "USB Headset",
                    default,
                )
            };
            let as_default = |mut device: AudioDevice| {
                device.is_default = true;
                device
            };
            // (before, after, pauses)
            let table = [
                // Headphones / Bluetooth removed while default: pause.
                (vec![speakers(), bluetooth(true)], vec![speakers()], true),
                (vec![speakers(), headset(true)], vec![speakers()], true),
                // Default speakers removed: keep playing.
                (
                    vec![as_default(speakers()), headset(false)],
                    vec![headset(false)],
                    false,
                ),
                // A private output removed while it was not the default.
                (
                    vec![as_default(speakers()), bluetooth(false)],
                    vec![as_default(speakers())],
                    false,
                ),
                // Plugging headphones in, or back in, never resumes or pauses.
                (
                    vec![as_default(speakers())],
                    vec![speakers(), headset(true)],
                    false,
                ),
                (
                    vec![speakers(), headset(true)],
                    vec![speakers(), headset(true)],
                    false,
                ),
            ];
            for (index, (before, after, pauses)) in table.into_iter().enumerate() {
                let before = sinks_graph(before);
                let after = sinks_graph(after);
                let delta = AudioGraph::diff(&before, &after);
                assert_eq!(pause_on_removal(&before, &delta), pauses, "row {index}");
            }
        }

        phase a_private_output_that_arrives_becomes_the_default_and_nothing_else_does;
        {
            let at = |id: u32, mut device: AudioDevice| {
                device.id = id;
                device
            };
            let speakers = |default| {
                at(
                    1,
                    sink(
                        "alsa_output.pci-0000_00_1f.3.analog-stereo",
                        "Built-in Audio Analog Stereo",
                        default,
                    ),
                )
            };
            let hdmi = || {
                at(
                    2,
                    sink("alsa_output.pci-0000_01_00.1.hdmi-stereo", "HDMI", false),
                )
            };
            let buds = |suffix: &str, default| {
                let mut device = at(
                    3,
                    sink(&format!("bluez_output.AA_BB.{suffix}"), "Buds", default),
                );
                device.codec = Some("AAC".into());
                device
            };
            let headset = |default| {
                at(
                    4,
                    sink(
                        "alsa_output.usb-Logi_USB_Headset-00.analog-stereo",
                        "USB Headset",
                        default,
                    ),
                )
            };
            let group = || {
                at(
                    5,
                    sink(media::audio::SPEAKER_GROUP_SINK, "Speaker group", true),
                )
            };
            // (before, after, the output switched to)
            let table = [
                // Earbuds connect, or a headset is plugged in, while the speakers play.
                (
                    vec![speakers(true)],
                    vec![speakers(true), buds("1", false)],
                    Some(3),
                ),
                (
                    vec![speakers(true)],
                    vec![speakers(true), headset(false)],
                    Some(4),
                ),
                // WirePlumber made it the default already.
                (
                    vec![speakers(false)],
                    vec![speakers(false), headset(true)],
                    None,
                ),
                // A screen's speakers are not private.
                (vec![speakers(true)], vec![speakers(true), hdmi()], None),
                // The earbuds the person moved away from change profile.
                (
                    vec![speakers(true), buds("1", false)],
                    vec![speakers(true), buds("headset-head-unit", false)],
                    None,
                ),
                // A speaker set is playing.
                (
                    vec![speakers(false), group()],
                    vec![speakers(false), group(), buds("1", false)],
                    None,
                ),
            ];
            for (index, (before, after, switched)) in table.into_iter().enumerate() {
                let before = sinks_graph(before);
                let delta = AudioGraph::diff(&before, &sinks_graph(after));
                assert_eq!(follow_on_arrival(&before, &delta), switched, "row {index}");
            }
        }

        phase a_failed_enumeration_is_not_an_unplug;
        {
            assert!(!enumerated(&AudioGraph::default()));
            assert!(enumerated(&sinks_graph(vec![sink("a", "A", true)])));
        }

        phase private_outputs_are_recognised_by_transport_and_name;
        {
            assert!(private_output(&sink("bluez_output.X.1", "Speaker", false)));
            assert!(private_output(&sink("alsa_output.x", "Headphones", false)));
            assert!(!private_output(&sink(
                "alsa_output.pci.hdmi-stereo",
                "HDMI / DisplayPort",
                false
            )));
            assert!(!private_output(&sink(
                "alsa_output.pci.analog-stereo",
                "Built-in Audio",
                false
            )));
        }
    }

    tilo_test_env::scenario! {
        fn a_still_graph_is_read_less_often;

        phase a_stable_graph_backs_off_pw_dump;
        {
            assert_eq!(poll_interval(0), POLL_INTERVAL);
            assert_eq!(poll_interval(STABLE_POLLS_BEFORE_IDLE - 1), POLL_INTERVAL);
            assert_eq!(poll_interval(STABLE_POLLS_BEFORE_IDLE), IDLE_POLL_INTERVAL);
            assert_eq!(poll_interval(u8::MAX), IDLE_POLL_INTERVAL);
            assert!(IDLE_POLL_INTERVAL > POLL_INTERVAL);
        }

        phase empty_and_volume_only_graphs_are_topology_stable;
        {
            let empty = AudioGraph::default();
            assert!(
                topology_unchanged(Some(idle_signature(&empty).as_str()), &empty),
                "two empty dumps are the same topology; PartialEq used to miss this              when last_graph stayed unset"
            );
            let mut louder = graph(&["Built-in Audio"]);
            louder.sinks.push(sink(
                "alsa_output.pci.analog-stereo",
                "Built-in Audio",
                true,
            ));
            let mut quieter = louder.clone();
            if let Some(device) = quieter.sinks.first_mut() {
                device.volume = Some(0.1);
            }
            assert_eq!(
                louder.topology_signature(),
                quieter.topology_signature(),
                "volume is not topology; comparing whole graphs kept pw-dump awake"
            );
        }

        phase a_transient_dump_stream_does_not_keep_the_graph_awake;
        {
            let mut still = graph(&["Built-in Audio"]);
            still.sinks.push(sink(
                "alsa_output.pci.analog-stereo",
                "Built-in Audio",
                true,
            ));
            let mut with_dump = still.clone();
            with_dump.playback_streams.push(media::audio::AudioStream {
                id: 99,
                serial: 1,
                app: "pw-dump".into(),
                media_name: None,
                playback: true,
                target_id: None,
                volume: None,
                muted: None,
            });
            assert_ne!(
                still.topology_signature(),
                with_dump.topology_signature(),
                "topology_signature still sees streams; idle compare must not"
            );
            assert!(
                topology_unchanged(Some(idle_signature(&still).as_str()), &with_dump),
                "pw-dump is a stream, not a device; including it in idle compare kept itself awake"
            );
        }
    }

    /// Whether the fake `PipeWire`'s socket exists, and whether it can be
    /// watched for.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FakeDaemon {
        Running,
        Stopped,
        StoppedUnwatchable,
    }

    /// The worker's world without `PipeWire`: each enumeration returns the
    /// next scripted graph (then keeps returning the last one), and every
    /// side effect is counted.
    struct FakeEnv {
        graphs: std::collections::VecDeque<AudioGraph>,
        last: AudioGraph,
        preferences: PersistentAudioPreferences,
        remembered: RememberedDevices,
        graph_watchable: bool,
        settings_watchable: bool,
        daemon: FakeDaemon,
        enumerations: usize,
        preference_loads: usize,
        pauses: usize,
        reconciles: usize,
        sounds: Vec<DeviceEvent>,
        defaults: Vec<u32>,
        inputs: Vec<u32>,
    }

    impl FakeEnv {
        fn new(graphs: impl IntoIterator<Item = AudioGraph>) -> Self {
            Self {
                graphs: graphs.into_iter().collect(),
                last: AudioGraph::default(),
                preferences: PersistentAudioPreferences::default(),
                remembered: RememberedDevices::default(),
                graph_watchable: true,
                settings_watchable: true,
                daemon: FakeDaemon::Running,
                enumerations: 0,
                preference_loads: 0,
                pauses: 0,
                reconciles: 0,
                sounds: Vec::new(),
                defaults: Vec::new(),
                inputs: Vec::new(),
            }
        }

        /// The person kept `output` (and `input`) as the devices to use.
        fn keeping(mut self, output: Option<&str>, input: Option<&str>) -> Self {
            self.remembered = RememberedDevices {
                output: output.map(str::to_owned),
                input: input.map(str::to_owned),
            };
            self
        }
    }

    impl PolicyEnv for FakeEnv {
        fn enumerate(&mut self) -> AudioGraph {
            self.enumerations = self.enumerations.saturating_add(1);
            if let Some(graph) = self.graphs.pop_front() {
                self.last = graph;
            }
            self.last.clone()
        }
        fn load_preferences(&mut self) -> PersistentAudioPreferences {
            self.preference_loads = self.preference_loads.saturating_add(1);
            self.preferences
        }
        fn pause_playing_players(&mut self) -> bool {
            self.pauses = self.pauses.saturating_add(1);
            true
        }
        fn set_default_sink(&mut self, node_id: u32) -> Result<(), String> {
            self.defaults.push(node_id);
            Ok(())
        }
        fn set_default_source(&mut self, node_id: u32) -> Result<(), String> {
            self.inputs.push(node_id);
            Ok(())
        }
        fn remembered_devices(&mut self) -> RememberedDevices {
            self.remembered.clone()
        }
        fn reconcile(
            &mut self,
            _preferences: PersistentAudioPreferences,
            _graph: &AudioGraph,
        ) -> Result<(), String> {
            self.reconciles = self.reconciles.saturating_add(1);
            Ok(())
        }
        fn next_retry(&self) -> Option<Instant> {
            None
        }
        fn device_event(&mut self, event: DeviceEvent) {
            self.sounds.push(event);
        }
        fn reading_changed(&mut self) {}
        fn watch_graph(&mut self) -> bool {
            self.graph_watchable
        }
        fn watch_settings(&mut self) -> bool {
            self.settings_watchable
        }
        fn watch_daemon(&mut self) -> bool {
            self.daemon != FakeDaemon::StoppedUnwatchable
        }
        fn daemon_running(&mut self) -> bool {
            self.daemon == FakeDaemon::Running
        }
    }

    /// A laptop's speakers, and a USB headset while it is plugged in — the
    /// default output whenever it is there.
    fn laptop(headset: bool) -> AudioGraph {
        let mut sinks = vec![sink(
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            "Built-in Audio Analog Stereo",
            !headset,
        )];
        let mut hardware = vec!["Built-in Audio"];
        if headset {
            sinks.push(sink(
                "alsa_output.usb-Logi_USB_Headset-00.analog-stereo",
                "USB Headset",
                true,
            ));
            hardware.push("USB Headset");
        }
        AudioGraph {
            sinks,
            ..graph(&hardware)
        }
    }

    /// Far more still observations than the three after which `bbbeed0a87`
    /// stopped enumerating for good.
    const LONG_STILL: usize = 20;
    /// The baseline and every still reading after it.
    const STILL_READINGS: usize = LONG_STILL + 1;

    tilo_test_env::scenario! {
        fn the_policy_worker_reads_the_graph_only_when_something_changed;

        phase removal_of_private_output_pauses_after_settling;
        {
            let mut graphs = vec![laptop(true); LONG_STILL];
            graphs.push(laptop(false));
            let (events, rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let mut env = FakeEnv::new(graphs);
                run(&mut env, &rx);
                env
            });
            for _ in 0..=LONG_STILL {
                events.send(PolicyEvent::GraphChanged).unwrap();
            }
            events.send(PolicyEvent::Stop).unwrap();
            let env = worker.join().unwrap();
            assert_eq!(env.enumerations, STILL_READINGS, "one reading per change");
            assert_eq!(
                env.pauses, 1,
                "unplugging the headset after the graph settled must pause playback"
            );
            assert_eq!(env.sounds, [DeviceEvent::Disconnected]);
        }

        phase a_headset_plugged_in_while_the_speakers_play_becomes_the_output;
        {
            let mut arrived = laptop(true);
            for sink in &mut arrived.sinks {
                sink.id = if sink.name.contains("Headset") { 7 } else { 1 };
                // WirePlumber keeps the output the person chose earlier.
                sink.is_default = sink.id == 1;
            }
            let mut env = FakeEnv::new([laptop(false), arrived]);
            let mut worker = PolicyWorker::start(&mut env);
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            assert!(env.defaults.is_empty(), "the baseline switches nothing");
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            assert_eq!(env.defaults, [7], "sound moves to the headset");
            assert_eq!(env.pauses, 0);
        }

        phase a_reading_that_saw_no_graph_is_not_the_base_for_an_arrival;
        {
            // The person chose the speakers while the headset stayed plugged in.
            let mut chosen = laptop(true);
            for sink in &mut chosen.sinks {
                sink.id = if sink.name.contains("Headset") { 7 } else { 1 };
                sink.is_default = sink.id == 1;
            }
            // `PipeWire` restarts: one reading sees nothing, the next sees the
            // same devices again.
            let mut env = FakeEnv::new([chosen.clone(), AudioGraph::default(), chosen]);
            let mut worker = PolicyWorker::start(&mut env);
            for _ in 0..3 {
                worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            }
            assert_eq!(env.enumerations, 3);
            assert!(
                env.defaults.is_empty(),
                "the headset was there all along and must not take the sound: {:?}",
                env.defaults
            );
            assert_eq!(env.pauses, 0);
        }

        phase the_devices_the_person_kept_are_put_in_use_at_the_start_and_when_they_return;
        {
            let speakers = |default: bool| {
                let mut device = sink(
                    "alsa_output.pci-0000_00_1f.3.analog-stereo",
                    "Built-in Audio Analog Stereo",
                    default,
                );
                device.id = 1;
                device
            };
            // The headset's node changes when it is plugged in again; the
            // person knows it by its label.
            let headset = |id: u32, default: bool| {
                let mut device = sink(
                    "alsa_output.usb-Logi_USB_Headset-00.analog-stereo",
                    "USB Headset",
                    default,
                );
                device.id = id;
                device
            };
            let microphone = |id: u32, default: bool| {
                let mut device = sink(
                    "alsa_input.usb-Logi_USB_Headset-00.mono-fallback",
                    "USB Headset Microphone",
                    default,
                );
                device.id = id;
                device
            };
            // The headset's nodes change when it is plugged in again; the
            // person knows it by its label.
            let plugged_in = |sink: u32, source: u32, speakers_default: bool| AudioGraph {
                sinks: vec![speakers(speakers_default), headset(sink, !speakers_default)],
                sources: vec![microphone(source, false)],
                // No hardware keeps this about the two devices the person
                // kept.
                ..AudioGraph::default()
            };
            let unplugged = || AudioGraph {
                sinks: vec![speakers(true)],
                ..AudioGraph::default()
            };
            let mut env = FakeEnv::new([
                // WirePlumber's own default is the speakers, with the set
                // plugged in.
                plugged_in(7, 8, true),
                // The person chose the speakers and the headset stayed put.
                plugged_in(7, 8, true),
                // Unplugged.
                unplugged(),
                // Plugged back in, on other nodes.
                plugged_in(9, 10, true),
            ])
            .keeping(Some("USB Headset"), Some("USB Headset Microphone"));
            // The policy loop the session runs, woken by the graph watch, as
            // a headset is kept, chosen against, unplugged and plugged back
            // in.
            let (events, received) = mpsc::channel();
            let policy = std::thread::spawn(move || {
                run(&mut env, &received);
                env
            });
            for _ in 0..4 {
                events.send(PolicyEvent::GraphChanged).unwrap();
            }
            events.send(PolicyEvent::Stop).unwrap();
            let env = policy.join().unwrap();
            assert_eq!(
                env.defaults,
                [7, 9],
                "the remembered output plays from the session's start and again when it returns, \
                 and a device that stayed put is left alone"
            );
            assert_eq!(
                env.inputs,
                [8, 10],
                "the remembered microphone records from the session's start and when it returns"
            );
        }

        phase a_device_kept_while_the_session_runs_is_put_in_use_at_once;
        {
            let mut chosen = laptop(true);
            for sink in &mut chosen.sinks {
                sink.id = if sink.name.contains("Headset") { 7 } else { 1 };
                sink.is_default = sink.id == 1;
            }
            let mut env = FakeEnv::new([chosen]);
            let mut worker = PolicyWorker::start(&mut env);
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            assert!(env.defaults.is_empty(), "nothing was kept yet");

            // Settings' pane, an agent or a script records a choice.
            env.remembered = RememberedDevices {
                output: Some("USB Headset".into()),
                input: None,
            };
            worker.handle(Wake::Event(PolicyEvent::SettingsChanged), &mut env);
            assert_eq!(env.defaults, [7], "the recorded choice plays");
        }

        phase idle_session_skips_pw_dump_until_the_graph_changes;
        {
            let mut env = FakeEnv::new([laptop(true)]);
            let mut worker = PolicyWorker::start(&mut env);
            assert_eq!(
                env.enumerations, 0,
                "the watch's baseline is the first read"
            );
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            let now = Instant::now();
            for later in [0, 4, 30, 3600] {
                assert_eq!(
                    worker.next_wake(now.checked_add(Duration::from_secs(later)).unwrap(), None),
                    None,
                    "R01's 30s empty desktop must not shell pw-dump at all once idle"
                );
            }
            assert_eq!(env.enumerations, 1);
            assert_eq!(env.preference_loads, 1, "settings are read on change only");
            for _ in 0..LONG_STILL {
                worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            }
            assert_eq!(
                env.enumerations, STILL_READINGS,
                "a change after any amount of stillness is still read"
            );
            assert_eq!(worker.next_wake(now, None), None);
        }

        phase unreachable_pipewire_falls_back_to_polling_that_still_sees_hotplug;
        {
            let mut env = FakeEnv::new([laptop(true)]);
            env.graph_watchable = false;
            let mut worker = PolicyWorker::start(&mut env);
            assert_eq!(env.enumerations, 1, "polling reads its own baseline");
            let now = Instant::now();
            assert_eq!(worker.next_wake(now, None), Some(POLL_INTERVAL));
            for _ in 0..LONG_STILL {
                worker.handle(Wake::Timeout, &mut env);
            }
            assert_eq!(
                worker.next_wake(now, None),
                Some(IDLE_POLL_INTERVAL),
                "a still graph is polled slower"
            );
            assert_eq!(
                env.enumerations, STILL_READINGS,
                "but every poll still reads the graph"
            );
            env.graphs.push_back(laptop(false));
            worker.handle(Wake::Timeout, &mut env);
            assert_eq!(env.pauses, 1, "hotplug lands within one idle poll");
            assert_eq!(env.sounds, [DeviceEvent::Disconnected]);

            env.graph_watchable = true;
            let before = env.enumerations;
            worker.handle(Wake::Timeout, &mut env);
            assert_eq!(worker.next_wake(now, None), None, "watching again");
            assert_eq!(env.enumerations, before, "the watch sends the baseline");

            // A lost watch is polled for until it is back.
            worker.handle(Wake::Event(PolicyEvent::WatchLost), &mut env);
            assert_eq!(env.enumerations, before.saturating_add(1), "a lost watch reads the graph at once");
            assert_eq!(worker.next_wake(now, None), Some(POLL_INTERVAL));
        }

        phase without_a_running_pipewire_the_worker_waits_for_its_socket;
        // With no `PipeWire` running there is no graph to poll: the worker
        // sleeps with no timer until the socket's watch says it started (an
        // idle desktop without it polled every 8 s, 0.4 wakeups/s).
        {
            let mut env = FakeEnv::new([AudioGraph::default(), laptop(false)]);
            env.graph_watchable = false;
            env.daemon = FakeDaemon::Stopped;
            let mut worker = PolicyWorker::start(&mut env);
            let now = Instant::now();
            assert_eq!(worker.next_wake(now, None), None, "no timer");
            assert_eq!(env.enumerations, 1, "the empty baseline");

            // Started, but not yet answering: poll it until it does.
            env.daemon = FakeDaemon::Running;
            worker.handle(Wake::Event(PolicyEvent::DaemonChanged), &mut env);
            assert_eq!(worker.next_wake(now, None), Some(POLL_INTERVAL));
            assert_eq!(env.enumerations, 2, "a running daemon is read at once");

            env.graph_watchable = true;
            let before = env.enumerations;
            worker.handle(Wake::Timeout, &mut env);
            assert_eq!(worker.next_wake(now, None), None, "watching");
            assert_eq!(env.enumerations, before, "the watch sends the baseline");

            // It stops: the lost watch waits for it again, still with no timer.
            env.graph_watchable = false;
            env.daemon = FakeDaemon::Stopped;
            worker.handle(Wake::Event(PolicyEvent::WatchLost), &mut env);
            assert_eq!(worker.next_wake(now, None), None);
            env.daemon = FakeDaemon::Running;
            env.graph_watchable = true;
            worker.handle(Wake::Event(PolicyEvent::DaemonChanged), &mut env);
            assert_eq!(worker.observation, Observation::Watching);
        }

        phase a_pipewire_socket_that_cannot_be_watched_is_polled_for;
        {
            let mut env = FakeEnv::new([laptop(true)]);
            env.graph_watchable = false;
            env.daemon = FakeDaemon::StoppedUnwatchable;
            let worker = PolicyWorker::start(&mut env);
            assert_eq!(worker.next_wake(Instant::now(), None), Some(POLL_INTERVAL));
        }

        phase settings_changes_reconcile_without_reading_the_graph;
        {
            let mut env = FakeEnv::new([laptop(true)]);
            let mut worker = PolicyWorker::start(&mut env);
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            let (reads, reconciles) = (env.enumerations, env.reconciles);
            worker.handle(Wake::Event(PolicyEvent::SettingsChanged), &mut env);
            assert_eq!(env.reconciles, reconciles, "an unrelated setting changed");
            env.preferences.mono_output = true;
            worker.handle(Wake::Event(PolicyEvent::SettingsChanged), &mut env);
            assert_eq!(env.reconciles, reconciles.saturating_add(1));
            assert_eq!(env.enumerations, reads, "the graph did not change");
        }

        phase without_a_settings_watch_preferences_follow_graph_changes;
        {
            let mut env = FakeEnv::new([laptop(true)]);
            env.settings_watchable = false;
            let mut worker = PolicyWorker::start(&mut env);
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            assert_eq!(env.preference_loads, 2);
            assert_eq!(worker.next_wake(Instant::now(), None), None);
        }

        phase a_due_retry_wakes_once_and_a_past_one_never_spins;
        {
            let mut env = FakeEnv::new([laptop(true)]);
            let mut worker = PolicyWorker::start(&mut env);
            worker.handle(Wake::Event(PolicyEvent::GraphChanged), &mut env);
            let now = Instant::now();
            let retry = now.checked_add(Duration::from_secs(5)).unwrap();
            assert_eq!(
                worker.next_wake(now, Some(retry)),
                Some(Duration::from_secs(5))
            );
            assert_eq!(worker.next_wake(retry, Some(retry)), None);
            let reconciles = env.reconciles;
            worker.handle(Wake::Timeout, &mut env);
            assert_eq!(
                env.reconciles,
                reconciles.saturating_add(1),
                "the retry reconciles"
            );
            assert_eq!(env.enumerations, 1, "against the graph it already has");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_idle_worker_thread_stays_asleep() {
        const COMM: &str = "tilo-audio-idle";
        let ((events, worker), tid) = tilo_test_env::idle::spawned_thread(COMM, || {
            let (events, rx) = mpsc::channel();
            let worker = std::thread::Builder::new()
                .name(COMM.into())
                .spawn(move || {
                    let mut env = FakeEnv::new([laptop(true)]);
                    run(&mut env, &rx);
                    env
                })
                .unwrap();
            events.send(PolicyEvent::GraphChanged).unwrap();
            (events, worker)
        });
        tilo_test_env::idle::assert_stays_asleep(&tid, "audio policy worker");
        events.send(PolicyEvent::Stop).unwrap();
        let env = worker.join().unwrap();
        assert_eq!(env.enumerations, 1);
        assert_eq!(env.preference_loads, 1);
    }

    tilo_test_env::scenario! {
        fn audio_preferences_read_from_the_settings_document_with_safe_defaults;

        phase malformed_or_out_of_range_preferences_are_safe_defaults;
        {
            let mut doc = serde_json::Map::new();
            doc.insert(
                "audio".into(),
                json!({"balance": 8.0, "mono_output": "yes", "echo_cancellation": "no"}),
            );
            assert_eq!(
                preferences_from(&doc),
                PersistentAudioPreferences::default()
            );
        }

        phase calls_are_echo_cancelled_unless_the_person_turned_it_off;
        {
            assert!(preferences_from(&serde_json::Map::new()).echo_cancellation);
            let mut doc = serde_json::Map::new();
            doc.insert("audio".into(), json!({"echo_cancellation": false}));
            assert!(!preferences_from(&doc).echo_cancellation);
        }
    }

    fn graph(devices: &[&str]) -> media::audio::AudioGraph {
        media::audio::AudioGraph {
            hardware: devices
                .iter()
                .enumerate()
                .map(|(id, name)| media::audio::AudioHardwareDevice {
                    id: u32::try_from(id).unwrap_or(0),
                    description: (*name).into(),
                    active_profile: None,
                    profiles: Vec::new(),
                })
                .collect(),
            ..media::audio::AudioGraph::default()
        }
    }

    #[test]
    fn devices_arriving_and_leaving_become_system_sounds() {
        let mut roster = DeviceRoster::default();
        assert!(
            roster.observe(&graph(&["Built-in Audio"])).is_empty(),
            "baseline"
        );
        assert!(roster.observe(&graph(&["Built-in Audio"])).is_empty());
        assert_eq!(
            roster.observe(&graph(&["Built-in Audio", "Headset"])),
            [DeviceEvent::Connected]
        );
        assert_eq!(
            roster.observe(&graph(&["Built-in Audio", "Headset", "Headset"])),
            [DeviceEvent::Connected],
            "a second identical headset is a new device"
        );
        assert!(
            roster.observe(&graph(&[])).is_empty(),
            "an unreadable graph is not every device leaving"
        );
        assert_eq!(
            roster.observe(&graph(&["Built-in Audio"])),
            [DeviceEvent::Disconnected]
        );
        assert_eq!(
            roster.observe(&graph(&["Dock", "Headset"])),
            [DeviceEvent::Connected, DeviceEvent::Disconnected]
        );
    }
}
