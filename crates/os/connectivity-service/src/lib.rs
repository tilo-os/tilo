//! The session's connectivity service.
//!
//! It publishes four resources, each a reading of the device and the
//! actions that change it:
//!
//! * `network`: Wi-Fi (the radio and the networks in reach, each a child
//!   offering to join or leave it), the networks this device keeps (each a
//!   child offering to join by itself again or be forgotten), the wired
//!   link, mobile data, airplane mode and whether the internet answers;
//! * `bluetooth`: the radio, the paired accessories (each a child offering
//!   to connect, disconnect or be forgotten) and the devices in reach (each
//!   a child offering to be paired);
//! * `vpn`: the VPN profiles, each a child offering to connect or
//!   disconnect it, which a configuration's text adds and removes;
//! * `tethering`: the hotspot sharing this device's connection, its name,
//!   band and the devices on it.
//!
//! Quick settings, Settings, the top bar, the palette, a script and an
//! agent read the same readings and invoke the same actions. An action the
//! device cannot do now (no adapter, a switch holding the radio off) is
//! published unavailable, with why. The device calls run on the service's
//! worker; while one runs its action is `pending` in the reading, and why a
//! change did not happen is its `problem` until the next.
//!
//! The readings follow the device: the session calls [`Connectivity::refresh`]
//! when `NetworkManager` or `BlueZ` say something changed
//! ([`Connectivity::follow`]), and after every change.

pub mod device;
pub mod effects;
tilo_resource::declared_names!();

pub mod model;

use std::sync::Arc;

use serde_json::{Map, Value};
use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_resource::Effect as _;
// A host that drives this service itself reads its actions and takes in what
// landed through the same trait and wake the session hosts it with.
use tilo_service::{Jobs, Started, Worker, decode, offer, reading, unavailable};
pub use tilo_service::{Service, Wake};

use device::{Change, Device, Readings};
use effects::{
    BluetoothAccessoryAction, BluetoothAction, BluetoothNearbyAction, ModemAction, NetworkAction,
    SavedNetworkAction, TetheringAction, VpnAction, VpnProfileAction, WifiNetworkAction,
};
use model::{Bluetooth, Modem, Network, Tethering, Vpn, VpnState};

/// The resources' ids.
pub const NETWORK: &str = "network";
pub const BLUETOOTH: &str = "bluetooth";
pub const VPN: &str = "vpn";
pub const TETHERING: &str = "tethering";
pub const MODEM: &str = "modem";
/// The kind part of a Wi-Fi network's address (`wifi-network:Home`).
pub const WIFI_NETWORK: &str = "wifi-network";
/// The kind part of a saved network's address (`saved-network:<id>`).
pub const SAVED_NETWORK: &str = "saved-network";
/// The kind part of a paired accessory's address (`bluetooth-accessory:<hardware address>`).
pub const BLUETOOTH_ACCESSORY: &str = "bluetooth-accessory";
/// The kind part of a Bluetooth device in reach's address (`bluetooth-nearby:<hardware address>`).
pub const BLUETOOTH_NEARBY: &str = "bluetooth-nearby";
/// The kind part of a VPN profile's address (`vpn-profile:<id>`).
pub const VPN_PROFILE: &str = "vpn-profile";

/// Which resource a change belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Network,
    Modem,
    Bluetooth,
    Vpn,
    Tethering,
}

/// What lands from the worker.
enum Landed {
    /// A fresh reading.
    Read(Box<Readings>),
    /// A change was made (or not), and the device read after it.
    Changed {
        part: Part,
        action: String,
        /// The one thing the change was about, as the reading names it: the
        /// network a join tried, so a refusal is said on that network's row.
        subject: Option<String>,
        result: Result<(), String>,
        readings: Box<Readings>,
    },
    /// A change the service made itself, with no action behind it: keeping the device to a
    /// policy of the person's.
    Kept {
        part: Part,
        result: Result<(), String>,
        readings: Box<Readings>,
    },
    /// What a modem answered an action that asks it something, which its reading then shows.
    Answered {
        action: String,
        modem: String,
        result: Result<Answer, String>,
        readings: Box<Readings>,
    },
}

/// What an action that asks the modem answered, kept in its reading.
enum Answer {
    /// The operators a scan found.
    Operators(Vec<model::Operator>),
    /// What the network said to a code; `None` when the session was ended.
    Code(Option<model::Code>),
}

/// Where this device's own network policy is kept: the leaves Tilo holds itself, beside what
/// `NetworkManager` holds per connection.
pub trait Preferences: Send + Sync {
    /// Whether this device asks before it joins an open Wi-Fi network it keeps.
    fn ask_before_open_networks(&self) -> bool;

    /// Keep whether it asks, or say why it could not be written.
    ///
    /// # Errors
    /// The settings could not be written.
    fn set_ask_before_open_networks(&self, on: bool) -> Result<(), String>;
}

/// The settings store this device keeps its policy in.
#[derive(Clone, Copy, Debug, Default)]
pub struct SettingsPreferences;

impl Preferences for SettingsPreferences {
    fn ask_before_open_networks(&self) -> bool {
        settings_store::network::ASK_BEFORE_OPEN_NETWORKS.get()
    }

    fn set_ask_before_open_networks(&self, on: bool) -> Result<(), String> {
        settings_store::network::ASK_BEFORE_OPEN_NETWORKS
            .set(on)
            .map_err(|error| error.to_string())
    }
}

/// No policy of a person's, before there is a person or a settings document
/// to keep it in: a saved network joins as its own setting says.
#[derive(Clone, Copy, Debug, Default)]
struct NoPolicy;

impl Preferences for NoPolicy {
    fn ask_before_open_networks(&self) -> bool {
        false
    }

    fn set_ask_before_open_networks(&self, _on: bool) -> Result<(), String> {
        Err("this device keeps no network settings yet".into())
    }
}

/// The connectivity service.
pub struct Connectivity {
    readings: Readings,
    preferences: Arc<dyn Preferences>,
    /// Whether this device asks before it joins an open network, as its settings last said: the
    /// service is the one that changes it, so the settings are read once, where the loop never
    /// waits for them.
    asking: bool,
    /// When the last reading was taken, so a tunnel's counters make a rate.
    last_read: Option<std::time::Instant>,
    worker: Worker<dyn Device, Landed>,
}

impl Connectivity {
    /// The service over `device`, reading it once at the start; `wake` is
    /// called whenever something landed for the session to take in. This
    /// device's own policy is read from its settings.
    ///
    /// # Errors
    /// The worker's thread did not start.
    pub fn new(device: Arc<dyn Device>, wake: Option<Wake>) -> std::io::Result<Self> {
        Self::over(device, wake, Arc::new(SettingsPreferences))
    }

    /// The service where no person's settings apply yet, as the installer on
    /// the live medium runs it: it reads and changes this device, and keeps no
    /// network policy of its own.
    ///
    /// # Errors
    /// The worker's thread did not start.
    pub fn unmanaged(device: Arc<dyn Device>, wake: Option<Wake>) -> std::io::Result<Self> {
        Self::over(device, wake, Arc::new(NoPolicy))
    }

    /// [`Connectivity::new`] over the policy `preferences` holds, as a test
    /// lends its own.
    ///
    /// # Errors
    /// The worker's thread did not start.
    pub fn over(
        device: Arc<dyn Device>,
        wake: Option<Wake>,
        preferences: Arc<dyn Preferences>,
    ) -> std::io::Result<Self> {
        let service = Self {
            readings: Readings::default(),
            asking: preferences.ask_before_open_networks(),
            preferences,
            last_read: None,
            worker: Worker::spawn("tilo-connectivity", device, wake)?,
        };
        service.refresh();
        Ok(service)
    }

    /// Read the device again.
    pub fn refresh(&self) {
        refresh(&self.worker.jobs());
    }

    /// Look for Wi-Fi networks now, as the `scan-wifi` action does, for a host
    /// that drives this service itself and hears from the device why it cannot.
    pub fn scan(&mut self) -> Started {
        self.start(Part::Network, "scan-wifi", Change::Scan)
    }

