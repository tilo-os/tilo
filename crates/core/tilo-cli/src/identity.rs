//! A person whose root this computer holds (`tilo login --new-identity`).
//!
//! The person is this account's one Tilo identity, kept where its session
//! keeps it: their identity in `$XDG_CONFIG_HOME/tilo/identity` with its secret
//! in the platform's secret store (or its private-file fallback), and this
//! computer's device key and the certificate the root signed for it under the
//! device's identity root
//! ([`collaboration_identity_root`](tilo_identity::provisioning::collaboration_identity_root)).
//! A Tilo session started on this account is that same person.

use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow};
use tilo_device_identity::IdentityPaths;
use tilo_device_identity::login::device_label;
use tilo_device_identity::persist::read_device_cert;
use tilo_identity::provisioning::IdentityStorage;
use tilo_user_identity::DeviceCert;

use crate::login;

/// The person this computer holds the root of.
///
/// Their root and this computer's device key stay where they are kept: the
/// daemon that keeps them signs for both ([`tilo_device_identity::login::ANSWER_SIGN_IN`],
/// [`tilo_device_identity::login::SIGN`]).
pub struct Person {
    /// The certificate the root signed for this computer's device key.
    pub cert: DeviceCert,
    /// How the person is named: empty while they gave no name.
    pub name: String,
}

impl Person {
    /// Who the person is in a sentence said to them: their name, or "you" while they gave none.
    #[must_use]
    pub fn who(&self) -> &str {
        if self.name.is_empty() {
            "you"
        } else {
            &self.name
        }
    }

    /// Whose a thing of theirs is, in a sentence said to them: "Ada's", or "your".
    #[must_use]
    pub fn whose(&self) -> String {
        if self.name.is_empty() {
            "your".to_owned()
        } else {
            format!("{}'s", self.name)
        }
    }

    /// Their user public key, hex.
    pub fn user(&self) -> String {
        hex::encode(self.public_key())
    }

    /// Their user public key.
    pub fn public_key(&self) -> [u8; 32] {
        self.cert.user_public_key
    }
}

/// This account's identity directory, the session's own.
pub fn dir() -> Result<PathBuf> {
    tilo_identity::store::identity_dir_from_env().context("this account has no identity directory")
}

/// This computer's device key and certificates, the session's own.
pub fn paths() -> IdentityPaths {
    tilo_identity::provisioning::collaboration_identity_paths()
}

/// The active identity's file, when this computer holds its root.
fn root_identity() -> Option<PathBuf> {
    // The person is the account's own, in the store it reads: no identity is kept beside it.
    tilo_identity::store::held_root(&tilo_identity::store::account_identity_dir(&dir().ok()?))
}

/// Whether this computer keeps a person's root, without reading it: a process
/// that reads it makes itself undumpable ([`held`]).
pub fn holds_root() -> bool {
    root_identity().is_some()
}

/// The person kept here, if this computer holds their root.
pub fn held() -> Result<Option<Person>> {
    let Some(active) = root_identity() else {
        return Ok(None);
    };
    // What the record says of the person, without their root: this process never reads it.
    let metadata = tilo_identity::store::load_metadata_from_path(&active)
        .map_err(|error| anyhow!("{} cannot be opened: {error}", active.display()))?;
    let name = metadata.display_name.trim();
    let name = if tilo_identity::store::is_chosen_display_name(name) {
        name.to_owned()
    } else {
        String::new()
    };
    let user = metadata.group_public_key;
    let paths = paths();
    let cert = read_device_cert(&paths.device_cert_for_user(&user))
        .ok()
        .filter(|cert| cert.user_public_key == user)
        .with_context(|| {
            format!(
                "this computer holds no certificate of {} for its device: start Tilo here once                  so it certifies this device",
                hex::encode(user)
            )
        })?;
    Ok(Some(Person { cert, name }))
}

/// A ticket the founding call issued as part of making the person, which their own act asks
/// for: what it lets in, and the ticket itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstTicket {
    /// `server` for a server, `device` for a computer at hand.
    pub kind: String,
    pub ticket: String,
}

/// The first tickets a founding asked for: those it was answered, or why it was not.
#[derive(Clone, Debug, Default)]
pub struct FirstTickets {
    pub tickets: Vec<FirstTicket>,
    /// Why the tickets asked for were not issued, when they were not.
    pub error: Option<String>,
}

