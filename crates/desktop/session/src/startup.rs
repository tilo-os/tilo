//! What the session settles about this device's identity before it opens a display: whether the
//! identity the machine already holds verifies, whether its owner must unlock or restore it first,
//! and whether the clock reads far enough for the certificate the device carries.
//! Nothing here replaces an identity. A record whose chain does not verify opens trusted recovery,
//! where only the person can unlock the store holding the key or bring the identity back from
//! another of their devices; a certificate the clock reads as not yet valid opens the wait for the
//! clock ([`BeforeShell::WaitForClock`]), because the identity itself is intact and waiting is all
//! that is asked of it. Anything else that fails (a store that cannot be read, a permission this
//! account does not have) stops the session instead of guessing, so a machine whose person cannot
//! be established never reaches a desktop under an identity that is not theirs.
//! A verified identity is also kept alive: this device's expiring certificates are renewed in the
//! background for as long as the session runs.
//! The headless identity commands run here as well: they settle the same identity in a login that starts
//! no display, which is how an installer and a test provision and verify one.

use std::path::{Path, PathBuf};

use tilo_device_identity::IdentityPaths;
use tilo_onboarding_session::ceremony::Ceremony;
use tilo_onboarding_session::firstboot;
use tilo_onboarding_session::identity::IdentityProblem;
use tilo_onboarding_session::identity_provisioning::{
    IDENTITY_RECOVERY_ENV, is_secret_service_unavailable, needs_first_run_flow,
};
use tilo_user_identity::CertificateClockError;

use crate::clock_wait::ClockWait;
use crate::setup::BeforeShell;

/// How many times startup asks for the identity's key before giving up on the Secret Service: a
/// login starts the keyring daemon and this session at the same moment, so the first asks come
/// before it answers.
const SECRET_SERVICE_ATTEMPTS: usize = 8;

/// How long to wait before asking again.
const SECRET_SERVICE_RETRY: std::time::Duration = std::time::Duration::from_millis(250);

/// What this device's identity admits before a display opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    /// The shell opens: the identity the device holds verifies, or it holds none yet and setup asks
    /// its person for one before the shell is used.
    Shell,
    /// The account signed in with no identity of its own, and this computer's daemon has yet to
    /// answer who it is to the account: what opens is the wait for it
    /// ([`BeforeShell::Starting`]), which takes the account's person up once it answers and then
    /// opens the shell, or says why it could not.
    Starting {
        /// The directory the person is taken up into.
        identity_dir: PathBuf,
    },
    /// The record is intact but the certificate it carries is outside its validity at the clock's
    /// reading. The shell waits for the clock: what opens is the wait [`BeforeShell::WaitForClock`],
    /// and the shell takes its place once the clock admits the certificate.
    WaitForClock {
        /// The directory the identity this device holds lives in, which the wait verifies again.
        identity_dir: PathBuf,
        /// What the clock read and what the certificate needs instead.
        refusal: CertificateClockError,
    },
    /// The record is here but its chain does not verify. Its owner unlocks what holds its key or
    /// restores the identity; trusted recovery opens in place of the shell.
    Recovery(IdentityProblem),
    /// Nothing proved the stored identity invalid, so the session stops rather than start a shell
    /// under an identity nobody could check.
    Refused(String),
    /// The account signed in with no identity, and this computer's daemon, which starts every
    /// login's person, made none for it, as the words say: setup has nothing behind it, so what
    /// opens is [`BeforeShell::NotStarted`] with them.
    NotStarted(String),
}

/// What a verification that did not pass calls for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The identity is intact and its certificate is outside its validity at the clock's reading:
    /// the shell waits for the clock, and offers neither recovery nor a replacement.
    WaitForClock(CertificateClockError),
    /// The record is here but does not verify: its owner unlocks or restores it. Never a reason to
    /// make a second identity.
    Recovery(IdentityProblem),
    /// The error proves nothing about the identity (a store or permission failure, a keyring that
    /// never came up): stop.
    Refused,
}

/// The headless identity command a `tilo-session` command line asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// `--provision-identity` : establish the machine's identity, then stop.
    Provision,
    /// `--verify-collaboration-identity` : prove the identity this device holds verifies, then
    /// stop.
    Verify,
}