    /// Join the Wi-Fi network `network` with `password`, when it asks for one.
    pub fn join(&mut self, network: &str, password: Option<&str>) -> Started {
        self.start(
            Part::Network,
            "connect-wifi",
            Change::Join {
                network: network.to_owned(),
                password: password.map(str::to_owned),
                hidden: false,
            },
        )
    }

    /// Read the device again whenever `NetworkManager` or `BlueZ` report a
    /// change, for as long as the returned followers live.
    ///
    /// # Errors
    /// The followers did not start.
    pub fn follow(&self) -> Result<Follow, String> {
        let jobs = self.worker.jobs();
        let network = os_actions::network::follow_network_changes(move || refresh(&jobs))?;
        let jobs = self.worker.jobs();
        let bluetooth = os_actions::bluez::follow_changes(move || refresh(&jobs))?;
        let jobs = self.worker.jobs();
        let modem = os_actions::bus_follow::follow_system_services(
            &["org.freedesktop.ModemManager1"],
            move || refresh(&jobs),
        )?;
        Ok(Follow {
            _network: network,
            _bluetooth: bluetooth,
            _modem: modem,
        })
    }

    /// What the device reads now.
    #[must_use]
    pub const fn readings(&self) -> &Readings {
        &self.readings
    }

    fn land(&mut self, landed: Landed) {
        let joining = self.open_networks_joining_by_themselves();
        match landed {
            Landed::Read(readings) => self.take(*readings),
            Landed::Changed {
                part,
                action,
                subject,
                result,
                readings,
            } => {
                self.take(*readings);
                // What a scan or a join refused is said where the person
                // looks for it: on the Wi-Fi section, or on that network's
                // own row. A change that landed clears what the last one said
                // of the same thing.
                if part == Part::Network {
                    self.say_why(&action, subject.as_deref(), result.as_ref().err());
                }
                if part == Part::Vpn {
                    self.say_why_vpn(subject.as_deref(), result.as_ref().err());
                }
                let (pending, problem) = self.status(part);
                if let Some(at) = pending.iter().position(|id| *id == action) {
                    pending.remove(at);
                }
                *problem = result.err();
            }
            Landed::Kept {
                part,
                result,
                readings,
            } => {
                self.take(*readings);
                let (_, problem) = self.status(part);
                *problem = result.err();
            }
            Landed::Answered {
                action,
                modem,
                result,
                readings,
            } => {
                self.take(*readings);
                {
                    let (pending, problem) = self.status(Part::Modem);
                    if let Some(at) = pending.iter().position(|id| *id == action) {
                        pending.remove(at);
                    }
                    *problem = result.as_ref().err().cloned();
                }
                if let Ok(answer) = result {
                    self.show_answer(&modem, answer);
                }
            }
        }
        // An open network this device keeps that joined by itself while it asks first is put
        // back in step once, when it starts doing so: a change that fails leaves the reading as
        // it was, so nothing loops.
        let out_of_step = self.open_networks_joining_by_themselves();
        if !out_of_step.is_empty() && out_of_step != joining {
            self.keep_open_networks_asked();
        }
    }

    /// The open Wi-Fi networks this device keeps that join by themselves, while it asks before
    /// joining one.
    fn open_networks_joining_by_themselves(&self) -> Vec<String> {
        let network = &self.readings.network;
        if !network.ask_before_open_networks {
            return Vec::new();
        }
        network
            .saved
            .iter()
            .filter(|saved| saved.open && saved.autoconnect)
            .map(|saved| saved.profile.clone())
            .collect()
    }

    /// Keep the open networks this device keeps from joining by themselves: the person asks
    /// first, as the policy says.
    fn keep_open_networks_asked(&self) {
        self.worker.run(move |device| {
            let result = device.change(&Change::OpenNetworks { ask: true });
            Landed::Kept {
                part: Part::Network,
                result,
                readings: Box::new(device.read()),
            }
        });
    }

    /// Show what a modem answered in its reading: the operators a scan found, or the code's
    /// answer.
    fn show_answer(&mut self, modem: &str, answer: Answer) {
        let Some(unit) = self
            .readings
            .modem
            .modems
            .iter_mut()
            .find(|unit| unit.path == modem)
        else {
            return;
        };
        match answer {
            Answer::Operators(operators) => unit.operators = operators,
            Answer::Code(code) => unit.code = code,
        }
    }

