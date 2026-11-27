//! What the API takes and answers, as types: every answer goes out through
//! one of them ([`typed`]), and the `OpenAPI` description's schemas are made from
//! the same types ([`schemas`]), so the two cannot differ.
//!
//! Fields an app types itself (a resource's fields, an action's result) are
//! JSON as the app gives them; their types are the app's surface, which the
//! description carries per app ([`super::openapi`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::tree::answers::{ActionAnswer, ActionRow, Listing, Resource};

/// Every refusal, whatever route it came from.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Error {
    pub error: ErrorBody,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct ErrorBody {
    /// Stable and typed: what a program branches on.
    pub code: String,
    /// For people.
    pub message: String,
    /// Calls that would work, each a sentence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_steps: Vec<String>,
    /// How long to wait before the same call works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    /// When the key was revoked, for `key_revoked`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_ms: Option<u64>,
    /// When the key expired, for `key_expired`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired_at_ms: Option<u64>,
    /// The action refused, with what it takes, for an action's refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ActionRow>,
}

/// `GET /v1`.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ApiInfo {
    /// The API's major version: `"1"`.
    pub api_version: String,
    /// The server's build.
    pub server: String,
    /// What the key sent reaches, when one was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyRow>,
}

pub use crate::server::Workspace;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct KeyRow {
    pub grant: String,
    pub name: String,
    /// `all` or the one workspace it reaches.
    pub scope: String,
    /// `agent`, `key` or `minted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at_ms: Option<u64>,
    /// The person's device that approved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at_ms: Option<u64>,
    /// `null` for a key that lasts until revoked.
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
    #[serde(default)]
    pub browser_pages: bool,
}

/// What an app's window shows for a resource: its view's semantic lines, the
/// same ones an MCP client's `tilo_view` prints, and a picture with `picture`.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct View {
    /// The lines, in reading order, one node each:
    /// `<role> "<name>" = "<value>" [state]`, indented by depth.
    pub text: String,
    pub path: String,
    /// The app whose window shows it.
    pub app: String,
    /// Whether the lines are of the resource or of the window it could not show.
    pub shown: String,
    /// The same view as a tree: each node's role, name, value, state, bounds and action.
    #[serde(default)]
    pub tree: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<u64>,
    /// The view's size, in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<[f64; 2]>,
    /// Where the view stands in the app's window, in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_origin: Option<[f64; 2]>,
    /// The revision of the document the view shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Where the picture is kept, as a content address, when one was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Program {
    /// tilolang: `notes.notebook.notes.filter(.pinned)`.
    pub program: String,
    /// The program session it continues, as an earlier answer named it: the
    /// `let`s its programs bound, the references its answers showed (`n3`),
    /// and the steps `undo` and `history task` take back and list. Without
    /// it the program starts a new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ProgramAnswer {
    /// `ok`, `waiting` (for its person's yes: `text` names where they answer, and it runs
    /// once they approve) or `failed`.
    pub status: String,
    /// The program's answer, a line per element.
    #[serde(default)]
    pub output: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<u64>,
    /// Why it failed: the trap's words, or what did not compile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    /// Every step of the run that changed something, oldest first.
    #[serde(default)]
    pub steps: Vec<Value>,
    /// What a person reads: the answer's lines, each resource by its
    /// reference (`n3`).
    #[serde(default)]
    pub text: String,
    /// The program session it ran in: send it with the next program to
    /// continue it.
    #[serde(default)]
    pub session: String,
}

/// A content put: where an unfinished one stands, and what every byte of it
/// is once the last piece answered.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PutContent {
    /// How many bytes the whole file is.
    pub size: u64,
    /// How many of them are there: the next piece goes at this offset.
    pub offset: u64,
    /// `tilo.content:<hash>`, once every byte is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// One event of a workspace's stream, or of a webhook's delivery.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    /// The cursor after it: `Last-Event-ID` resumes there.
    pub id: String,
    /// `change`, `invocation` or `presence`.
    #[serde(rename = "type")]
    pub kind: String,
    pub workspace: String,
    /// The event as its kind gives it.
    pub data: Value,
}

/// One turn asked of the person's own model, which the server that keeps
/// their workspace asks with the key their vault keeps there: the
/// conversation as the model service takes it. The answer streams as
/// server-sent events: `text` and `reasoning` each carry `{"text": …}`, what
/// the model wrote since the event before; `answer` ends the stream with the
/// whole turn, `{"Ok": {"message", "stop_reason", "usage"}}` or
/// `{"Err": {"kind", "message"}}`, the kind telling a caller what to do
/// (`no_provider`: none set up yet; `authentication`: no key kept); `error`
/// ends it with a refusal of the API's own shape.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ModelAsk {
    /// The conversation: each `{"role", "content"}`, the role `system`,
    /// `user`, `assistant` or `tool`.
    pub messages: Vec<Value>,
    /// The tools the model may call, each `{"name", "description",
    /// "input_schema"}`.
    #[serde(default)]
    pub tools: Vec<Value>,
    /// `auto`, `required` or `none`.
    pub tool_choice: String,
    /// The most tokens the answer may take.
    pub max_output_tokens: u32,
}

/// Every schema the description carries, by the name operations give it.
#[must_use]
pub fn schemas(generator: &mut schemars::SchemaGenerator) -> Vec<(&'static str, schemars::Schema)> {
    macro_rules! each {
        ($($name:ident),* $(,)?) => {
            vec![$((stringify!($name), generator.subschema_for::<$name>())),*]
        };
    }
    each![
        Error,
        ApiInfo,
        Workspace,
        KeyRow,
        Listing,
        Resource,
        ActionAnswer,
        View,
        Program,
        ProgramAnswer,
        PutContent,
        Event,
        ModelAsk,
    ]
}