/// The person kept here, made first when there is none: whether it was made now, and the tickets
/// `tickets` asks the founding for. `name` names a new one; one already kept stays as it is.
///
/// A person is made one way: this computer's daemon makes them (`devices#found`), with the class
/// this computer is, so it needs the daemon running; nothing makes one here instead. The tickets
/// come back from that same call, as the person's own first act: waiting for them another way is
/// asking the person to approve, which no one at a fresh computer can.
pub fn ensure(
    name: Option<&str>,
    tickets: &[tilo_api::daemon::TicketKind],
) -> Result<(Person, bool, FirstTickets)> {
    let made = !holds_root();
    // A person goes by the name they give, else by none until they give one: never their
    // computer's account name or a made-up one.
    let name = name.map(str::trim).filter(|name| !name.is_empty());
    let mut first = FirstTickets::default();
    if made {
        let founding = tilo_api::daemon::Founding {
            name: name.map(str::to_owned),
            tickets: tickets.to_vec(),
        };
        let founded = login::ensure_daemon_founding(&founding).map(|(_, answer)| answer);
        // The daemon makes this account's person as its first command reaches it, and answers
        // the tickets the founding asked for; a daemon that serves no person yet (the system
        // unit's) is asked outright. A person already kept here is served, and asking again
        // would wait on the person's part the daemon is starting.
        // Why the tickets were not answered, in the daemon's words, when its call failed: a
        // founding that went wrong says what, never only that the tickets are missing.
        let answer = match founded {
            Ok(answer) => {
                if answer.is_some() || held().is_ok_and(|person| person.is_some()) {
                    Ok(answer)
                } else {
                    tilo_api::daemon::this_computer().and_then(|place| place.found(&founding))
                }
            }
            Err(why) if held()?.is_none() => return Err(anyhow::Error::msg(why)),
            Err(why) => Err(format!("{why:#}")),
        };
        first = first_tickets(tickets, answer);
    } else if !tickets.is_empty() {
        // A person made already issues nothing: only the call that made them could ask for
        // their first tickets.
        first.error = Some(
            "this computer already has a person, and only the call that makes one issues its \
             first tickets"
                .to_owned(),
        );
    }
    let mut person =
        held()?.context("this computer's daemon made no person it holds the root of")?;
    // The daemon may have made the person as it started, before it was told their name.
    if made && let Some(name) = name {
        keep_name(&mut person, name)?;
    }
    Ok((person, made, first))
}

