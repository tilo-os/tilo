//! The cloud-source conformance suite for FTPS, against an in-process
//! libunftp server with explicit TLS, plus what only FTPS has: plain FTP
//! refused, and a wrong password reported.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

use std::net::TcpListener;
use std::sync::Arc;

use cloud_source::conformance::{Fault, Fixture, SwitchableCredential};
use cloud_source::{CloudSource, Credential, Error, StaticCredential};
use cloud_source_ftps::{FtpsConfig, FtpsSource};
use libunftp::ServerBuilder;
use unftp_core::auth::{AuthenticationError, Authenticator, Credentials, Principal};
use unftp_sbe_fs::Filesystem;
use zeroize::Zeroizing;

pub const USER: &str = "ada";
pub const PASSWORD: &str = "conformance-password";

fn basic(password: &str) -> Credential {
    Credential::Basic {
        username: USER.to_owned(),
        password: Zeroizing::new(password.to_owned()),
    }
}

#[derive(Debug)]
struct PasswordAuth;

#[async_trait::async_trait]
impl Authenticator for PasswordAuth {
    async fn authenticate(
        &self,
        username: &str,
        creds: &Credentials,
    ) -> Result<Principal, AuthenticationError> {
        if username == USER && creds.password.as_deref() == Some(PASSWORD) {
            Ok(Principal {
                username: username.to_owned(),
            })
        } else {
            Err(AuthenticationError::BadUser)
        }
    }
}

/// An in-process FTP(S) server over a temporary directory.
struct FakeFtps {
    port: u16,
    _root: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
    _cert: tempfile::TempDir,
    certificate: Vec<u8>,
}

impl FakeFtps {
    fn start(tls: bool) -> Self {
        Self::starting(tls, PasswordAuth)
    }

    fn starting<A: Authenticator + 'static>(tls: bool, auth: A) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let root = tempfile::tempdir().expect("root");
        let certs = tempfile::tempdir().expect("certificates");
        // Keep the socket bound so the first connection can queue even before
        // the accept task runs. The plain FTP test must reach AUTH TLS.
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listener");
        let port = listener.local_addr().expect("address").port();
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let passive = port.saturating_add(1)..=port.saturating_add(40);
        let root_path = root.path().to_owned();
        let auth = Arc::new(auth);
        let cert_path = certs.path().join("cert.pem");
        let key_path = certs.path().join("key.pem");
        let mut certificate = Vec::new();
        if tls {
            let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
                .expect("certificate");
            certificate = generated.cert.der().to_vec();
            std::fs::write(&cert_path, generated.cert.pem()).expect("certificate file");
            std::fs::write(&key_path, generated.signing_key.serialize_pem()).expect("key file");
        }
        runtime.spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("FTPS listener");
            loop {
                let (stream, _) = listener.accept().await.expect("FTPS connection");
                let root = root_path.clone();
                let mut builder = ServerBuilder::new(Box::new(move || {
                    Filesystem::new(root.clone()).expect("filesystem")
                }))
                .authenticator(auth.clone())
                .passive_ports(passive.clone());
                if tls {
                    builder = builder.ftps(cert_path.clone(), key_path.clone());
                }
                let server = builder.build().expect("server");
                tokio::spawn(server.service(stream));
            }
        });
        Self {
            port,
            _root: root,
            _runtime: runtime,
            _cert: certs,
            certificate,
        }
    }

    fn url(&self) -> url::Url {
        url::Url::parse(&format!("ftps://localhost:{}/", self.port)).expect("url")
    }

    fn config(&self) -> FtpsConfig {
        FtpsConfig::new(self.url())
    }
}

/// The certificate authorities a test trusts: the server's own certificate.
fn trusting(source: &FakeFtps, credentials: Arc<dyn cloud_source::CredentialSource>) -> FtpsSource {
    let certificate = rustls::pki_types::CertificateDer::from(source.certificate.clone());
    let tls = tilo_net::client_config_also_trusting(vec![certificate]).expect("tls");
    FtpsSource::trusting(source.config(), credentials, tls).expect("source")
}

// The suite's fixture trusts the in-process certificate.
struct FakeFixture {
    _server: FakeFtps,
    credentials: Arc<SwitchableCredential>,
    source: FtpsSource,
    remote: FtpsSource,
}

impl FakeFixture {
    fn start() -> Self {
        let server = FakeFtps::start(true);
        let credentials = Arc::new(SwitchableCredential::new(Box::new(StaticCredential(
            basic(PASSWORD),
        ))));
        let source = trusting(&server, Arc::clone(&credentials) as _);
        let remote = trusting(&server, Arc::new(StaticCredential(basic(PASSWORD))));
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

cloud_source::conformance_suite!(fake_ftps, FakeFixture::start());

/// A server that offers no `AUTH TLS` is refused with the reason: this
/// account never sends a password over plain FTP.
#[test]
fn plain_ftp_is_refused() {
    let server = FakeFtps::start(false);
    let credentials = Arc::new(StaticCredential(basic(PASSWORD)));
    // The test's own certificate authorities are irrelevant to a server that
    // never gets to TLS; an empty store would refuse it first.
    let source = FtpsSource::new(server.config(), credentials).unwrap();
    let result = source.list(&source.root());
    let error = result.expect_err("a plain FTP server is refused");
    assert!(
        matches!(error, Error::Unsupported(detail) if detail.contains("plain FTP")),
        "the refusal names plain FTP: {error:?}"
    );
}

/// A wrong password is a sign-in failure, and the credential store hears it.
#[test]
fn a_wrong_password_is_reported() {
    let server = FakeFtps::start(true);
    let credentials = Arc::new(SwitchableCredential::new(Box::new(StaticCredential(
        basic("wrong-password"),
    ))));
    let source = trusting(&server, Arc::clone(&credentials) as _);
    let result = source.list(&source.root());
    assert!(matches!(result, Err(Error::Unauthorized)), "{result:?}");
    assert!(credentials.rejections() > 0);
}
