//! The devices of this machine, as the person's privacy stands with them: the camera, the
//! microphone, the screen and the location — whether the machine has each, whether a switch
//! blocks it, what uses it now and who, and every answer the person gave about the devices of
//! theirs.
//!
//! The session is where these are known, so the reading is the session's (`session:privacy`):
//! the switches are the machine's (`os_actions`), the uses are the capture streams the sound
//! service sees `PipeWire` attribute to the program behind them and the captures this desktop's
//! portal brokers, and the answers are the person's own, kept in their workspace and following them to their other
//! devices. A use is named by the program it is, never by a name the program gave itself.
//!
//! A device the platform asks the person about as each use — the location — is one this session
//! does not see in use: its posture says so instead of counting no use.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_device_surfaces::privacy::{
    Answer, Capability, InUse, Posture, PrivacyAction, Reading, SavedSecrets, SecretApp, Security,
    Standing, SwitchState,
};
#[cfg(target_os = "linux")]
use tilo_device_surfaces::privacy::{FirewallInForce, Protection};
use tilo_lock::MutexRecover as _;
use tilo_service::{Service, Started, decode, offer};

use crate::i18n::t;

/// The privacy reading in the session's catalogue.
pub(crate) const RESOURCE: &str = "session:privacy";

/// The privacy of this machine's devices, as the session publishes it: its declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "session.privacy", label = "Privacy")]
pub struct PrivacyRoot;

/// How often the machine's switches and the portal's captures are read again: nothing tells the
/// session when a switch moves, so the reading follows them at a pace of its own rather than on
/// every pass of the loop. What the sound service hears moves the reading at once instead.
const REFRESH: Duration = Duration::from_secs(2);

/// How long a reading stays worth refreshing after something last read it: nothing follows the
/// privacy of a session whose Settings is closed, and the machine is not asked for it.
const KEEP_WARM: Duration = Duration::from_secs(30);

/// How often the secret store and the device's own protection are read: listing the store starts
/// a process and reading the disk starts two, so they are asked at a pace of their own rather
/// than on every pass, and again at once when the person changes one.
const DEVICE_FACTS: Duration = Duration::from_secs(30);

/// The phone book of the store's own console: the same command line Settings and scripts run.
#[cfg(target_os = "linux")]
const SECRET_SERVICE: &str = "/usr/libexec/tilo/tilo-secret-service";

/// How long one read of the secret store or the machine may take.
#[cfg(target_os = "linux")]
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

/// The most one of those commands may answer.
#[cfg(target_os = "linux")]
const COMMAND_OUTPUT_LIMIT: usize = 1024 * 1024;

/// Where the session reads the privacy of this machine's devices: the machine itself in a
/// session, a stand-in in a test. What the machine says ([`Facts`]) is read on a worker of its
/// own; what the session itself holds (what it heard, the captures it brokers, the names of apps)
/// is read on its loop.
pub(crate) trait Sources: Send + Sync {
    /// What the machine says of its switches and whether it has a camera.
    fn status(&self) -> os_actions::PrivacyStatus;

    /// What the sound service last heard of the microphone and of who captures.
    fn heard(&self) -> &Hearing;

    /// The captures this desktop's portal brokers now, each the app it was granted to.
    fn captures(&self) -> Vec<Capture>;

    /// The answers the person kept about the devices of theirs, on any of their devices.
    fn answers(&self) -> Vec<tilo_capabilities::device_answers::Kept>;

    /// What people call `app`, from the device's own lists.
    fn app_name(&self, app: &str) -> String;

    /// The applications that use this device's saved passwords and keys.
    fn secret_apps(&self) -> SavedSecrets {
        SavedSecrets::default()
    }

    /// What protects this device itself: its disk, its firmware and its firewall.
    fn security(&self) -> Security {
        Security::default()
    }

    /// What the person changed of the two above: they are read again at the next reading.
    fn changed(&self) {}
}

/// One capture the session brokers now, as the reading says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Capture {
    /// The application it was granted to.
    pub app: String,
    /// The device it captures.
    pub capability: Capability,
}

/// What the sound service heard of the microphone and of the capture streams, as privacy reads
/// it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard {
    /// Whether the microphone is muted, once the service knows of one.
    pub microphone_muted: Option<bool>,
    /// The capture streams, each named by the program behind it.
    pub uses: Vec<StreamUse>,
}

/// One capture stream `PipeWire` attributes to the program behind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamUse {
    /// The program's app, when its executable has one.
    pub app_id: String,
    /// The program, as its executable names it.
    pub label: String,
    /// The device it captures.
    pub capability: Capability,
}

/// Where the session hands privacy what the sound service published: the one reader of the
/// `PipeWire` graph is that service, and privacy reads again the moment what it heard moves
/// rather than at the pace of its refresh.
#[derive(Clone, Default)]
pub(crate) struct Hearing(Arc<Mutex<Ear>>);

#[derive(Default)]
struct Ear {
    /// Moves whenever `heard` does.
    revision: u64,
    heard: Heard,
    /// The services' revision the sound reading was last taken at.
    #[cfg(target_os = "linux")]
    followed: Option<u64>,
}

impl Hearing {
    /// Take `heard` in: whether it moved what privacy reads.
    pub(crate) fn hear(&self, heard: Heard) -> bool {
        let mut ear = self.0.lock_recover();
        if ear.heard == heard {
            return false;
        }
        ear.heard = heard;
        ear.revision = ear.revision.wrapping_add(1);
        true
    }

    /// What was heard last, and its revision.
    fn now(&self) -> (u64, Heard) {
        let ear = self.0.lock_recover();
        (ear.revision, ear.heard.clone())
    }

