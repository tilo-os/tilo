//! One vault item's secret handed to a process of an app's own ([`workspace_vault::RELEASE`]).
//!
//! Some protocols need the raw secret inside the app's own process: a gateway login, voice, an
//! SSH or VNC handshake, a database login. A call the vault makes itself (a web call with the
//! key added where the vault is) cannot do that. So the app holds a read grant on that one item,
//! given once by its person as an asked record, and the release is addressed at the item
//! (`vault.item:<id>#release`), so the grant "Approve and grant" writes for it covers that item
//! alone.
//!
//! Whoever runs the process vouches for what it is ([`AppProcess`]): the device's daemon, which
//! started it and knows it by its pid. The item is handed over ([`Workspaces::release_to`]) only
//! where all of these hold:
//!
//! - the process is a sandboxed launch of the app's own package that a turn of work placed here
//!   ([`tilo_workspace_service::work::takes_turn`]): today its held connection, while this device holds the
//!   connection's lease. A process apps share (the desktop session, a tilolang process, a
//!   connector running inside the daemon) never receives a secret;
//! - this device may read the workspace's vault for the app;
//! - the vault keeps the item, and a grant of the workspace's lets the app read it.
//!
//! An app's held connection also keeps a secret it obtained or made itself ([`Workspaces::keep_for`],
//! [`workspace_vault::KEEP`]): an OAuth token, a key it generated. The item is the app's own, tagged
//! with its app and purpose, under the app's install grant as a login a page of its own keeps is,
//! so keeping it asks nobody, and neither does releasing it to that app again. Any other app is
//! asked for it as for every item.
//!
//! An app's held connection reaches the vault's web call the same way
//! ([`Workspaces::web_call_to`]): the vault makes the request, so the key never reaches the app,
//! and the grant "Approve and grant" writes covers that item at that place alone.
//!
//! The process's network is its package's grant, as for every launch: the item's places say only
//! where a secret the vault sends itself may go ([`workspace_vault::WEB_CALL`]).
//!
//! The secret is answered on that process's connection alone. Nothing here writes it down: the
//! item's uses say when, where and for which app, never what was handed. Every other caller of
//! the action reaches the vault's provider, which refuses it saying what is missing
//! ([`refusal_for`]).

use std::sync::Arc;

use accounts::vault_items::{Allowance, ItemFacts, ItemId, ItemKind, NewItem, Place, UsedFor};
use serde_json::Value;
use tilo_action_policy::{Answer, Context, Grantee, TreePath, decide};
use tilo_action_types::ActionKind;
use tilo_actions::InvocationId;
use tilo_actions::remote::asked::{AskedDispatch, AskedFacts, AskedRecords, Fact};
use tilo_actions::remote::{ActionCallError, ActionProvider, Caller, InvokeRequest, Pending};
use zeroize::Zeroizing;

use crate::person_vault::asked_of;
use tilo_workspace_records::vault::{
    self as workspace_vault, DeviceKey, Found, ItemRef, Kept, Released, VaultAction,
};
use tilo_workspace_service::work::Turn;

/// The name an app's asks are kept under in the store of asked records: a release of a vault
/// item, a web call that carries its key, and any other use its own process asks for
/// ([`Workspaces::ask_for_app`]).
pub(super) const VAULT_ASKS: &str = "vault-asks";

/// What a release is written down as among the item's uses.
const RELEASE_USE: &str = "tilo.vault/release";

/// What a person's, or a page's, call of a release or of an app's keep is refused with.
pub const BY_A_PERSON: &str = "This call is a person's, or a page's they opened. A person reads \
                               and keeps vault items in Passwords; the vault releases an item's \
                               secret to, and keeps an app's own secret for, only a sandboxed \
                               process of an app's own.";

/// What an agent's call of a release or of an app's keep is refused with.
pub const BY_AN_AGENT: &str = "An agent never holds a vault item's secret, and keeps none as an \
                               app's own. Use the item by its reference, as vault#web-call does, \
                               and the vault adds the secret where it is.";

/// What a keep that names no purpose, or one that is not a single short line, is refused with.
pub const NOT_A_PURPOSE: &str =
    "A secret an app keeps names what it keeps it for, such as `oauth-token`: one short line.";

/// What a release to the tilolang process of the app's own instances of an item the app did not
/// keep itself is refused with: one another app kept, the person kept, or one lent to the app.
#[must_use]
pub fn not_kept_by_the_app(app: &str) -> String {
    format!(
        "{app} asked from its tilolang process, which is released only the secrets {app} kept \
         itself. This item is another app's or the person's: a sandboxed process of {app}'s own \
         that a turn placed here may be lent it."
    )
}

/// What a keep whose `replacing` names an item the app did not keep for that purpose is refused
/// with.
#[must_use]
pub fn not_its_own(app: &str) -> String {
    format!(
        "{app} did not keep this item for that purpose, so it does not renew it. An app renews \
         only a secret it kept itself."
    )
}

/// What a release addressed at something that is no vault item is refused with.
pub const NOT_AN_ITEM: &str =
    "A release is addressed at the vault item it hands out: vault.item:<id>#release";

