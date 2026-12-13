#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "shared test harness helpers; each test module uses a subset"
)]

use std::path::PathBuf;

use ed25519_dalek::SigningKey;
use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget};
use tilo_actions::{ActionAddress, InvocationId};
use tilo_server_protocol::config::ServerConfig;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList};

use crate::device::keep::server::{KeptServer, Server, ServerIdentity};

/// A device `root` certified, and its key.
pub(crate) fn enrol(
    root: &SigningKey,
    label: &str,
    capabilities: DeviceCapabilities,
) -> (SigningKey, DeviceCert) {
    let key = SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
    let cert = tilo_peer_state::fixture::labelled(root, &key, label, capabilities);
    (key, cert)
}

/// An endpoint keyed by `key`, reached on this machine alone: the daemon's endpoint, in a test.
pub(crate) async fn endpoint(key: &SigningKey) -> iroh::Endpoint {
    iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
        .relay_mode(iroh::RelayMode::Disabled)
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .bind()
        .await
        .unwrap()
}

/// The computer's login, naming `server`'s address: the device whose certificate is `device_cert`,
/// in `workspace`, with `agent` as its default agent name.
pub(crate) fn login_to_as(
    server: &Server,
    workspace: &str,
    agent: &str,
    (device_cert, server_cert): (&DeviceCert, &DeviceCert),
) -> tilo_device_identity::login::Device {
    tilo_device_identity::login::Device {
        site: "https://tilo.test/".into(),
        host_origin: "https://eu1.tilo.test".into(),
        workspace: workspace.to_owned(),
        workspace_name: Some("Studio".into()),
        agent: agent.to_owned(),
        cert: device_cert.clone(),
        server_cert: server_cert.clone(),
        server_address: Some(tilo_server_protocol::web::ServerAddress {
            endpoint_addr: server.node_addr(),
            relay_url: None,
            web: None,
        }),
    }
}

/// [`login_to_as`] for the default `"Claude Code"` agent.
pub(crate) fn login_to(
    server: &Server,
    workspace: &str,
    certs: (&DeviceCert, &DeviceCert),
) -> tilo_device_identity::login::Device {
    login_to_as(server, workspace, "Claude Code", certs)
}

/// A [`ServerIdentity`] for a host owned by `root` with `key` and `cert` and no revocations.
pub(crate) fn server_identity(
    root: &SigningKey,
    key: SigningKey,
    cert: DeviceCert,
) -> ServerIdentity {
    ServerIdentity {
        user_public_key: root.verifying_key().to_bytes(),
        device_signing_key: key,
        device_cert: cert,
        revocations: RevocationList::new(),
    }
}

/// Start a [`KeptServer`] on the loopback test relay with `config`, `dir`, and a fresh
/// [`ServerIdentity`] for `root` / `key` / `cert`.
pub(crate) async fn start_kept_server_with(
    config: ServerConfig,
    dir: PathBuf,
    root: &SigningKey,
    key: SigningKey,
    cert: DeviceCert,
) -> KeptServer {
    KeptServer::start(
        test_server::on_loopback_relay(config),
        dir,
        server_identity(root, key, cert),
    )
    .await
    .unwrap()
}

/// Start a [`KeptServer`] on the loopback test relay with [`ServerConfig::loopback`].
pub(crate) async fn start_kept_server(
    dir: PathBuf,
    root: &SigningKey,
    key: SigningKey,
    cert: DeviceCert,
) -> KeptServer {
    start_kept_server_with(ServerConfig::loopback(), dir, root, key, cert).await
}

/// Build an [`InvokeRequest`] for `target` and `argument` with default optional fields.
pub(crate) fn invoke_request(
    target: RemoteActionTarget,
    argument: InvokeArgument,
) -> InvokeRequest {
    invoke_with_id(InvocationId::new(), target, argument)
}

/// Build an [`InvokeRequest`] with an explicit [`InvocationId`] and default optional fields.
pub(crate) fn invoke_with_id(
    invocation: InvocationId,
    target: RemoteActionTarget,
    argument: InvokeArgument,
) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        on_behalf_of: None,
        invocation,
        target,
        argument,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// Build an [`InvokeRequest`] targeting `(provider, resource, action)` with `argument`.
pub(crate) fn invoke_action(
    provider: impl Into<String>,
    resource: impl Into<String>,
    action: impl Into<String>,
    argument: InvokeArgument,
) -> InvokeRequest {
    invoke_request(
        RemoteActionTarget {
            provider: provider.into(),
            address: ActionAddress::new(resource, action),
        },
        argument,
    )
}

/// Build an [`InvokeRequest`] targeting `(provider, resource, action)` with a JSON object argument.
pub(crate) fn invoke_json(
    provider: impl Into<String>,
    resource: impl Into<String>,
    action: impl Into<String>,
    argument: serde_json::Map<String, serde_json::Value>,
) -> InvokeRequest {
    invoke_action(provider, resource, action, InvokeArgument::Json(argument))
}