    /// Follow the sound service's reading among `services`: when what it heard moved, the
    /// services are polled again, so privacy publishes the change on this same pass.
    #[cfg(target_os = "linux")]
    pub(crate) fn follow(&self, services: &mut tilo_service::Services) -> bool {
        let revision = services.revision();
        if self.0.lock_recover().followed.replace(revision) == Some(revision) {
            return false;
        }
        let heard = services
            .published::<tilo_audio_service::sound::Sound>(tilo_audio_service::sound::SOUND)
            .map(|sound| heard_of(&sound))
            .unwrap_or_default();
        if !self.hear(heard) {
            return false;
        }
        services.poll();
        true
    }
}

/// What privacy reads of the sound service's reading.
#[cfg(target_os = "linux")]
fn heard_of(sound: &tilo_audio_service::sound::Sound) -> Heard {
    use tilo_audio_service::sound::UseKind;
    Heard {
        microphone_muted: sound.input.map(|_| sound.input_muted),
        uses: sound
            .uses
            .iter()
            .map(|used| StreamUse {
                app_id: used.app_id.clone(),
                label: used.label.clone(),
                capability: match used.kind {
                    UseKind::Microphone => Capability::Microphone,
                    UseKind::Camera => Capability::Camera,
                },
            })
            .collect(),
    }
}

/// This machine, as the person's session knows it.
struct ThisMachine {
    heard: Hearing,
    captures: Option<tilo_portal::captures::Captures>,
    consents: Option<tilo_portal::consent::Consents>,
    /// What the secret store held when it was last asked, and when.
    secrets: Mutex<Option<(Instant, SavedSecrets)>>,
    /// What protected this device when it was last asked, and when.
    security: Mutex<Option<(Instant, Security)>>,
}

impl Sources for ThisMachine {
    fn status(&self) -> os_actions::PrivacyStatus {
        os_actions::get_privacy_status()
    }

    fn heard(&self) -> &Hearing {
        &self.heard
    }