/// What a release of an item the workspace's vault does not keep is refused with.
pub const NOT_KEPT: &str = "This workspace's vault keeps no such item.";

/// What a release of a provider's grant is refused with where no account of the workspace names
/// it: the grant renews itself for an account, and is never handed out as it is.
pub const NO_ACCOUNT_FOR_GRANT: &str = "This sign-in is a provider's grant that no account of the workspace names, so it is not \
     released.";

/// What an app's call that reached the vault from a process apps share is refused with: the
/// desktop session, or code running inside this computer's daemon, such as a tilolang app's
/// connector. Only the device's daemon vouches for a process of the app's own, on that process's
/// own connection, so any call that reaches the vault's provider came from somewhere else.
#[must_use]
pub fn from_a_shared_process(app: &str) -> String {
    format!(
        "{app} asked from code running in a process apps share: the desktop session, or this \
         computer's daemon, where a tilolang app's connector runs. The vault releases an item \
         to, and keeps an app's own secret for, only a sandboxed process of {app}'s own that a \
         turn placed on this device; a connector gets one once it runs in a process of its own."
    )
}

/// What a release asked from a tilolang process is refused with.
#[must_use]
pub fn from_a_tilolang_process(app: &str) -> String {
    format!(
        "{app} asked from a tilolang process, which runs the code of the language every app \
         shares. The vault releases an item to, and keeps an app's own secret for, only a \
         sandboxed process of {app}'s own that a turn placed on this device."
    )
}

/// What a release asked from a launch of the app no turn placed (a window, a process started
/// for a call) is refused with.
#[must_use]
pub fn from_an_unplaced_process(app: &str) -> String {
    format!(
        "{app} asked from a window or a process started for a call, which no turn placed on this \
         device. The vault releases an item to, and keeps a secret of {app}'s own for, only \
         {app}'s held connection."
    )
}

/// What a release to a connection this device no longer holds is refused with.
#[must_use]
pub fn held_elsewhere(app: &str) -> String {
    format!(
        "{app}'s connection is held by another device now, so this device releases it nothing \
         and keeps nothing for it."
    )
}

/// What a release on a device that may not read the workspace's vault for the app is refused
/// with: why not, in the vault's own words.
#[must_use]
pub fn device_may_not_read(app: &str, why: &str) -> String {
    format!("This device may not read the workspace's vault for {app}: {why}")
}

/// What a release waits on while its person is asked whether the app may read the item.
#[must_use]
pub fn asked_first(app: &str) -> String {
    format!(
        "{app} may not read this vault item yet: your person is asked whether it may, once. Call \
         again once they allowed it."
    )
}

/// What an app's call its person declined is refused with: it is not asked again.
#[must_use]
pub fn declined_by_person(app: &str) -> String {
    format!(
        "{app} may not do this: your person declined. They can allow it where the workspace's \
         app permissions are."
    )
}

/// What a web call waits on while its person is asked whether the app may call that service with
/// that item: once per app, item and place.
#[must_use]
pub fn call_asked_first(app: &str) -> String {
    format!(
        "{app} may not call this service with this vault item yet: your person is asked whether \
         it may, once. Call again once they allowed it."
    )
}

/// Why `caller`'s release, which reached the vault's provider rather than the process it would
/// be answered to, is refused: every such caller is.
#[must_use]
pub fn refusal_for(caller: &Caller) -> String {
    let acting = caller.acting();
    if acting.is_agent() {
        return BY_AN_AGENT.to_owned();
    }
    match acting.app() {
        Some(app) => from_a_shared_process(app.as_str()),
        None => BY_A_PERSON.to_owned(),
    }
}

/// What process of the app asks for a release, as the daemon that started it knows it by its
/// pid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppProcess {
    /// A sandboxed launch of the app's own package, for the turn whose lease `lease` names.
    Placed { lease: String },
    /// A sandboxed launch of the app's own package no turn placed: a window, or a process
    /// started for a call.
    Unplaced,
    /// A process the daemon started for the app that is not its own instances' tilolang process:
    /// a task's host, a page's window, a connector.
    Tilolang,
    /// The tilolang process the daemon started to run this one app's instances alone. Its Rust
    /// host code keeps the app's own secrets and reads back what the app kept itself, to use
    /// them on the app's behalf (a connection, a signature); no value its tilolang code holds is
    /// ever one. It is released nothing else: no item another app kept, the person kept or lent
    /// it.
    OwnTilolang,
}

impl AppProcess {
    /// The app's held connection.
    #[must_use]
    pub fn connection(app: &str) -> Self {
        Self::Placed {
            lease: Turn::connection(app, Vec::new()).lease(),
        }
    }
}

/// Where a grant that lets an app read `item` stands in `workspace`'s policy: what "Approve and
/// grant" on an asked release writes, the release being addressed at the item.
pub(super) fn read_node(workspace: &str, item: &ItemRef) -> TreePath {
    TreePath::workspace(workspace)
        .app(workspace_vault::PROVIDER)
        .kind(workspace_vault::ITEM_KIND)
        .resource(item.to_string())
        .action(workspace_vault::RELEASE)
}

