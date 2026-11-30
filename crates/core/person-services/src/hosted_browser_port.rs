//! Port delegating hosted-browser page fills without depending on `tilo-server`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tilo_actions::remote::ActionCallError;
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_lock::RwLockRecover as _;
use tilo_server_protocol::WorkspaceId;
use zeroize::Zeroizing;

use crate::PersonServices;

pub enum PageFillRelease {
    Text {
        text: Zeroizing<String>,
        into: &'static str,
    },
    Asked(String),
    Refused(String),
}

impl fmt::Debug for PageFillRelease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text { into, .. } => f
                .debug_struct("Text")
                .field("text", &"<redacted>")
                .field("into", into)
                .finish(),
            Self::Asked(ask) => f.debug_tuple("Asked").field(ask).finish(),
            Self::Refused(reason) => f.debug_tuple("Refused").field(reason).finish(),
        }
    }
}

pub type PageFillCallback =
    Box<dyn FnOnce(String) -> Pin<Box<dyn Future<Output = PageFillRelease> + Send>> + Send>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageFillRequest {
    pub invocation: InvocationId,
    pub element: String,
    pub item: String,
    pub reason: String,
}

pub trait HostedBrowserPort: Send + Sync {
    fn has_browser_for(&self, workspace: WorkspaceId) -> bool;
    fn fill_page_for_turn(
        &self,
        workspace: WorkspaceId,
        request: PageFillRequest,
        release: PageFillCallback,
    ) -> Pin<Box<dyn Future<Output = Result<InvocationUpdate, ActionCallError>> + Send>>;
}

impl PersonServices {
    pub fn set_hosted_browser(&self, port: Arc<dyn HostedBrowserPort>) {
        *self.inner.hosted_browser.write_recover() = Some(port);
    }

    #[must_use]
    pub fn hosted_browser(&self) -> Option<Arc<dyn HostedBrowserPort>> {
        self.inner.hosted_browser.read_recover().clone()
    }
}