/// What the identity flags among `args` (the program's arguments, without the
/// program) ask for, and `None` for a command line that starts a session.
///
/// # Errors
/// Conflicting identity commands.
pub fn command(args: &[String]) -> Result<Option<Command>, String> {
    let asked = |flag: &str| args.iter().any(|arg| arg == flag);
    match (
        asked("--provision-identity"),
        asked("--verify-collaboration-identity"),
    ) {
        (true, true) => Err(
            "--provision-identity and --verify-collaboration-identity are mutually exclusive"
                .to_owned(),
        ),
        (true, false) => Ok(Some(Command::Provision)),
        (false, true) => Ok(Some(Command::Verify)),
        (false, false) => Ok(None),
    }
}

/// Carry out `command` , which opens no display: what it prints and the code the process stops with
/// are its whole answer.
pub fn run(command: Command) -> std::process::ExitCode {
    use std::process::ExitCode;
    let identity_path = match tilo_identity::store::active_identity_path() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("identity verification failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(identity_dir) = identity_path.parent() else {
        eprintln!("identity verification failed: primary identity has no parent directory");
        return ExitCode::FAILURE;
    };
    let paths = firstboot::collaboration_identity_paths();
    match command {
        Command::Verify => verify_only(identity_dir, &paths),
        Command::Provision => provision(&identity_path, identity_dir, &paths),
    }
}