/// Whether `app` kept the item `facts` describe itself, for a purpose of its own: on its held
/// connection ([`workspace_vault::KEEP`]), or as a login a page of its own kept. An item adopted from
/// a device's old keeper also names the entry it was kept as, and the person kept it, so a
/// release of it still asks them.
pub(super) fn kept_by_app(facts: &ItemFacts, app: &str) -> bool {
    let purpose = workspace_vault::purpose_tag("");
    let adopted = workspace_vault::item_tag("");
    facts.tags.contains(&workspace_vault::app_tag(app))
        && facts.tags.iter().any(|tag| tag.starts_with(&purpose))
        && !facts.tags.iter().any(|tag| tag.starts_with(&adopted))
}

/// The longest purpose an app keeps a secret for, in characters.
const MAX_PURPOSE_CHARS: usize = 64;

/// `purpose` as an app names what it keeps a secret, or holds a device key, for: one short line.
fn purpose_of(purpose: &str) -> Result<String, ActionCallError> {
    let purpose = purpose.trim();
    if purpose.is_empty()
        || purpose.chars().count() > MAX_PURPOSE_CHARS
        || purpose.chars().any(char::is_control)
    {
        return Err(ActionCallError::refused(NOT_A_PURPOSE.to_owned()));
    }
    Ok(purpose.to_owned())
}

/// The context every device key is derived in: no other key of the device's is derived in it.
const DEVICE_KEY_CONTEXT: &str = "tilo.so 2026-11 device key of an app's own purpose v1";