    fn captures(&self) -> Vec<Capture> {
        self.captures
            .as_ref()
            .map(|captures| {
                captures
                    .broker()
                    .lock_recover()
                    .live()
                    .into_iter()
                    .map(|live| Capture {
                        app: live.app_id,
                        capability: capability_of_capture(live.kind),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn answers(&self) -> Vec<tilo_capabilities::device_answers::Kept> {
        self.consents
            .as_ref()
            .map(tilo_portal::consent::Consents::standing)
            .unwrap_or_default()
    }

    fn app_name(&self, app: &str) -> String {
        crate::app_names::app_name(app)
    }

    fn secret_apps(&self) -> SavedSecrets {
        let mut held = self.secrets.lock_recover();
        if let Some((at, secrets)) = held.as_ref()
            && at.elapsed() < DEVICE_FACTS
        {
            return secrets.clone();
        }
        let secrets = read_secret_apps();
        *held = Some((Instant::now(), secrets.clone()));
        secrets
    }

    fn security(&self) -> Security {
        let mut held = self.security.lock_recover();
        if let Some((at, security)) = held.as_ref()
            && at.elapsed() < DEVICE_FACTS
        {
            return security.clone();
        }
        let security = read_security();
        *held = Some((Instant::now(), security.clone()));
        security
    }

    fn changed(&self) {
        *self.secrets.lock_recover() = None;
    }
}

/// What the machine says of its devices, read on a worker of its own: asking for the switches,
/// the person's answers, the secret store and the device's protection waits on the kernel, on
/// the workspace's records and on processes, and none of that ever runs on the session's loop.
#[derive(Clone)]
struct Facts {
    status: os_actions::PrivacyStatus,
    location: bool,
    answers: Vec<tilo_capabilities::device_answers::Kept>,
    secrets: SavedSecrets,
    security: Security,
}

/// What `sources` says of the machine now: a read that waits, for a worker.
fn facts_of(sources: &dyn Sources) -> Facts {
    Facts {
        status: sources.status(),
        location: !matches!(
            tilo_location::availability(tilo_location::Feature::Locate),
            tilo_location::Availability::Unsupported(_)
        ),
        answers: sources.answers(),
        secrets: sources.secret_apps(),
        security: sources.security(),
    }
}

/// The machine's facts as the worker last read them, shared with the loop.
struct Read {
    sources: Arc<dyn Sources>,
    /// The facts last read: the number of the read they came from, and when it began.
    facts: Mutex<Option<(u64, Instant, Facts)>>,
    /// The number the next read takes: a read that began earlier never replaces a later one.
    next: AtomicU64,
    /// Whether a read was asked for and has not landed yet: the loop asks once at a time.
    asked: AtomicBool,
    /// What wakes the session's loop once a read landed.
    wake: tilo_service::Wake,
}

impl Read {
    /// Read the machine's facts and keep them, unless a read that began later already landed,
    /// then wake the loop to take them in.
    fn read(&self) {
        let number = self.next.fetch_add(1, Ordering::AcqRel);
        let began = Instant::now();
        let facts = facts_of(self.sources.as_ref());
        {
            let mut held = self.facts.lock_recover();
            if held.as_ref().is_none_or(|(landed, _, _)| *landed < number) {
                *held = Some((number, began, facts));
            }
        }
        (self.wake)();
    }
}

/// The privacy of this machine's devices, published as `session:privacy`.
pub(crate) struct Privacy {
    read: Arc<Read>,
    /// Where the loop asks the worker for the machine's facts again; `None` when no worker could
    /// start, which the error said.
    asks: Option<std::sync::mpsc::Sender<()>>,
    /// The reading last published, and what it was made of: the read of the facts and the
    /// revision of what had been heard.
    last: Mutex<Option<((u64, u64), Reading)>>,
    /// When something last read the resource: nothing follows it while nothing reads it.
    asked: Cell<Option<Instant>>,
}

impl Privacy {
    /// The privacy of `portal`'s captures and answers, of what the sound service hears and of the
    /// machine's own switches: the session's reading. `wake` wakes the loop once the machine's
    /// facts were read.
    pub(crate) fn new(
        captures: Option<tilo_portal::captures::Captures>,
        consents: Option<tilo_portal::consent::Consents>,
        heard: Hearing,
        wake: tilo_service::Wake,
    ) -> Self {
        Self::over(
            Arc::new(ThisMachine {
                heard,
                captures,
                consents,
                secrets: Mutex::default(),
                security: Mutex::default(),
            }),
            wake,
        )
    }

    /// The privacy as `sources` reads it, waking the loop with `wake`.
    pub(crate) fn over(sources: Arc<dyn Sources>, wake: tilo_service::Wake) -> Self {
        let read = Arc::new(Read {
            sources,
            facts: Mutex::new(None),
            next: AtomicU64::new(0),
            asked: AtomicBool::new(false),
            wake,
        });
        let (asks, asked) = std::sync::mpsc::channel::<()>();
        let reading = Arc::clone(&read);
        let started = std::thread::Builder::new()
            .name("privacy-facts".into())
            .spawn(move || {
                while asked.recv().is_ok() {
                    while asked.try_recv().is_ok() {}
                    reading.asked.store(false, Ordering::Release);
                    reading.read();
                }
            });
        let asks = match started {
            Ok(_) => Some(asks),
            Err(error) => {
                tracing::error!(%error, "the privacy of this machine's devices is not read: its worker did not start");
                None
            }
        };
        Self {
            read,
            asks,
            last: Mutex::new(None),
            asked: Cell::new(None),
        }
    }

    /// Ask the worker for the machine's facts when none were read, or the last read is older
    /// than [`REFRESH`], and none is asked for yet.
    fn ask_when_aged(&self, now: Instant) {
        let aged = self
            .read
            .facts
            .lock_recover()
            .as_ref()
            .is_none_or(|(_, at, _)| now.duration_since(*at) >= REFRESH);
        if aged
            && !self.read.asked.swap(true, Ordering::AcqRel)
            && let Some(asks) = &self.asks
        {
            let _ = asks.send(());
        }
    }

    /// Make the reading again from the facts last read and what was heard since, when either
    /// moved: whether the reading moved. Nothing here waits: the facts are the worker's, and what
    /// was heard and the captures are the session's own.
    fn take_in(&self) -> bool {
        let heard = self.read.sources.heard().now();
        let Some((landed, facts)) = self
            .read
            .facts
            .lock_recover()
            .as_ref()
            .map(|(landed, _, facts)| (*landed, facts.clone()))
        else {
            return false;
        };
        let made_of = (landed, heard.0);
        if self
            .last
            .lock_recover()
            .as_ref()
            .is_some_and(|(of, _)| *of == made_of)
        {
            return false;
        }
        let reading = reading_from(&facts, self.read.sources.as_ref(), &heard.1);
        let was = self.last.lock_recover().replace((made_of, reading.clone()));
        was.is_none_or(|(_, was)| reading != was)
    }

    /// The reading last made, `None` while the machine's facts were never read.
    fn current(&self) -> Option<Reading> {
        self.take_in();
        self.last
            .lock_recover()
            .as_ref()
            .map(|(_, reading)| reading.clone())
    }
}

impl Service for Privacy {
    fn poll(&mut self) -> bool {
        let now = Instant::now();
        // Nothing has read the privacy lately: the machine is not asked for what uses it.
        let Some(asked) = self.asked.get() else {
            return false;
        };
        if now.duration_since(asked) > KEEP_WARM {
            return false;
        }
        // The machine is asked again at the pace of the refresh, on the worker; what was heard
        // or read since moves the reading on this pass.
        self.ask_when_aged(now);
        self.take_in()
    }

    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<PrivacyAction>(
            tilo_resource::LiveRow::typed::<PrivacyRoot>(RESOURCE, t("session-privacy"))
                .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        if resource != RESOURCE {
            return None;
        }
        let now = Instant::now();
        self.asked.set(Some(now));
        self.ask_when_aged(now);
        // Until the machine's facts are read the reading is not there yet, rather than a
        // machine with no devices.
        serde_json::to_value(self.current()?).ok()
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != RESOURCE {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let args: Vec<String> =
            match decode::<PrivacyAction>(&self.resources(), resource, action, arguments)? {
                PrivacyAction::SetSecretsAccess { app, allowed } => {
                    let verb = if allowed { "allow" } else { "revoke" };
                    vec!["apps".into(), verb.into(), app]
                }
                PrivacyAction::ForgetSecrets { app } => {
                    vec!["apps".into(), "forget".into(), app]
                }
            };
        // The store's console is a process: it runs off the loop, and the call is answered once
        // it ended. What the person changed is read again at once, rather than after the pace of
        // the reading or of the store, before the answer: the reading the caller reads next
        // lists what they left.
        let (done, answer) = tilo_actions::remote::pending();
        let read = Arc::clone(&self.read);
        let changing = std::thread::Builder::new()
            .name("privacy-secrets".into())
            .spawn(move || {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let changed = secret_command(&args).map_err(ApiError::Failed);
                read.sources.changed();
                read.read();
                done.complete(changed.map(|()| ActionOutput::default()));
            });
        changing.map_err(|error| {
            ApiError::Failed(format!("the secret store was not asked: {error}"))
        })?;
        Ok(Started::Later(answer))
    }
}

/// The answers the person gave, as the reading lists them.
fn answers_of(
    kept: &[tilo_capabilities::device_answers::Kept],
    sources: &dyn Sources,
) -> Vec<Answer> {
    let mut answers: Vec<Answer> = kept
        .iter()
        .filter_map(|kept| {
            let capability = capability_of_device(kept.answer.cap)?;
            let (standing, until_unix_ms) = standing_of(kept.answer.lifetime);
            Some(Answer {
                // The answer as the resource it is: the consent this session's portal publishes
                // for it, whose `forget` takes it back from any of the person's devices.
                address: tilo_resource::Handle::new(tilo_portal::consent_resource(&kept.answer)),
                app: kept.answer.app.clone(),
                name: sources.app_name(&kept.answer.app),
                capability,
                allowed: kept.answer.answer == tilo_action_policy::Answer::Allow,
                standing,
                until_unix_ms,
                device: kept.device_label.clone(),
                this_device: kept.this_device,
            })
        })
        .collect();
    answers.sort_by(|a, b| {
        (
            a.device.as_str(),
            a.name.as_str(),
            capability_name(a.capability),
        )
            .cmp(&(
                b.device.as_str(),
                b.name.as_str(),
                capability_name(b.capability),
            ))
    });
    answers
}

/// The reading `sources` gives now, with what the sound service `heard`: the four devices, and the
/// answers the person gave.
fn reading_from(facts: &Facts, sources: &dyn Sources, heard: &Heard) -> Reading {
    let status = &facts.status;
    let captures = sources.captures();
    let uses = |cap: Capability| -> Vec<InUse> {
        let mut found: Vec<InUse> = Vec::new();
        let mut add = |app: &str| {
            if app.is_empty() || found.iter().any(|use_| use_.app == app) {
                return;
            }
            found.push(InUse {
                app: app.to_owned(),
                name: sources.app_name(app),
            });
        };
        for capture in &captures {
            if capture.capability == cap {
                add(&capture.app);
            }
        }
        for use_ in &heard.uses {
            if use_.capability == cap {
                // The stream names its program: its app when the session knows one, else the
                // program it is.
                add(if use_.app_id.trim().is_empty() {
                    &use_.label
                } else {
                    &use_.app_id
                });
            }
        }
        found
    };
    let posture =
        |cap: Capability, present: bool, switch: SwitchState, (muted, mute_known)| Posture {
            capability: cap,
            present,
            switch,
            muted,
            mute_known,
            watched: cap != Capability::Location,
            in_use: uses(cap),
        };
    let microphone_present = heard.microphone_muted.is_some()
        || status.microphone_kill != os_actions::KillState::Unavailable;
    let mute = heard.microphone_muted;
    let capabilities = vec![
        posture(
            Capability::Camera,
            status.camera_present || status.camera_kill != os_actions::KillState::Unavailable,
            switch_of(status.camera_kill),
            (false, false),
        ),
        posture(
            Capability::Microphone,
            microphone_present,
            switch_of(status.microphone_kill),
            (mute == Some(true), mute.is_some()),
        ),
        // A desktop captures what it shows: the screen is here whenever the session is.
        posture(
            Capability::Screen,
            true,
            SwitchState::Unavailable,
            (false, false),
        ),
        // The platform asks the person about the location each time it is wanted, so this session
        // sees no use of it: it says the machine has it where the build reaches one, and that it
        // cannot say who asks.
        posture(
            Capability::Location,
            facts.location,
            SwitchState::Unavailable,
            (false, false),
        ),
    ];
    let answers = answers_of(&facts.answers, sources);
    Reading {
        capabilities,
        answers,
        secrets: Some(facts.secrets.clone()),
        security: Some(facts.security.clone()),
    }
}

/// The reading `sources` gives now, read in one go: what a test reads.
#[cfg(test)]
fn reading_of(sources: &dyn Sources, heard: &Heard) -> Reading {
    reading_from(&facts_of(sources), sources, heard)
}

/// The applications that use this device's saved passwords and keys, as the store lists them.
#[cfg(target_os = "linux")]
fn read_secret_apps() -> SavedSecrets {
    #[derive(serde::Deserialize)]
    struct Stored {
        id: String,
        #[serde(default)]
        name: String,
        access: String,
        #[serde(default)]
        uses: u64,
        #[serde(default)]
        items: u32,
    }
    let listed = bounded_command::run(
        SECRET_SERVICE,
        &["apps", "list", "--json"],
        None,
        COMMAND_OUTPUT_LIMIT,
        COMMAND_TIMEOUT,
    )
    .map_err(|error| format!("{SECRET_SERVICE}: {error}"))
    .and_then(|output| {
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        } else {
            let said = output.stderr_diagnostic();
            Err(if said.is_empty() {
                format!("{SECRET_SERVICE}: exited with {}", output.status)
            } else {
                format!("{SECRET_SERVICE}: {said}")
            })
        }
    })
    .and_then(|json| serde_json::from_str::<Vec<Stored>>(&json).map_err(|error| error.to_string()));
    match listed {
        Ok(apps) => SavedSecrets {
            apps: apps
                .into_iter()
                .map(|app| SecretApp {
                    allowed: app.access == "allowed",
                    name: if app.name.is_empty() {
                        crate::app_names::app_name(&app.id)
                    } else {
                        app.name
                    },
                    app: app.id,
                    uses: app.uses,
                    items: app.items,
                })
                .collect(),
            read_error: None,
        },
        Err(why) => SavedSecrets {
            apps: Vec::new(),
            read_error: Some(why),
        },
    }
}

/// A device that keeps no store of saved passwords and keys of its own.
#[cfg(not(target_os = "linux"))]
fn read_secret_apps() -> SavedSecrets {
    SavedSecrets {
        apps: Vec::new(),
        read_error: Some("This device keeps no saved passwords and keys.".to_owned()),
    }
}

/// What protects this device itself: its disk, its firmware and its firewall.
fn read_security() -> Security {
    #[cfg(target_os = "linux")]
    {
        let (firewall, firewall_error) = firewall_in_force(query);
        Security {
            disk_encryption: disk_encryption(),
            secure_boot: secure_boot(),
            firewall,
            firewall_error,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        Security::default()
    }
}

/// Whether the disk this system runs from is encrypted: whether its device is a `crypt` one, or
/// one built on a `crypt` device below it.
#[cfg(target_os = "linux")]
fn disk_encryption() -> Protection {
    let Ok(source) = query("findmnt", &["-no", "SOURCE", "/"]) else {
        return Protection::Unknown;
    };
    let Ok(chain) = query("lsblk", &["-s", "-n", "-o", "TYPE", &source]) else {
        return Protection::Unknown;
    };
    if chain.lines().any(|line| line.trim() == "crypt") {
        Protection::On
    } else {
        Protection::Off
    }
}

/// Whether the firmware verifies what it boots: the `SecureBoot` variable the firmware keeps, and
/// the byte inside it. A machine with no EFI variables has no Secure Boot; one whose variables
/// cannot be read says it cannot tell.
#[cfg(target_os = "linux")]
fn secure_boot() -> Protection {
    let Ok(entries) = std::fs::read_dir("/sys/firmware/efi/efivars") else {
        return Protection::Unknown;
    };
    let Some(path) = entries.flatten().map(|entry| entry.path()).find(|path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("SecureBoot-"))
    }) else {
        return Protection::Off;
    };
    match std::fs::read(path)
        .ok()
        .and_then(|value| value.get(4).copied())
    {
        Some(0) => Protection::Off,
        Some(_) => Protection::On,
        None => Protection::Unknown,
    }
}

/// The firewall in force: `firewalld` when it serves, else the kernel's own ruleset, which is off
/// only when it was read and holds nothing.
#[cfg(target_os = "linux")]
fn firewall_in_force(
    probe: impl Fn(&str, &[&str]) -> Result<String, String>,
) -> (FirewallInForce, Option<String>) {
    // Privacy refreshes in the background. Asking firewalld for its zones
    // can prompt for administrator access. Only Firewall needs those rules.
    let service = probe(
        "systemctl",
        &["--no-ask-password", "is-active", "firewalld.service"],
    );
    if service.as_deref() == Ok("active") {
        return (FirewallInForce::Firewalld, None);
    }
    match probe("nft", &["list", "ruleset"]) {
        Ok(ruleset) if !ruleset.trim().is_empty() => (FirewallInForce::Nftables, None),
        Ok(_) => (FirewallInForce::Off, None),
        Err(nft_error) => (
            FirewallInForce::Unknown,
            Some(match service {
                Err(error) => format!("{error}; {nft_error}"),
                Ok(_) => nft_error,
            }),
        ),
    }
}

/// One read-only `program` query, its trimmed standard output.
#[cfg(target_os = "linux")]
fn query(program: &str, args: &[&str]) -> Result<String, String> {
    let output = bounded_command::run(program, args, None, COMMAND_OUTPUT_LIMIT, COMMAND_TIMEOUT)
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        let said = output.stderr_diagnostic();
        return Err(if said.is_empty() {
            format!("{program}: exited with {}", output.status)
        } else {
            format!("{program}: {said}")
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// One change the secret store's own console makes: letting an application use it again,
/// stopping it, or forgetting it.
#[cfg(target_os = "linux")]
fn secret_command(args: &[&str]) -> Result<(), String> {
    let output = bounded_command::run(
        SECRET_SERVICE,
        args,
        None,
        COMMAND_OUTPUT_LIMIT,
        COMMAND_TIMEOUT,
    )
    .map_err(|error| format!("{SECRET_SERVICE}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = output.stderr_diagnostic();
    Err(if said.is_empty() {
        format!("{SECRET_SERVICE}: exited with {}", output.status)
    } else {
        format!("{SECRET_SERVICE}: {said}")
    })
}

/// The machine's switch for one of its devices, as the reading says it.
fn switch_of(state: os_actions::KillState) -> SwitchState {
    match state {
        os_actions::KillState::Unavailable => SwitchState::Unavailable,
        os_actions::KillState::Allowed => SwitchState::Allowed,
        os_actions::KillState::SoftwareBlocked => SwitchState::SoftwareBlocked,
        os_actions::KillState::HardwareBlocked => SwitchState::HardwareBlocked,
    }
}

/// The capability a portal capture is of.
fn capability_of_capture(kind: tilo_portal::capture_broker::CaptureKind) -> Capability {
    use tilo_portal::capture_broker::CaptureKind;
    match kind {
        CaptureKind::Camera => Capability::Camera,
        CaptureKind::Microphone => Capability::Microphone,
        CaptureKind::Screen => Capability::Screen,
        CaptureKind::SystemAudio => Capability::SystemAudio,
    }
}

/// The capability one of the person's answered devices is, when the pane lists answers about it.
fn capability_of_device(cap: tilo_capabilities::DeviceCap) -> Option<Capability> {
    use tilo_capabilities::DeviceCap;
    match cap {
        DeviceCap::Camera => Some(Capability::Camera),
        DeviceCap::Microphone => Some(Capability::Microphone),
        DeviceCap::Screen => Some(Capability::Screen),
        DeviceCap::Input => Some(Capability::Input),
        DeviceCap::SystemAudio => Some(Capability::SystemAudio),
        DeviceCap::Api => Some(Capability::Api),
        DeviceCap::Native => Some(Capability::Native),
        DeviceCap::HostShell => Some(Capability::HostShell),
        _ => None,
    }
}

/// How long an answer stands, and the moment it ends at when it is timed.
fn standing_of(lifetime: tilo_action_types::Lifetime) -> (Standing, i64) {
    use tilo_action_types::Lifetime;
    match lifetime {
        Lifetime::Once => (Standing::Once, 0),
        Lifetime::Session => (Standing::Session, 0),
        Lifetime::Until(at) => (Standing::Until, i64::try_from(at).unwrap_or(i64::MAX)),
        Lifetime::UntilRevoked => (Standing::UntilRevoked, 0),
    }
}

/// The capability's own name, for a stable order the pane reads.
const fn capability_name(cap: Capability) -> &'static str {
    match cap {
        Capability::Camera => "camera",
        Capability::Microphone => "microphone",
        Capability::Screen => "screen",
        Capability::Location => "location",
        Capability::Input => "input",
        Capability::SystemAudio => "system-audio",
        Capability::Api => "api",
        Capability::Native => "native",
        Capability::HostShell => "host-shell",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn privacy_checks_the_service_without_requesting_firewall_configuration() {
        let active = firewall_in_force(|program, args| {
            assert_eq!(program, "systemctl");
            assert!(args.contains(&"--no-ask-password"));
            assert!(args.contains(&"firewalld.service"));
            Ok("active".into())
        });
        assert_eq!(active, (FirewallInForce::Firewalld, None));

        let unavailable = firewall_in_force(|program, _| match program {
            "systemctl" => Err("inactive".into()),
            "nft" => Err("denied".into()),
            _ => panic!("unexpected background probe: {program}"),
        });
        assert_eq!(unavailable.0, FirewallInForce::Unknown);
        assert!(unavailable.1.is_some());
    }

    /// A machine with the person's answers, and what a stand-in says uses them.
    struct Stand {
        status: os_actions::PrivacyStatus,
        heard: Hearing,
        captures: Vec<Capture>,
        answers: Vec<tilo_capabilities::device_answers::Kept>,
        secrets: SavedSecrets,
        security: Security,
    }

    impl Sources for Stand {
        fn status(&self) -> os_actions::PrivacyStatus {
            self.status.clone()
        }

        fn heard(&self) -> &Hearing {
            &self.heard
        }

        fn captures(&self) -> Vec<Capture> {
            self.captures.clone()
        }

        fn answers(&self) -> Vec<tilo_capabilities::device_answers::Kept> {
            self.answers.clone()
        }

        fn app_name(&self, app: &str) -> String {
            app.rsplit('.').next().unwrap_or(app).to_owned()
        }

        fn secret_apps(&self) -> SavedSecrets {
            self.secrets.clone()
        }

        fn security(&self) -> Security {
            self.security.clone()
        }
    }

    fn answer(
        app: &str,
        cap: tilo_capabilities::DeviceCap,
        allowed: bool,
    ) -> tilo_capabilities::device_answers::Kept {
        tilo_capabilities::device_answers::Kept {
            answer: tilo_capabilities::device_answers::DeviceAnswer {
                device: "ab".into(),
                app: app.into(),
                cap,
                answer: if allowed {
                    tilo_action_policy::Answer::Allow
                } else {
                    tilo_action_policy::Answer::Deny
                },
                lifetime: tilo_action_types::Lifetime::UntilRevoked,
            },
            device_label: "Laptop".into(),
            this_device: true,
        }
    }

    /// The sound service hearing the microphone muted and the recorder on the camera.
    fn heard_recorder() -> Hearing {
        let hearing = Hearing::default();
        hearing.hear(Heard {
            microphone_muted: Some(true),
            uses: vec![StreamUse {
                app_id: "so.tilo.recorder".into(),
                label: "recorder".into(),
                capability: Capability::Camera,
            }],
        });
        hearing
    }

    /// `sources` as the session's service, and what tells the test the worker read the machine:
    /// each read wakes it once.
    fn served(sources: impl Sources + 'static) -> (Privacy, std::sync::mpsc::Receiver<()>) {
        let (woke, woken) = std::sync::mpsc::channel();
        let woke = Mutex::new(woke);
        let privacy = Privacy::over(
            Arc::new(sources),
            Arc::new(move || {
                let _ = woke.lock_recover().send(());
            }),
        );
        (privacy, woken)
    }

    /// `privacy` once its worker read the machine: a first read asks for it, and nothing is
    /// published before it lands.
    fn read_once(privacy: &Privacy, woken: &std::sync::mpsc::Receiver<()>) {
        assert!(
            privacy.read(RESOURCE).is_none(),
            "nothing is published before the machine was read"
        );
        woken.recv().expect("the worker reads the machine");
    }

    /// What `privacy` reads as using `cap`.
    fn in_use(privacy: &Privacy, cap: Capability) -> Vec<String> {
        let reading: Reading =
            serde_json::from_value(privacy.read(RESOURCE).expect("the reading")).unwrap();
        reading
            .capabilities
            .into_iter()
            .find(|posture| posture.capability == cap)
            .map(|posture| posture.in_use.into_iter().map(|use_| use_.app).collect())
            .unwrap_or_default()
    }

    fn machine() -> Stand {
        Stand {
            status: os_actions::PrivacyStatus {
                microphone_kill: os_actions::KillState::Allowed,
                camera_present: true,
                camera_kill: os_actions::KillState::SoftwareBlocked,
                ..os_actions::PrivacyStatus::default()
            },
            heard: heard_recorder(),
            captures: vec![Capture {
                app: "so.tilo.meet".into(),
                capability: Capability::Screen,
            }],
            answers: vec![
                answer(
                    "so.tilo.recorder",
                    tilo_capabilities::DeviceCap::Camera,
                    true,
                ),
                answer(
                    "so.tilo.meet",
                    tilo_capabilities::DeviceCap::Microphone,
                    false,
                ),
            ],
            secrets: SavedSecrets {
                apps: vec![SecretApp {
                    app: "sandbox:so.tilo.mail".into(),
                    name: "mail".into(),
                    allowed: true,
                    uses: 7,
                    items: 2,
                }],
                read_error: None,
            },
            security: Security {
                disk_encryption: tilo_device_surfaces::privacy::Protection::On,
                secure_boot: tilo_device_surfaces::privacy::Protection::Off,
                firewall: tilo_device_surfaces::privacy::FirewallInForce::Firewalld,
                firewall_error: None,
            },
        }
    }

    /// The reading names each device, whether the machine has it, what blocks it and what uses
    /// it now, and the location says the session cannot see its use.
    #[test]
    fn the_reading_says_what_uses_each_device() {
        let reading = reading_of(&machine(), &heard_recorder().now().1);
        let posture = |cap: Capability| {
            reading
                .capabilities
                .iter()
                .find(|posture| posture.capability == cap)
                .unwrap_or_else(|| panic!("{cap:?} is one of the four"))
        };
        assert_eq!(
            reading
                .capabilities
                .iter()
                .map(|posture| posture.capability)
                .collect::<Vec<_>>(),
            vec![
                Capability::Camera,
                Capability::Microphone,
                Capability::Screen,
                Capability::Location
            ]
        );
        let camera = posture(Capability::Camera);
        assert!(camera.present);
        assert_eq!(camera.switch, SwitchState::SoftwareBlocked);
        assert_eq!(
            camera.in_use,
            vec![InUse {
                app: "so.tilo.recorder".into(),
                name: "recorder".into()
            }],
            "the capture stream names the program behind it"
        );
        let microphone = posture(Capability::Microphone);
        assert!(microphone.mute_known && microphone.muted);
        assert_eq!(microphone.switch, SwitchState::Allowed);
        let screen = posture(Capability::Screen);
        assert_eq!(
            screen.in_use,
            vec![InUse {
                app: "so.tilo.meet".into(),
                name: "meet".into()
            }]
        );
        let location = posture(Capability::Location);
        assert!(!location.watched, "the platform asks, so no use is seen");
        assert!(location.in_use.is_empty());
    }

    /// The answers are the person's, each with the device it stands on and how long it stands.
    #[test]
    fn the_answers_name_their_app_and_their_device() {
        let reading = reading_of(&machine(), &heard_recorder().now().1);
        assert_eq!(reading.answers.len(), 2);
        let camera = &reading.answers[0];
        assert_eq!(
            (camera.app.as_str(), camera.name.as_str()),
            ("so.tilo.meet", "meet")
        );
        assert!(!camera.allowed, "the microphone was refused there");
        assert_eq!(camera.capability, Capability::Microphone);
        assert_eq!(camera.standing, Standing::UntilRevoked);
        let recorder = &reading.answers[1];
        assert_eq!(recorder.capability, Capability::Camera);
        assert!(recorder.allowed);
        assert!(recorder.this_device);
        assert_eq!(recorder.device, "Laptop");
    }

    /// The person's answer for their own shell on this device is listed with the others, where
    /// they take it back.
    #[test]
    fn the_answer_for_the_own_shell_is_listed() {
        let mut stand = machine();
        let terminal = tilo_app_id::apps::TERMINAL;
        stand.answers = vec![answer(
            terminal,
            tilo_capabilities::DeviceCap::HostShell,
            false,
        )];
        let reading = reading_of(&stand, &heard_recorder().now().1);
        let listed: Vec<_> = reading
            .answers
            .iter()
            .map(|answer| (answer.capability, answer.allowed))
            .collect();
        assert_eq!(listed, [(Capability::HostShell, false)]);
    }

    /// Each answer is the consent resource the portal publishes for it: the address its own
    /// `forget` is called on is the one the answer carries.
    #[test]
    fn each_answer_carries_the_consent_its_forget_is_called_on() {
        let reading = reading_of(&machine(), &heard_recorder().now().1);
        let placed: Vec<&str> = reading
            .answers
            .iter()
            .map(|answer| answer.address.address())
            .collect();
        assert_eq!(
            placed,
            vec![
                "portal:consent:ab\u{1f}so.tilo.meet\u{1f}microphone",
                "portal:consent:ab\u{1f}so.tilo.recorder\u{1f}camera",
            ]
        );
    }

    /// The applications that use the saved passwords and keys, and the device's own protection,
    /// are published with the reading: a pane draws them from what the session read.
    #[test]
    fn the_reading_carries_the_saved_secrets_and_the_protection() {
        let reading = reading_of(&machine(), &heard_recorder().now().1);
        let secrets = reading.secrets.expect("the store was read");
        assert_eq!(secrets.apps.len(), 1);
        assert_eq!(secrets.apps[0].app, "sandbox:so.tilo.mail");
        assert!(secrets.apps[0].allowed);
        assert_eq!((secrets.apps[0].uses, secrets.apps[0].items), (7, 2));
        let security = reading.security.expect("the device was read");
        assert_eq!(
            security.disk_encryption,
            tilo_device_surfaces::privacy::Protection::On
        );
        assert_eq!(
            security.secure_boot,
            tilo_device_surfaces::privacy::Protection::Off
        );
        assert_eq!(
            security.firewall,
            tilo_device_surfaces::privacy::FirewallInForce::Firewalld
        );
    }

    /// The session's service publishes the reading on its resource and on no other, once the
    /// machine was read: never an empty machine before it.
    #[test]
    fn the_service_publishes_the_reading_where_a_view_reads_it() {
        let (privacy, woken) = served(machine());
        read_once(&privacy, &woken);
        let published = privacy.resources();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].id.as_str(), RESOURCE);
        let read = privacy.read(RESOURCE).expect("the reading");
        let reading: Reading =
            serde_json::from_value(read).expect("the reading is the surface's type");
        assert_eq!(reading.capabilities.len(), 4);
        assert_eq!(reading.answers.len(), 2);
        assert!(privacy.read("session:displays").is_none());
    }

    /// The machine is asked again only after its reading has aged: a pass of the loop does not
    /// read its switches per frame.
    #[test]
    fn the_machine_is_not_asked_again_within_the_refresh() {
        struct Counted(std::sync::Arc<std::sync::atomic::AtomicUsize>, Stand);
        impl Sources for Counted {
            fn status(&self) -> os_actions::PrivacyStatus {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.1.status()
            }
            fn heard(&self) -> &Hearing {
                self.1.heard()
            }
            fn captures(&self) -> Vec<Capture> {
                self.1.captures()
            }
            fn answers(&self) -> Vec<tilo_capabilities::device_answers::Kept> {
                self.1.answers()
            }
            fn app_name(&self, app: &str) -> String {
                self.1.app_name(app)
            }
            fn secret_apps(&self) -> SavedSecrets {
                self.1.secret_apps()
            }
            fn security(&self) -> Security {
                self.1.security()
            }
        }
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (mut privacy, woken) = served(Counted(std::sync::Arc::clone(&asked), machine()));
        read_once(&privacy, &woken);
        let _ = privacy.read(RESOURCE).expect("the reading");
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(!privacy.poll(), "nothing moved in the reading");
        let _ = privacy.read(RESOURCE);
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "a read within the refresh answers from the reading read before"
        );
    }

    /// The machine is read on a worker, never on the loop: while reading it waits, the service
    /// answers every pass at once, and the reading lands once the machine answered.
    #[test]
    fn a_machine_that_answers_slowly_holds_up_no_pass() {
        struct Held(std::sync::Mutex<std::sync::mpsc::Receiver<()>>, Stand);
        impl Sources for Held {
            fn status(&self) -> os_actions::PrivacyStatus {
                // The machine answers once the test lets it.
                let _ = self.0.lock_recover().recv();
                self.1.status()
            }
            fn heard(&self) -> &Hearing {
                self.1.heard()
            }
            fn captures(&self) -> Vec<Capture> {
                self.1.captures()
            }
            fn answers(&self) -> Vec<tilo_capabilities::device_answers::Kept> {
                self.1.answers()
            }
            fn app_name(&self, app: &str) -> String {
                self.1.app_name(app)
            }
        }
        let (answer, answered) = std::sync::mpsc::channel();
        let (mut privacy, woken) = served(Held(std::sync::Mutex::new(answered), machine()));
        assert!(
            privacy.read(RESOURCE).is_none(),
            "the machine is still being read"
        );
        for _ in 0..100 {
            assert!(!privacy.poll(), "nothing landed while the machine is read");
            assert!(privacy.read(RESOURCE).is_none());
        }
        answer.send(()).expect("the worker waits on the machine");
        woken.recv().expect("the reading lands");
        assert!(
            privacy.poll(),
            "the machine's reading is taken in on the next pass"
        );
        assert_eq!(
            in_use(&privacy, Capability::Camera),
            vec!["so.tilo.recorder"]
        );
    }

    /// A camera use that starts shows in the reading on the pass the sound service publishes it,
    /// well within the refresh: no timer stands between the use and the person seeing it.
    #[test]
    fn a_camera_use_that_starts_shows_at_once() {
        let mut stand = machine();
        stand.heard = Hearing::default();
        let hearing = stand.heard.clone();
        let (mut privacy, woken) = served(stand);
        read_once(&privacy, &woken);
        assert!(in_use(&privacy, Capability::Camera).is_empty());
        assert!(!privacy.poll(), "nothing was heard yet");
        assert!(hearing.hear(heard_recorder().now().1));
        assert!(privacy.poll(), "what was heard moves the reading at once");
        assert_eq!(
            in_use(&privacy, Capability::Camera),
            vec!["so.tilo.recorder"]
        );
    }

    /// The same, through the session's services: the sound service publishes the use, and the
    /// pass that follows its reading has privacy publish it too, without waiting on a refresh.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_camera_use_the_sound_service_publishes_reaches_privacy_on_the_same_pass() {
        use tilo_audio_service::sound::{SOUND, Sound, Use, UseKind};
        struct Published(std::rc::Rc<std::cell::RefCell<Sound>>);
        impl Service for Published {
            fn resources(&self) -> Vec<ResourceSpec> {
                Vec::new()
            }
            fn read(&self, resource: &str) -> Option<Value> {
                (resource == SOUND).then(|| serde_json::to_value(&*self.0.borrow()).unwrap())
            }
            fn invoke(
                &mut self,
                resource: &str,
                action: &str,
                _arguments: &Map<String, Value>,
            ) -> Result<Started, ApiError> {
                Err(ApiError::Unknown(ActionAddress::new(resource, action)))
            }
            fn poll(&mut self) -> bool {
                true
            }
        }
        let sound = std::rc::Rc::new(std::cell::RefCell::new(Sound::default()));
        let mut stand = machine();
        stand.heard = Hearing::default();
        let hearing = stand.heard.clone();
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Published(std::rc::Rc::clone(&sound))));
        let (privacy, woken) = served(stand);
        read_once(&privacy, &woken);
        services.add(Box::new(privacy));
        let read = |services: &tilo_service::Services| {
            services
                .published::<Reading>(RESOURCE)
                .expect("privacy publishes")
                .capabilities[0]
                .in_use
                .iter()
                .map(|use_| use_.app.clone())
                .collect::<Vec<_>>()
        };
        services.poll();
        hearing.follow(&mut services);
        assert!(read(&services).is_empty());
        sound.borrow_mut().uses.push(Use {
            app_id: "so.tilo.recorder".into(),
            label: "recorder".into(),
            kind: UseKind::Camera,
            ..Use::default()
        });
        services.poll();
        assert!(hearing.follow(&mut services), "the use was heard");
        assert_eq!(read(&services), vec!["so.tilo.recorder"]);
    }
}

/// A device with no store of saved passwords and keys to change.
#[cfg(not(target_os = "linux"))]
fn secret_command(_arguments: &[&str]) -> Result<(), String> {
    Err("This device keeps no saved passwords and keys.".to_owned())
}
