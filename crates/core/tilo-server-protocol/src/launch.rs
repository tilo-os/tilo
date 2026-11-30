//! Signing what a device attests about a connection program it started, and checking it as the
//! host that decides the program's calls.
//!
//! The device signs a [`LaunchStatement`] with its own key ([`sign_launch_now`]) once its
//! launcher verified the package it runs from. A host takes a call the program makes as the
//! holder through the app only when [`verify_launch`] accepts the statement against what the
//! workspace holds now: the delegation still live, the signing device the holder's, the package
//! the installed release, the entry a file inside it and the interpreter one the image ships.

use collab_types::signer::DeviceSigner;
use tilo_actions::remote::launch_attestation::{
    LaunchStatement, ShippedRuntime, SignedLaunch, entry_stays_inside,
};
use tilo_actions::remote::signed_invocation::MAX_SIGNER_CERT_BYTES;
use tilo_user_identity::{DeviceCert, DeviceCertError, RevocationList, verify_device_cert_at};

/// Why a launch was not attested, or its attestation not accepted. Each says in words what a
/// person reading the refusal of the program's call needs to know.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LaunchError {
    /// The call carries no attestation, where one is required.
    #[error("the program's start is not attested by the computer that started it")]
    Unattested,
    /// The carried certificate does not decode, or is too large.
    #[error("the program's attestation carries a certificate that does not decode")]
    Encoding,
    /// The certificate certifies another key than the one that signed.
    #[error("the program's attestation is signed by another key than its certificate's")]
    SignerMismatch,
    /// The signature does not verify under the signer's key.
    #[error("the program's attestation does not verify")]
    Signature,
    /// The signer's certificate does not verify, or is expired or not yet valid.
    #[error("the certificate of the computer that started the program is not valid: {0}")]
    Certificate(DeviceCertError),
    /// The signer's person revoked its key.
    #[error("the computer that started the program was removed")]
    Revoked,
    /// No live delegation names this holder, app and connection.
    #[error("nobody holds this connection")]
    NotHeld,
    /// The attestation names another workspace or app than the one the call is decided in.
    #[error("the program's attestation is for another app or workspace")]
    OtherApp,
    /// The signing device is not one of the holder's, or reaches not this workspace.
    #[error(
        "the computer that started the program is not one of the person's who holds the connection"
    )]
    NotHolders,
    /// The workspace installed no release of the app.
    #[error("the app is not installed in this workspace any more")]
    Uninstalled,
    /// The package the program ran from is not the release the workspace installed.
    #[error("the program is not the version of the app this workspace installed")]
    Package,
    /// The entry is a path outside the package and the interpreter's bundle, or no file of either.
    #[error("the program runs a file that is not inside its package or its interpreter's bundle")]
    Entry,
    /// The interpreter is none the system image ships.
    #[error("the program runs under an interpreter this system does not ship")]
    Runtime,
    /// The call came on no open line of the program's.
    #[error("the program's line to the computer that started it is closed")]
    LineClosed,
    /// The call came on another line than the one the statement names.
    #[error("the program's attestation is for another line than the one it called on")]
    OtherLine,
    /// The device's signer failed.
    #[error("this computer could not sign the program's start: {0}")]
    Signer(String),
}

/// What the workspace holds now that a launch is checked against.
pub struct Installed<'a> {
    /// The workspace the call is decided in.
    pub workspace: &'a str,
    /// The app the call is made through.
    pub app: &'a str,
    /// The content hash of the release the workspace installed for the app; `None` where it
    /// installed none.
    pub package: Option<[u8; 32]>,
    /// Whether the installed package — or the interpreter `runtime`, where the statement names
    /// one — holds a file at a path: a program an entrypoint's runtime runs is that bundle's own
    /// file, not the package's.
    pub holds: &'a dyn Fn(&str, Option<&ShippedRuntime>) -> bool,
    /// The interpreters the system image ships.
    pub runtimes: &'a [ShippedRuntime],
    /// The live delegation of the app's connection: its holder and the connection it names.
    /// `None` when nobody holds it.
    pub delegation: Option<(&'a str, &'a str)>,
    /// The nonce of the open line the call came on: `None` where it came on none, or the line
    /// closed.
    pub line: Option<[u8; 32]>,
}

