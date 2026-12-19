//! The platform's published resources a hosted test's window reads, where a session publishes
//! them over the window's connection: the workspace's connected accounts, each with every
//! device's row of its sync, and this person's devices. A test publishes them through the same
//! [`PublishedSource`] a window follows in a session, so a view of them never holds a copy, and
//! the mail connector reports this device's row through the same [`Reports`] a session's
//! connector does.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tilolang_mail::serve::Reports;
use tilolang_tilo::platform_apps::{PublishedSource, Reading, Seen};

/// The resource the workspace's connected accounts are published as.
pub const ACCOUNTS: &str = "accounts";

/// The resource the person's devices are published as.
pub const DEVICES: &str = "session:devices";

/// The resource the workspace's model providers are published as.
pub const MODELS: &str = "models";

/// One of the person's devices, as the session's devices reading shows it.
#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub label: String,
    pub online: bool,
    pub local: bool,
}

impl Device {
    /// The device a test's window runs on, as its user names it.
    #[must_use]
    pub fn here(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            online: true,
            local: true,
        }
    }

    /// Another of the person's devices, with a session with this one.
    #[must_use]
    pub fn away(id: &str, label: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: label.to_owned(),
            online: true,
            local: false,
        }
    }
}

/// The platform's published readings of one test's process: what its windows follow as a
/// session publishes them, and what the mail connector reports this device's account rows to.
#[derive(Clone, Default)]
pub struct Platform {
    state: Arc<Mutex<State>>,
    /// The clock the readings are stamped by: the real one, which a test may pin.
    now_ms: Arc<AtomicU64>,
}

/// What the platform publishes and who follows it.
#[derive(Default)]
struct State {
    agent_requests: Vec<(Option<u32>, serde_json::Value)>,
    /// The reading each resource stands at.
    readings: BTreeMap<String, String>,
    /// The windows following each resource: where each reading is handed and what to wake.
    watchers: BTreeMap<String, Vec<Watcher>>,
    /// The workspace's accounts, by the id every action names them by.
    accounts: BTreeMap<String, Account>,
    /// The person's devices, as the session's devices reading lists them.
    devices: Vec<Device>,
}

/// One window following a resource: the newest reading not yet taken, and what wakes its loop.
#[derive(Clone)]
struct Watcher {
    latest: Arc<Mutex<Option<String>>>,
    wake: tilo_rt::wake::WakeHandle,
}

/// One account of the workspace's, as the accounts reading shows it.
#[derive(Default)]
struct Account {
    address: String,
    name: String,
    /// Every device's row of its sync, by the device's key.
    rows: BTreeMap<String, Row>,
}

/// One device's row of an account's sync, as `report-sync` writes it.
#[derive(Clone, Default)]
struct Row {
    attached: bool,
    checking: bool,
    /// The health the device reported, in the accounts' words.
    health: String,
    attempted_ms: u64,
    checked_ms: u64,
    words: String,
    kind: String,
}

/// The platform of this test's process, installed once as the window's published resources.
///
/// A test binary runs one test per process, so one platform is one test's.
#[must_use]
pub fn platform() -> &'static Platform {
    static PLATFORM: OnceLock<Platform> = OnceLock::new();
    PLATFORM.get_or_init(|| {
        let platform = Platform::default();
        tilolang_tilo::platform_apps::install(Box::new(platform.clone()));
        platform
    })
}

