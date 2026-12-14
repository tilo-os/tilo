//! A personal server's own terminal during `tilo-runtime --pair-devices`. This is the
//! approving device. It uses the same pending page requests and approval as a browser
//! holding the root. Connections to this device's socket have no access to this terminal.

use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal as _, Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::time::Duration;

use tilo_device_identity::login::{SigningIn, Tab};
use tilo_device_identity::new_device::{Refusal, Tickets};
use tilo_workspace_service::workspaces::Workspaces;
use zeroize::Zeroizing;

use crate::device::{serve::Stop, services, signing, workspaces::block_on_owned};

/// Only the controlling terminal of the unprivileged account starting this server. A
/// pipe, a file, a terminal handed to a socket or a service's log is no approval prompt.
pub(crate) fn terminal() -> io::Result<File> {
    let owner = rustix::process::geteuid();
    let stdin = io::stdin();
    let input = rustix::fs::fstat(&stdin)?;
    if owner.is_root()
        || owner != rustix::process::getuid()
        || input.st_uid != owner.as_raw()
        || input.st_mode & 0o044 != 0
        || !stdin.is_terminal()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Start pairing yourself in a private terminal as the owner of the profile.",
        ));
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/tty")
}

/// The comparison digits the other device shows (`deviceCodeOf` in the web entry).
/// They identify a candidate for review, never an authorization.
fn digits(device: &str) -> Option<String> {
    let first = u32::from_str_radix(device.get(..8)?, 16).ok()?;
    Some(format!("{:06}", first % 1_000_000))
}

/// Keep the whole request across the question. In particular, a repeated sign-in with
/// the same device key has the same digits but a different ticket.
struct Review {
    person: [u8; 32],
    secret: Zeroizing<String>,
    tab: SigningIn,
}

impl Review {
    fn find(tickets: &Tickets, person: [u8; 32], code: &str) -> Result<Self, &'static str> {
        let mut matches = tickets.waiting_for(person).into_iter().filter(|(_, tab)| {
            tab.key_for.is_none() && digits(&tab.device).as_deref() == Some(code)
        });
        let (secret, tab) = matches
            .next()
            .ok_or("No device is waiting with that code.")?;
        if matches.next().is_some() {
            return Err("Two requests share this code. Start a new pairing on the other device.");
        }
        Ok(Self {
            person,
            secret: Zeroizing::new(secret),
            tab,
        })
    }

    fn question(&self) -> String {
        // The name comes from the requesting device. It must never draw another prompt.
        format!(
            "Device: \"{}\" ({})\nIt will become {}.\nType approve only for your own device, or deny: ",
            self.tab.label.escape_default(),
            self.tab.device,
            self.tab.capability
        )
    }

    async fn answer(
        self,
        workspace: &Workspaces,
        person: [u8; 32],
        code: &str,
        choice: &str,
    ) -> Result<&'static str, String> {
        let tickets = workspace.action_service().tickets();
        let current = Self::find(&tickets, person, code)?;
        if person != self.person || current.secret != self.secret || current.tab != self.tab {
            return Err("The request changed. Start pairing again.".into());
        }
        match choice {
            "deny" => {
                tickets
                    .decline_page(person, &self.secret)
                    .map_err(Refusal::message)?;
                Ok("Sign-in declined.")
            }
            "approve" => {
                let tab = Tab {
                    device_public_key: self.tab.device,
                    label: self.tab.label,
                    key_for: None,
                };
                let cert = signing::sign_tab(None, &tab)
                    .await
                    .map_err(|_| "This server could not sign the device.")?;
                if workspace.revoked(&cert).is_some() {
                    return Err("This device was revoked.".into());
                }
                tickets.approve(person, &self.secret, cert, None)?;
                Ok("Approved. Wait for the other device to finish signing in.")
            }
            _ => Err("Nothing approved. Enter the code again to review.".into()),
        }
    }
}

