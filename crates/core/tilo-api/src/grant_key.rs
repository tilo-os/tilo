//! The key of one grant: what the server acts with, and the only thing.
//!
//! The server holds no device of anyone. When a person approves an agent, the
//! server generates a key for that one grant, and the person's own Tilo
//! certifies it with their root as an agent's grant
//! ([`tilo_user_identity::AgentScope`]): it reaches the workspaces the person
//! chose (all of them and new ones, or one), and it expires — but for an API
//! key the person creates for their own backend that reaches all of them (a
//! server key), which lasts until they revoke it unless they chose an expiry
//! ([`tilo_user_identity::DeviceCapabilities::server_key`]). Everything the
//! server then does for the agent (listing and making workspaces on the
//! person's hosts, opening sessions at their runtime) it does as that key,
//! and every host and runtime checks the certificate, its scope and the
//! person's revocations themselves. Revoking the grant forgets the key.

use std::time::Duration;
use tilo_user_identity::{AgentScope, DeviceCert};

/// How long the person is asked to let a grant last: a day short of the
/// most a grant's certificate may (90 days), so a page whose clock runs
/// behind the server's still certifies it. Past it the agent's tokens stop
/// working and it asks the person again.
pub const GRANT_LIFETIME: Duration = Duration::from_secs(89 * 24 * 60 * 60);

/// A grant's key and the person's certificate for it.
#[derive(Clone)]
pub struct GrantKey {
    key: ed25519_dalek::SigningKey,
    cert: DeviceCert,
    scope: AgentScope,
    browser_pages: bool,
    /// What its person approved it as ("Linear import"), when known: the
    /// name its workspaces list it by.
    name: Option<String>,
}

impl std::fmt::Debug for GrantKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrantKey")
            .field("device", &hex::encode(self.cert.device_public_key))
            .field("person", &hex::encode(self.cert.user_public_key))
            .field("scope", &self.cert.capabilities.agent)
            .field("browser_pages", &self.browser_pages)
            .finish_non_exhaustive()
    }
}