    /// Take a fresh reading, keeping what is the service's own: the actions
    /// pending, the last problem and the person's network policy.
    #[allow(
        clippy::cast_precision_loss,
        reason = "a tunnel's byte counters stay far below f64's exact range"
    )]
    fn take(&mut self, mut readings: Readings) {
        let now = std::time::Instant::now();
        let elapsed = self
            .last_read
            .map(|last| now.duration_since(last).as_secs_f64())
            .filter(|seconds| *seconds > 0.0);
        self.last_read = Some(now);
        let now_ms = unix_millis();
        let old = &mut self.readings;
        // A tunnel's own account: when its state last changed, how fast its counters moved
        // since the reading before, and what the last change to it said.
        for profile in &mut readings.vpn.profiles {
            let Some(held) = old.vpn.profiles.iter().find(|held| held.id == profile.id) else {
                profile.since = now_ms;
                continue;
            };
            profile.notice.clone_from(&held.notice);
            profile.since = if held.state == profile.state {
                held.since
            } else {
                now_ms
            };
            if let Some(elapsed) = elapsed
                && held.state == VpnState::Connected
                && profile.state == VpnState::Connected
            {
                profile.received_rate =
                    (profile.received.saturating_sub(held.received)) as f64 / elapsed;
                profile.sent_rate = (profile.sent.saturating_sub(held.sent)) as f64 / elapsed;
            }
        }
        readings.vpn.pending = std::mem::take(&mut old.vpn.pending);
        readings.vpn.problem = old.vpn.problem.take();
        readings.network.pending = std::mem::take(&mut old.network.pending);
        readings.network.problem = old.network.problem.take();
        readings.bluetooth.pending = std::mem::take(&mut old.bluetooth.pending);
        readings.bluetooth.problem = old.bluetooth.problem.take();
        readings.modem.pending = std::mem::take(&mut old.modem.pending);
        readings.modem.problem = old.modem.problem.take();
        readings.tethering.pending = std::mem::take(&mut old.tethering.pending);
        readings.tethering.problem = old.tethering.problem.take();
        readings.network.ask_before_open_networks = self.asking;
        // What the last scan and the last join said of a network stay across
        // the readings the device publishes: they are the service's account
        // of what it asked, not something the device reads.
        readings.network.wifi.scan_problem = old.network.wifi.scan_problem.take();
        for row in &mut readings.network.wifi.networks {
            if let Some(held) = old
                .network
                .wifi
                .networks
                .iter_mut()
                .find(|held| held.name == row.name)
            {
                row.problem = held.problem.take();
            }
        }
        // What the service itself asked a modem: the operators a scan found and the code the
        // network answered stay across the readings the device publishes.
        for unit in &mut readings.modem.modems {
            if let Some(held) = old.modem.modems.iter().find(|held| held.path == unit.path) {
                unit.operators.clone_from(&held.operators);
                unit.code.clone_from(&held.code);
            }
        }
        address_rows(&mut readings);
        self.readings = readings;
    }

    fn status(&mut self, part: Part) -> (&mut Vec<String>, &mut Option<String>) {
        let readings = &mut self.readings;
        match part {
            Part::Network => (&mut readings.network.pending, &mut readings.network.problem),
            Part::Bluetooth => (
                &mut readings.bluetooth.pending,
                &mut readings.bluetooth.problem,
            ),
            Part::Modem => (&mut readings.modem.pending, &mut readings.modem.problem),
            Part::Vpn => (&mut readings.vpn.pending, &mut readings.vpn.problem),
            Part::Tethering => (
                &mut readings.tethering.pending,
                &mut readings.tethering.problem,
            ),
        }
    }

    /// Make `change` on the worker, then read the device back. Whoever asked
    /// hears whether the device made it once it is read back, as the reading
    /// shows it.
    fn start(&mut self, part: Part, action: &str, change: Change) -> Started {
        // The one thing this change is about, as the reading names it: the
        // network a join tries. What the previous change of it said goes as
        // this one starts, so a retry shows the attempt and not the refusal
        // before it.
        let subject = match &change {
            Change::Join { network, .. } => Some(network.clone()),
            Change::Enterprise { config, .. } => Some(config.ssid.clone()),
            Change::Vpn { profile, .. } | Change::EditVpn { profile, .. } => Some(profile.clone()),
            _ => None,
        };
        if part == Part::Network {
            self.clear_what_the_last_change_said(&change, subject.as_deref());
        }
        self.status(part).0.push(action.to_owned());
        let action = action.to_owned();
        let (answer, answered) = tilo_actions::remote::pending();
        self.worker.run(move |device| {
            let result = device.change(&change);
            let readings = Box::new(device.read());
            answer.complete(
                result
                    .clone()
                    .map(|()| ActionOutput::default())
                    .map_err(ApiError::Failed),
            );
            Landed::Changed {
                part,
                action,
                subject,
                result,
                readings,
            }
        });
        Started::Later(answered)
    }

    /// Say what a network change refused where the person looks for it: on
    /// the Wi-Fi section for a search, on the network's own row for a join.
    /// A change that landed clears what the last one of it said.
    fn say_why(&mut self, action: &str, subject: Option<&str>, why: Option<&String>) {
        let wifi = &mut self.readings.network.wifi;
        if action == "scan-wifi" {
            wifi.scan_problem = why.cloned();
        }
        if let Some(name) = subject
            && let Some(row) = wifi.networks.iter_mut().find(|row| row.name == name)
        {
            row.problem = why.cloned();
        }
    }

    /// Say what a VPN change refused on the profile's own row, where the person
    /// looks for it; a change that landed clears what the last one said.
    fn say_why_vpn(&mut self, profile: Option<&str>, why: Option<&String>) {
        if let Some(id) = profile
            && let Some(row) = self
                .readings
                .vpn
                .profiles
                .iter_mut()
                .find(|row| row.id == id)
        {
            row.notice = why.cloned();
        }
    }

    /// Clear what the last scan or join said, as the next one starts: the
    /// person sees the attempt they made, not the failure before it.
    fn clear_what_the_last_change_said(&mut self, change: &Change, subject: Option<&str>) {
        let wifi = &mut self.readings.network.wifi;
        if matches!(change, Change::Scan) {
            wifi.scan_problem = None;
        }
        if let Some(name) = subject
            && let Some(row) = wifi.networks.iter_mut().find(|row| row.name == name)
        {
            row.problem = None;
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per action the network offers"
    )]
    fn network(&mut self, action: NetworkAction) -> Result<Started, ApiError> {
        let id = action.id();
        if matches!(action, NetworkAction::Diagnose) {
            return Ok(self.check_connection());
        }
        let network = &self.readings.network;
        let change = match action {
            // The check answers what it found by itself, above.
            NetworkAction::Diagnose => return Ok(self.check_connection()),
            NetworkAction::SetWifi { on } => Change::Wifi(on),
            NetworkAction::ToggleWifi => Change::Wifi(!network.wifi.on),
            NetworkAction::ScanWifi => Change::Scan,
            NetworkAction::ConnectWifi { network, password } => Change::Join {
                network,
                password: Some(password),
                hidden: false,
            },
            NetworkAction::ConnectHiddenWifi { network, password } => Change::Join {
                network,
                password: password.filter(|password| !password.is_empty()),
                hidden: true,
            },
            NetworkAction::ConnectEnterpriseWifi {
                profile,
                ssid,
                identity,
                anonymous_identity,
                ca_certificate,
                method,
                inner_auth,
                client_certificate,
                private_key,
                password,
            } => {
                let ssid = named(ssid, "network's name (ssid)")?;
                Change::Enterprise {
                    config: os_actions::EnterpriseWifiConfiguration {
                        profile_name: given(profile).unwrap_or_else(|| ssid.clone()),
                        ssid,
                        identity: named(identity, "identity")?,
                        anonymous_identity: given(anonymous_identity),
                        ca_certificate: named(ca_certificate, "CA certificate")?,
                        method: eap_method(method)?,
                        phase2_auth: phase2_auth(inner_auth)?,
                        client_certificate: given(client_certificate),
                        private_key: given(private_key),
                    },
                    password: password.filter(|password| !password.is_empty()),
                }
            }
            NetworkAction::SetMobileMetered { metered } => Change::MobileMetered {
                metered: metered_from_key(&metered)?,
            },
            NetworkAction::SetWired { on } => Change::Wired(on),
            NetworkAction::SetMobileData { on } => Change::MobileData(on),
            NetworkAction::SetMobileApn { apn } => Change::MobileApn {
                apn: apn.filter(|apn| !apn.trim().is_empty()),
            },
            NetworkAction::SetMobileRoaming { on } => Change::MobileRoaming(on),
            NetworkAction::SetAirplaneMode { on } => Change::Airplane(on),
            NetworkAction::ToggleAirplaneMode => Change::Airplane(!network.airplane_mode),
            NetworkAction::SetNetworkIpv4 {
                profile,
                automatic,
                addresses,
                gateway,
                dns,
            } => Change::Ipv4 {
                profile,
                config: os_actions::IpConfiguration {
                    automatic,
                    addresses,
                    gateway: given(gateway),
                    dns,
                },
            },
            NetworkAction::SetNetworkIpv6 {
                profile,
                method,
                addresses,
                gateway,
                dns,
            } => Change::Ipv6 {
                profile,
                config: os_actions::network_settings::Ipv6Configuration {
                    method: ipv6_method(&method)?,
                    addresses,
                    gateway: given(gateway),
                    dns,
                },
            },
            NetworkAction::SetNetworkDns { profile, servers } => Change::Dns { profile, servers },
            NetworkAction::SetNetworkPolicy {
                profile,
                metered,
                mac_address,
                proxy,
                proxy_address,
                browser_only,
                priority,
                hidden,
            } => Change::Policy {
                profile,
                patch: os_actions::ConnectionPolicyPatch {
                    metered: metered.as_deref().map(metered_policy).transpose()?,
                    mac: mac_address.as_deref().map(mac_policy).transpose()?,
                    proxy: proxy
                        .as_deref()
                        .map(|kind| proxy_configuration(kind, given(proxy_address), browser_only))
                        .transpose()?,
                    priority: priority
                        .map(|priority| {
                            i32::try_from(priority).map_err(|_| {
                                ApiError::InvalidArguments(format!("{priority} is not a priority"))
                            })
                        })
                        .transpose()?,
                    hidden,
                },
            },
            NetworkAction::SetEnterpriseIdentity {
                profile,
                identity,
                ca_certificate,
            } => Change::Identity {
                profile,
                identity: os_actions::network_settings::EnterpriseIdentity {
                    identity,
                    ca_certificate,
                },
            },
            NetworkAction::SetAskBeforeOpenNetworks { on } => {
                self.preferences
                    .set_ask_before_open_networks(on)
                    .map_err(ApiError::Failed)?;
                self.asking = on;
                self.readings.network.ask_before_open_networks = on;
                Change::OpenNetworks { ask: on }
            }
            NetworkAction::SetWifiPassword { profile, password } => {
                Change::WifiPassword { profile, password }
            }
        };
        Ok(self.start(Part::Network, id, change))
    }

    /// Check this machine's connection on the worker and answer what it found, once the check
    /// ends: the network service's state, the address, gateway and name servers, and what to try.
    fn check_connection(&self) -> Started {
        let (answer, answered) = tilo_actions::remote::pending();
        self.worker.run(move |device| {
            let output = device
                .diagnostics()
                .and_then(|found| serde_json::to_value(found).map_err(|error| error.to_string()))
                .map(|value| ActionOutput {
                    value: Some(value),
                    resources: Vec::new(),
                })
                .map_err(ApiError::Failed);
            answer.complete(output);
            Landed::Read(Box::new(device.read()))
        });
        Started::Later(answered)
    }

    /// `action` on the Wi-Fi network in reach named `name`.
    fn wifi_network(&mut self, name: &str, action: WifiNetworkAction) -> Result<Started, ApiError> {
        let id = action.id();
        let network = self
            .readings
            .network
            .wifi
            .networks
            .iter()
            .find(|n| n.name == name);
        let change = match action {
            WifiNetworkAction::Join => {
                if network.is_some_and(|n| n.secure && !n.known) {
                    return Err(ApiError::Unavailable {
                        code: "password_needed".into(),
                        reason: format!("{name} asks for a password: join it with connect-wifi"),
                    });
                }
                Change::Join {
                    network: name.to_owned(),
                    password: None,
                    hidden: false,
                }
            }
            WifiNetworkAction::Leave => Change::Leave {
                network: name.to_owned(),
            },
        };
        Ok(self.start(Part::Network, id, change))
    }

    /// `action` on the network this device keeps under the id `profile`.
    fn saved_network(
        &mut self,
        profile: &str,
        action: SavedNetworkAction,
    ) -> Result<Started, ApiError> {
        let id = action.id();
        let change = match action {
            SavedNetworkAction::Join => {
                let saved = self
                    .readings
                    .network
                    .saved
                    .iter()
                    .find(|s| s.profile == profile);
                Change::Join {
                    network: saved.map_or_else(|| profile.to_owned(), |s| s.name.clone()),
                    password: None,
                    hidden: false,
                }
            }
            SavedNetworkAction::SetAutoconnect { on } => Change::Autoconnect {
                profile: profile.to_owned(),
                on,
            },
            SavedNetworkAction::Forget => Change::Forget {
                profile: profile.to_owned(),
            },
            SavedNetworkAction::SetProxy { server } => Change::Proxy {
                profile: profile.to_owned(),
                server: proxy(server)?,
            },
            SavedNetworkAction::SetWake { on } => Change::Wake {
                profile: profile.to_owned(),
                on,
            },
            SavedNetworkAction::ShareWithDevices => Change::ShareWifi {
                profile: profile.to_owned(),
            },
        };
        Ok(self.start(Part::Network, id, change))
    }

    fn bluetooth(&mut self, action: BluetoothAction) -> Started {
        let id = action.id();
        let change = match action {
            BluetoothAction::SetBluetooth { on } => Change::Bluetooth(on),
            BluetoothAction::ToggleBluetooth => Change::Bluetooth(!self.readings.bluetooth.on),
            BluetoothAction::Scan { on } => Change::ScanBluetooth(on),
        };
        self.start(Part::Bluetooth, id, change)
    }

    /// `action` on the paired accessory whose hardware address is `address`.
    fn bluetooth_accessory(&mut self, address: &str, action: BluetoothAccessoryAction) -> Started {
        let id = action.id();
        let address = address.to_owned();
        let change = match action {
            BluetoothAccessoryAction::Connect => Change::Connect { address },
            BluetoothAccessoryAction::Disconnect => Change::Disconnect { address },
            BluetoothAccessoryAction::Forget => Change::ForgetBluetooth { address },
            BluetoothAccessoryAction::Rename { name } => Change::RenameBluetooth { address, name },
            BluetoothAccessoryAction::SetTrusted { trusted } => {
                Change::TrustBluetooth { address, trusted }
            }
        };
        self.start(Part::Bluetooth, id, change)
    }

    /// `action` on the Bluetooth device in reach whose hardware address is `address`. A radio
    /// that is missing or off has nothing in reach, so no row to call it on.
    fn bluetooth_nearby(&mut self, address: &str, action: BluetoothNearbyAction) -> Started {
        let id = action.id();
        let change = match action {
            BluetoothNearbyAction::Pair => Change::Pair {
                address: address.to_owned(),
            },
        };
        self.start(Part::Bluetooth, id, change)
    }

    fn vpn(&mut self, action: VpnAction) -> Result<Started, ApiError> {
        let id = action.id();
        let change = match action {
            VpnAction::ImportVpn { kind, name, text } => Change::ImportVpn { kind, name, text },
            VpnAction::SetTor { on } => {
                if !self.readings.vpn.tor_available {
                    return Err(ApiError::Unavailable {
                        code: "no_tor".into(),
                        reason: "This device has no Tor service".into(),
                    });
                }
                Change::SetTor { on }
            }
        };
        Ok(self.start(Part::Vpn, id, change))
    }

    /// `action` on the VPN profile whose id is `profile`.
    fn vpn_profile(
        &mut self,
        profile: &str,
        action: VpnProfileAction,
    ) -> Result<Started, ApiError> {
        let id = action.id();
        let profile = profile.to_owned();
        let change = match action {
            VpnProfileAction::Export => {
                let text = os_actions::network_settings::export_vpn(&profile)
                    .map_err(ApiError::InvalidArguments)?;
                return Ok(Started::Done(ActionOutput {
                    value: Some(Value::String(text.to_string())),
                    resources: Vec::new(),
                }));
            }
            VpnProfileAction::Connect => Change::Vpn { profile, on: true },
            VpnProfileAction::Disconnect => Change::Vpn { profile, on: false },
            VpnProfileAction::Dismiss => {
                if let Some(row) = self
                    .readings
                    .vpn
                    .profiles
                    .iter_mut()
                    .find(|p| p.id == profile)
                {
                    row.notice = None;
                }
                return Ok(Started::Done(ActionOutput::default()));
            }
            VpnProfileAction::Forget => Change::ForgetVpn { profile },
            VpnProfileAction::Edit {
                name,
                autoconnect,
                all_traffic,
                dns,
                mtu,
                endpoint,
                allowed_ips,
                keepalive,
                tor,
            } => Change::EditVpn {
                profile,
                patch: os_actions::network_settings::VpnProfilePatch {
                    name,
                    autoconnect,
                    all_traffic,
                    dns,
                    mtu: mtu.map(|mtu| (mtu != 0).then_some(mtu)),
                    endpoint,
                    allowed_ips,
                    keepalive: keepalive.map(|seconds| (seconds != 0).then_some(seconds)),
                    tor,
                },
            },
        };
        Ok(self.start(Part::Vpn, id, change))
    }

    fn tethering(&mut self, action: TetheringAction) -> Result<Started, ApiError> {
        let id = action.id();
        let change = match action {
            TetheringAction::SetHotspot { on } => Change::Hotspot(on),
            TetheringAction::ConfigureHotspot {
                name,
                password,
                band,
            } => Change::ConfigureHotspot {
                name,
                password,
                band: band
                    .parse::<model::Band>()
                    .map_err(ApiError::InvalidArguments)?,
            },
        };
        Ok(self.start(Part::Tethering, id, change))
    }
}

