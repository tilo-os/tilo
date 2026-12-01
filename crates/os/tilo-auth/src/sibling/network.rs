//! The network early boot needs to reach a sibling.

use super::material;
use anyhow::{Context as _, Result, bail};
use std::path::{Path, PathBuf};
use tilo_rollback::argv;
use tilo_rollback::exec::{Runner, require};

pub const NETWORK_UNIT: &str = "tilo-unlock-network.service";

pub const KEYFILE_DIR: &str = "/run/NetworkManager/system-connections";

/// What the machine has to reach the internet with: a default route and a name server. The
/// peer-network endpoint reads both when it opens, so it opens once they are there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub route: bool,
    pub name_server: bool,
}

impl Reach {
    #[must_use]
    pub fn read(proc_net: &Path, resolv_conf: &Path) -> Self {
        let default_in = |file: &str, field: usize, zero: &str| {
            std::fs::read_to_string(proc_net.join(file)).is_ok_and(|table| {
                table
                    .lines()
                    .filter_map(|line| line.split_whitespace().nth(field))
                    .any(|destination| destination == zero)
            })
        };
        let route = default_in("route", 1, "00000000")
            || default_in("ipv6_route", 0, "00000000000000000000000000000000");
        let name_server = std::fs::read_to_string(resolv_conf).is_ok_and(|conf| {
            conf.lines()
                .any(|line| line.split_whitespace().next() == Some("nameserver"))
        });
        Self { route, name_server }
    }

    #[must_use]
    pub fn ready(&self) -> bool {
        self.route && self.name_server
    }

    #[must_use]
    pub fn describe(&self) -> &'static str {
        match (self.route, self.name_server) {
            (true, true) => "a route out and a name server",
            (true, false) => "a route out but no name server",
            (false, true) => "a name server but no route out",
            (false, false) => "no route out and no name server",
        }
    }
}

/// Where the platform's certificate loader reads the CA bundle from, most specific first.
const TRUST_STORES: [&str; 5] = [
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/ssl/cert.pem",
    "/etc/pki/tls/cacert.pem",
];

/// The CA bundle this root holds, when it holds one. The peer-network endpoint verifies the relay
/// and the discovery service against the system's store; with no bundle it refuses every one of
/// them, and the boot can then say why no relay answered instead of only that none did.
#[must_use]
pub fn trust_store_in(root: &Path) -> Option<PathBuf> {
    TRUST_STORES
        .iter()
        .map(|path| root.join(path.trim_start_matches('/')))
        .find(|path| path.exists())
}

/// [`trust_store_in`] for the machine this boot runs on.
#[must_use]
pub fn trust_store() -> Option<PathBuf> {
    trust_store_in(Path::new("/"))
}