/// Why a certificate is not the one asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl GrantKey {
    /// A fresh key for a grant not certified yet.
    ///
    /// # Errors
    /// The system's random source failed.
    pub fn generate() -> std::io::Result<ed25519_dalek::SigningKey> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed)?;
        Ok(ed25519_dalek::SigningKey::from_bytes(&seed))
    }

    /// `key` with `cert`, which must certify it as an agent's grant that
    /// holds at `now_ns` and reaches no more than `asked`: what the person
    /// was asked to approve, or less of it where they chose so. It is a
    /// server key exactly when one was asked for (`server_key`), and lets
    /// the key operate web pages in Browser only where the person was asked
    /// for that (`browser_pages`).
    ///
    /// # Errors
    /// The certificate is for another key or reaches more than was asked, is
    /// no grant, is a server key when none was asked for or the reverse,
    /// operates web pages when the person was not asked for that, or does
    /// not hold.
    pub fn new(
        key: ed25519_dalek::SigningKey,
        cert: DeviceCert,
        asked: &AgentScope,
        server_key: bool,
        browser_pages: bool,
        now_ns: u64,
    ) -> Result<Self, Refused> {
        if cert.device_public_key != key.verifying_key().to_bytes() {
            return Err(Refused("the certificate is for another key".into()));
        }
        if cert.capabilities.server_key != server_key {
            return Err(Refused(if server_key {
                "the certificate is no server key".into()
            } else {
                "a server key is certified only for an API key".into()
            }));
        }
        if cert.capabilities.browser_pages && !browser_pages {
            return Err(Refused(
                "the certificate operates web pages, which the person was not asked for".into(),
            ));
        }
        let certified = cert
            .capabilities
            .agent
            .as_ref()
            .filter(|certified| certified.within(asked))
            .cloned();
        let Some(scope) = certified else {
            return Err(Refused(
                "the certificate does not grant what was approved".into(),
            ));
        };
        tilo_user_identity::verify_device_cert_at(&cert, now_ns)
            .map_err(|error| Refused(format!("the certificate does not hold: {error}")))?;
        Ok(Self {
            key,
            browser_pages: cert.capabilities.browser_pages,
            cert,
            scope,
            name: None,
        })
    }

    /// The person deleting `workspace` at `at_ns`, signed by this key: what their workspace's
    /// members' devices check against the owner their copies name, so only the owner's deletion
    /// ends their copies.
    ///
    /// # Errors
    /// The certificate does not encode.
    pub fn deletion(
        &self,
        workspace: tilo_server_protocol::WorkspaceId,
        at_ns: u64,
    ) -> Result<tilo_server_protocol::ended::WorkspaceDeletion, String> {
        tilo_server_protocol::ended::WorkspaceDeletion::signed(
            workspace,
            at_ns,
            self.cert.clone(),
            &self.key,
        )
        .map_err(|error| error.to_string())
    }

    /// A grant as the store keeps it: the key's 32 secret bytes and the
    /// certificate's canonical encoding. Not checked against the clock: a
    /// kept grant that expired is still read, to be refused where it is used.
    ///
    /// # Errors
    /// The bytes are not a key and a grant certificate for it.
    pub fn from_kept(secret: &[u8], cert: &[u8]) -> Result<Self, Refused> {
        let secret: [u8; 32] = secret
            .try_into()
            .map_err(|_| Refused("a kept grant key is 32 bytes".into()))?;
        let key = ed25519_dalek::SigningKey::from_bytes(&secret);
        let cert: DeviceCert = tilo_user_identity::canonical::from_canonical_bytes(cert)
            .map_err(|error| Refused(format!("a kept grant certificate: {error}")))?;
        let issued = cert.issued_at_ns;
        Self::held(key, cert, issued)
    }

    /// A key its holder brings, with the certificate the person's root (or a
    /// key of theirs) gave it: an agent's grant within its scope, or a device
    /// of the person's own, which reaches all their workspaces as they do.
    /// This is how the API is served in process, as the holder's own key
    /// ([`crate::direct`]).
    ///
    /// # Errors
    /// The certificate is not for this key, or does not hold at `now_ns`.
    pub fn held(
        key: ed25519_dalek::SigningKey,
        cert: DeviceCert,
        now_ns: u64,
    ) -> Result<Self, Refused> {
        if let Some(scope) = cert.capabilities.agent.clone() {
            let (server_key, browser_pages) = (
                cert.capabilities.server_key,
                cert.capabilities.browser_pages,
            );
            return Self::new(key, cert, &scope, server_key, browser_pages, now_ns);
        }
        if cert.device_public_key != key.verifying_key().to_bytes() {
            return Err(Refused("the certificate is for another key".into()));
        }
        tilo_user_identity::verify_device_cert_at(&cert, now_ns)
            .map_err(|error| Refused(format!("the certificate does not hold: {error}")))?;
        Ok(Self {
            key,
            browser_pages: false,
            cert,
            scope: AgentScope::AllWorkspaces,
            name: None,
        })
    }

    #[must_use]
    pub fn secret(&self) -> [u8; 32] {
        self.key.to_bytes()
    }

    /// The certificate's canonical encoding, for the store.
    #[must_use]
    pub fn cert_bytes(&self) -> Vec<u8> {
        tilo_user_identity::canonical::canonical_bytes(&self.cert).unwrap_or_default()
    }

    #[must_use]
    pub const fn key(&self) -> &ed25519_dalek::SigningKey {
        &self.key
    }

    #[must_use]
    pub const fn cert(&self) -> &DeviceCert {
        &self.cert
    }

    /// The key, approved as `name`.
    #[must_use]
    pub fn named(self, name: &str) -> Self {
        let name = name.trim();
        Self {
            name: (!name.is_empty()).then(|| name.to_owned()),
            ..self
        }
    }

    /// The name its workspaces list it by: the one its person approved it
    /// as, else its certificate's label.
    #[must_use]
    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.cert.device_label)
    }

    /// The person, by their identity root key, hex.
    #[must_use]
    pub fn person(&self) -> String {
        hex::encode(self.cert.user_public_key)
    }

    /// What the grant reaches: the scope the person certified, which is what
    /// the server holds to from then on.
    #[must_use]
    pub fn scope(&self) -> AgentScope {
        self.scope.clone()
    }

    /// Whether the person let this key operate web pages in Browser.
    #[must_use]
    pub const fn browser_pages(&self) -> bool {
        self.browser_pages
    }

    /// Whether the certificate still holds at `now_ns`.
    #[must_use]
    pub fn holds(&self, now_ns: u64) -> bool {
        tilo_user_identity::verify_device_cert_at(&self.cert, now_ns).is_ok()
    }
}
