//! The cloud-source conformance suite for SMB, against the real server a t
//! check starts (`TILO_TEST_SMB_*`): a Samba share, a password account and a
//! guest share. Every run works in a `conformance-<uuid>` folder of its own,
//! and the checks skip where the variables are absent (a developer's machine).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

use std::sync::Arc;

use cloud_source::conformance::{Fault, Fixture, SwitchableCredential};
use cloud_source::{CloudSource, Credential, Error, ItemId, StaticCredential};
use cloud_source_smb::{SmbConfig, SmbSource};
use zeroize::Zeroizing;

fn env(prefix: &str, name: &str) -> Option<String> {
    std::env::var(format!("{prefix}_{name}"))
        .ok()
        .filter(|value| !value.is_empty())
}

fn basic(user: &str, password: &str) -> Credential {
    Credential::Basic {
        username: user.to_owned(),
        password: Zeroizing::new(password.to_owned()),
    }
}

struct Server {
    config: SmbConfig,
    user: String,
    password: String,
}

impl Server {
    fn from_env() -> Option<Self> {
        let address = env("TILO_TEST_SMB", "SERVER")?;
        let share = env("TILO_TEST_SMB", "SHARE")?;
        let user = env("TILO_TEST_SMB", "USER").unwrap_or_default();
        let password = env("TILO_TEST_SMB", "PASSWORD").unwrap_or_default();
        let server = url::Url::parse(&format!("smb://{address}")).expect("server url");
        let config = SmbConfig::new(server, &share);
        Some(Self {
            config,
            user,
            password,
        })
    }

    fn source(&self) -> SmbSource {
        SmbSource::new(
            self.config.clone(),
            Arc::new(StaticCredential(basic(&self.user, &self.password))),
        )
        .expect("source")
    }
}

struct ServerFixture {
    credentials: Arc<SwitchableCredential>,
    source: SmbSource,
    remote: SmbSource,
    account: SmbSource,
    folder: ItemId,
}

impl ServerFixture {
    fn start(server: &Server) -> Self {
        let account = server.source();
        let folder_name = format!("conformance-{}", uuid::Uuid::new_v4().simple());
        let folder = account
            .create_folder(&account.root(), &folder_name)
            .expect("create the run's folder")
            .id;
        let mut scoped = server.config.clone();
        folder.as_str().clone_into(&mut scoped.root);
        let credentials = Arc::new(SwitchableCredential::new(Box::new(StaticCredential(
            basic(&server.user, &server.password),
        ))));
        let source = SmbSource::new(scoped.clone(), Arc::clone(&credentials) as _).expect("source");
        let remote = SmbSource::new(
            scoped,
            Arc::new(StaticCredential(basic(&server.user, &server.password))),
        )
        .expect("remote");
        Self {
            credentials,
            source,
            remote,
            account,
            folder,
        }
    }
}

impl Drop for ServerFixture {
    fn drop(&mut self) {
        let _ = self.account.delete(&self.folder, None);
    }
}

impl Fixture for ServerFixture {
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

cloud_source::conformance_suite!(
    real_samba,
    match Server::from_env() {
        Some(server) => ServerFixture::start(&server),
        None => return,
    }
);

#[test]
fn a_wrong_password_is_a_sign_in_failure() {
    let Some(server) = Server::from_env() else {
        return;
    };
    let source = SmbSource::new(
        server.config.clone(),
        Arc::new(StaticCredential(basic(
            &server.user,
            &format!("{}x", server.password),
        ))),
    )
    .unwrap();
    let result = source.list(&source.root());
    assert!(
        matches!(result, Err(Error::Unauthorized | Error::Forbidden)),
        "a wrong password is refused: {result:?}"
    );
}

#[test]
fn a_share_that_is_not_there_is_reported() {
    let Some(server) = Server::from_env() else {
        return;
    };
    let mut config = server.config.clone();
    config.share = format!("tilo-conformance-missing-{}", uuid::Uuid::new_v4().simple());
    let source = SmbSource::new(
        config,
        Arc::new(StaticCredential(basic(&server.user, &server.password))),
    )
    .unwrap();
    assert!(matches!(source.list(&source.root()), Err(Error::NotFound)));
}