/// `statement`, signed by the key `cert` certifies, which `signer` holds and answers at once.
/// The statement's signer is set to that key.
///
/// # Errors
///
/// [`LaunchError::SignerMismatch`] when `signer` holds another key than `cert`'s,
/// [`LaunchError::Encoding`] for a certificate that does not encode within its bound,
/// [`LaunchError::Signer`] when the signer fails.
pub fn sign_launch_now(
    mut statement: LaunchStatement,
    cert: &DeviceCert,
    signer: &dyn DeviceSigner,
) -> Result<SignedLaunch, LaunchError> {
    let key = signer.device_public_key();
    if key != cert.device_public_key {
        return Err(LaunchError::SignerMismatch);
    }
    let encoded = postcard::to_allocvec(cert).map_err(|_| LaunchError::Encoding)?;
    if encoded.len() > MAX_SIGNER_CERT_BYTES {
        return Err(LaunchError::Encoding);
    }
    statement.signer = key;
    let signature = collab_types::signer::sign_now(signer, statement.signing_message())
        .map_err(|error| LaunchError::Signer(error.0))?;
    Ok(SignedLaunch::new(statement, signature, encoded))
}

/// Check `signed` against `installed` at `now_ns`, and return the signing device's verified
/// certificate. Checks, in order: the signature under the signing key, the certificate (its
/// chain to the person's root and its validity now) and its revocation in `revocations`, that
/// the call came on the open line the statement names, that the statement is for this workspace
/// and app, that a live delegation names its holder and
/// connection, that the signing device is the holder's and reaches the workspace, that the
/// package is the installed release, that the interpreter is one the image ships (none for a
/// native program), and that the entry is a file inside the package — or, for a program its
/// entrypoint's runtime runs, inside that interpreter's bundle.
///
/// # Errors
///
/// The [`LaunchError`] naming the first check that fails.
pub fn verify_launch(
    signed: &SignedLaunch,
    installed: &Installed<'_>,
    revocations: &RevocationList,
    now_ns: u64,
) -> Result<DeviceCert, LaunchError> {
    let statement = signed.statement();
    let key = ed25519_dalek::VerifyingKey::from_bytes(&statement.signer)
        .map_err(|_| LaunchError::Signature)?;
    let signature = signed.signature().ok_or(LaunchError::Signature)?;
    key.verify_strict(
        &statement.signing_message(),
        &ed25519_dalek::Signature::from_bytes(&signature),
    )
    .map_err(|_| LaunchError::Signature)?;
    let cert = decode_cert(signed.signer_cert())?;
    if cert.device_public_key != statement.signer {
        return Err(LaunchError::SignerMismatch);
    }
    verify_device_cert_at(&cert, now_ns).map_err(LaunchError::Certificate)?;
    if revocations.refuses(&cert) {
        return Err(LaunchError::Revoked);
    }
    match installed.line {
        None => return Err(LaunchError::LineClosed),
        Some(line) if line != statement.line => return Err(LaunchError::OtherLine),
        Some(_) => {}
    }
    if statement.workspace != installed.workspace || statement.app != installed.app {
        return Err(LaunchError::OtherApp);
    }
    if installed.delegation != Some((statement.holder.as_str(), statement.connection.as_str())) {
        return Err(LaunchError::NotHeld);
    }
    // The holder's own device, or one their root certified: never an agent's key, nor a device
    // confined to another workspace.
    if hex::encode(cert.user_public_key) != statement.holder
        || cert.capabilities.agent.is_some()
        || !cert.capabilities.reaches_workspace(installed.workspace)
    {
        return Err(LaunchError::NotHolders);
    }
    if installed.package.is_none() {
        return Err(LaunchError::Uninstalled);
    }
    if Some(statement.package) != installed.package {
        return Err(LaunchError::Package);
    }
    if statement
        .runtime
        .as_ref()
        .is_some_and(|runtime| !installed.runtimes.contains(runtime))
    {
        return Err(LaunchError::Runtime);
    }
    // The runtime a statement names is one the image ships by now, so the entry is held by a
    // signed bundle: a program an entrypoint's runtime runs is that bundle's own file.
    if !entry_stays_inside(&statement.entry)
        || !(installed.holds)(&statement.entry, statement.runtime.as_ref())
    {
        return Err(LaunchError::Entry);
    }
    Ok(cert)
}