/// The tickets `asked` for, read from the founding `answer`: those issued, or why none were.
fn first_tickets(
    asked: &[tilo_api::daemon::TicketKind],
    answer: Result<Option<serde_json::Value>, String>,
) -> FirstTickets {
    if asked.is_empty() {
        return FirstTickets::default();
    }
    let missed = |why: String| FirstTickets {
        tickets: Vec::new(),
        error: Some(why),
    };
    let answer = match answer {
        Ok(Some(answer)) => answer,
        Ok(None) => {
            return missed(
                "this computer's person was made without the call that issues them".into(),
            );
        }
        Err(why) => return missed(why),
    };
    let error = answer
        .get("tickets_error")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let tickets = answer
        .get("tickets")
        .and_then(serde_json::Value::as_array)
        .map(|tickets| {
            tickets
                .iter()
                .filter_map(|ticket| {
                    Some(FirstTicket {
                        kind: ticket.get("kind")?.as_str()?.to_owned(),
                        ticket: ticket.get("ticket")?.as_str()?.to_owned(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    FirstTickets { tickets, error }
}

/// Become again the person whose 24-word recovery key `words` is: their root
/// kept here as `tilo login --new-identity` keeps a new one, and this computer
/// certified by it as a device of its own. A computer that holds them already
/// keeps them; one that holds someone else refuses.
///
/// # Errors
/// The words are not a recovery key, they are someone else's than the person
/// kept here, or the identity could not be written or certified.
pub fn restore(words: &str) -> Result<Person> {
    let dir = tilo_identity::store::account_identity_dir(&dir()?);
    tilo_identity::provisioning::restore_from_recovery_words(
        &dir,
        &paths(),
        words,
        Some(&device_label("tilo", &login::hostname())),
        IdentityStorage::for_session(),
    )
    .map_err(
        |error| match tilo_identity::store::recovery_words_error(&error) {
            Some(tilo_identity::store::RecoveryWordsError::DifferentIdentity {
                expected, ..
            }) => {
                anyhow!(
                    "This computer holds another Tilo identity ({}), not the one these words are: \
                 log in as that person, or use a computer account of its own for this one.",
                    hex::encode(expected)
                )
            }
            Some(problem) => anyhow!("{problem}"),
            None => anyhow!(error).context(format!("restore the identity in {}", dir.display())),
        },
    )?;
    held()?.context("the identity just restored is not there")
}

/// Name the person kept here `name`, when they go by none yet: how a person who joins a
/// workspace from a computer that holds their identity already names themselves there.
///
/// # Errors
/// The name could not be written.
pub fn keep_name(person: &mut Person, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || !person.name.is_empty() {
        return Ok(());
    }
    // The record is sealed with the device key, so the device's daemon writes it.
    tilo_device_identity::login::daemon::DeviceActions::of_this_computer()
        .map_err(anyhow::Error::msg)?
        .act(
            tilo_device_identity::login::SET_PROFILE,
            serde_json::json!({ "name": name }),
        )
        .map_err(anyhow::Error::msg)?;
    name.clone_into(&mut person.name);
    Ok(())
}

/// `tilo login --new-identity`: make the person, or say there is one, and
/// print their user public key — or, as one line of JSON, the key, the
/// name they go by and the first tickets `tickets` asked for, for a script
/// that declares them somewhere and adds the first computers with them.
///
/// # Errors
/// The person could not be made, or the tickets the founding asked for were not issued.
pub fn new_identity(
    name: Option<&str>,
    json: bool,
    tickets: &[tilo_api::daemon::TicketKind],
) -> Result<std::process::ExitCode> {
    let (person, made, first) = ensure(name, tickets)?;
    let dir = dir()?;
    let missed = first.error.clone();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "user_public_key": person.user(),
                "name": person.name,
                "tickets": first
                    .tickets
                    .iter()
                    .map(|ticket| serde_json::json!({"kind": ticket.kind, "ticket": ticket.ticket}))
                    .collect::<Vec<_>>(),
            })
        );
        if let Some(why) = missed {
            return not_issued(&why);
        }
        return Ok(std::process::ExitCode::SUCCESS);
    }
    if made {
        eprintln!(
            "Made {} Tilo identity on this computer ({}). Once a host's operator declares \
             this key an owner, `tilo do account/keys#create` makes its keys here.",
            person.whose(),
            dir.display()
        );
    } else {
        eprintln!(
            "This computer already holds {} Tilo identity ({}).",
            person.whose(),
            dir.display()
        );
    }
    println!("{}", person.user());
    for ticket in &first.tickets {
        let what = if ticket.kind == "server" {
            "a server"
        } else {
            "a computer"
        };
        eprintln!("The ticket for {what}:");
        println!("{}", ticket.ticket);
    }
    if let Some(why) = missed {
        return not_issued(&why);
    }
    Ok(std::process::ExitCode::SUCCESS)
}

/// Why the tickets the founding was asked for were not issued.
fn not_issued(why: &str) -> Result<std::process::ExitCode> {
    Err(anyhow!(
        "This computer's person is made, but the tickets asked for were not issued: {why}"
    ))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::path::Path;
    #[cfg(unix)]
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A person made on this computer account as its daemon makes one
    /// ([`tilo_identity::provisioning::create_person`]), for a test that needs one there. The
    /// person is the account's own, in the store it reads.
    fn made_here(name: &str) -> Person {
        tilo_identity::provisioning::create_person(
            &tilo_identity::store::account_identity_dir(&dir().unwrap()),
            &paths(),
            name,
            "",
            IdentityStorage::for_session(),
        )
        .unwrap();
        held().unwrap().expect("the person just made")
    }

    /// The record this account acts as, in the store it reads.
    fn active_here() -> std::path::PathBuf {
        let account = tilo_identity::store::account_identity_dir_from_env().unwrap();
        tilo_identity::store::resolve_active_identity(&account).unwrap()
    }

    /// This computer's device key taken in this process, as its device service holds it while
    /// it runs: the account's root is sealed with that key, so only the process holding it opens
    /// the root. A test has no device service of its own to ask, so it takes the key here.
    fn took_the_device_key() -> tilo_device_identity::persist::DeviceKeyLock {
        let paths = paths();
        tilo_device_identity::persist::load_or_create_device_key(&paths).unwrap();
        tilo_device_identity::persist::take_device_key(&paths).unwrap()
    }

    #[test]
    fn a_person_restored_from_their_recovery_words_is_who_they_were() {
        let mut env = tilo_test_env::ScopedEnv::new();
        let at = |env: &mut tilo_test_env::ScopedEnv, home: &std::path::Path| {
            env.set("HOME", home)
                .set("XDG_CONFIG_HOME", home.join("config"))
                .set("TILO_IDENTITY_ROOT", home.join("system"))
                .set(tilo_identity::store::FILE_SECRETS_ENV, "1");
        };
        let first = tempfile::tempdir().unwrap();
        at(&mut env, first.path());
        let _first_taken = took_the_device_key();
        let ada = made_here("Ada");
        let words = tilo_identity::store::recovery_words(active_here()).unwrap();
        let other = tempfile::tempdir().unwrap();
        at(&mut env, other.path());
        let _other_taken = took_the_device_key();
        made_here("Bea");
        let bea_words = tilo_identity::store::recovery_words(active_here()).unwrap();

        // A computer account with nothing of Tilo on it: the words make it Ada's again, with a
        // device of its own that her root certified.
        let fresh = tempfile::tempdir().unwrap();
        at(&mut env, fresh.path());
        let _fresh_taken = took_the_device_key();
        assert!(!holds_root());
        let restored = restore(&format!("  {}\n", words.as_str())).unwrap();
        assert_eq!(restored.public_key(), ada.public_key(), "the same person");
        assert_eq!(restored.cert.user_public_key, ada.public_key());
        tilo_user_identity::verify_device_cert(&restored.cert).unwrap();
        assert_ne!(
            restored.cert.device_public_key, ada.cert.device_public_key,
            "this computer is a device of its own"
        );
        let profile = tilo_identity::store::identity_for_workspace("any")
            .unwrap()
            .expect("the session's registry names her");
        assert_eq!(profile.user_public_key, ada.public_key());

        // Her words again keep her, on the same device; someone else's are refused.
        let again = restore(&words).unwrap();
        assert_eq!(again.public_key(), ada.public_key());
        assert_eq!(
            again.cert.device_public_key,
            restored.cert.device_public_key
        );
        let refused = restore(&bea_words).err().expect("another person's words");
        assert!(
            refused.to_string().contains("another Tilo identity"),
            "{refused:#}"
        );
        assert_eq!(held().unwrap().unwrap().public_key(), ada.public_key());
        let wrong = restore("abandon ability able").err().expect("three words");
        assert!(wrong.to_string().contains("24 words"), "{wrong:#}");
    }

    /// A daemon at `path` that records every line it is sent, answers a `who` with `who`, and
    /// refuses anything else: a call a program in a shell must not make is a line it answers no
    /// to.
    #[cfg(unix)]
    fn answering(path: &Path, who: serde_json::Value, asked: &Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead as _, Write as _};

        let listener = std::os::unix::net::UnixListener::bind(path).unwrap();
        let asked = Arc::clone(asked);
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if !reader.read_line(&mut line).is_ok_and(|read| read > 0) {
                        break;
                    }
                    let asking_who = line.contains("account#who");
                    asked.lock().unwrap().push(line);
                    let answer = if asking_who {
                        who.clone()
                    } else {
                        serde_json::json!({"error": "the daemon refuses a founding here"})
                    };
                    let _ = writeln!(stream, "{answer}");
                }
            }
        });
    }

    /// The environment of a test whose terminal names both of its daemon's endpoints, as the
    /// shell runtime does: the shell's for the program's workspace calls, the daemon's own at
    /// `own` for who its account is. The daemon's own endpoint is answered; the shell's is not,
    /// and a call that goes there instead is refused by the connection itself.
    #[cfg(unix)]
    fn in_a_terminal(env: &mut tilo_test_env::ScopedEnv, dir: &Path) -> std::path::PathBuf {
        let own = dir.join("own.sock");
        env.set("TILO_DAEMON_NATIVE", dir.join("shell.sock"))
            .set("TILO_DAEMON_OWN", &own);
        own
    }

    #[cfg(unix)]
    fn a_fresh_computer(env: &mut tilo_test_env::ScopedEnv, dir: &Path) {
        std::fs::create_dir_all(dir.join("run")).unwrap();
        env.set("HOME", dir)
            .set("XDG_CONFIG_HOME", dir.join("config"))
            .set("XDG_STATE_HOME", dir.join("state"))
            .set("TILO_IDENTITY_ROOT", dir.join("system"))
            .set("XDG_RUNTIME_DIR", dir.join("run"))
            .set(tilo_identity::store::FILE_SECRETS_ENV, "1")
            .remove("TILO_RUNTIME_PROFILE");
    }

    /// `tilo login --server` in a terminal, on a computer that holds its person's root but whose
    /// daemon names no person: the daemon is waited for ready at its own endpoint, which founds
    /// nobody there.
    #[cfg(unix)]
    #[test]
    fn a_server_login_in_a_terminal_founds_nobody() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        a_fresh_computer(&mut env, dir.path());
        let _taken = took_the_device_key();
        made_here("Ada");
        let own = in_a_terminal(&mut env, dir.path());
        let asked = Arc::new(Mutex::new(Vec::new()));
        answering(
            &own,
            serde_json::json!({
                "device": hex::encode([7_u8; 32]),
                "claimed": false,
                "person": null,
            }),
            &asked,
        );
        crate::login::login_at_server("https://eu1.tilo.example")
            .expect_err("no server answers here");
        assert!(
            !asked
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("devices#found")),
            "a server login in a terminal founds nobody"
        );
    }

    /// `tilo login --server` outside a terminal, on a computer that holds its person's root but
    /// whose daemon names no person: the daemon is waited for ready and founds this computer's
    /// person, as this computer's first command always has.
    #[cfg(unix)]
    #[test]
    fn a_server_login_outside_a_terminal_founds_the_person() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        a_fresh_computer(&mut env, dir.path());
        let _taken = took_the_device_key();
        made_here("Ada");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let native = tilo_api::daemon::this_computer().unwrap().native();
        answering(
            &native,
            serde_json::json!({
                "device": hex::encode([7_u8; 32]),
                "claimed": false,
                "person": null,
            }),
            &asked,
        );
        crate::login::login_at_server("https://eu1.tilo.example")
            .expect_err("no server answers here");
        assert!(
            asked
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("devices#found")),
            "a server login outside a terminal founds this computer's person"
        );
    }

    /// What a program in a terminal is told when it asks to set up a person: where the account's
    /// identity is, never the shell endpoint's machinery.
    #[cfg(unix)]
    const FOUNDING_IN_A_TERMINAL: &str = "This account joined with a ticket from one of your \
        devices, and its Tilo identity is on that device. A program in a terminal can't set up \
        another one here.";

    /// `tilo login --new-identity` in a terminal founds nobody: the account a session runs for
    /// without an identity of its own joined with a ticket, and the command says where its
    /// identity is.
    #[cfg(unix)]
    #[test]
    fn a_founding_in_a_terminal_says_where_the_identity_is() {
        assert_eq!(founding_in_a_terminal(&[]), FOUNDING_IN_A_TERMINAL);
    }

    /// A founding that issues first tickets is refused in a terminal in the same words: asking
    /// for tickets says nothing about where the account's identity is.
    #[cfg(unix)]
    #[test]
    fn a_founding_that_issues_tickets_in_a_terminal_says_the_same() {
        assert_eq!(
            founding_in_a_terminal(&[tilo_api::daemon::TicketKind::Server]),
            FOUNDING_IN_A_TERMINAL
        );
    }

    /// Asks `tilo login --new-identity` with `tickets` in a terminal on a fresh computer: what it
    /// is refused, after checking no founding was asked.
    #[cfg(unix)]
    fn founding_in_a_terminal(tickets: &[tilo_api::daemon::TicketKind]) -> String {
        let dir = tempfile::tempdir().unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        a_fresh_computer(&mut env, dir.path());
        let own = in_a_terminal(&mut env, dir.path());
        let asked = Arc::new(Mutex::new(Vec::new()));
        answering(
            &own,
            serde_json::json!({
                "device": hex::encode([7_u8; 32]),
                "claimed": false,
                "person": null,
            }),
            &asked,
        );
        let refused = new_identity(None, false, tickets).expect_err("a terminal founds no person");
        assert!(
            !asked
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.contains("devices#found")),
            "a terminal asks no founding"
        );
        refused.to_string()
    }
}