/// Following `NetworkManager` and `BlueZ`; it stops when dropped.
pub struct Follow {
    _network: os_actions::network::NetworkFollow,
    _bluetooth: os_actions::bluez::BluetoothFollow,
    _modem: os_actions::bus_follow::ServiceFollow,
}

fn refresh(jobs: &Jobs<dyn Device, Landed>) {
    jobs.run(|device| Landed::Read(Box::new(device.read())));
}

/// Now, in Unix milliseconds: when a tunnel entered the state it is in.
fn unix_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

/// A child resource's id: its kind and its key.
fn child_id(kind: &str, key: &str) -> Option<String> {
    (!key.is_empty() && !key.contains(tilo_actions::resource::KEY_SEP))
        .then(|| format!("{kind}:{key}"))
}

/// Each row of the readings that is a resource of its own carries its address, the one its
/// child is published at: a view calls the row's own actions on it, as every caller does.
fn address_rows(readings: &mut Readings) {
    let network = &mut readings.network;
    for wifi in &mut network.wifi.networks {
        wifi.address =
            tilo_resource::Handle::new(child_id(WIFI_NETWORK, &wifi.name).unwrap_or_default());
    }
    for saved in &mut network.saved {
        saved.address =
            tilo_resource::Handle::new(child_id(SAVED_NETWORK, &saved.profile).unwrap_or_default());
    }
    for accessory in &mut readings.bluetooth.accessories {
        accessory.handle = tilo_resource::Handle::new(
            child_id(BLUETOOTH_ACCESSORY, &accessory.address).unwrap_or_default(),
        );
    }
    for nearby in &mut readings.bluetooth.nearby {
        nearby.handle = tilo_resource::Handle::new(
            child_id(BLUETOOTH_NEARBY, &nearby.address).unwrap_or_default(),
        );
    }
    for profile in &mut readings.vpn.profiles {
        profile.address =
            tilo_resource::Handle::new(child_id(VPN_PROFILE, &profile.id).unwrap_or_default());
    }
}

