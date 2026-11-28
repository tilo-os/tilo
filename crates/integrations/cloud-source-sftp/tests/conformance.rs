//! The cloud-source conformance suite for SFTP, against an in-process SSH and
//! SFTP server over a temporary directory, plus the checks only SFTP has: the
//! host key a person confirms, a changed one, password and key sign-in.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

use std::sync::Arc;

use cloud_source::conformance::{Fault, Fixture, SwitchableCredential};
use cloud_source::{CloudSource, Credential, Error, StaticCredential};
use cloud_source_sftp::fake::{FakeSftp, PASSWORD, USER, WRONG_PASSWORD};
use cloud_source_sftp::{SftpAuth, SftpConfig, SftpSource};
use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};
use zeroize::Zeroizing;

fn basic(password: &str) -> Credential {
    Credential::Basic {
        username: USER.to_owned(),
        password: Zeroizing::new(password.to_owned()),
    }
}

fn config(server: &FakeSftp, auth: SftpAuth) -> SftpConfig {
    let mut config = SftpConfig::new(server.url());
    config.auth = auth;
    config.host_key = Some(server.fingerprint().to_owned());
    config
}

struct FakeFixture {
    _server: FakeSftp,
    credentials: Arc<SwitchableCredential>,
    source: SftpSource,
    remote: SftpSource,
}

impl FakeFixture {
    fn start() -> Self {
        let server = FakeSftp::start();
        let credentials = Arc::new(SwitchableCredential::new(Box::new(StaticCredential(
            basic(PASSWORD),
        ))));
        let source = SftpSource::new(
            config(&server, SftpAuth::Password),
            Arc::clone(&credentials) as _,
        )
        .unwrap();
        let remote = SftpSource::new(
            config(&server, SftpAuth::Password),
            Arc::new(StaticCredential(basic(PASSWORD))),
        )
        .unwrap();
        Self {
            _server: server,
            credentials,
            source,
            remote,
        }
    }
}

impl Fixture for FakeFixture {
    fn source(&self) -> &dyn CloudSource {
        &self.source
    }

    fn remote(&self) -> &dyn CloudSource {
        &self.remote
    }

    fn credentials(&self) -> &SwitchableCredential {
        &self.credentials
    }

    fn inject(&self, _fault: Fault) -> bool {
        false
    }
}

cloud_source::conformance_suite!(fake_sftp, FakeFixture::start());

/// The first connection reports the server's fingerprint, which is what a
/// person is asked to confirm, and no password goes anywhere before that.
#[test]
fn the_host_key_is_reported_and_a_changed_one_refused() {
    let first = FakeSftp::start();
    let probe = SftpSource::new(
        SftpConfig::new(first.url()),
        Arc::new(StaticCredential(basic(PASSWORD))),
    )
    .unwrap();
    assert_eq!(
        probe.host_key().expect("the server's key"),
        first.fingerprint()
    );

    // The same account, now talking to a server whose key is another.
    let second = FakeSftp::start();
    let mut config = SftpConfig::new(second.url());
    config.host_key = Some(first.fingerprint().to_owned());
    let source = SftpSource::new(config, Arc::new(StaticCredential(basic(PASSWORD)))).unwrap();
    let result = source.list(&source.root());
    assert!(
        matches!(result, Err(Error::ServerIdentityChanged)),
        "a server with another key is refused: {result:?}"
    );

    // The key the person confirmed still works.
    let mut config = SftpConfig::new(second.url());
    config.host_key = Some(second.fingerprint().to_owned());
    let source = SftpSource::new(config, Arc::new(StaticCredential(basic(PASSWORD)))).unwrap();
    source.list(&source.root()).expect("the confirmed server");
}

/// An account whose host key was never confirmed connects nowhere.
#[test]
fn an_unconfirmed_host_key_is_refused() {
    let server = FakeSftp::start();
    let source = SftpSource::new(
        SftpConfig::new(server.url()),
        Arc::new(StaticCredential(basic(PASSWORD))),
    )
    .unwrap();
    assert!(matches!(
        source.list(&source.root()),
        Err(Error::Unsupported(
            "the server's host key is not confirmed yet"
        ))
    ));
}

/// A wrong password is a sign-in failure, and the credential store hears it.
#[test]
fn a_wrong_password_is_reported() {
    let server = FakeSftp::start();
    let credentials = Arc::new(SwitchableCredential::new(Box::new(StaticCredential(
        basic(WRONG_PASSWORD),
    ))));
    let source = SftpSource::new(
        config(&server, SftpAuth::Password),
        Arc::clone(&credentials) as _,
    )
    .unwrap();
    let result = source.list(&source.root());
    assert!(matches!(result, Err(Error::Unauthorized)), "{result:?}");
    assert!(credentials.rejections() > 0);
}

/// A private key pasted as the account's secret signs in; a key the server
/// does not take is a sign-in failure like a wrong password.
#[test]
fn a_private_key_signs_in() {
    let server = FakeSftp::start();
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("key");
    let pem = key.to_openssh(LineEnding::LF).expect("openssh").to_string();
    let credentials = Arc::new(StaticCredential(Credential::Basic {
        username: USER.to_owned(),
        password: Zeroizing::new(pem),
    }));
    let source = SftpSource::new(config(&server, SftpAuth::Key), credentials).unwrap();
    let root = source.root();
    source.list(&root).expect("a key signs in");

    let credentials = Arc::new(StaticCredential(Credential::Basic {
        username: USER.to_owned(),
        password: Zeroizing::new("not a private key".to_owned()),
    }));
    let source = SftpSource::new(config(&server, SftpAuth::Key), credentials).unwrap();
    assert!(matches!(source.list(&root), Err(Error::Unauthorized)));
}

/// An upload continues from the bytes the server has after the mount lost
/// its connection: the state names the temporary file and the offset.
#[test]
fn an_upload_resumes_after_the_connection_is_dropped() {
    let server = FakeSftp::start();
    let source = SftpSource::new(
        config(&server, SftpAuth::Password),
        Arc::new(StaticCredential(basic(PASSWORD))),
    )
    .unwrap();
    let root = source.root();
    let bytes: Vec<u8> = (0..50_000_u32).map(|i| (i % 251) as u8).collect();
    let mut session = source
        .begin_upload(
            cloud_source::UploadTarget::Create {
                parent: root,
                name: "resume.bin".to_owned(),
            },
            bytes.len() as u64,
        )
        .unwrap();
    let first = 20_000_u64;
    session
        .write_chunk(
            Box::new(std::io::Cursor::new(bytes[..20_000].to_vec())),
            first,
        )
        .unwrap();
    let state = session.state().expect("a resumable upload has a state");
    drop(session);
    let mut resumed = source.resume_upload(&state).expect("resume");
    assert_eq!(resumed.offset(), first);
    let owned = bytes.clone();
    cloud_source::drive(
        resumed.as_mut(),
        bytes.len() as u64,
        20_000,
        &mut |offset| {
            let start = usize::try_from(offset).unwrap();
            Ok(Box::new(std::io::Cursor::new(owned[start..].to_vec())))
        },
    )
    .unwrap();
    let item = resumed.finish().expect("finish");
    let mut body = Vec::new();
    source
        .read(&item.id, None, None)
        .expect("read")
        .body
        .read_to_end(&mut body)
        .unwrap();
    assert_eq!(body, bytes);
}

use std::io::Read as _;