/// The key the device whose key is `device` holds for `app`'s own `purpose` in `workspace`: each
/// part length-prefixed, so no two triples hash alike, under the device's own key as the secret
/// it is derived from. The device's key cannot be read back from it.
fn derive_device_key(
    device: &ed25519_dalek::SigningKey,
    (workspace, app, purpose): (&str, &str, &str),
) -> Zeroizing<[u8; 32]> {
    let secret = Zeroizing::new(device.to_bytes());
    let mut hasher = blake3::Hasher::new_derive_key(DEVICE_KEY_CONTEXT);
    hasher.update(secret.as_slice());
    for part in [workspace, app, purpose] {
        hasher.update(&u64::try_from(part.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    Zeroizing::new(*hasher.finalize().as_bytes())
}

/// What kind of item a person reads it as.
pub(super) const fn kind_word(kind: accounts::vault_items::ItemKind) -> &'static str {
    use accounts::vault_items::ItemKind;
    match kind {
        ItemKind::Login => "Login",
        ItemKind::Key => "Key",
        ItemKind::CodeGenerator => "Code generator",
        ItemKind::SshKey => "SSH key",
        ItemKind::Value => "Value",
        ItemKind::Note => "Note",
        ItemKind::Wifi => "Wi-Fi password",
    }
}

impl crate::PersonServices {
    /// Whether a grant of `workspace`'s lets `app` read `item`, spending it where it was given
    /// once.
    pub(super) async fn app_reads(&self, workspace: &str, app: &str, item: &ItemRef) -> bool {
        self.app_granted(
            workspace,
            app,
            &read_node(workspace, item),
            ActionKind::Read,
        )
        .await
    }

    /// Whether a grant of `workspace`'s lets `app`, acting by itself, take an action of `kind` at
    /// `node`. A grant given for one use ([`tilo_action_types::Lifetime::Once`]) that the answer
    /// rests on is taken back as it is used, so the next use is asked again.
    pub(super) async fn app_granted(
        &self,
        workspace: &str,
        app: &str,
        node: &TreePath,
        kind: ActionKind,
    ) -> bool {
        let Some(policy) = self.policy_of(workspace).await else {
            return false;
        };
        let decision = decide(
            policy.grants.iter(),
            &[Grantee::app(app)],
            node,
            kind,
            &Context::at(tilo_clock::unix_now_ms()),
        );
        let Some(grant) = decision
            .grant()
            .filter(|_| decision.answer == Answer::Allow)
        else {
            return false;
        };
        if grant.lifetime == tilo_action_types::Lifetime::Once {
            let grant = grant.id.clone();
            if let Err(error) = self.spend_once(workspace, &grant).await {
                // A use given once that another call took, or that cannot be taken back, is not
                // taken.
                tracing::warn!(app, %error, "a grant given once admits nothing more");
                return false;
            }
        }
        true
    }

    /// Vouch that `process` is `app`'s held connection in `workspace`, on this device, and that
    /// this device may read the workspace's vault for it: what a release, a find and a web call
    /// are answered to, and nothing else.
    pub(super) async fn held_connection(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
    ) -> Result<(), ActionCallError> {
        let refused = ActionCallError::refused;
        let lease = match process {
            AppProcess::Placed { lease } => lease,
            AppProcess::Unplaced => return Err(refused(from_an_unplaced_process(app))),
            AppProcess::Tilolang | AppProcess::OwnTilolang => {
                return Err(refused(from_a_tilolang_process(app)));
            }
        };
        let here = self.lease_device(workspace).await;
        let holder = self.lease_holder(workspace, lease).await.ok().flatten();
        if holder != Some(here) {
            return Err(refused(held_elsewhere(app)));
        }
        let cert = self.device_cert();
        let device = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace);
        self.using_vault(workspace, &device, Some(app), false)
            .await
            .map_err(|why| refused(device_may_not_read(app, &why)))?;
        Ok(())
    }

    /// Vouch that `process` may keep `app`'s own secrets and read them back: its held connection
    /// ([`Self::held_connection`]), or the tilolang process of the app's own instances on a
    /// device that may read the vault for it. `true` for that tilolang process, which is
    /// released only what the app kept itself.
    async fn keeps_own_secrets(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
    ) -> Result<bool, ActionCallError> {
        if *process != AppProcess::OwnTilolang {
            return self
                .held_connection((app, workspace), process)
                .await
                .map(|()| false);
        }
        let cert = self.device_cert();
        let device = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace);
        self.using_vault(workspace, &device, Some(app), false)
            .await
            .map_err(|why| ActionCallError::refused(device_may_not_read(app, &why)))?;
        Ok(true)
    }

    /// Write `request`, `app`'s call on its own process's connection, into the device's record
    /// of invocations as it ended, as every call the device is asked for is: without the
    /// arguments its action publishes as secret, and, for one that answers a secret, keeping of
    /// the answer only that it was given.
    fn note_own_call(
        &self,
        (app, workspace): (&str, &str),
        request: &InvokeRequest,
        ended: Result<Value, &ActionCallError>,
        answers_a_secret: bool,
    ) {
        let Some(records) = self.inner.invocations.get() else {
            return;
        };
        let invocation = request.invocation;
        let update = match ended {
            Ok(value) => tilo_actions::InvocationUpdate::Succeeded {
                invocation,
                output: tilo_actions::ActionOutput {
                    value: Some(value),
                    resources: Vec::new(),
                },
            },
            Err(error) => tilo_actions::InvocationUpdate::Failed {
                invocation,
                error: tilo_actions::ActionFailure {
                    code: error.code().to_owned(),
                    message: error.to_string(),
                    details: None,
                    retryable: false,
                },
            },
        };
        let person = hex::encode(self.device_cert().user_public_key);
        let caller = Caller::local_app(app)
            .acting_for(person)
            .in_workspace(workspace);
        let state = tilo_actions::remote::InvocationState::new(invocation, update);
        let route: Arc<dyn ActionProvider + Send + Sync> = Arc::new(Ended(state.clone()));
        records.record(
            &caller,
            &caller,
            request,
            Some(workspace),
            (route, caller.clone()),
        );
        if answers_a_secret {
            records.keep_secret(&invocation);
        }
        // The call ended as it was answered: its record says so now, not once a later read asked
        // the route how it stands.
        records.answered(state);
    }

    /// The item of `workspace`'s vault tagged for `app` and `purpose`, the newest such: what an
    /// app finds a secret it was moved to by. A read of the vault, not an action: only the app's
    /// held connection reaches it ([`Self::find_tagged`]).
    ///
    /// # Errors
    /// The vault does not open here or does not read.
    pub async fn item_tagged(
        &self,
        workspace: &str,
        app: &str,
        purpose: &str,
    ) -> Result<Option<ItemRef>, String> {
        self.tagged(workspace, app, purpose, None).await
    }

    /// The item of `workspace`'s vault tagged for `app`, `purpose` and `item`, when it keeps one:
    /// the item one entry of the device's old keeper was adopted as.
    async fn item_tagged_as(
        &self,
        workspace: &str,
        app: &str,
        purpose: &str,
        item: &str,
    ) -> Result<Option<ItemRef>, String> {
        self.tagged(workspace, app, purpose, Some(item)).await
    }

    /// The newest item of `workspace`'s vault whose tags hold those of `app`, `purpose` and,
    /// when named, `item`.
    ///
    /// A find is a read: a vault this device holds no keys for yet has kept nothing it could
    /// answer with, and it answers that without making any
    /// ([`tilo_workspace_service::workspaces::Workspaces::read_made_vault`]).
    /// Making the keys here would write the vault's key group on a read, which a device that
    /// keeps the vault only as a copy takes the workspace's write path for and waits on.
    async fn tagged(
        &self,
        workspace: &str,
        app: &str,
        purpose: &str,
        item: Option<&str>,
    ) -> Result<Option<ItemRef>, String> {
        let tags = [
            Some(workspace_vault::app_tag(app)),
            Some(workspace_vault::purpose_tag(purpose)),
            item.map(workspace_vault::item_tag),
        ];
        let Some(opened) = self.read_made_vault(workspace).await? else {
            return Ok(None);
        };
        let items = opened.items();
        Ok(items
            .facts()
            .into_iter()
            .filter(|facts| tags.iter().flatten().all(|tag| facts.tags.contains(tag)))
            .max_by_key(|facts| facts.added_unix)
            .and_then(|facts| ItemRef::from_id(facts.id.as_str())))
    }

    /// Answer `app`'s connection the reference of the item tagged for the app and purpose
    /// `request` names ([`workspace_vault::FIND`]): the item a secret the app was moved to is kept
    /// as. The app is the connection's, never the one the request names, so a call cannot read
    /// another app's tags. It reads the vault and releases nothing, so its person is not asked; a
    /// release of the item afterwards is, and names the asking app. Every process that is not the
    /// app's held connection is refused as a release's is, but the tilolang process of the app's
    /// own instances, which is answered only what the app kept itself.
    ///
    /// # Errors
    /// Refused for a process no turn placed here, a connection another device holds, and a device
    /// that may not read the vault for the app.
    pub async fn find_tagged(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<Found, ActionCallError> {
        let tilolang = self.keeps_own_secrets((app, workspace), process).await?;
        let VaultAction::Find { purpose, .. } = asked_of(request)? else {
            return Err(ActionCallError::UnknownAction);
        };
        let mut reference = self
            .item_tagged(workspace, app, &purpose)
            .await
            .map_err(ActionCallError::refused)?;
        if tilolang && let Some(found) = &reference {
            let id = ItemId::parse(found.id())
                .ok_or_else(|| ActionCallError::refused(not_kept_by_the_app(app)))?;
            let own = self
                .open_vault(workspace)
                .await
                .map_err(|why| ActionCallError::refused(device_may_not_read(app, &why)))?
                .items()
                .facts()
                .into_iter()
                .find(|facts| facts.id == id)
                .is_some_and(|facts| kept_by_app(&facts, app));
            if !own {
                // Its own process is answered only its own; it has kept nothing here.
                reference = None;
            }
        }
        Ok(Found { reference })
    }

    /// Keep `secret` in `workspace`'s vault as the item an app the person was moved to still
    /// needs, tagged with its app, its purpose and the item it was kept as, as the person: what
    /// the device's old keeper held. An item already tagged for that app, purpose and item is
    /// answered and nothing is added, so running it again does nothing. The vault keeps one item
    /// per entry: two entries of one purpose, such as an app's seeds, each become their own item.
    /// Only the person's own device adopts: `person` must be the person this device's certificate
    /// names.
    ///
    /// # Errors
    /// `person` is not this device's person, or the vault does not open, keep or read.
    pub async fn adopt_secret(
        &self,
        workspace: &str,
        person: &str,
        app: &str,
        purpose: &str,
        item: &str,
        secret: Zeroizing<String>,
    ) -> Result<ItemRef, String> {
        if person != hex::encode(self.device_cert().user_public_key) {
            return Err(
                "Only the person's own device adopts a keeper's secret into their vault".to_owned(),
            );
        }
        if let Some(kept) = self.item_tagged_as(workspace, app, purpose, item).await? {
            return Ok(kept);
        }
        let adding = VaultAction::Add {
            item: None,
            kind: workspace_vault::ItemKind::Value,
            belongs_to: Some(vec![format!("https://{app}")]),
            username: None,
            sent_in: None,
            algorithm: None,
            digits: None,
            period: None,
            title: None,
            notes: None,
            fields: None,
            tags: Some(vec![
                workspace_vault::app_tag(app),
                workspace_vault::purpose_tag(purpose),
                workspace_vault::item_tag(item),
            ]),
            generate: None,
            secret: Some(secret.to_string()),
        };
        let acting = tilo_member_types::Acting::person(person);
        self.changing_vault(workspace, (Some(&acting), None), |items| {
            crate::person_vault::add(items, adding)
        })
        .await
        .map(|view| view.reference)
    }

    /// Hand the secret of the item `request` is addressed at to `process`, a process of `app`'s
    /// own in `workspace` as the daemon that started it vouches for it, answered on its
    /// connection alone. The use is written into the item first, naming the app and never the
    /// secret.
    ///
    /// Where no grant lets the app read the item yet, its person is asked, once, as an asked
    /// record whose "Approve and grant" writes that grant; the call is refused saying so, and
    /// the app calls again once they allowed it.
    ///
    /// # Errors
    /// Refused, in words a person reads, for a process no turn placed here or one apps share,
    /// a connection another device holds, a device that may not read the vault for the app, an
    /// item the vault does not keep, and an item no grant lets the app read. The tilolang process
    /// of the app's own instances is refused every item the app did not keep itself, lent or not.
    pub async fn release_to(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<Released, ActionCallError> {
        let released = self.release_on((app, workspace), process, request).await;
        let ended = released.as_ref().map(|_| Value::Null);
        self.note_own_call((app, workspace), request, ended, true);
        released
    }

    async fn release_on(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<Released, ActionCallError> {
        let refused = ActionCallError::refused;
        let item =
            ItemRef::addressed(&request.target, workspace_vault::RELEASE).ok_or_else(|| {
                ActionCallError::InvalidRequest {
                    reason: NOT_AN_ITEM.to_owned(),
                }
            })?;
        let tilolang = self.keeps_own_secrets((app, workspace), process).await?;
        let cert = self.device_cert();
        let person = hex::encode(cert.user_public_key);
        let id = ItemId::parse(item.id()).ok_or_else(|| refused(NOT_KEPT.to_owned()))?;
        // The item's facts, and the secret it keeps, read without writing a use: a refusal made
        // below records nothing in the entry.
        let (facts, kept) = {
            let opened = self
                .open_vault(workspace)
                .await
                .map_err(|why| refused(device_may_not_read(app, &why)))?;
            let items = opened.items();
            let facts = items
                .facts()
                .into_iter()
                .find(|facts| facts.id == id)
                .ok_or_else(|| refused(NOT_KEPT.to_owned()))?;
            let kept = items
                .kept()
                .into_iter()
                .find(|(entry, _)| entry.id.0 == id.as_str())
                .map(|(entry, _)| entry.password)
                .ok_or_else(|| refused(NOT_KEPT.to_owned()))?;
            (facts, kept)
        };
        let caller = Caller::local_app(app)
            .acting_for(person.clone())
            .in_workspace(workspace);
        // What the app kept itself is its own, under its install grant: releasing it asks nobody.
        let own = kept_by_app(&facts, app);
        if tilolang && !own {
            return Err(refused(not_kept_by_the_app(app)));
        }
        if !own && !self.app_reads(workspace, app, &item).await {
            self.ask_release(workspace, &caller, request, &item, &facts)
                .await
                .map_err(refused)?;
            return Err(refused(asked_first(app)));
        }
        // A sign-in of an account this workspace keeps that its provider's page left is handed
        // out as the access token the grant holds now, renewed here: never the grant itself,
        // whose refresh token would sign in as the person for good. Which account names the
        // item is decided before the use is written, so a grant no account names is refused
        // with nothing recorded.
        let grant = accounts::Secret {
            password: String::new(),
            token: Some(kept),
        };
        let account = if account_credentials::oauth_tokens(&grant).is_some() {
            Some(
                self.workspace_accounts(workspace)
                    .await
                    .ok()
                    .and_then(|held| {
                        held.all().into_iter().find(|account| {
                            crate::person_settings::kept_sign_ins::sign_in_of(&account.config)
                                .as_ref()
                                == Some(&item)
                        })
                    })
                    .ok_or_else(|| refused(NO_ACCOUNT_FOR_GRANT.to_owned()))?,
            )
        } else {
            None
        };
        let what = format!("{app}'s connection");
        let released = self
            .changing_vault(workspace, (Some(caller.acting()), None), |items| {
                items.use_as_kept(
                    &id,
                    &facts.places,
                    app,
                    UsedFor {
                        using: RELEASE_USE,
                        what: &what,
                        allowed: (!own).then_some(Allowance::Always),
                    },
                )
            })
            .await
            .map_err(refused)?;
        let released = if let Some(account) = account {
            crate::person_settings::oauth_grant::signs_in_with(
                self.vault_for(workspace, caller.acting()),
                &self.workspace_root(workspace),
                &account,
                released,
            )
            .await
            .map_err(refused)?
        } else {
            released
        };
        let secret: Zeroizing<String> = released.secret;
        Ok(Released {
            secret: String::clone(&secret),
        })
    }

    /// Keep the secret `request` carries ([`workspace_vault::VaultAction::Keep`]) in `workspace`'s vault as
    /// `app`'s own, for `process`, a process of `app`'s own as the daemon that started it vouches
    /// for it: a value item tagged with the app and the purpose, titled with both for its
    /// person, answered by its reference and never by its secret. Where `replacing` names an
    /// item, or the app already keeps a value for that purpose, that item's secret is renewed in
    /// place. Nobody is asked: it is the app's own, under its install grant. The call is written
    /// down as the app's, acting for the device's person, and nothing writes the secret down.
    ///
    /// # Errors
    /// Refused, in words a person reads, as a release is for a process that is not the app's
    /// held connection here, and for a purpose that is no short line, a `replacing` the app did
    /// not keep for that purpose, and a secret the vault does not keep (empty, too long).
    pub async fn keep_for(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<Kept, ActionCallError> {
        let kept = self.keep_on((app, workspace), process, request).await;
        let ended = kept
            .as_ref()
            .map(|kept| serde_json::json!({"reference": kept.reference.to_string()}));
        self.note_own_call((app, workspace), request, ended, false);
        kept
    }

    async fn keep_on(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<Kept, ActionCallError> {
        let refused = ActionCallError::refused;
        self.keeps_own_secrets((app, workspace), process).await?;
        let VaultAction::Keep {
            purpose,
            value,
            replacing,
        } = asked_of(request)?
        else {
            return Err(ActionCallError::UnknownAction);
        };
        let purpose = purpose_of(&purpose)?;
        let tags = [
            workspace_vault::app_tag(app),
            workspace_vault::purpose_tag(&purpose),
        ];
        let own = |facts: &ItemFacts| {
            kept_by_app(facts, app) && tags.iter().all(|tag| facts.tags.contains(tag))
        };
        let kept = self
            .open_vault(workspace)
            .await
            .map_err(|why| refused(device_may_not_read(app, &why)))?
            .items()
            .facts();
        let replacing = match &replacing {
            Some(item) => {
                let id = ItemId::parse(item.id()).ok_or_else(|| refused(NOT_KEPT.to_owned()))?;
                let facts = kept
                    .iter()
                    .find(|facts| facts.id == id)
                    .ok_or_else(|| refused(NOT_KEPT.to_owned()))?;
                if !own(facts) {
                    return Err(refused(not_its_own(app)));
                }
                Some(id)
            }
            None => kept
                .iter()
                .filter(|facts| facts.kind == ItemKind::Value && own(facts))
                .max_by_key(|facts| facts.added_unix)
                .map(|facts| facts.id.clone()),
        };
        let place = Place::parse(&format!("https://{app}"))
            .map_err(|_| refused(format!("{app} is no app the vault keeps a secret for")))?;
        let item = NewItem::new(ItemKind::Value, vec![place], String::new(), value);
        let title = format!("{app} · {}", purpose.replace(['-', '_'], " "));
        let person = hex::encode(self.device_cert().user_public_key);
        let caller = Caller::local_app(app)
            .acting_for(person)
            .in_workspace(workspace);
        let kept = self
            .changing_vault(workspace, (Some(caller.acting()), None), |items| {
                items.keep_tagged(&tags, replacing.as_ref(), item, &title)
            })
            .await
            .map_err(refused)?;
        let reference = ItemRef::from_id(kept.id.as_str())
            .ok_or_else(|| refused("the kept item has no reference".to_owned()))?;
        Ok(Kept { reference })
    }

    /// The key this device holds for `app`'s own `purpose` in `workspace`
    /// ([`workspace_vault::DEVICE_KEY`]), answered to `process`: derived from the device's own key,
    /// so the same on every ask here and different on every other device, for every other app,
    /// purpose and workspace, and kept nowhere. Nobody is asked: it is no item of the vault, and
    /// says nothing of the device's key. The call is written down as the app's, as its keep is,
    /// and the key is not.
    ///
    /// # Errors
    /// Refused, in the words a keep is, for a process no turn placed here or one apps share, a
    /// connection another device holds, and a purpose that is no short line.
    pub async fn device_key_for(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<DeviceKey, ActionCallError> {
        let derived = self.device_key_on((app, workspace), process, request).await;
        let ended = derived.as_ref().map(|_| Value::Null);
        self.note_own_call((app, workspace), request, ended, true);
        derived
    }

    async fn device_key_on(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Result<DeviceKey, ActionCallError> {
        let refused = ActionCallError::refused;
        match process {
            AppProcess::OwnTilolang => {}
            AppProcess::Placed { lease } => {
                let here = self.lease_device(workspace).await;
                let holder = self.lease_holder(workspace, lease).await.ok().flatten();
                if holder != Some(here) {
                    return Err(refused(held_elsewhere(app)));
                }
            }
            AppProcess::Unplaced => return Err(refused(from_an_unplaced_process(app))),
            AppProcess::Tilolang => return Err(refused(from_a_tilolang_process(app))),
        }
        let VaultAction::DeviceKey { purpose } = asked_of(request)? else {
            return Err(ActionCallError::UnknownAction);
        };
        let purpose = purpose_of(&purpose)?;
        let key = derive_device_key(self.host_key(), (workspace, app, &purpose));
        Ok(DeviceKey {
            key: hex::encode(key.as_slice()),
        })
    }

    /// Ask the person `caller` acts for whether its app may read `item`, as an asked record
    /// whose "Approve and grant" writes the grant on that item alone: unless one asks already.
    async fn ask_release(
        &self,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
        item: &ItemRef,
        facts: &accounts::vault_items::ItemFacts,
    ) -> Result<(), String> {
        let app = caller
            .acting()
            .app()
            .map(ToString::to_string)
            .unwrap_or_default();
        let title = if facts.title.trim().is_empty() {
            "a vault item".to_owned()
        } else {
            facts.title.clone()
        };
        let places: Vec<&str> = facts.places.iter().map(Place::as_str).collect();
        let asked = AskedFacts {
            words: format!(
                "{app} asks to read {title} in its own connection, for a protocol that needs \
                 the secret there. Approve and grant, and it reads this one item each time its \
                 connection starts."
            ),
            on: Some(title),
            facts: vec![
                Fact::new("Item", kind_word(facts.kind)),
                Fact::new("Belongs to", places.join(" ")),
            ],
            name: tilo_actions::action_label(workspace_vault::RELEASE),
            verb: "read".to_owned(),
            plural: Some("this vault item".to_owned()),
            kind: workspace_vault::ITEM_KIND.to_owned(),
            effect: Some(tilo_actions::ActionKind::Read),
            ..AskedFacts::default()
        };
        let request = InvokeRequest {
            target: item.target(workspace_vault::RELEASE),
            ..request.clone()
        };
        self.ask_for_app(workspace, caller, &request, asked).await
    }

    /// Ask the person `caller` acts for whether its app may make `request`, which the app's own
    /// process made and the workspace grants it no use of yet, as an asked record shown as
    /// `asked` says: unless the same app's ask of the same target waits already. Their answer
    /// runs nothing. "Approve and grant" writes the grant on that action for the app alone, and
    /// the app calls again on its own connection.
    ///
    /// # Errors
    /// This device keeps no asked records, or the record was not written.
    pub async fn ask_for_app(
        &self,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
        asked: AskedFacts,
    ) -> Result<(), String> {
        let asked = AskedFacts {
            by: tilo_workspace_service::workspaces::asking::asked_by(caller),
            ..asked
        };
        let app = caller.acting().app().map(ToString::to_string);
        // Their decline is the refusal it wrote, under the id an approve and grant writes: it
        // stands, unasked, until they change it where the workspace's app permissions are.
        let person = caller.acting_for_person().unwrap_or_default().to_owned();
        let refusal = tilo_remote_actions::asked::asked_grant(
            workspace,
            request,
            &asked,
            (Answer::Deny, &person),
        )
        .map_err(|error| error.to_string())?;
        let declined = self.policy_of(workspace).await.is_some_and(|policy| {
            policy
                .grants
                .iter()
                .any(|grant| grant.id == refusal.id && grant.answer == Answer::Deny)
        });
        if declined {
            return Err(declined_by_person(app.as_deref().unwrap_or_default()));
        }
        let (store, records) = self
            .vault_asks()
            .ok_or("This device keeps no asked records, so nobody can be asked")?;
        let waits = store.waiting_in(workspace).into_iter().any(|waiting| {
            waiting.caller.acting().app().map(ToString::to_string) == app
                && store
                    .kept_ask(&waiting.asked.record)
                    .is_some_and(|kept| kept.request.target == request.target)
        });
        if waits {
            return Ok(());
        }
        records
            .write_asked(workspace, caller, request, &asked)
            .map(drop)
    }

    /// The caller an app's own process acts as when it asks its person: the app, acting for this
    /// device's person, in `workspace`.
    #[must_use]
    pub fn app_asking(&self, app: &str, workspace: &str) -> Caller {
        Caller::local_app(app)
            .acting_for(hex::encode(self.device_cert().user_public_key))
            .in_workspace(workspace)
    }

    /// The store an app's asks are kept in, and the records they are written through: once the
    /// host named its store.
    pub(super) fn vault_asks(
        &self,
    ) -> Option<(
        Arc<tilo_remote_actions::asked::AskedStore>,
        Arc<dyn AskedRecords>,
    )> {
        let store = self.asked_store()?;
        let records = self.inner.vault_asks.get()?.1.clone();
        Some((store, records))
    }

    /// Write an app's asks into `store`, answered through [`VaultAsks`]: once, however many of
    /// the host's dispatches the store hands its records.
    pub(super) fn keep_vault_asks_in(&self, store: &Arc<tilo_remote_actions::asked::AskedStore>) {
        if self.inner.vault_asks.get().is_some() {
            return;
        }
        let dispatch: Arc<dyn AskedDispatch> = Arc::new(VaultAsks(self.downgrade()));
        let records = self.told(store.for_dispatch(VAULT_ASKS, Arc::downgrade(&dispatch)));
        let _ = self.inner.vault_asks.set((dispatch, records));
    }
}

/// Where the record of a call on an app's own connection says it ran: the call ended as it was
/// answered, so there is nothing to follow or stop.
struct Ended(tilo_actions::remote::InvocationState);

impl ActionProvider for Ended {
    fn query(
        &self,
        _: &Caller,
        _: tilo_actions::remote::CatalogueQuery,
    ) -> Pending<Result<tilo_actions::remote::CataloguePage, ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn invoke(
        &self,
        _: &Caller,
        _: InvokeRequest,
    ) -> Pending<Result<tilo_actions::remote::InvocationReceipt, ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn observe(
        &self,
        _: &Caller,
        id: &InvocationId,
    ) -> Option<tilo_actions::remote::InvocationState> {
        (self.0.update.invocation() == *id).then(|| self.0.clone())
    }

    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }
}

/// The dispatch an app's asked use is kept under ([`Workspaces::ask_for_app`]). Its person's
/// answer runs nothing: a secret never goes to a record, and a join is the app's own to make, so
/// their "Approve and grant" is the whole of it, written before this hears of it, and the app
/// calls again on its own connection.
struct VaultAsks(crate::WeakPersonServices);

impl VaultAsks {
    /// Forget the record `request`'s approve names: its answer is in.
    fn settle(&self, request: &InvokeRequest) {
        if let (Some(workspaces), Some(approval)) = (self.0.upgrade(), request.approval())
            && let Some(store) = workspaces.asked_store()
        {
            store.settled(&approval.record);
        }
    }
}

impl AskedDispatch for VaultAsks {
    fn context(&self, _: InvocationId) -> Value {
        Value::Null
    }

    fn runs_nothing(&self) -> bool {
        true
    }

    fn readmit(
        &self,
        _: &Caller,
        request: InvokeRequest,
        _: &Value,
    ) -> Result<(), ActionCallError> {
        self.settle(&request);
        Ok(())
    }

    fn declined(&self, _: &Caller, _: InvocationId) -> Result<(), ActionCallError> {
        Ok(())
    }
}

#[cfg(all(test, feature = "agents"))]
#[path = "release_tests.rs"]
pub(crate) mod release_tests;
