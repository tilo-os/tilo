//! What the device that started a person's connection program attests about it: which package,
//! by its content hash, which file inside it the program runs, under which interpreter the
//! system ships, and the delegation it runs under.
//!
//! A person hands one of their connections to an app's program (a chat bridge's bot) by a
//! delegation the workspace keeps. The program then acts for them through the app, and every
//! call it makes carries this statement, signed by the key of the device that started it. The
//! program never makes it: the daemon does, from what the launcher verified, so a host deciding
//! the call checks what ran against what the workspace installed, not what the program says.
//!
//! This module holds the statement and its exact bytes. Signing it with a device key and
//! checking it are the identity layer's (`tilo_server_protocol::launch`).

use serde::{Deserialize, Serialize};

/// Domain separator for a device's signature over a launch it attests: the next version of the
/// app invocation signatures ([`super::signed_invocation::APP_INVOCATION_SIGNATURE_DOMAIN`]),
/// which a call made through an app is signed under, so neither checks as the other.
pub const LAUNCH_ATTESTATION_SIGNATURE_DOMAIN: &[u8] = b"tilo-invocation-v3\0";

/// An interpreter the system image ships: where it is and the SHA-256 of its file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ShippedRuntime {
    /// The interpreter's path in the image.
    pub path: String,
    /// The SHA-256 of the interpreter's file, as the device read it.
    pub sha256: [u8; 32],
}

/// What a device states about a program it started for a connection's holder.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LaunchStatement {
    /// The workspace the program acts in, as its id's text.
    pub workspace: String,
    /// The app whose package the program is, by its id.
    pub app: String,
    /// The package's content hash (the BLAKE3 of its signed root): the copy the device ran from.
    pub package: [u8; 32],
    /// The file inside the package the program runs, by its path in the package.
    pub entry: String,
    /// The interpreter the program runs under, one the image ships; `None` for a native program.
    pub runtime: Option<ShippedRuntime>,
    /// The person whose connection the program keeps, by person id.
    pub holder: String,
    /// The connection the delegation names.
    pub connection: String,
    /// The line the device handed this launch, by the nonce it registered for it ([`Lines`]): the
    /// statement holds only on that line, and only while it is open.
    pub line: [u8; 32],
    /// The device's clock when it started the program, in ns since the epoch.
    pub issued_at_ns: u64,
    /// The key that signs: the one the carried certificate certifies.
    pub signer: [u8; 32],
}

impl LaunchStatement {
    /// The bytes the device's key signs: the domain separator and the BLAKE3 hash of the
    /// statement's exact encoding.
    #[must_use]
    pub fn signing_message(&self) -> Vec<u8> {
        let mut message = LAUNCH_ATTESTATION_SIGNATURE_DOMAIN.to_vec();
        message.extend_from_slice(blake3::hash(&self.encode()).as_bytes());
        message
    }

    /// The statement's one encoding: every field in order, each text length prefixed, so two
    /// statements encode alike only when they are alike.
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(256);
        text(&mut out, &self.workspace);
        text(&mut out, &self.app);
        out.extend_from_slice(&self.package);
        text(&mut out, &self.entry);
        match &self.runtime {
            None => out.push(0),
            Some(runtime) => {
                out.push(1);
                text(&mut out, &runtime.path);
                out.extend_from_slice(&runtime.sha256);
            }
        }
        text(&mut out, &self.holder);
        text(&mut out, &self.connection);
        out.extend_from_slice(&self.line);
        out.extend_from_slice(&self.issued_at_ns.to_le_bytes());
        out.extend_from_slice(&self.signer);
        out
    }
}

/// The lines a device handed the connection programs it started, each by the nonce a
/// [`LaunchStatement`] names: open while its launch runs, closed when it ends. The host that
/// decides a program's calls takes its statement only on an open line of these that the statement
/// names, so the statement is never a token that holds by itself.
#[derive(Clone, Debug, Default)]
pub struct Lines(std::sync::Arc<std::sync::Mutex<std::collections::HashSet<[u8; 32]>>>);