/// Prove the identity this device holds verifies, as a release check runs it on an installed
/// machine.
fn verify_only(identity_dir: &Path, paths: &IdentityPaths) -> std::process::ExitCode {
    use std::process::ExitCode;
    match firstboot::verify_collaboration_identity(identity_dir, paths, tilo_clock::unix_now_ns()) {
        Ok(()) => {
            println!("Tilo collaboration identity verified");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("identity verification failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Establish the machine's identity, or prove the one it holds verifies. An identity already here
/// is never replaced: this repairs a missing or damaged chain, it does not mint a second person
/// onto a used machine.
fn provision(
    identity_path: &Path,
    identity_dir: &Path,
    paths: &IdentityPaths,
) -> std::process::ExitCode {
    use std::process::ExitCode;
    if needs_first_run_flow(identity_path) {
        // This computer's daemon makes the person, as every person is made, and keeps their root.
        return match tilo_onboarding_session::identity::found_by_daemon(identity_dir) {
            Ok(_) => {
                println!("Tilo collaboration identity is provisioned");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("could not provision collaboration identity: {error}");
                ExitCode::FAILURE
            }
        };
    }
    match verify(identity_dir, paths) {
        Ok(()) => {
            println!("Tilo collaboration identity is provisioned");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("could not provision collaboration identity: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What this device's identity admits now, settling the setup a verified
/// identity leaves behind.
///
/// Trusted recovery and a certificate the clock refuses both leave the
/// process running: what opens in place of the shell is the session's own,
/// once this returns.
///
/// `after_a_link` is a session that holds a sign-in's founding link and asks its person's link
/// next: the person must be made before that ask, which waits for their services, so the account
/// settles here and now. Any other session takes the person up in front of the desktop instead
/// ([`Identity::Starting`]), where a daemon that starts slowly is waited for with a screen rather
/// than a blank display.
#[must_use]
pub fn identity(after_a_link: bool) -> Identity {
    // A device enrolled without the person's root (a node's session, certified when its node was
    // installed) takes up the identity it holds before the store below is asked what is here, so
    // this login reads the person's record rather than the absence setup would take as a first use.
    if let Err(error) = tilo_onboarding_session::identity_provisioning::complete_enrolled_device() {
        tracing::warn!(%error, "the enrolled device could not take up its identity");
    }
    // An image the person wrote as one of their devices carries a one-use ticket: its first boot
    // redeems it here, before setup would ask for an identity, with nothing typed.
    if tilo_identity::store::active_identity_path().is_err()
        && let Ok(identity_dir) = tilo_identity::store::account_identity_dir_from_env()
    {
        match tilo_onboarding_session::nearby::redeem_staged_ticket(
            &identity_dir,
            &firstboot::collaboration_identity_paths(),
        ) {
            Ok(true) => tracing::info!("this computer joined the person's devices from its image"),
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "the ticket this image carried was not redeemed"),
        }
    }
    let identity_path = match tilo_identity::store::active_identity_path() {
        Ok(path) => path,
        Err(error) => return Identity::Refused(format!("no identity store: {error}")),
    };
    if needs_first_run_flow(&identity_path) {
        // An account signed in on this computer with no identity of its own makes one here, the
        // one way a person is made: the daemon founds them and keeps their root, and this
        // account takes up their public record. It then certifies the key the daemon made it,
        // as a person whose identity another device of theirs holds does. A daemon that answers
        // nothing has none to wait for, and the setup the device still needs opens.
        let Some(identity_dir) = identity_path.parent() else {
            return Identity::Shell;
        };
        if after_a_link {
            if let Err(why) = found_here(identity_dir)
                && stands_in_place_of_the_shell()
            {
                return Identity::NotStarted(why);
            }
            return Identity::Shell;
        }
        if tilo_api::daemon::this_computer().is_err() {
            return Identity::Shell;
        }
        return Identity::Starting {
            identity_dir: identity_dir.to_path_buf(),
        };
    }
    let Some(identity_dir) = identity_path.parent() else {
        return Identity::Refused("primary identity has no parent directory".to_owned());
    };
    match verify_now(identity_dir) {
        Ok(()) => {
            settle(identity_dir);
            certify_this_computers_key(&identity_path);
            Identity::Shell
        }
        Err(error) => match failure(&error) {
            Failure::Recovery(problem) => {
                tracing::warn!(
                    %error,
                    problem = problem.as_str(),
                    "existing Tilo identity needs recovery; opening trusted recovery"
                );
                open_recovery(Some(problem));
                Identity::Recovery(problem)
            }
            Failure::WaitForClock(refusal) => {
                tracing::warn!(
                    %error,
                    valid_from_ns = refusal.valid_from_ns,
                    clock_ns = refusal.clock_ns,
                    "this device's certificate is outside its validity at the clock's \
                     reading; the shell waits for the clock"
                );
                Identity::WaitForClock {
                    identity_dir: identity_dir.to_path_buf(),
                    refusal,
                }
            }
            Failure::Refused => Identity::Refused(error.to_string()),
        },
    }
}

/// Settle what [`Identity::Starting`] waits for, here and now: a session that shows no layer to
/// wait on — one in a workspace's VM, started for its window — takes the person up before its
/// shell opens, as every session did before the wait had a screen. What is not a wait is returned
/// as it is.
#[must_use]
pub fn settle_before_the_shell(identity: &Identity) -> Identity {
    let Identity::Starting { identity_dir } = identity else {
        return identity.clone();
    };
    match found_here(identity_dir) {
        Ok(_) => Identity::Shell,
        Err(why) if stands_in_place_of_the_shell() => Identity::NotStarted(why),
        // `found_here` said what failed; this session shows no layer to say it in, so it goes on
        // with the setup the device still needs, as it did before the wait had a screen.
        Err(why) => {
            tracing::warn!(%why, "this account's person is not taken up here");
            Identity::Shell
        }
    }
}

/// Whether a failure to take this account's person up stands in place of the shell: the system
/// unit starts every login's shell, so a login it did not start keeps nothing and says why. A
/// daemon of the account's own leaves the session with the setup the device still needs instead.
pub(crate) fn stands_in_place_of_the_shell() -> bool {
    tilo_api::daemon::this_computer().is_ok_and(|place| place.system())
}

/// What this session shows before its shell is used, given what `identity` settled: the wait for the
/// clock or for the daemon to answer who this account is, the setup this device still needs, or
/// nothing and the shell opens.
///
/// `first_use` is a sign-in that held a founding link: the person was made or joined as this
/// session started, so first use on this computer has not finished, whatever an identity record
/// says.
#[must_use]
pub fn before_shell(
    identity: &Identity,
    host_desktop: bool,
    first_use: bool,
) -> Option<BeforeShell> {
    match identity {
        Identity::WaitForClock {
            identity_dir,
            refusal,
        } => Some(BeforeShell::WaitForClock(ClockWait::new(
            identity_dir.clone(),
            host_desktop,
            refusal.clone(),
        ))),
        Identity::Starting { identity_dir } => Some(BeforeShell::Starting(
            crate::starting::StartingWait::new(identity_dir.clone(), host_desktop),
        )),
        Identity::NotStarted(why) => Some(BeforeShell::NotStarted {
            why: Some(why.clone()),
        }),
        Identity::Shell | Identity::Recovery(_) | Identity::Refused(_) => {
            setup_due_now(host_desktop, first_use).map(|view| BeforeShell::Ceremony(Box::new(view)))
        }
    }
}

/// The setup this device still needs once its identity verifies: the first use when it has no
/// identity yet, the first use of `first_use`, a person the sign-in just made or joined here,
/// setup it started and did not finish, the recovery of its identity when startup found it
/// unusable; `None` when there is nothing left to set up.
#[must_use]
pub(crate) fn setup_due_now(host_desktop: bool, first_use: bool) -> Option<Ceremony> {
    use crate::firstboot::setup_due;
    let identity_path = match tilo_identity::store::active_identity_path() {
        Ok(path) => path,
        Err(error) => {
            tracing::warn!(%error, "no identity record to set up");
            return None;
        }
    };
    let recovery = std::env::var_os(IDENTITY_RECOVERY_ENV).is_some();
    let identity_dir = identity_path.parent()?.to_path_buf();
    if !(first_use || setup_due(needs_first_run_flow(&identity_path), recovery)) {
        return None;
    }
    Some(match (host_desktop, recovery) {
        // A computer Tilo now runs on whole may keep the system it ran before on a disk: the
        // hand-off offers to bring the person's things over from it.
        (false, false) => {
            let ceremony = Ceremony::new(identity_dir)
                .with_old_system(tilo_migrate::old_system::on_this_computer().map(str::to_owned));
            if first_use {
                ceremony.after_sign_in()
            } else {
                ceremony
            }
        }
        (false, true) => Ceremony::new_for_recovery(identity_dir),
        (true, false) if first_use => Ceremony::new_for_host_desktop(identity_dir).after_sign_in(),
        (true, false) => Ceremony::new_for_host_desktop(identity_dir),
        (true, true) => Ceremony::new_for_host_desktop_recovery(identity_dir),
    })
}

/// The identity backup a desktop already in use opens: the export, the file it is written to and
/// the proof it opens that first use offers, over the desktop rather than in front of it.
///
/// # Errors
/// This computer keeps no identity of its own to back up, or it cannot say whether it does.
pub fn portable_backup(host_desktop: bool) -> Result<Ceremony, String> {
    let record = tilo_identity::store::active_identity_path().map_err(|error| error.to_string())?;
    let identity_dir = record
        .parent()
        .ok_or_else(|| "the identity record has no directory".to_owned())?
        .to_path_buf();
    if host_desktop {
        Ceremony::portable_backup_for_host_desktop(identity_dir)
    } else {
        Ceremony::portable_backup(identity_dir)
    }
}

/// How startup handles a verification that did not pass.
/// The clock's reading is asked first because a refusal for it alone is reported as
/// [`std::io::ErrorKind::InvalidData`] too, and it is the one failure that leaves the identity
/// intact. A chain that does not verify is the person's to unlock or restore. Everything else — a
/// store or permission failure, a keyring that never came up — proves nothing about the stored
/// identity and is not readable as permission to replace it, so the session stops and the login is
/// tried again rather than open a shell nobody could establish.
#[must_use]
pub fn failure(error: &std::io::Error) -> Failure {
    if let Some(refusal) = CertificateClockError::in_io(error) {
        return Failure::WaitForClock(refusal.clone());
    }
    if error.kind() == std::io::ErrorKind::InvalidData {
        return Failure::Recovery(
            IdentityProblem::of(error).unwrap_or(IdentityProblem::ChainInvalid),
        );
    }
    Failure::Refused
}

/// Verify the identity this device already holds, asking again while the Secret Service comes up.
fn verify(identity_dir: &Path, paths: &IdentityPaths) -> std::io::Result<()> {
    let mut attempt = 1;
    loop {
        match firstboot::verify_existing_collaboration_identity(identity_dir, paths) {
            Err(error)
                if is_secret_service_unavailable(&error) && attempt < SECRET_SERVICE_ATTEMPTS =>
            {
                tracing::info!(
                    attempt,
                    max_attempts = SECRET_SERVICE_ATTEMPTS,
                    "Secret Service is not ready; retrying existing identity verification"
                );
                std::thread::sleep(SECRET_SERVICE_RETRY);
                attempt = attempt.saturating_add(1);
            }
            result => return result,
        }
    }
}

/// Certify the key this computer's daemon made for this account when another person than the
/// device's signed in on it, with the identity at `identity_path`: the account acts as that key
/// from then on. An identity this account holds the root of signs the certificate itself; one it
/// holds the public record of makes the daemon sign it with the root kept here for the account.
/// The device's own person has no key to certify; a daemon that is not running, or refuses,
/// leaves the account served the device's own actions, and is logged.
fn certify_this_computers_key(identity_path: &Path) {
    // A root sealed with the device key opens only in the daemon, which then signs with it.
    let held = tilo_identity::store::load_from_path(identity_path.to_path_buf())
        .ok()
        .filter(tilo_identity::store::SigningIdentity::is_single_device);
    let certified = match held {
        Some(signer) => tilo_api::daemon::who::certify_my_key(&signer),
        // The root stays with the daemon: this account holds only its public record.
        None => tilo_api::daemon::who::certify_here(),
    };
    match certified {
        Ok(true) => tracing::info!("this account acts on this computer as its own certified key"),
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(%error, "this account's key on this computer is not certified");
        }
    }
}

/// Make this account's person here when it signed in with none: the daemon founds them, the one
/// way a person is made, and this account takes up their public record; then the key the daemon
/// made it is certified with the root the daemon keeps for the account. A person the daemon
/// founded for the account already (asked by another of its programs before this session
/// started) is taken up the same way: the daemon, not this account's store, says whether the
/// person exists. An account that signed in as a person whose identity another device of theirs
/// holds makes none. A sign-in that makes the account the computer's own person while its person
/// is founded here takes the person up too, and leaves no key of the account's to certify.
///
/// The session after a login that made no identity reads and writes nothing of a person's, so
/// that is logged as the error it is (a session logs errors alone unless asked for more), and
/// answered as the words the screen in front of it shows.
///
/// Answers whether this login took up a person now, which is what makes first use due for them:
/// an account whose person another of their programs took up first is answered `false`.
pub(crate) fn found_here(identity_dir: &Path) -> Result<bool, String> {
    let failed = match found_and_certify(identity_dir) {
        Ok(true) => {
            tracing::info!("this account made its Tilo identity on this computer");
            return Ok(true);
        }
        // A person another device of theirs certifies this account for is on the way; an
        // account the daemon names no person at all is left with none.
        Ok(false)
            if tilo_api::daemon::who::who()
                .is_ok_and(|who| who.person.is_none() && who.certify_person.is_none()) =>
        {
            "this computer's daemon has no person for this account and lets it make none".to_owned()
        }
        Ok(false) => return Ok(false),
        Err(error) => error,
    };
    tracing::error!(error = %failed, "this account's identity was not made on this computer");
    Err(failed)
}

/// [`found_here`], answering whether an identity was made and its key certified, and why not.
pub(crate) fn found_and_certify(identity_dir: &Path) -> Result<bool, String> {
    let mut who = tilo_api::daemon::who::who()?;
    let founds = who.founding;
    if founds {
        // The answer read before the founding names no person: the daemon names the one it made
        // once its part serves them.
        who = tilo_api::daemon::who::found(&tilo_api::daemon::Founding::default())?;
    }
    let Some(person) = who.certify_person.or(who.person) else {
        return if founds {
            Err("this computer's daemon made this account no person".to_owned())
        } else {
            Ok(false)
        };
    };
    let taken = tilo_identity::provisioning::take_up_certified_person(
        identity_dir,
        &firstboot::collaboration_identity_paths(),
        person,
        tilo_clock::unix_now_ns(),
        &tilo_identity::provisioning::login_account_display_name(),
    )
    .map_err(|error| error.to_string())?;
    match (taken, founds) {
        (true, _) => {}
        // A person another device of theirs certified this one for, with no certificate here
        // naming them yet: nothing is this account's to take up.
        (false, false) => return Ok(false),
        (false, true) => {
            return Err("this computer's daemon certified no person for this account".to_owned());
        }
    }
    // The device's own person acts as the device itself: the daemon made this account no key of
    // its own, and there is nothing to certify.
    if who.certify_person.is_none() {
        record_setup_backup();
        return Ok(true);
    }
    // The account a person's own daemon runs as holds the root it just made, and certifies its
    // key itself; another account's session holds the public record, and the daemon signs with
    // the root it keeps for that account.
    let held = tilo_identity::store::resolve_active_identity(identity_dir)
        .and_then(|path| tilo_identity::store::load_from_path(path).ok())
        .filter(tilo_identity::store::SigningIdentity::is_single_device);
    match held {
        Some(signer) => {
            tilo_api::daemon::who::certify_my_key(&signer)?;
        }
        None => {
            if let Err(refused) = tilo_api::daemon::who::certify_here() {
                // The same sign-in may land between the two answers: the account acts as the
                // computer's person then, and no key of its own was left uncertified.
                let serves_the_person = tilo_api::daemon::who::who()
                    .is_ok_and(|who| who.certify_person.is_none() && who.person == Some(person));
                if !serves_the_person {
                    return Err(refused);
                }
            }
        }
    }
    record_setup_backup();
    Ok(true)
}

/// Keep that this device's setup stopped at the backup step: the person made here still has
/// their recovery key written down and goes through the tour, as a computer set up through setup
/// does.
fn record_setup_backup() {
    if let Err(error) = tilo_onboarding_session::ceremony::record_backup_step() {
        tracing::warn!(%error, "this device's setup step was not kept");
    }
}

/// Verify the identity `identity_dir` holds at the clock's reading now.
///
/// # Errors
/// What verification answered: a clock refusal, a chain that does not
/// verify, or a store this account cannot read.
pub(crate) fn verify_now(identity_dir: &Path) -> std::io::Result<()> {
    verify(identity_dir, &firstboot::collaboration_identity_paths())
}

/// What a verified identity leaves behind: this device's expiring certificates
/// renewed on a thread of its own for as long as the session runs, so nobody
/// has to remember to do it.
pub(crate) fn settle(identity_dir: &Path) {
    firstboot::keep_device_certificates_renewed(identity_dir);
    // A certificate that ran out while this device slept is renewed here,
    // at the start of the session, before anything presents it: a join, an
    // enrollment, a host asked to share a workspace. A renewal that fails
    // is tried again by the loop, and by the join that needs it.
    if let Err(error) = firstboot::renew_due_device_certificates() {
        tracing::warn!(
            target: tilo_startup_metrics::JOIN_FLOW_TARGET,
            %error,
            "renewal: this session starts with a certificate due and could not renew it yet"
        );
    }
}

/// Point setup at trusted recovery for `problem` , which this session's view reads from its own
/// environment.
#[allow(
    clippy::disallowed_methods,
    reason = "the marker is how the session's own setup learns which recovery to open, and it is set before any thread that reads the environment is started"
)]
fn open_recovery(problem: Option<IdentityProblem>) {
    // SAFETY: called before the session starts any thread of its own; the
    // walk to this point reads the identity on this thread only, and the
    // markers only select a stricter setup surface and the step it offers
    // first.
    unsafe {
        std::env::set_var(IDENTITY_RECOVERY_ENV, "1");
        if let Some(problem) = problem {
            std::env::set_var(IdentityProblem::RECOVERY_ENV, problem.as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sign-in makes this account's person before the session installs the person's settings,
    /// so the step startup records to say first use has not finished is kept in the profile's
    /// file alone. The sign-in itself makes first use due; a person who finished it is not asked
    /// again, and one whose setup stopped at a step is reopened there.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_person_a_sign_in_made_gets_first_use_and_a_finished_one_does_not() {
        use std::sync::Arc;
        use std::time::{Duration, SystemTime};

        use settings_store::outside::{self, Outside};

        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("config");
        let system = root.path().join("system");
        let runtime = root.path().join("run");
        let profile = root.path().join("profile");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&runtime).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", &home)
            .set("XDG_CONFIG_HOME", &config)
            .set("XDG_STATE_HOME", home.join(".local/state"))
            .set("XDG_RUNTIME_DIR", &runtime)
            .set("TILO_IDENTITY_ROOT", &system)
            .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
            .set(tilo_machine::DAEMON_PROFILE_VAR, &profile)
            .remove(tilo_machine::DAEMON_NATIVE_VAR)
            .remove(tilo_machine::DAEMON_OWN_VAR);
        // This account signed in with an identity made here, and setup has not run: the record
        // is there, and nothing says setup stopped at a step.
        let identity_path = tilo_identity::store::active_identity_path().unwrap();
        std::fs::create_dir_all(identity_path.parent().unwrap()).unwrap();
        let record = tilo_identity::store::IdentityRecord::from_root(
            &ed25519_dalek::SigningKey::from_bytes(&[7; 32]),
            "Person",
            [40, 90, 160],
            SystemTime::UNIX_EPOCH + Duration::from_secs(1),
        );
        tilo_files::native::atomic::write_with_mode(
            &identity_path,
            &record.to_json_bytes().unwrap(),
            0o600,
        )
        .unwrap();
        // The device's key, taken here as this computer's daemon takes it: the step setup keeps
        // is named by its public half.
        let paths = firstboot::collaboration_identity_paths();
        let device = tilo_device_identity::persist::adopt_device_key(&paths, &[5; 32]).unwrap();
        let _taken = tilo_device_identity::persist::take_device_key(&paths).unwrap();
        // Before the session installs its settings, the profile's file is the one source there
        // is; it is where this login records the step.
        let _scope = settings_store::scoped_source(Some(Arc::new(Outside::at(
            settings_store::outside::path(),
            Box::new(outside::set_on_this_device),
        ))
            as Arc<dyn settings_store::SettingsSource>));
        assert!(
            !tilo_onboarding_session::ceremony::setup_unfinished(),
            "an identity with no setup under way reads as set up"
        );
        assert!(
            setup_due_now(false, false).is_none(),
            "an identity alone asks nothing of a person who has not signed in anew"
        );
        assert!(
            setup_due_now(false, true).is_some(),
            "the person the sign-in just took up gets first use"
        );

        tilo_onboarding_session::ceremony::record_backup_step()
            .expect("the backup step is kept for a person just taken up");
        assert!(
            tilo_onboarding_session::ceremony::setup_unfinished(),
            "the step this login recorded is read back"
        );
        // The workspace accepted the write before the power went away. Nothing remains
        // in the offline queue when the next session checks setup, before attaching.
        {
            let synced = crate::SessionSettings::initial_settings();
            synced.attach(settings_sections::in_memory::Workspaces::new());
            synced.flush_kept();
        }
        let restarted = crate::SessionSettings::initial_settings();
        let _login = settings_store::scoped_source(Some(restarted));
        assert!(
            setup_due_now(false, false).is_some(),
            "a restart in the middle of setup opens it again"
        );

        // Onboarding reached its end: this device's step is removed, as finishing does.
        settings_store::update_section_by(
            tilo_onboarding_session::ceremony::PROGRESS_SECTION,
            serde_json::Map::from_iter([(
                hex::encode(device.verifying_key().to_bytes()),
                serde_json::Value::Null,
            )]),
            &settings_store::ChangeOrigin::default(),
        )
        .expect("the finished step is cleared");
        assert!(
            !tilo_onboarding_session::ceremony::setup_unfinished(),
            "a finished setup has no step"
        );
        assert!(
            setup_due_now(false, false).is_none(),
            "a person who finished first use is not asked again"
        );
    }

    /// A sign-in by the machine's daemon may make this account the computer's person between the
    /// answer that names the key it waits for and the certification: the daemon then has no key
    /// of the account's left to certify, and serves it as that person. The refusal must not leave
    /// the login showing that Tilo did not start while the account acts as the person already.
    #[cfg(target_os = "linux")]
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one daemon's answers, the founding they answer, and what the session asks, read top to bottom"
    )]
    fn a_sign_in_that_made_the_account_the_person_midway_is_no_failure() {
        use std::io::{BufRead as _, Write as _};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        use serde_json::json;

        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config = root.path().join("config");
        let system = root.path().join("system");
        let runtime = root.path().join("run");
        let profile = root.path().join("profile");
        for dir in [&home, &config, &system, &runtime, &profile] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", &home)
            .set("XDG_CONFIG_HOME", &config)
            .set("XDG_STATE_HOME", home.join(".local/state"))
            .set("XDG_RUNTIME_DIR", &runtime)
            .set("TILO_IDENTITY_ROOT", &system)
            .set(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
            .set(tilo_machine::DAEMON_PROFILE_VAR, &profile)
            .remove(tilo_machine::DAEMON_NATIVE_VAR)
            .remove(tilo_machine::DAEMON_OWN_VAR);
        tilo_identity::sources::test_trust::install();
        // This computer enrolled the person, and the account holds no identity of its own yet.
        let paths = firstboot::collaboration_identity_paths();
        let identity_dir = tilo_identity::store::account_identity_dir(&profile.join("identity"));
        let _taken = tilo_identity::provisioning::provisioned_as_its_daemon(
            &identity_dir,
            &paths,
            tilo_identity::provisioning::IdentityStorage::Files,
        )
        .expect("this computer's identity");
        let cert = tilo_device_identity::persist::read_owner_cert(&paths)
            .expect("this device's certificate")
            .expect("the owner's certificate");
        let person = cert.user_public_key;
        let device = cert.device_public_key;
        std::fs::remove_dir_all(&identity_dir).expect("the account's identity is not made yet");
        // The daemon's answers, one connection each: the key it waits for the account to certify
        // (both the founding's answer and the certification's own question), the refusal a
        // sign-in that made the account the person leaves, and then the account served as that
        // person.
        let socket = tilo_api::daemon::this_computer()
            .expect("the daemon's place")
            .native();
        if let Some(directory) = socket.parent() {
            std::fs::create_dir_all(directory).expect("the daemon's socket directory");
        }
        let listener =
            std::os::unix::net::UnixListener::bind(&socket).expect("the daemon's socket");
        let waiting = json!({
            "device": hex::encode(device), "claimed": true,
            "certify": {"person": hex::encode(person), "key": hex::encode([9_u8; 32])},
        });
        let answers = [
            waiting.clone(),
            waiting,
            json!({"device": hex::encode(device),
                   "error": "this account is to certify no key on this computer"}),
            json!({"device": hex::encode(device), "claimed": true, "person": hex::encode(person),
                   "holds_root": true}),
        ];
        let asked = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let answering = {
            let asked = Arc::clone(&asked);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                listener.set_nonblocking(true).expect("a socket looked at");
                let mut given = 0;
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream.set_nonblocking(false).expect("a socket answered");
                            let mut request = String::new();
                            std::io::BufReader::new(stream.try_clone().expect("its reading half"))
                                .read_line(&mut request)
                                .expect("the daemon reads the request");
                            asked.lock().unwrap().push(request.trim().to_owned());
                            let answer = answers.get(given).cloned().unwrap_or_else(
                                || json!({"device": hex::encode(device), "error": "asked more than who"}),
                            );
                            given += 1;
                            writeln!(stream, "{answer}").expect("the daemon answers");
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => panic!("the daemon's endpoint failed: {error}"),
                    }
                }
            })
        };
        let made = found_and_certify(&identity_dir);
        stop.store(true, Ordering::SeqCst);
        answering.join().expect("the daemon's endpoint");
        assert_eq!(
            made,
            Ok(true),
            "the account acts as the person the sign-in made it"
        );
        let asked = asked.lock().unwrap().clone();
        assert_eq!(
            asked,
            [
                r#"{"native":"account#who"}"#.to_owned(),
                r#"{"native":"account#who"}"#.to_owned(),
                r#"{"native":"seats#certified"}"#.to_owned(),
                r#"{"native":"account#who"}"#.to_owned(),
            ],
            "the certification was not asked of the seats, or the refusal was not checked: {asked:?}"
        );
    }
}
