//! The person's server, as a device's tests stand it up: a host on this machine's loopback keeping
//! their workspaces and their own, where the workspaces they know and their devices are listed, and
//! the runtime a ticket's laptop runs on. Founding their own workspace lists there every workspace
//! this host keeps for them: where a device of theirs reads its list, and their devices' record.

use std::path::Path;
use std::sync::mpsc;

use ed25519_dalek::SigningKey;
use serde_json::json;
use tilo_actions::remote::{Caller, ReceiptStatus};
use tilo_device_identity::login::Entry;
use tilo_workspace_service::workspaces::{Workspaces, fixtures, person_workspace};

use crate::{Host, signing_key};

/// What the person calls the workspace a device of theirs signs in to.
pub const WORKSPACE_NAME: &str = "Studio";

/// The person's server: a host on this machine's loopback keeping their workspace, which they own,
/// and the runtime the laptop that prints a device's ticket runs on.
pub struct Server {
    /// The runtime a ticket's laptop runs on, and the one an install runs on.
    pub runtime: tokio::runtime::Runtime,
    /// The host keeping the person's workspaces.
    pub host: Host,
    /// The person's root key.
    pub person: SigningKey,
    /// The person's workspace a device signs in to, by id.
    pub workspace: String,
}

impl Server {
    /// The person's server, with their own workspace founded on it: founding lists there every
    /// workspace this host keeps for them, where a device of theirs reads its list.
    ///
    /// # Panics
    /// The runtime does not start, or the person's own workspace is not founded.
    #[must_use]
    pub fn start() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("person-server")
            .enable_all()
            .build()
            .expect("the person's server runtime");
        let person = signing_key(7);
        let host = Host::of(&person, WORKSPACE_NAME);
        let workspace = host.workspace().to_owned();
        runtime.block_on(async {
            person_workspace::found_named_by_the_fixture(host.workspaces())
                .await
                .expect("the person's own workspace is founded on their server");
            tilo_app_host::test_support::decide_record_reads(host.workspaces());
        });
        Self {
            runtime,
            host,
            person,
            workspace,
        }
    }

    /// Where this server keeps the person's workspaces, their own among them.
    #[must_use]
    pub fn workspaces(&self) -> Workspaces {
        self.host.workspaces().clone()
    }

    /// The person's own workspace, which every device of theirs finds by their key alone.
    #[must_use]
    pub fn own(&self) -> String {
        tilo_server_protocol::servers::person_workspace_id(&self.person.verifying_key().to_bytes())
    }

    /// Where a device the person's laptop lets in enters: this host's workspace, at this host.
    #[must_use]
    pub fn entry(&self) -> Entry {
        self.entry_of(&self.workspace, WORKSPACE_NAME)
    }

    /// Where a device the person's laptop lets in enters `workspace`, named `name`: at this host.
    #[must_use]
    pub fn entry_of(&self, workspace: &str, name: &str) -> Entry {
        Entry {
            workspace: workspace.to_owned(),
            workspace_name: Some(name.into()),
            server_cert: self.host.host_hint().host,
            server: tilo_api::daemon::enter::reached_of(&self.host.addr()),
            site: "https://tilo.test/".into(),
            host_origin: "https://server.tilo.test".into(),
        }
    }

    /// The relay this host answers through, which a device's daemon is told to answer through
    /// too: every device of the flow is found there, on this machine's loopback.
    #[must_use]
    pub fn relay_url(&self) -> String {
        self.host
            .addr()
            .relay_urls()
            .next()
            .expect("the host names its packet relay")
            .to_string()
    }

    /// Install the app `tapp` holds in the person's workspace, as `tilo-app push` does: its host
    /// keeps the file, and the workspace's governance (`workspace/apps#install`) names the version.
    ///
    /// # Panics
    /// The package does not read, or the workspace does not take it.
    pub fn install(&self, tapp: &Path) {
        let workspace = self.workspace.as_str();
        let bytes = std::fs::read(tapp).expect("the package file reads");
        let read = tilo_app_package::tapp::read(
            std::io::BufReader::new(bytes.as_slice()),
            &mut tilo_app_package::blobs::DiscardBlobs,
        )
        .expect("the package is a signed .tapp");
        let manifest = read.meta.manifest.package.clone();
        let app = &manifest.id;
        let file = self
            .host
            .workspaces()
            .keep_app_file(workspace, &bytes)
            .expect("the workspace's host keeps the package file");
        let release = json!({
            "app": app,
            "version": manifest.version,
            "package": hex::encode(read.meta.id.0),
            "publisher": hex::encode(read.meta.root.publisher_identity),
            "file": file,
            "dev": false,
        });
        let request = fixtures::request(workspace, "install-app", release);
        let cert = self.host.host_hint().host;
        let person = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace);
        // The install runs on the server's runtime, where the workspace's providers answer.
        let pending = {
            let _entered = self.runtime.enter();
            self.host
                .workspaces()
                .providers()
                .invoke(&person, request)
                .expect("the workspace publishes its apps' install")
        };
        let (sender, receiver) = mpsc::channel();
        pending.then(move |answer| {
            let _ = sender.send(answer);
        });
        let receipt = receiver
            .recv_timeout(tilo_test_env::hang_bound())
            .expect("the workspace answers the install")
            .expect("the install is answered, not abandoned")
            .unwrap_or_else(|error| panic!("the workspace takes {app}: {error:?}"));
        assert!(
            matches!(receipt.status, ReceiptStatus::Completed { .. }),
            "the workspace takes {app}: {receipt:?}"
        );
    }
}