impl Platform {
    /// The clock the readings are stamped by, in milliseconds since the Unix epoch.
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        let pinned = self.now_ms.load(Ordering::Acquire);
        if pinned == 0 { now_ms() } else { pinned }
    }

    /// Pin the clock the readings are stamped by, as a test that reads how long ago a check was
    /// does.
    pub fn pin_clock(&self, at: u64) {
        self.now_ms.store(at, Ordering::Release);
    }

    /// The person's devices are `devices`, as their session says: this one, and another with a
    /// session with it.
    pub fn devices(&self, devices: Vec<Device>) {
        self.state().devices = devices;
        self.publish(DEVICES);
        // A device coming or going moves the accounts' rows with it: each row says whether its
        // device is online now, as the workspace's accounts reading is re-read for it.
        self.publish(ACCOUNTS);
    }

    /// The workspace has the mail account `id` at `address`, signed in as `name`: what every
    /// window reads before any device reports how its sync goes.
    pub fn mail_account(&self, id: &str, address: &str, name: &str) {
        let mut state = self.state();
        state.accounts.insert(
            id.to_owned(),
            Account {
                address: address.to_owned(),
                name: name.to_owned(),
                rows: BTreeMap::new(),
            },
        );
        drop(state);
        self.publish(ACCOUNTS);
    }

    /// The device `id`, called `label`, last synced the account `account` at `checked_ms`: a
    /// device that is here now says it checked the account, as its row in the workspace's
    /// accounts says.
    pub fn checked_by(&self, account: &str, id: &str, label: &str, checked_ms: u64) {
        let mut state = self.state();
        if !state.devices.iter().any(|device| device.id == id) {
            state.devices.push(Device::away(id, label));
        } else if let Some(device) = state.devices.iter_mut().find(|device| device.id == id) {
            device.online = true;
        }
        let row = state
            .accounts
            .entry(account.to_owned())
            .or_default()
            .rows
            .entry(id.to_owned())
            .or_default();
        row.attached = true;
        "connected".clone_into(&mut row.health);
        "Up to date".clone_into(&mut row.words);
        row.attempted_ms = checked_ms;
        row.checked_ms = checked_ms;
        drop(state);
        self.publish(DEVICES);
        self.publish(ACCOUNTS);
    }

    /// The account `account` has no device that has it set up any more: a row that only says
    /// the device no longer attaches it.
    pub fn detached(&self, account: &str, id: &str) {
        let mut state = self.state();
        let row = state
            .accounts
            .entry(account.to_owned())
            .or_default()
            .rows
            .entry(id.to_owned())
            .or_default();
        row.attached = false;
        row.checking = false;
        drop(state);
        self.publish(ACCOUNTS);
    }

    /// This device's row of `account` as the connector reports it, as `report-sync` would put it
    /// in the workspace's accounts: its health, the words a person reads, of what kind the
    /// trouble is, and whether it still has the account and is checking it now.
    fn reported(
        &self,
        device: &str,
        account: &str,
        health: &str,
        details: (&str, &str),
        state: (bool, bool),
    ) {
        let now = self.now_ms();
        let mut held = self.state();
        let row = held
            .accounts
            .entry(account.to_owned())
            .or_default()
            .rows
            .entry(device.to_owned())
            .or_default();
        // When a sync last went through is the last healthy report: a failed try says when
        // it was attempted and leaves the last success where it was.
        if health == "healthy" {
            row.checked_ms = now;
        }
        row.attempted_ms = now;
        row.attached = state.0;
        row.checking = state.1;
        health_word(health).clone_into(&mut row.health);
        row.words = if details.0.trim().is_empty() {
            health_summary(health).to_owned()
        } else {
            details.0.to_owned()
        };
        details.1.clone_into(&mut row.kind);
        drop(held);
        self.publish(ACCOUNTS);
    }

    /// The workspace's model providers read as `reading`, as the host that keeps them lists
    /// them.
    pub fn models(&self, reading: &serde_json::Value) {
        self.state()
            .readings
            .insert(MODELS.to_owned(), reading.to_string());
        self.publish(MODELS);
    }

    /// Hand every window following `resource` its newest reading, and wake it.
    fn publish(&self, resource: &str) {
        let reading = match resource {
            ACCOUNTS => self.accounts_reading(),
            DEVICES => self.devices_reading(),
            MODELS => match self.state().readings.get(MODELS) {
                Some(reading) => reading.clone(),
                None => return,
            },
            _ => return,
        };
        let mut state = self.state();
        state.readings.insert(resource.to_owned(), reading.clone());
        let watchers = state.watchers.get(resource).cloned().unwrap_or_default();
        drop(state);
        for watcher in watchers {
            watcher
                .latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone_from(&Some(reading.clone()));
            watcher.wake.wake();
        }
    }

    /// The workspace's accounts as one reading (`accounts.accounts`), every device's row of each.
    fn accounts_reading(&self) -> String {
        let state = self.state();
        let here: Vec<&str> = state
            .devices
            .iter()
            .filter(|device| device.online)
            .map(|device| device.id.as_str())
            .collect();
        let accounts: Vec<serde_json::Value> = state
            .accounts
            .iter()
            .map(|(id, account)| {
                let devices: Vec<serde_json::Value> = account
                    .rows
                    .iter()
                    .map(|(device, row)| {
                        serde_json::json!({
                            "device": device,
                            "attached": row.attached,
                            "online": here.contains(&device.as_str()),
                            "checking": row.checking,
                            "health": row.health,
                            "attemptedMs": row.attempted_ms,
                            "checkedMs": row.checked_ms,
                            "words": row.words,
                            "kind": row.kind,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "id": id,
                    "kind": "mail",
                    "name": account.name,
                    "address": account.address,
                    "username": account.address,
                    "provider": "other",
                    "status": "connected",
                    "words": "",
                    "devices": devices,
                    "enabled": true,
                    "incoming": "",
                    "outgoing": "",
                    "identities": [],
                    "calendars": [],
                    "services": {"mail": true, "calendar": false, "files": false},
                    "filesMode": "",
                    "paused": false,
                    "service": "imap",
                    "scope": "",
                })
            })
            .collect();
        drop(state);
        serde_json::json!({
            "accounts": accounts,
            "connected": [],
            "now_ms": self.now_ms(),
        })
        .to_string()
    }

    /// The person's devices as one reading (`device.devices`).
    fn devices_reading(&self) -> String {
        let state = self.state();
        let devices: Vec<serde_json::Value> = state
            .devices
            .iter()
            .map(|device| {
                serde_json::json!({
                    "id": device.id,
                    "label": device.label,
                    "online": device.online,
                    "nearby": false,
                    "local": device.local,
                    "display": false,
                    "wakeable": false,
                    "audio_output": false,
                    "displays": [],
                    "seen_ms": 0,
                    "storage": [],
                })
            })
            .collect();
        drop(state);
        serde_json::json!({
            "devices": devices,
            "access": [],
            "playing": null,
            "chosen": null,
            "sounds": [],
            "routes": [],
            "asks": [],
            "signed_in": true,
            "workspaces": [],
            "workspace": "",
            "picked": false,
            "waiting": false,
            "held_back": "",
            "refused": "",
            "connection": null,
            "remote": [],
        })
        .to_string()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the mail connector reports, as the device it runs for: this device's own row of each
/// account's sync, through the same trait a session's connector reports by.
pub struct ReportsHere {
    platform: Platform,
    device: String,
}

impl ReportsHere {
    /// The rows of the device `device`, published in `platform`'s accounts reading.
    #[must_use]
    pub fn on(platform: Platform, device: &str) -> Self {
        Self {
            platform,
            device: device.to_owned(),
        }
    }
}

impl Reports for ReportsHere {
    fn reported(
        &self,
        account: &str,
        health: &str,
        _signed_in: bool,
        details: (&str, &str),
        state: (bool, bool),
    ) -> Result<(), String> {
        self.platform
            .reported(&self.device, account, health, details, state);
        Ok(())
    }
}

/// The account `account`'s row of the device `device`, as the accounts reading shows it: what
/// the workspace's accounts say, and what a window reads. `None` until the device reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowView {
    pub attached: bool,
    pub checking: bool,
    /// Its health, as the accounts reading names it (`connected`, `needs-reconnect`, `error`,
    /// `waiting`, `syncing`, `never`).
    pub health: String,
    pub checked_ms: u64,
    pub words: String,
    pub kind: String,
}

impl Platform {
    /// The press and requested name for each attempt to create a workspace agent.
    #[must_use]
    pub fn agent_requests(&self) -> Vec<(Option<u32>, serde_json::Value)> {
        self.state().agent_requests.clone()
    }

    /// The row of `account` the device `device` reports, when it reported one.
    #[must_use]
    pub fn row(&self, account: &str, device: &str) -> Option<RowView> {
        let state = self.state();
        let row = state.accounts.get(account)?.rows.get(device)?;
        let view = RowView {
            attached: row.attached,
            checking: row.checking,
            health: row.health.clone(),
            checked_ms: row.checked_ms,
            words: row.words.clone(),
            kind: row.kind.clone(),
        };
        drop(state);
        Some(view)
    }
}

impl PublishedSource for Platform {
    fn follow(
        &self,
        resource: &str,
        wake: tilo_rt::wake::WakeHandle,
    ) -> Result<Box<dyn Reading>, String> {
        if ![ACCOUNTS, DEVICES, MODELS].contains(&resource) {
            return Err(format!("no service publishes {resource} here"));
        }
        let latest = Arc::new(Mutex::new(self.state().readings.get(resource).cloned()));
        self.state()
            .watchers
            .entry(resource.to_owned())
            .or_default()
            .push(Watcher {
                latest: Arc::clone(&latest),
                wake,
            });
        Ok(Box::new(Followed(latest)))
    }

    fn invoke(
        &self,
        resource: &str,
        action: &str,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        if resource == "workspace:tilo.workspace.agent" && action == "create-agent" {
            self.state().agent_requests.push((
                tilo_ui_base::press::current(),
                arguments.get("name").cloned().unwrap_or_default(),
            ));
        }
        Err(format!("{resource}'s {action} runs nowhere here"))
    }
}

use super::FollowedReading as Followed;

/// The account's health in the words the accounts reading names it by.
fn health_word(health: &str) -> &str {
    match health {
        "healthy" => "connected",
        "needs_sign_in" => "needs-reconnect",
        "offline" | "waiting" => "waiting",
        "syncing" => "syncing",
        "error" => "error",
        _ => "never",
    }
}

/// What a person reads of a health the device named no words for.
fn health_summary(health: &str) -> &str {
    match health {
        "healthy" => "Up to date",
        "syncing" => "Syncing",
        "offline" | "waiting" => "Waiting for a connection",
        "needs_sign_in" => "Sign-in required",
        "error" => "Sync failed",
        _ => "",
    }
}

/// The wall clock now, in milliseconds since the Unix epoch.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| u64::try_from(since.as_millis()).unwrap_or_default())
        .unwrap_or_default()
}
