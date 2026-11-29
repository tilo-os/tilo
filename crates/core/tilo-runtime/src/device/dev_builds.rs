//! A development build in the workspace its device serves.
//!
//! A device's development build of an app (`<app>.dev.<device key>`) is its own install, under
//! its own id. A development build is an untrusted package: installing it grants nothing, and
//! what it may do in the workspace comes only from the person's ordinary consent when they first
//! use it. So the device that installs a build also installs it in the workspace its person's
//! services serve, through the workspace's own install action, asked as that person: the
//! workspace decides whether they may install apps, as for any install, and marks the record as a
//! development build, published by the device that signed it. Members see it among the
//! workspace's apps, and uninstalling it is the workspace's ordinary uninstall. Its records are
//! its own id's, apart from the app it is a build of.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tilo_actions::remote::{
    ActionCallError, Caller, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
    WORKSPACE_GOVERNANCE_PROVIDER,
};
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::person_workspace::devices::{
    DEVICES, Devices, MAX_NOTICE_SHOWN_MS, SharedNotice,
};

use super::workspaces::ServiceWorkspaces;

/// The bytes of a package file one upload piece carries: the most the workspace takes in one.
const PIECE: usize = 256 * 1024;

/// How long one call of the workspace's governance is waited for.
const WAIT: Duration = Duration::from_secs(60);

/// The workspace's action that keeps a piece of a package file its install names.
const UPLOAD: &str = "upload-app-file";

/// The notice's id in the record of the person's devices: one for each build, so installing the
/// same app again replaces its notice rather than stacking another.
fn notice_id(device: [u8; 32], app: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"tilo-dev-build-notice-v1\0");
    hasher.update(&device);
    hasher.update(b"\0");
    hasher.update(app.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// The workspace a device's development builds are installed in, and the device's service that
/// keeps it.
pub(crate) struct DevBuilds {
    workspaces: Arc<ServiceWorkspaces>,
    workspace: String,
}

impl DevBuilds {
    pub(crate) fn new(workspaces: Arc<ServiceWorkspaces>, workspace: String) -> Self {
        Self {
            workspaces,
            workspace,
        }
    }

    /// Install the development build `package` (a signed `.tapp` this device packed) in the
    /// workspace, as this device's person: its file handed over first, then the workspace's
    /// install of it, marked as a development build. What a person reads of it.
    ///
    /// # Errors
    /// The package is unreadable, or the workspace refused the install: the refusal in the
    /// words its person reads.
    pub(crate) fn install(&self, package: &[u8]) -> Result<String, String> {
        let tapp =
            tilo_app_package::tapp::read(package, &mut tilo_app_package::blobs::DiscardBlobs)
                .map_err(|error| format!("the development build: {error}"))?;
        let manifest = &tapp.meta.manifest.package;
        let app = manifest.id.clone();
        if manifest.dev.is_none() {
            return Err(format!("{app} is no development build"));
        }
        let started = std::time::Instant::now();
        let total = package.len() as u64;
        let uploaded = install_package(package, &mut |verb, arguments| {
            self.ask(&app, verb, arguments)
        })?;
        self.told(&app);
        Ok(format!(
            "installed in the workspace as a development build: {app} ({} KiB handed over in {} \
             ms, installed in {} ms)",
            total / 1024,
            uploaded.as_millis(),
            started.elapsed().saturating_sub(uploaded).as_millis()
        ))
    }

    /// Tell the person a development build of `app` is installed on this computer, as a notice in
    /// the record of their devices where their shell shows it: it is untrusted code, given
    /// nothing until they allow what it may do, and removed in the App Store.
    fn told(&self, app: &str) {
        let copies = self.workspaces.copies().clone();
        let own = self.workspaces.device_cert().device_public_key;
        let now = i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX);
        let notice = SharedNotice {
            from: hex::encode(own),
            app_id: app.to_owned(),
            app_name: app.to_owned(),
            title: crate::i18n::t_args("dev-build-installed-title", &[("app", app.into())]),
            body: crate::i18n::t("dev-build-installed-body"),
            redacted: false,
            actions: Vec::new(),
            urgency: 1,
            shown_ms: now,
            until_ms: now.saturating_add(MAX_NOTICE_SHOWN_MS),
            ..SharedNotice::default()
        };
        let id = notice_id(own, app);
        let workspace = self.workspace.clone();
        let told = tilo_rt::app().handle().block_on(async move {
            person_workspace::apply_on(
                &copies,
                &workspace,
                DEVICES,
                Devices::showing_notice(&id, &notice),
            )
            .await
        });
        match told {
            Ok(()) => {}
            Err(error) => tracing::warn!(
                %error,
                app,
                "the development build's notice did not reach the person's record"
            ),
        }
    }

    /// The workspace's governance action `verb` with `arguments`, asked as this device's person,
    /// as their own act on the workspace's tree is asked: its answer.
    fn ask(&self, app: &str, verb: &str, arguments: Value) -> Result<Value, String> {
        let status = match ask_as_person(&self.workspaces, &self.workspace, verb, arguments) {
            Ok(status) => status,
            Err(Unasked::NoWorkspace) => {
                return Err(format!(
                    "{app} is installed on this device alone: it keeps no workspace"
                ));
            }
            Err(Unasked::Refused(refused)) => return Err(refusal(app, &refused)),
            Err(Unasked::Unanswered) => {
                return Err(format!(
                    "{app} is installed on this device, and the workspace did not answer its \
                     install in time"
                ));
            }
        };
        match status {
            ReceiptStatus::Completed { output } => Ok(output.value.unwrap_or_default()),
            ReceiptStatus::Failed { error } => Err(format!(
                "{app} is installed on this device, and the workspace's install of it failed: {}",
                error.message
            )),
            ReceiptStatus::Rejected { error } => Err(refusal(app, &error)),
            ReceiptStatus::Cancelled { .. } | ReceiptStatus::Accepted => Err(format!(
                "{app} is installed on this device, and the workspace did not install it"
            )),
        }
    }
}

