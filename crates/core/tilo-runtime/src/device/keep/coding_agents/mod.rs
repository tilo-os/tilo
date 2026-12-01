//! Coding agent harness protocols, model endpoints, and host egress adapter.
//!
//! Each coding harness runs in an isolated machine and reaches host services over
//! loopback served endpoints (`model`, `tilo`, `egress`) so credentials never enter
//! the machine:
//! - [`harness`] and [`claude_code`]: harness abstraction, command-line/env setup,
//!   and stream-JSON line reader.
//! - [`model_endpoint`] and [`openai_endpoint`]: Anthropic Messages and `OpenAI` Chat
//!   Completions wire codecs backed by the person's own model provider.
//! - [`egress`]: universal host-side HTTP & SSH dev-auth egress adapter.

pub mod claude_code;
pub mod egress;
pub mod harness;
pub mod model_endpoint;
pub mod openai_endpoint;

use std::sync::atomic::AtomicBool;

use serde_json::Value;

/// Placeholder token substituted by a served-run launcher with the loopback URL of `name`.
#[must_use]
pub fn placeholder(name: &str) -> String {
    format!("{{endpoint:{name}}}")
}

/// Request metadata forwarded from an isolated worker's loopback endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
}

/// Complete HTTP response returned to a worker's loopback endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointAnswer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl EndpointAnswer {
    #[must_use]
    pub fn plain(status: u16, text: &str) -> Self {
        Self {
            status,
            headers: vec![(
                "content-type".to_owned(),
                "text/plain; charset=utf-8".to_owned(),
            )],
            body: text.as_bytes().to_vec(),
        }
    }

    #[must_use]
    pub fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: value.to_string().into_bytes(),
        }
    }

    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.as_str())
    }
}

/// Synchronous request handler for a worker's served loopback endpoint.
pub type EndpointHandler =
    dyn Fn(&EndpointRequest, &[u8], &AtomicBool) -> EndpointAnswer + Send + Sync;