/// The proxy server as it is used: `host:port`, or nothing for no proxy. An
/// empty entry is none.
fn proxy(server: Option<String>) -> Result<Option<String>, ApiError> {
    let Some(server) = server.map(|server| server.trim().to_owned()) else {
        return Ok(None);
    };
    if server.is_empty() {
        return Ok(None);
    }
    let host_and_port = server
        .split_once(':')
        .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok());
    if host_and_port {
        Ok(Some(server))
    } else {
        Err(ApiError::InvalidArguments(format!(
            "{server} is not a proxy as host:port"
        )))
    }
}

/// The IPv6 method `method` names.
fn ipv6_method(method: &str) -> Result<os_actions::network_settings::Ipv6Method, ApiError> {
    use os_actions::network_settings::Ipv6Method;
    match method {
        "automatic" => Ok(Ipv6Method::Automatic),
        "manual" => Ok(Ipv6Method::Manual),
        "link-local" => Ok(Ipv6Method::LinkLocal),
        "disabled" => Ok(Ipv6Method::Disabled),
        _ => Err(ApiError::InvalidArguments(format!(
            "{method} is not an IPv6 method: automatic, manual, link-local or disabled"
        ))),
    }
}

/// Whether a network is metered, as `metered` names it.
fn metered_policy(metered: &str) -> Result<os_actions::MeteredPolicy, ApiError> {
    match metered {
        "automatic" => Ok(os_actions::MeteredPolicy::Automatic),
        "metered" => Ok(os_actions::MeteredPolicy::Metered),
        "unmetered" => Ok(os_actions::MeteredPolicy::Unmetered),
        _ => Err(ApiError::InvalidArguments(format!(
            "{metered} is not automatic, metered or unmetered"
        ))),
    }
}

/// The hardware address a network is shown, as `mac` names it.
fn mac_policy(mac: &str) -> Result<os_actions::MacPolicy, ApiError> {
    match mac {
        "permanent" => Ok(os_actions::MacPolicy::Permanent),
        "random" => Ok(os_actions::MacPolicy::Random),
        "stable" => Ok(os_actions::MacPolicy::Stable),
        _ => Err(ApiError::InvalidArguments(format!(
            "{mac} is not permanent, random or stable"
        ))),
    }
}

/// A network's proxy: none, the configuration at `address` (automatic), or
/// the server `address` as host:port (manual).
fn proxy_configuration(
    kind: &str,
    address: Option<String>,
    browser_only: Option<bool>,
) -> Result<os_actions::ProxyConfiguration, ApiError> {
    let browser_only = browser_only.unwrap_or_default();
    let needed = |address: Option<String>| {
        address
            .ok_or_else(|| ApiError::InvalidArguments(format!("a {kind} proxy needs its address")))
    };
    match kind {
        "none" => Ok(os_actions::ProxyConfiguration::default()),
        "automatic" => Ok(os_actions::ProxyConfiguration {
            automatic_url: Some(needed(address)?),
            manual: None,
            browser_only,
        }),
        "manual" => Ok(os_actions::ProxyConfiguration {
            automatic_url: None,
            manual: proxy(Some(needed(address)?))?,
            browser_only,
        }),
        _ => Err(ApiError::InvalidArguments(format!(
            "{kind} is not a proxy: none, automatic or manual"
        ))),
    }
}

/// The given entry as it is used: trimmed, and nothing when it is empty.
fn given(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// The entry `field` demands, else a refusal naming it: an enterprise
/// network has nothing to join without it.
fn named(value: Option<String>, field: &str) -> Result<String, ApiError> {
    given(value).ok_or_else(|| {
        ApiError::InvalidArguments(format!("an enterprise network joins with its {field}"))
    })
}

/// The 802.1X method `method` names, PEAP when it names none.
fn eap_method(method: Option<String>) -> Result<os_actions::EnterpriseEapMethod, ApiError> {
    let Some(method) = given(method) else {
        return Ok(os_actions::EnterpriseEapMethod::Peap);
    };
    match method.to_ascii_uppercase().as_str() {
        "PEAP" => Ok(os_actions::EnterpriseEapMethod::Peap),
        "TTLS" => Ok(os_actions::EnterpriseEapMethod::Ttls),
        "TLS" => Ok(os_actions::EnterpriseEapMethod::Tls),
        _ => Err(ApiError::InvalidArguments(format!(
            "{method} is not an 802.1X method: PEAP, TTLS or TLS"
        ))),
    }
}

/// The inner authentication `inner_auth` names, `MSCHAPv2` when it names
/// none.
fn phase2_auth(inner_auth: Option<String>) -> Result<Option<String>, ApiError> {
    let Some(inner_auth) = given(inner_auth) else {
        return Ok(Some("mschapv2".to_owned()));
    };
    let named = inner_auth.to_ascii_lowercase();
    match named.as_str() {
        "mschapv2" | "pap" | "chap" => Ok(Some(named)),
        _ => Err(ApiError::InvalidArguments(format!(
            "{inner_auth} is not an inner authentication: MSCHAPv2, PAP or CHAP"
        ))),
    }
}

/// The network resource as a view of another language reads and changes it: its reading
/// ([`Network`]) as its fields and its actions as its verbs.
#[must_use]
pub fn network_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Network, NetworkAction>("network", "Network")
}

/// A Wi-Fi network in reach as a view of another language calls it: the actions offered on the
/// address its row in the network's reading carries.
#[must_use]
pub fn wifi_network_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::row_surface::<WifiNetworkRow, WifiNetworkAction>()
}

/// A network this device keeps as a view of another language calls it.
#[must_use]
pub fn saved_network_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::row_surface::<SavedNetworkRow, SavedNetworkAction>()
}

/// The Bluetooth resource as a view of another language reads and changes it.
#[must_use]
pub fn bluetooth_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Bluetooth, BluetoothAction>("bluetooth", "Bluetooth")
}

/// The VPN resource as a view of another language reads and changes it: the profiles and whether
/// each is connected, and the verbs that join, import and forget one.
#[must_use]
pub fn vpn_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Vpn, VpnAction>("vpn", "VPN")
}

/// The tethering resource as a view of another language reads and changes it.
#[must_use]
pub fn tethering_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Tethering, TetheringAction>("tethering", "Tethering")
}

/// A paired Bluetooth accessory as a view of another language calls it: the actions offered on
/// the address its row in the Bluetooth reading carries.
#[must_use]
pub fn bluetooth_accessory_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::row_surface::<BluetoothAccessoryRow, BluetoothAccessoryAction>()
}

/// A Bluetooth device in reach as a view of another language calls it.
#[must_use]
pub fn bluetooth_nearby_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::row_surface::<BluetoothNearbyRow, BluetoothNearbyAction>()
}

/// A VPN profile as a view of another language calls it.
#[must_use]
pub fn vpn_profile_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::row_surface::<VpnProfileRow, VpnProfileAction>()
}

/// The modem resource as a view of another language reads and changes it.
#[must_use]
pub fn modem_surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Modem, ModemAction>("modem", "Modem")
}

/// The `network` resource's declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.connectivity.network", label = "Network")]
pub struct NetworkReading;

