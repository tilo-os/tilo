//! The one place a refusal becomes the text an MCP client reads.
//!
//! Each refusal starts with the code the API documents
//! (`docs/tilo-sh/errors.md`) and then what happened, so a caller that reads
//! the typed answer gets the code rather than a bare `failed`, and one that
//! reads the text still reads a sentence.

use super::BridgeError;

pub(crate) fn said(error: BridgeError) -> String {
    match error {
        BridgeError::Host(host) => host.said(),
        BridgeError::Bridge(message) => message,
        BridgeError::Uncorrelated => {
            "unavailable: The response did not match this action. Its outcome is unknown.".into()
        }
    }
}