impl Lines {
    /// Open a new line, by a fresh nonce.
    #[must_use]
    pub fn open(&self) -> OpenLine {
        // Two random v4 ids: 244 random bits, from the same source every invocation id takes.
        let mut nonce = [0; 32];
        nonce[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        nonce[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        self.held().insert(nonce);
        OpenLine {
            nonce,
            lines: self.clone(),
        }
    }

    /// The line `nonce` names, while it is open.
    #[must_use]
    pub fn line(&self, nonce: [u8; 32]) -> Option<OpenLine> {
        self.held().contains(&nonce).then(|| OpenLine {
            nonce,
            lines: self.clone(),
        })
    }

    /// Close the line `nonce` names: a statement naming it holds on it no more.
    pub fn close(&self, nonce: [u8; 32]) {
        self.held().remove(&nonce);
    }

    /// Whether `line` is one of these lines and still open.
    #[must_use]
    pub fn is_open(&self, line: &OpenLine) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &line.lines.0) && self.held().contains(&line.nonce)
    }

    fn held(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<[u8; 32]>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// One line of a device's [`Lines`], as the caller of a call that came on it carries it.
#[derive(Clone, Debug)]
pub struct OpenLine {
    nonce: [u8; 32],
    lines: Lines,
}

impl OpenLine {
    /// The nonce the line is registered by.
    #[must_use]
    pub const fn nonce(&self) -> [u8; 32] {
        self.nonce
    }

    /// Close this line: a statement naming it holds on it no more ([`Lines::close`]).
    pub fn close(&self) {
        self.lines.close(self.nonce);
    }
}

impl PartialEq for OpenLine {
    fn eq(&self, other: &Self) -> bool {
        self.nonce == other.nonce && std::sync::Arc::ptr_eq(&self.lines.0, &other.lines.0)
    }
}

impl Eq for OpenLine {}

impl std::hash::Hash for OpenLine {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.nonce.hash(state);
    }
}

/// `text`, length prefixed.
fn text(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&u64::try_from(text.len()).unwrap_or(u64::MAX).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

/// Whether `entry` names a file inside a package rather than a path anywhere: relative, with
/// every part a plain name (no `.`, `..`, empty part or backslash).
#[must_use]
pub fn entry_stays_inside(entry: &str) -> bool {
    !entry.is_empty()
        && !entry.starts_with('/')
        && !entry.contains(['\\', '\0'])
        && entry
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// A [`LaunchStatement`], the device's signature over it and the device's certificate.
/// Decoded, it is only what it claims: nothing in it is trusted until the identity layer
/// verified the signature, the certificate and what it names against the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SignedLaunch {
    statement: LaunchStatement,
    signature: Vec<u8>,
    signer_cert: Vec<u8>,
}

impl SignedLaunch {
    /// `statement` with the `signature` its signer made over
    /// [`LaunchStatement::signing_message`], and `signer_cert`, the signer's certificate in its
    /// binary encoding.
    #[must_use]
    pub fn new(statement: LaunchStatement, signature: [u8; 64], signer_cert: Vec<u8>) -> Self {
        Self {
            statement,
            signature: signature.to_vec(),
            signer_cert,
        }
    }

    /// What the device claims to have started. Trust it only once verified.
    #[must_use]
    pub const fn statement(&self) -> &LaunchStatement {
        &self.statement
    }

    /// The signature, where it has a signature's length.
    #[must_use]
    pub fn signature(&self) -> Option<[u8; 64]> {
        self.signature.as_slice().try_into().ok()
    }

    /// The signer's certificate in its binary encoding.
    #[must_use]
    pub fn signer_cert(&self) -> &[u8] {
        &self.signer_cert
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_a_file_inside_its_package_never_a_path_out_of_it() {
        for inside in ["main.js", "bridge/main.js", "a.b/c"] {
            assert!(entry_stays_inside(inside), "{inside}");
        }
        for outside in [
            "",
            "/usr/bin/bun",
            "../other/main.js",
            "bridge/../../x",
            "./main.js",
            "bridge//main.js",
            "bridge\\main.js",
            "main.js/",
        ] {
            assert!(!entry_stays_inside(outside), "{outside}");
        }
    }
}