/// The `bluetooth` resource's declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.connectivity.bluetooth", label = "Bluetooth")]
pub struct BluetoothReading;

/// The `modem` resource's declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.connectivity.modem", label = "Modem")]
pub struct ModemReading;

/// The `vpn` resource's declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.connectivity.vpn", label = "VPN")]
pub struct VpnReading;

/// The `tethering` resource's declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.connectivity.tethering", label = "Tethering")]
pub struct TetheringReading;

/// A Wi-Fi network in reach, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.connectivity.wifi-network",
    label = "Wi-Fi network",
    effects = WifiNetworkAction
)]
pub struct WifiNetworkRow;

/// A network this device keeps, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.connectivity.saved-network",
    label = "Saved network",
    effects = SavedNetworkAction
)]
pub struct SavedNetworkRow;

/// A paired Bluetooth accessory, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.connectivity.bluetooth-accessory",
    label = "Bluetooth accessory",
    effects = BluetoothAccessoryAction
)]
pub struct BluetoothAccessoryRow;

/// A Bluetooth device in reach, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.connectivity.bluetooth-nearby",
    label = "Bluetooth device",
    effects = BluetoothNearbyAction
)]
pub struct BluetoothNearbyRow;

/// A VPN profile, as a declared type.
#[derive(tilo_resource::Row)]
#[row(
    kind = "so.tilo.connectivity.vpn-profile",
    label = "VPN profile",
    effects = VpnProfileAction
)]
pub struct VpnProfileRow;

/// The `network` resource reading `network`.
#[must_use]
pub fn network_resource(network: &Network) -> ResourceSpec {
    let mut resource = offer::<NetworkAction>(tilo_resource::typed_resource::<NetworkReading>(
        NETWORK,
        crate::i18n::name("so.tilo.connectivity.network", "Network"),
    ));
    mark_what_the_device_lacks(&mut resource, network);
    resource.with_children(network_children(network))
}

/// Publish what `network` cannot do now (no radio, no modem, Wi-Fi off) as
/// its actions being unavailable, saying why.
fn mark_what_the_device_lacks(resource: &mut ResourceSpec, network: &Network) {
    if !network.wifi.available {
        for action in [
            "set-wifi",
            "toggle-wifi",
            "scan-wifi",
            "connect-wifi",
            "connect-hidden-wifi",
            "connect-enterprise-wifi",
            "set-ask-before-open-networks",
        ] {
            unavailable(resource, action, "no_wifi", "This device has no Wi-Fi");
        }
    } else if network.wifi.hardware_blocked {
        for action in ["set-wifi", "toggle-wifi"] {
            unavailable(
                resource,
                action,
                "hardware_switch",
                "A switch on the device holds Wi-Fi off",
            );
        }
    } else if !network.wifi.on {
        for action in [
            "scan-wifi",
            "connect-wifi",
            "connect-hidden-wifi",
            "connect-enterprise-wifi",
        ] {
            unavailable(resource, action, "wifi_off", "Wi-Fi is off");
        }
    }
    if network.wired.is_none() {
        unavailable(
            resource,
            "set-wired",
            "no_wired",
            "This device has no wired network",
        );
    }
    if !network.mobile.available {
        for action in ["set-mobile-data", "set-mobile-apn", "set-mobile-roaming"] {
            unavailable(
                resource,
                action,
                "no_modem",
                "This device has no mobile data",
            );
        }
    }
    if !network.wifi.available && !network.mobile.available {
        for action in ["set-airplane-mode", "toggle-airplane-mode"] {
            unavailable(
                resource,
                action,
                "no_radio",
                "This device has no wireless radio",
            );
        }
    }
}

/// No argument bound: a row's own action knows the row by the address it is called on.
const NO_ARGUMENTS: [(&str, Value); 0] = [];

/// The networks in reach and the networks this device keeps, each with what
/// pressing it does now.
fn network_children(network: &Network) -> impl Iterator<Item = ResourceSpec> + '_ {
    let reachable = network.wifi.networks.iter().filter_map(|wifi| {
        let id = child_id(WIFI_NETWORK, &wifi.name)?;
        let action = if wifi.connected {
            WifiNetworkAction::LEAVE
        } else {
            WifiNetworkAction::JOIN
        };
        let bindings = tilo_resource::RowBindings::new().bind(action, NO_ARGUMENTS);
        Some(
            tilo_resource::LiveRow::typed_with::<WifiNetworkRow>(id, wifi.name.clone(), &bindings)
                .into_resource(),
        )
    });
    let saved = network.saved.iter().filter_map(|profile| {
        let id = child_id(SAVED_NETWORK, &profile.profile)?;
        let profile_id: Value = profile.profile.clone().into();
        let bindings = tilo_resource::RowBindings::new()
            .bind(SavedNetworkAction::JOIN, NO_ARGUMENTS)
            .bind(SavedNetworkAction::SET_AUTOCONNECT, NO_ARGUMENTS)
            .bind(SavedNetworkAction::FORGET, NO_ARGUMENTS)
            .bind(SavedNetworkAction::SET_PROXY, NO_ARGUMENTS)
            .bind(SavedNetworkAction::SET_WAKE, NO_ARGUMENTS)
            .bind(SavedNetworkAction::SHARE_WITH_DEVICES, NO_ARGUMENTS)
            .bind(
                NetworkAction::SET_NETWORK_IPV4,
                [("profile", profile_id.clone())],
            )
            .bind(
                NetworkAction::SET_NETWORK_IPV6,
                [("profile", profile_id.clone())],
            )
            .bind(
                NetworkAction::SET_NETWORK_DNS,
                [("profile", profile_id.clone())],
            )
            .bind(
                NetworkAction::SET_NETWORK_POLICY,
                [("profile", profile_id.clone())],
            )
            .bind(
                NetworkAction::SET_ENTERPRISE_IDENTITY,
                [("profile", profile_id.clone())],
            )
            .bind(NetworkAction::SET_WIFI_PASSWORD, [("profile", profile_id)]);
        Some(
            tilo_resource::LiveRow::typed_with::<SavedNetworkRow>(
                id,
                profile.name.clone(),
                &bindings,
            )
            .into_resource(),
        )
    });
    reachable.chain(saved)
}

/// The `bluetooth` resource reading `bluetooth`.
#[must_use]
pub fn bluetooth_resource(bluetooth: &Bluetooth) -> ResourceSpec {
    let mut resource = offer::<BluetoothAction>(tilo_resource::typed_resource::<BluetoothReading>(
        BLUETOOTH,
        crate::i18n::name("so.tilo.connectivity.bluetooth", "Bluetooth"),
    ));
    if !bluetooth.available {
        for action in ["set-bluetooth", "toggle-bluetooth", "scan"] {
            unavailable(
                &mut resource,
                action,
                "no_adapter",
                "This device has no Bluetooth",
            );
        }
    } else if !bluetooth.on {
        unavailable(&mut resource, "scan", "bluetooth_off", "Bluetooth is off");
    }
    let paired = bluetooth.accessories.iter().filter_map(|accessory| {
        let id = child_id(BLUETOOTH_ACCESSORY, &accessory.address)?;
        let action = if accessory.connected {
            BluetoothAccessoryAction::DISCONNECT
        } else {
            BluetoothAccessoryAction::CONNECT
        };
        let bindings = tilo_resource::RowBindings::new()
            .bind(action, NO_ARGUMENTS)
            .bind(BluetoothAccessoryAction::FORGET, NO_ARGUMENTS)
            .bind(BluetoothAccessoryAction::RENAME, NO_ARGUMENTS)
            .bind(BluetoothAccessoryAction::SET_TRUSTED, NO_ARGUMENTS);
        Some(
            tilo_resource::LiveRow::typed_with::<BluetoothAccessoryRow>(
                id,
                accessory.name.clone(),
                &bindings,
            )
            .into_resource(),
        )
    });
    let nearby = bluetooth.nearby.iter().filter_map(|nearby| {
        let id = child_id(BLUETOOTH_NEARBY, &nearby.address)?;
        let bindings =
            tilo_resource::RowBindings::new().bind(BluetoothNearbyAction::PAIR, NO_ARGUMENTS);
        Some(
            tilo_resource::LiveRow::typed_with::<BluetoothNearbyRow>(
                id,
                nearby.name.clone(),
                &bindings,
            )
            .into_resource(),
        )
    });
    resource.with_children(paired.chain(nearby))
}