/// The device's own person must still be present, with a valid admitting certificate,
/// both when the prompt is displayed and when it is answered.
fn owner(device: &services::Daemon) -> io::Result<[u8; 32]> {
    let cert = device.serving().device_cert();
    let root = services::device_root_record()
        .ok()
        .and_then(|record| tilo_identity::store::load_metadata_from_path(&record).ok());
    if !cert.capabilities.can_admit_devices
        || root.is_none_or(|metadata| metadata.group_public_key != cert.user_public_key)
        || tilo_user_identity::verify_device_cert_at(&cert, tilo_clock::unix_now_ns()).is_err()
        || device.serving().copies().revoked(&cert).is_some()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Only the owner's device holding their identity can approve a sign-in here.",
        ));
    }
    Ok(cert.user_public_key)
}

/// An idle terminal must not hold up shutdown. Read only a single short, completed
/// line at each step. An EOF, a hangup or a partial line never answers the question.
fn input(terminal: &mut File, stop: &Stop) -> io::Result<Option<String>> {
    let mut bytes = [0; 80];
    while !stop.told() {
        match terminal.read(&mut bytes) {
            Ok(0) => break,
            Ok(n) => {
                let Some(line) = bytes.get(..n).and_then(|line| line.strip_suffix(b"\n")) else {
                    return Err(io::Error::other("Pairing needs a complete line."));
                };
                if stop.told() || line == b"quit" {
                    break;
                }
                return Ok(Some(String::from_utf8_lossy(line).into_owned()));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                stop.wait(Duration::from_millis(100));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

pub(crate) fn review(mut terminal: File, device: &services::Daemon, stop: &Stop) -> io::Result<()> {
    let person = owner(device)?;
    let tickets = device.serving().copies().action_service().tickets();
    writeln!(
        terminal,
        "Device pairing for {}. Type quit to stop the supervised server.",
        hex::encode(person)
    )?;
    loop {
        write!(
            terminal,
            "Enter the six digits on the device you are adding: "
        )?;
        let Some(code) = input(&mut terminal, stop)? else {
            break;
        };
        let candidate = match Review::find(&tickets, person, &code) {
            Ok(found) => found,
            Err(reason) => {
                writeln!(terminal, "{reason}")?;
                continue;
            }
        };
        write!(terminal, "{}", candidate.question())?;
        let Some(choice) = input(&mut terminal, stop)? else {
            break;
        };
        let person = owner(device)?;
        let held = device.serving().copies().clone();
        let outcome =
            block_on_owned(async move { candidate.answer(&held, person, &code, &choice).await });
        match outcome {
            Ok(result) => writeln!(terminal, "{result}")?,
            Err(why) => writeln!(terminal, "No sign-in approved. {why}")?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::page_ticket_tests::{ask, followed, new_key};
    use crate::device::ticket_tests::{Studio, studio};
    use serde_json::json;
    use tilo_device_identity::login::{FOLLOW, ISSUE};
    use tilo_session_client::session::TicketLink;
    use tilo_user_identity::{RevocationEntry, RevocationReason, sign_revocation_entry};

    #[test]
    fn the_six_digits_are_the_ones_a_page_shows() {
        assert_eq!(digits("0000002a").as_deref(), Some("000042"));
        assert_eq!(digits("ffffffff").as_deref(), Some("967295"));
        assert!(digits("invalid").is_none());
    }

    #[test]
    fn the_supervised_server_accepts_no_decision_in_its_arguments() {
        let parse =
            |args: &[&str]| crate::daemon::parse_args(args.iter().map(std::ffi::OsString::from));
        let chosen = parse(&["--profile", "/tmp/host", "--pair-devices"]).unwrap();
        assert_eq!(chosen.mode, crate::daemon::Mode::PairDevices);
        assert!(parse(&["--pair-devices", "approve"]).is_err());
        assert!(parse(&["--pair-devices", "--connect"]).is_err());
        assert!(parse(&["--connect", "--pair-devices"]).is_err());
    }

    // A real page requests a certificate from this host. No remote home or other
    // root-holding browser participates. Each review must stay bound while the owner reads it.
    fn hold(
        root: &ed25519_dalek::SigningKey,
        identity: &std::path::Path,
    ) -> services::RootRecordForTest {
        tilo_identity::provisioning::import_single_device_root(
            identity,
            root,
            "",
            tilo_identity::provisioning::IdentityStorage::Files,
        )
        .unwrap();
        services::root_record_for_test(
            tilo_identity::store::resolve_active_identity(identity).unwrap(),
        )
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_host_reviews_only_the_exact_page_still_waiting_for_its_owner() {
        let (root, _) = tilo_user_identity::UserIdentity::generate("Ada", 1);
        let identity = tempfile::tempdir().unwrap();
        let _identity = hold(&root, identity.path());
        let state = tempfile::tempdir().unwrap();
        let Studio {
            server,
            hosted,
            login,
            ..
        } = studio(&root, state.path()).await;
        let host = login.server_cert.device_public_key;
        let link = TicketLink::new(tilo_server_client::ServerAddress::at(server.node_addr()));
        let person = root.verifying_key().to_bytes();
        let tab = new_key();
        let key = tab.verifying_key().to_bytes();
        let code = digits(&hex::encode(key)).unwrap();
        let tickets = hosted.action_service().tickets();
        let request = || {
            ask(
                &link,
                &tab,
                host,
                ISSUE,
                json!({"direction": "sign-in", "user": hex::encode(person), "label": "Assistant on Mac"}),
            )
        };
        let review = || Review::find(&tickets, person, &code).unwrap();
        let first = request().await.unwrap();
        let old = review();
        assert!(old.question().contains("Assistant on Mac"));
        assert!(!old.question().contains(old.secret.as_str()));
        assert!(Review::find(&tickets, [9; 32], &code).is_err());
        assert!(Review::find(&tickets, person, "123").is_err());
        assert!(review().answer(&hosted, person, &code, "").await.is_err());
        assert!(
            review()
                .answer(&hosted, [9; 32], &code, "approve")
                .await
                .is_err()
        );
        let second = request().await.unwrap();
        assert!(old.answer(&hosted, person, &code, "approve").await.is_err());
        let retry = review();
        review()
            .answer(&hosted, person, &code, "deny")
            .await
            .unwrap();
        assert!(
            retry
                .answer(&hosted, person, &code, "approve")
                .await
                .is_err()
        );
        for denied in [first, second] {
            let refusal = ask(&link, &tab, host, FOLLOW, json!({"id": denied["id"]}))
                .await
                .unwrap_err();
            assert!(refusal.contains("declined"), "{refusal}");
        }
        let last = request().await.unwrap();
        let later = tilo_clock::unix_now_ms().saturating_add(3_600_000);
        tilo_clock::with_wall_ms(later, || {
            assert!(Review::find(&tickets, person, &code).is_err());
        });
        let replay = review();
        review()
            .answer(&hosted, person, &code, "approve")
            .await
            .unwrap();
        assert!(
            replay
                .answer(&hosted, person, &code, "approve")
                .await
                .is_err()
        );
        let (_, cert, _) = followed(&link, &tab, host, &last["id"]).await;
        assert_eq!(cert.device_public_key, key);
        assert_eq!(cert.user_public_key, person);
        assert!(cert.expires_at_ns.is_some());
        assert!(!cert.capabilities.can_admit_devices);
        tilo_user_identity::verify_device_cert(&cert).unwrap();

        let _again = request().await.unwrap();
        let before_revocation = review();
        let mut revoked = RevocationEntry {
            user_public_key: person,
            revoked_device_public_key: key,
            revoked_at_ns: tilo_clock::unix_now_ns(),
            reason: RevocationReason::Retired,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut revoked, &root).unwrap();
        hosted.take_revocations(vec![revoked]).await.unwrap();
        assert!(
            before_revocation
                .answer(&hosted, person, &code, "approve")
                .await
                .is_err()
        );
        link.close().await;
        server.shutdown().await;
    }
}