/// Why a governance action asked as this device's person ended in no receipt.
#[derive(Debug)]
pub(crate) enum Unasked {
    /// No workspace governance answers on this device.
    NoWorkspace,
    /// The workspace refused the call: it does not let this person take it.
    Refused(ActionCallError),
    /// It did not answer in time.
    Unanswered,
}

/// The workspace `workspace`'s governance action `verb` with `arguments`, asked as this device's
/// person, as their own act on the workspace's tree is asked (the workspace decides whether they
/// may, as for a call from their terminal): how it ended. Blocking.
///
/// # Errors
/// No workspace answers here, the workspace refused the call, or it did not answer in time.
pub(crate) fn ask_as_person(
    workspaces: &ServiceWorkspaces,
    workspace: &str,
    verb: &str,
    arguments: Value,
) -> Result<ReceiptStatus, Unasked> {
    let tree = workspaces
        .copies()
        .providers()
        .get(WORKSPACE_GOVERNANCE_PROVIDER)
        .ok_or(Unasked::NoWorkspace)?;
    let cert = workspaces.device_cert();
    let person =
        Caller::authenticated(cert.user_public_key, cert.device_public_key).in_workspace(workspace);
    let request = InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget::workspace_governance(workspace, verb),
        argument: InvokeArgument::Json(match arguments {
            Value::Object(arguments) => arguments,
            _ => serde_json::Map::new(),
        }),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    match tree.answers.invoke(&person, request).wait_timeout(WAIT) {
        Ok(Some(Ok(receipt))) => Ok(receipt.status),
        Ok(Some(Err(refused))) => Err(Unasked::Refused(refused)),
        Ok(None) | Err(_) => Err(Unasked::Unanswered),
    }
}

/// Install the signed package `package` in a workspace through its own install action, which
/// `ask` asks as the person installing it (`verb` and its arguments): its file is handed over in
/// pieces first, then the workspace's install of that file, marked as a development build when the
/// package is one. How long handing the file over took.
///
/// # Errors
/// The package is unreadable, or `ask`'s refusal of a piece or of the install.
pub fn install_package(
    package: &[u8],
    ask: &mut dyn FnMut(&str, Value) -> Result<Value, String>,
) -> Result<Duration, String> {
    let tapp = tilo_app_package::tapp::read(package, &mut tilo_app_package::blobs::DiscardBlobs)
        .map_err(|error| format!("the package: {error}"))?;
    let manifest = &tapp.meta.manifest.package;
    let app = manifest.id.clone();
    let started = std::time::Instant::now();
    let surface = app_registry::publisher::entry::surface_hex(package)
        .map_err(|error| format!("the package {app}: {error:#}"))?;
    let file = blake3::hash(package).to_hex().to_string();
    let total = package.len() as u64;
    let mut offset = 0_u64;
    for piece in package.chunks(PIECE) {
        let args =
            json!({"file": file, "offset": offset, "total": total, "data": hex::encode(piece)});
        ask(UPLOAD, args)?;
        offset = offset.saturating_add(piece.len() as u64);
    }
    let uploaded = started.elapsed();
    ask(
        tilo_action_policy::roles::governance::INSTALL_APP,
        json!({
            "app": app,
            "version": manifest.version,
            "surface": surface,
            "package": hex::encode(tapp.meta.id.0),
            "publisher": hex::encode(tapp.meta.root.publisher_identity),
            "file": file,
            "dev": manifest.dev.is_some(),
        }),
    )?;
    Ok(uploaded)
}

/// What a person reads when the workspace refused installing `app`: a workspace offers its
/// install only to those it lets install apps.
fn refusal(app: &str, refused: &ActionCallError) -> String {
    match refused {
        ActionCallError::UnknownAction | ActionCallError::NotPermitted => format!(
            "{app} is installed on this device, but this workspace does not let you install \
             apps, so it keeps no records here. An owner of the workspace can let you."
        ),
        other => format!(
            "{app} is installed on this device, and the workspace refused it: {}",
            other.said()
        ),
    }
}

#[cfg(test)]
#[path = "dev_builds_tests.rs"]
pub(super) mod tests;