/// The `vpn` resource reading `vpn`.
#[must_use]
pub fn vpn_resource(vpn: &Vpn) -> ResourceSpec {
    let mut resource = offer::<VpnAction>(tilo_resource::typed_resource::<VpnReading>(
        VPN,
        crate::i18n::name("so.tilo.connectivity.vpn", "VPN"),
    ));
    if !vpn.tor_available {
        unavailable(
            &mut resource,
            "set-tor",
            "no_tor",
            "This device has no Tor service",
        );
    }
    let children = vpn.profiles.iter().filter_map(|profile| {
        let id = child_id(VPN_PROFILE, &profile.id)?;
        let action = if profile.connected {
            VpnProfileAction::DISCONNECT
        } else {
            VpnProfileAction::CONNECT
        };
        let bindings = tilo_resource::RowBindings::new()
            .bind(action, NO_ARGUMENTS)
            .bind(VpnProfileAction::EDIT, NO_ARGUMENTS)
            .bind(VpnProfileAction::DISMISS, NO_ARGUMENTS)
            .bind(VpnProfileAction::FORGET, NO_ARGUMENTS);
        Some(
            tilo_resource::LiveRow::typed_with::<VpnProfileRow>(
                id,
                profile.name.clone(),
                &bindings,
            )
            .into_resource(),
        )
    });
    resource.with_children(children)
}

/// The `tethering` resource reading `tethering`.
#[must_use]
pub fn tethering_resource(tethering: &Tethering) -> ResourceSpec {
    let mut resource = offer::<TetheringAction>(tilo_resource::typed_resource::<TetheringReading>(
        TETHERING,
        crate::i18n::name("so.tilo.connectivity.tethering", "Tethering"),
    ));
    if !tethering.available {
        for action in ["set-hotspot", "configure-hotspot"] {
            unavailable(
                &mut resource,
                action,
                "no_wifi",
                "This device has no Wi-Fi to share over",
            );
        }
    }
    resource
}

impl Service for Connectivity {
    fn resources(&self) -> Vec<ResourceSpec> {
        let readings = &self.readings;
        vec![
            network_resource(&readings.network),
            bluetooth_resource(&readings.bluetooth),
            modem_resource(&readings.modem),
            vpn_resource(&readings.vpn),
            tethering_resource(&readings.tethering),
        ]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        let readings = &self.readings;
        match resource {
            NETWORK => Some(reading(&readings.network)),
            BLUETOOTH => Some(reading(&readings.bluetooth)),
            MODEM => Some(reading(&readings.modem)),
            VPN => Some(reading(&readings.vpn)),
            TETHERING => Some(reading(&readings.tethering)),
            _ => None,
        }
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let published = self.resources();
        // A row that is a resource of its own (a Wi-Fi network, a saved network, a Bluetooth
        // device, a VPN profile) takes its own actions, the row named by its address.
        let (parent, key) = resource
            .split_once(':')
            .map_or((resource, ""), |(kind, key)| (kind, key));
        match parent {
            WIFI_NETWORK => {
                let action = decode::<WifiNetworkAction>(&published, resource, action, arguments)?;
                self.wifi_network(key, action)
            }
            SAVED_NETWORK => {
                let action = decode::<SavedNetworkAction>(&published, resource, action, arguments)?;
                self.saved_network(key, action)
            }
            NETWORK => {
                let action = decode::<NetworkAction>(&published, resource, action, arguments)?;
                self.network(action)
            }
            MODEM => {
                let action = decode::<ModemAction>(&published, resource, action, arguments)?;
                self.modem(action)
            }
            BLUETOOTH => {
                let action = decode::<BluetoothAction>(&published, resource, action, arguments)?;
                Ok(self.bluetooth(action))
            }
            BLUETOOTH_ACCESSORY => {
                let action =
                    decode::<BluetoothAccessoryAction>(&published, resource, action, arguments)?;
                Ok(self.bluetooth_accessory(key, action))
            }
            BLUETOOTH_NEARBY => {
                let action =
                    decode::<BluetoothNearbyAction>(&published, resource, action, arguments)?;
                Ok(self.bluetooth_nearby(key, action))
            }
            VPN => {
                let action = decode::<VpnAction>(&published, resource, action, arguments)?;
                self.vpn(action)
            }
            VPN_PROFILE => {
                let action = decode::<VpnProfileAction>(&published, resource, action, arguments)?;
                self.vpn_profile(key, action)
            }
            TETHERING => {
                let action = decode::<TetheringAction>(&published, resource, action, arguments)?;
                self.tethering(action)
            }
            _ => Err(ApiError::Unknown(tilo_actions::ActionAddress::new(
                resource, action,
            ))),
        }
    }

    fn poll(&mut self) -> bool {
        let landed = self.worker.landed();
        let changed = !landed.is_empty();
        for landed in landed {
            self.land(landed);
        }
        changed
    }

    fn settle(&mut self) {
        for landed in self.worker.settle() {
            self.land(landed);
        }
    }
}

#[cfg(test)]
mod tests;

/// The `modem` resource reading `modem`.
#[must_use]
pub fn modem_resource(modem: &Modem) -> ResourceSpec {
    let mut resource = offer::<ModemAction>(tilo_resource::typed_resource::<ModemReading>(
        MODEM,
        crate::i18n::name("so.tilo.connectivity.modem", "Modem"),
    ));
    if !modem.available {
        for action in [
            "unlock-sim",
            "unblock-sim",
            "set-sim-pin-lock",
            "change-sim-pin",
            "use-sim",
            "set-preferred-network",
            "scan-operators",
            "select-operator",
            "send-code",
            "answer-code",
            "cancel-code",
        ] {
            unavailable(
                &mut resource,
                action,
                "no_modem",
                "This device has no mobile modem",
            );
        }
    }
    resource
}

/// The metering `metered` names: `automatic`, `metered` or `unmetered`.
fn metered_from_key(metered: &str) -> Result<model::Metered, ApiError> {
    match metered.trim().to_ascii_lowercase().as_str() {
        "automatic" | "auto" | "" => Ok(model::Metered::Automatic),
        "metered" => Ok(model::Metered::Metered),
        "unmetered" => Ok(model::Metered::Unmetered),
        other => Err(ApiError::InvalidArguments(format!(
            "{other} is not a metering: automatic, metered or unmetered"
        ))),
    }
}

/// The entry `field` demands, else a refusal naming it.
fn demanded(value: Option<String>, field: &str) -> Result<String, ApiError> {
    given(value).ok_or_else(|| ApiError::InvalidArguments(format!("no {field} was given")))
}

/// The network types `key` names (`5g-4g-3g`, optionally `-prefer-4g`) as
/// `ModemManager` bits.
fn network_modes(key: &str) -> Result<os_actions::NetworkModes, String> {
    let generation_bit = |generation: u8| match generation {
        5 => Some(1 << 4),
        4 => Some(1 << 3),
        3 => Some(1 << 2),
        2 => Some(1 << 1),
        _ => None,
    };
    let (allowed, preferred) = key.trim().split_once("-prefer-").map_or_else(
        || (key.trim(), None),
        |(allowed, preferred)| (allowed, Some(preferred)),
    );
    let mut allowed_bits = 0_u32;
    for part in allowed.split('-').filter(|part| !part.is_empty()) {
        let generation = part
            .trim_end_matches('g')
            .parse::<u8>()
            .map_err(|_| format!("{part} is not a network generation"))?;
        allowed_bits |= generation_bit(generation)
            .ok_or_else(|| format!("{part} is not a network generation: 5g, 4g, 3g or 2g"))?;
    }
    if allowed_bits == 0 {
        return Err("no network generation is named".into());
    }
    let preferred_bits = match preferred {
        Some(preferred) => {
            let generation = preferred
                .trim_end_matches('g')
                .parse::<u8>()
                .map_err(|_| format!("{preferred} is not a network generation"))?;
            generation_bit(generation)
                .filter(|bit| allowed_bits & bit != 0)
                .ok_or_else(|| format!("{preferred} is not one of the listed generations"))?
        }
        None => 0,
    };
    Ok(os_actions::NetworkModes {
        allowed: allowed_bits,
        preferred: preferred_bits,
    })
}