/// Waits up to `within` for the network the unlock started to give the machine a way out, and
/// says what it has when it stops waiting.
pub async fn settle(within: std::time::Duration) -> Reach {
    let read = || Reach::read(Path::new("/proc/net"), Path::new("/etc/resolv.conf"));
    let ready = async {
        loop {
            let reach = read();
            if reach.ready() {
                return reach;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    };
    tokio::time::timeout(within, ready)
        .await
        .unwrap_or_else(|_| read())
}

pub struct Network<'a> {
    runner: &'a (dyn Runner + Sync),
    keyfiles: Vec<PathBuf>,
    started: bool,
}

pub fn write_profiles(dir: &Path, networks: &[material::Network]) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
    let mut written = Vec::new();
    for network in networks {
        if !material::valid_network_id(&network.id) {
            bail!("unlock network {:?} has an unusable name", network.id);
        }
        let path = dir.join(format!(
            "tilo-unlock-{}.nmconnection",
            network.id.replace(' ', "_")
        ));
        tilo_files::native::atomic::write_regenerable_with_mode(
            &path,
            network.keyfile.as_bytes(),
            0o600,
        )
        .with_context(|| format!("could not write {}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

pub fn remove_profiles(keyfiles: &[PathBuf]) {
    for path in keyfiles {
        if let Ok(meta) = std::fs::metadata(path) {
            let zeros = vec![0_u8; usize::try_from(meta.len()).unwrap_or(0)];
            let _ = std::fs::write(path, zeros);
        }
        let _ = std::fs::remove_file(path);
    }
}

impl<'a> Network<'a> {
    pub fn up(runner: &'a (dyn Runner + Sync), networks: &[material::Network]) -> Result<Self> {
        let keyfiles = write_profiles(Path::new(KEYFILE_DIR), networks)?;
        let mut network = Self {
            runner,
            keyfiles,
            started: false,
        };
        require(
            runner,
            "systemctl",
            &argv!["start", "--no-block", NETWORK_UNIT],
            "starting the unlock network",
        )?;
        network.started = true;
        Ok(network)
    }

    pub fn down(&mut self) {
        if self.started {
            let _ = require(
                self.runner,
                "systemctl",
                &argv!["stop", NETWORK_UNIT],
                "stopping the unlock network",
            );
            self.started = false;
            flush_links(self.runner);
        }
        remove_profiles(&self.keyfiles);
        self.keyfiles.clear();
    }
}

impl Drop for Network<'_> {
    fn drop(&mut self) {
        self.down();
    }
}

/// Removes the addresses `NetworkManager` configured and sets every link but
/// loopback down.
fn flush_links(runner: &dyn Runner) {
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == "lo" {
            continue;
        }
        let _ = require(
            runner,
            "ip",
            &argv!["address", "flush", "dev", name],
            "flushing a link",
        );
        let _ = require(
            runner,
            "ip",
            &argv!["link", "set", "dev", name, "down"],
            "setting a link down",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn profiles_are_private_and_wiped() {
        let dir = tempfile::tempdir().unwrap();
        let networks = vec![material::Network {
            id: "Home Wi-Fi".into(),
            keyfile: "[wifi-security]\npsk=hunter2\n".into(),
        }];
        let written = write_profiles(dir.path(), &networks).unwrap();
        assert_eq!(
            written,
            vec![dir.path().join("tilo-unlock-Home_Wi-Fi.nmconnection")]
        );
        let mode = std::fs::metadata(&written[0]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        remove_profiles(&written);
        assert!(!written[0].exists());
    }
}

#[cfg(test)]
mod reach_tests {
    use super::Reach;

    #[test]
    fn a_machine_has_a_way_out_once_it_has_a_default_route_and_a_name_server() {
        let dir = tempfile::tempdir().unwrap();
        let proc_net = dir.path().join("net");
        std::fs::create_dir(&proc_net).unwrap();
        let resolv = dir.path().join("resolv.conf");
        let header = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n";

        // Nothing yet: DHCP has not answered and nothing wrote the resolver's file.
        std::fs::write(proc_net.join("route"), header).unwrap();
        let none = Reach::read(&proc_net, &resolv);
        assert!(!none.ready());
        assert_eq!(none.describe(), "no route out and no name server");

        // The link's own subnet is not a way out; the default route is.
        std::fs::write(
            proc_net.join("route"),
            format!("{header}enp0s1\t0002000A\t00000000\t0001\t0\t0\t100\t00FFFFFF\n"),
        )
        .unwrap();
        assert!(!Reach::read(&proc_net, &resolv).route);
        std::fs::write(
            proc_net.join("route"),
            format!("{header}enp0s1\t00000000\t0202000A\t0003\t0\t0\t100\t00000000\n"),
        )
        .unwrap();
        std::fs::write(&resolv, "# Generated by NetworkManager\nsearch example\n").unwrap();
        let routed = Reach::read(&proc_net, &resolv);
        assert_eq!(routed.describe(), "a route out but no name server");

        std::fs::write(
            &resolv,
            "# Generated by NetworkManager\nnameserver 10.0.2.3\n",
        )
        .unwrap();
        let ready = Reach::read(&proc_net, &resolv);
        assert!(ready.ready());
        assert_eq!(ready.describe(), "a route out and a name server");
    }

    #[test]
    fn an_ipv6_default_route_is_a_way_out() {
        let dir = tempfile::tempdir().unwrap();
        let proc_net = dir.path().join("net");
        std::fs::create_dir(&proc_net).unwrap();
        std::fs::write(
            proc_net.join("ipv6_route"),
            "00000000000000000000000000000000 00 00000000000000000000000000000000 00 \
             fe800000000000000000000000000001 00000400 00000001 00000000 00000003 enp0s1\n",
        )
        .unwrap();
        assert!(Reach::read(&proc_net, &dir.path().join("resolv.conf")).route);
    }

    #[test]
    fn a_machine_names_its_ca_bundle_when_it_has_one() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            super::trust_store_in(dir.path()),
            None,
            "nothing is trusted"
        );
        let bundle = dir
            .path()
            .join("etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem");
        std::fs::create_dir_all(bundle.parent().unwrap()).unwrap();
        std::fs::write(&bundle, "a certificate\n").unwrap();
        assert_eq!(super::trust_store_in(dir.path()), Some(bundle));
    }
}