fn decode_cert(bytes: &[u8]) -> Result<DeviceCert, LaunchError> {
    if bytes.len() > MAX_SIGNER_CERT_BYTES {
        return Err(LaunchError::Encoding);
    }
    match postcard::take_from_bytes::<DeviceCert>(bytes) {
        Ok((cert, [])) => Ok(cert),
        _ => Err(LaunchError::Encoding),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use tilo_user_identity::{DeviceCapabilities, UserIdentity, sign_device_cert};

    const WORKSPACE: &str = "6f1d2c3b-4a59-4e7f-8a1b-2c3d4e5f6a7b";
    const APP: &str = "so.tilo.discord";
    const CONNECTION: &str = "connection/so.tilo.discord";
    const NOW: u64 = 10_000_000_000_000;
    const PACKAGE: [u8; 32] = [3; 32];
    const LINE: [u8; 32] = [5; 32];

    fn cert_of(root: &SigningKey, key: &SigningKey) -> DeviceCert {
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "laptop".into(),
            capabilities: DeviceCapabilities::primary(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, root).unwrap();
        cert
    }

    fn bun() -> ShippedRuntime {
        ShippedRuntime {
            path: "/usr/lib/tilo/runtime/bun".into(),
            sha256: [9; 32],
        }
    }

    fn statement(holder: &str) -> LaunchStatement {
        LaunchStatement {
            workspace: WORKSPACE.into(),
            app: APP.into(),
            package: PACKAGE,
            entry: "bridge/main.js".into(),
            runtime: Some(bun()),
            holder: holder.into(),
            connection: CONNECTION.into(),
            line: LINE,
            issued_at_ns: NOW,
            signer: [0; 32],
        }
    }

    fn check(signed: &SignedLaunch, holder: &str) -> Result<DeviceCert, LaunchError> {
        let runtimes = [bun()];
        verify_launch(
            signed,
            &Installed {
                workspace: WORKSPACE,
                app: APP,
                package: Some(PACKAGE),
                holds: &|entry, _runtime| entry == "bridge/main.js",
                runtimes: &runtimes,
                delegation: Some((holder, CONNECTION)),
                line: Some(LINE),
            },
            &RevocationList::new(),
            NOW,
        )
    }

    /// `signed` with its statement changed by `change` and signed again by the same device: what
    /// a device that ran something else would attest.
    fn resigned(
        change: impl FnOnce(&mut LaunchStatement),
        holder: &str,
        (cert, key): (&DeviceCert, &SigningKey),
    ) -> SignedLaunch {
        let mut changed = statement(holder);
        change(&mut changed);
        sign_launch_now(changed, cert, key).unwrap()
    }

    tilo_test_env::scenario! {
        fn a_host_takes_a_launch_only_as_the_holders_device_attested_what_the_workspace_installed;

        phase a_launch_the_holders_device_attested_verifies;
        {
            let (root, _) = UserIdentity::generate("Ada", 1);
            let holder = hex::encode(root.verifying_key().to_bytes());
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key);
            let signed = sign_launch_now(statement(&holder), &cert, &key).unwrap();
            assert_eq!(check(&signed, &holder).unwrap(), cert);
            let native = resigned(|s| s.runtime = None, &holder, (&cert, &key));
            assert!(check(&native, &holder).is_ok(), "a native program names no interpreter");
        }

        phase a_launch_unlike_what_was_installed_is_refused;
        {
            let (root, _) = UserIdentity::generate("Ada", 1);
            let holder = hex::encode(root.verifying_key().to_bytes());
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key);
            let device = (&cert, &key);
            let other_package = resigned(|s| s.package = [4; 32], &holder, device);
            assert_eq!(check(&other_package, &holder), Err(LaunchError::Package));
            for entry in ["../../usr/bin/sh", "/tmp/main.js", "bridge/other.js"] {
                let outside = resigned(|s| s.entry = entry.into(), &holder, device);
                assert_eq!(check(&outside, &holder), Err(LaunchError::Entry), "{entry}");
            }
            let path_bun = resigned(
                |s| s.runtime = Some(ShippedRuntime { path: "/home/ada/.bun/bin/bun".into(), sha256: [9; 32] }),
                &holder,
                device,
            );
            assert_eq!(check(&path_bun, &holder), Err(LaunchError::Runtime));
            let changed_bun = resigned(
                |s| s.runtime = Some(ShippedRuntime { sha256: [8; 32], ..bun() }),
                &holder,
                device,
            );
            assert_eq!(check(&changed_bun, &holder), Err(LaunchError::Runtime));
            let mut tampered = statement(&holder);
            tampered.signer = key.verifying_key().to_bytes();
            let signature = sign_launch_now(statement(&holder), &cert, &key).unwrap();
            tampered.package = [4; 32];
            let forged = SignedLaunch::new(tampered, signature.signature().unwrap(), signature.signer_cert().to_vec());
            assert_eq!(check(&forged, &holder), Err(LaunchError::Signature), "a statement changed after signing");
        }

        phase a_runtimes_own_program_is_a_file_inside_its_bundle;
        {
            let (root, _) = UserIdentity::generate("Ada", 1);
            let holder = hex::encode(root.verifying_key().to_bytes());
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key);
            // A tilolang app's process is the runtime's own binary, not a file the package carries.
            let tilolang = ShippedRuntime {
                path: "/usr/lib/tilo/runtimes/tilolang/0.1.0+tilolang".into(),
                sha256: [11; 32],
            };
            let signed = resigned(
                |s| {
                    s.entry = "bin/tilolang-process".into();
                    s.runtime = Some(tilolang.clone());
                },
                &holder,
                (&cert, &key),
            );
            let runtimes = [bun(), tilolang.clone()];
            let verify = |in_runtime: bool| {
                let holds = |entry: &str, runtime: Option<&ShippedRuntime>| {
                    in_runtime && entry == "bin/tilolang-process" && runtime == Some(&tilolang)
                };
                verify_launch(
                    &signed,
                    &Installed {
                        workspace: WORKSPACE,
                        app: APP,
                        package: Some(PACKAGE),
                        holds: &holds,
                        runtimes: &runtimes,
                        delegation: Some((holder.as_str(), CONNECTION)),
                        line: Some(LINE),
                    },
                    &RevocationList::new(),
                    NOW,
                )
            };
            assert!(verify(true).is_ok(), "the runtime's own binary is held by its bundle");
            assert_eq!(
                verify(false),
                Err(LaunchError::Entry),
                "a file neither the package nor its runtime holds"
            );
        }

        phase another_devices_key_cannot_attest_for_the_holder;
        {
            let (ada, _) = UserIdentity::generate("Ada", 1);
            let holder = hex::encode(ada.verifying_key().to_bytes());
            let (bob, _) = UserIdentity::generate("Bob", 1);
            let bobs_key = SigningKey::from_bytes(&[8; 32]);
            let bobs = cert_of(&bob, &bobs_key);
            let signed = sign_launch_now(statement(&holder), &bobs, &bobs_key).unwrap();
            assert_eq!(check(&signed, &holder), Err(LaunchError::NotHolders));
            let adas_key = SigningKey::from_bytes(&[7; 32]);
            let adas = cert_of(&ada, &adas_key);
            assert_eq!(
                sign_launch_now(statement(&holder), &adas, &bobs_key),
                Err(LaunchError::SignerMismatch),
                "a key signs only under its own certificate"
            );
            let bobs_signature = sign_launch_now(statement(&holder), &bobs, &bobs_key).unwrap();
            let mismatched = SignedLaunch::new(
                bobs_signature.statement().clone(),
                bobs_signature.signature().unwrap(),
                postcard::to_allocvec(&adas).unwrap(),
            );
            assert_eq!(check(&mismatched, &holder), Err(LaunchError::SignerMismatch), "Ada's certificate under Bob's key");
        }

        phase a_launch_holds_only_on_the_open_line_it_names;
        {
            let (root, _) = UserIdentity::generate("Ada", 1);
            let holder = hex::encode(root.verifying_key().to_bytes());
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key);
            let signed = sign_launch_now(statement(&holder), &cert, &key).unwrap();
            let runtimes = [bun()];
            let on = |line| {
                verify_launch(
                    &signed,
                    &Installed {
                        workspace: WORKSPACE,
                        app: APP,
                        package: Some(PACKAGE),
                        holds: &|_, _| true,
                        runtimes: &runtimes,
                        delegation: Some((holder.as_str(), CONNECTION)),
                        line,
                    },
                    &RevocationList::new(),
                    NOW,
                )
            };
            assert_eq!(on(Some([6; 32])), Err(LaunchError::OtherLine), "the same bytes on another line");
            assert_eq!(on(None), Err(LaunchError::LineClosed), "its line closed");
            let moved = resigned(|s| s.line = [6; 32], &holder, (&cert, &key));
            assert_eq!(check(&moved, &holder), Err(LaunchError::OtherLine), "signed for another line");
        }

        phase a_launch_with_no_live_delegation_is_refused;
        {
            let (root, _) = UserIdentity::generate("Ada", 1);
            let holder = hex::encode(root.verifying_key().to_bytes());
            let key = SigningKey::from_bytes(&[7; 32]);
            let cert = cert_of(&root, &key);
            let signed = sign_launch_now(statement(&holder), &cert, &key).unwrap();
            let runtimes = [bun()];
            let refused = verify_launch(
                &signed,
                &Installed {
                    workspace: WORKSPACE,
                    app: APP,
                    package: Some(PACKAGE),
                    holds: &|_, _| true,
                    runtimes: &runtimes,
                    delegation: None,
                    line: Some(LINE),
                },
                &RevocationList::new(),
                NOW,
            );
            assert_eq!(refused, Err(LaunchError::NotHeld));
            assert_eq!(LaunchError::NotHeld.to_string(), "nobody holds this connection");
        }
    }
}