impl Connectivity {
    fn modem(&mut self, action: ModemAction) -> Result<Started, ApiError> {
        let id = action.id().to_owned();
        // What the modem answers is the reading's to show, not a change's.
        let change = match action {
            ModemAction::ScanOperators { modem } => {
                let path = self.modem_at(modem.as_deref())?;
                return Ok(self.answer_from_modem(&id, path, |device, path| {
                    device.scan_operators(path).map(|found| {
                        Answer::Operators(model::ordered_operators(
                            found.iter().map(model::Operator::from).collect(),
                        ))
                    })
                }));
            }
            ModemAction::SendCode { modem, code } => {
                let path = self.modem_at(modem.as_deref())?;
                return Ok(self.answer_from_modem(&id, path, move |device, path| {
                    device
                        .send_code(path, &code)
                        .map(|answer| Answer::Code(Some(model::Code::from(&answer))))
                }));
            }
            ModemAction::AnswerCode { modem, answer } => {
                let path = self.modem_at(modem.as_deref())?;
                return Ok(self.answer_from_modem(&id, path, move |device, path| {
                    device
                        .answer_code(path, &answer)
                        .map(|answer| Answer::Code(Some(model::Code::from(&answer))))
                }));
            }
            ModemAction::CancelCode { modem } => {
                let path = self.modem_at(modem.as_deref())?;
                return Ok(self.answer_from_modem(&id, path, |device, path| {
                    device.cancel_code(path).map(|()| Answer::Code(None))
                }));
            }
            ModemAction::RefreshModems => {
                refresh(&self.worker.jobs());
                return Ok(Started::Accepted);
            }
            ModemAction::UnlockSim { sim, pin } => {
                let pin = demanded(pin, "PIN")?;
                let sim =
                    self.sim_path(sim.as_deref(), |modem| modem.lock == model::SimLock::Pin)?;
                Change::ModemPin { sim, pin }
            }
            ModemAction::UnblockSim { sim, puk, pin } => {
                let puk = demanded(puk, "PUK")?;
                let new_pin = demanded(pin, "new PIN")?;
                let sim =
                    self.sim_path(sim.as_deref(), |modem| modem.lock == model::SimLock::Puk)?;
                Change::ModemPuk { sim, puk, new_pin }
            }
            ModemAction::SetSimPinLock { sim, on, pin } => {
                let pin = demanded(pin, "PIN")?;
                let sim = self.sim_path(sim.as_deref(), model::ModemUnit::usable)?;
                Change::ModemPinLock { sim, pin, on }
            }
            ModemAction::ChangeSimPin {
                sim,
                old_pin,
                new_pin,
            } => {
                let old_pin = demanded(old_pin, "current PIN")?;
                let new_pin = demanded(new_pin, "new PIN")?;
                let sim = self.sim_path(sim.as_deref(), model::ModemUnit::usable)?;
                Change::ModemChangePin {
                    sim,
                    old_pin,
                    new_pin,
                }
            }
            ModemAction::UseSim { sim } => {
                let (modem, slot) = self.sim_slot(&sim)?;
                Change::ModemUseSlot { modem, slot }
            }
            ModemAction::SetPreferredNetwork { modem, network } => {
                let modes = network_modes(&network).map_err(ApiError::InvalidArguments)?;
                let path = self.modem_path(modem.as_deref(), &network)?;
                Change::ModemModes { modem: path, modes }
            }
            ModemAction::SelectOperator { modem, operator } => {
                let path = self.modem_at(modem.as_deref())?;
                Change::ModemRegister {
                    modem: path,
                    operator,
                }
            }
        };
        Ok(self.start(Part::Modem, &id, change))
    }

    /// Run `work` on the worker: what the modem at `path` answered, which its reading then shows
    /// when it lands.
    fn answer_from_modem(
        &mut self,
        action: &str,
        path: String,
        work: impl FnOnce(&dyn Device, &str) -> Result<Answer, String> + Send + 'static,
    ) -> Started {
        let action = action.to_owned();
        self.status(Part::Modem).0.push(action.clone());
        let (answer, answered) = tilo_actions::remote::pending();
        let modem = path;
        let asked = modem.clone();
        self.worker.run(move |device| {
            let result = work(device, &asked);
            let readings = Box::new(device.read());
            answer.complete(
                result
                    .as_ref()
                    .map(|_| ActionOutput::default())
                    .map_err(|why| ApiError::Failed(why.clone())),
            );
            Landed::Answered {
                action,
                modem,
                result,
                readings,
            }
        });
        Started::Later(answered)
    }

    /// The modem the person names, by its path or name, or the first one this device has.
    fn modem_at(&self, wanted: Option<&str>) -> Result<String, ApiError> {
        self.readings
            .modem
            .modems
            .iter()
            .find(|modem| wanted.is_none_or(|wanted| modem.path == wanted || modem.name == wanted))
            .map(|modem| modem.path.clone())
            .ok_or_else(|| ApiError::Unavailable {
                code: "no_such_modem".into(),
                reason: match wanted {
                    Some(wanted) => format!("{wanted} is not a modem of this device"),
                    None => "this device has no modem".into(),
                },
            })
    }

    fn sim_path(
        &self,
        wanted: Option<&str>,
        fallback: impl Fn(&model::ModemUnit) -> bool,
    ) -> Result<String, ApiError> {
        let modems = &self.readings.modem.modems;
        if let Some(wanted) = wanted {
            return modems
                .iter()
                .flat_map(|modem| &modem.sims)
                .find(|sim| sim.path == wanted || sim.label == wanted)
                .map(|sim| sim.path.clone())
                .ok_or_else(|| ApiError::Unavailable {
                    code: "no_such_sim".into(),
                    reason: format!("{wanted} is not a SIM of this device"),
                });
        }
        modems
            .iter()
            .filter(|modem| fallback(modem))
            .find_map(|modem| modem.active_sim().map(|sim| sim.path.clone()))
            .ok_or_else(|| ApiError::Unavailable {
                code: "no_sim".into(),
                reason: "no SIM of this device takes the change".into(),
            })
    }

    fn sim_slot(&self, sim: &str) -> Result<(String, u32), ApiError> {
        for modem in &self.readings.modem.modems {
            let Some(held) = modem
                .sims
                .iter()
                .find(|held| held.path == sim || held.label == sim)
            else {
                continue;
            };
            return held.slot.map_or_else(
                || {
                    Err(ApiError::Unavailable {
                        code: "no_slot".into(),
                        reason: "this SIM is not in a slot that can be chosen".into(),
                    })
                },
                |slot| Ok((modem.path.clone(), slot)),
            );
        }
        Err(ApiError::Unavailable {
            code: "no_such_sim".into(),
            reason: format!("{sim} is not a SIM of this device"),
        })
    }

    fn modem_path(&self, wanted: Option<&str>, network: &str) -> Result<String, ApiError> {
        let modems = &self.readings.modem.modems;
        let offers =
            |modem: &model::ModemUnit| modem.network_types.iter().any(|key| key == network);
        modems
            .iter()
            .filter(|modem| wanted.is_none_or(|wanted| modem.path == wanted))
            .find(|modem| offers(modem))
            .map(|modem| modem.path.clone())
            .ok_or_else(|| ApiError::Unavailable {
                code: "no_such_network_type".into(),
                reason: format!("no modem offers {network}"),
            })
    }
}
