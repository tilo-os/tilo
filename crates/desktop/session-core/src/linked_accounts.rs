//! Accounts elsewhere a person links to who they are in a workspace: their
//! Discord account in a workspace bridged to a Discord server, say.
//!
//! A connector keeps the workspace's record (the bridged server) and publishes
//! actions on it that any member may ask the workspace's host to run for
//! themselves ([`tilo_actions::MEMBER_OWN_TAG`]), which the profile card and
//! Settings use the same way for every service:
//!
//! - a read, [`READ_ACTION`], answering a [`Reading`]: whether the workspace is
//!   connected to the service at all, the reader's linked account if any,
//!   and the actions below;
//! - the connect action, when the host offers signing in with the service,
//!   answering a [`LinkStart`]: the service's consent page, which sends the
//!   person back to the workspace's host and from there to Tilo with a one-time
//!   link token;
//! - the offer read and the accept action, which take such a token (from
//!   the consent page's return, or from a button the service's side
//!   handed out): the read answers the account it offers ([`OfferReading`]),
//!   the accept links it;
//! - the unlink action.
//!
//! The workspace's host runs them: the connector's code stays there, and the
//! shell only asks, through [`record_invocation`].

use serde::{Deserialize, Serialize};

/// The glyph of a service by the name a profile gives it ("Discord").
#[must_use]
pub fn service_name_icon(service: &str) -> tilo_ui_base::icons::Icon {
    if service.eq_ignore_ascii_case("discord") {
        tilo_ui_base::icons::Icon::Discord
    } else {
        tilo_ui_base::icons::Icon::Link
    }
}

/// A linked account as the person's profile names it to everyone: the
/// service, the handle there, and the account's picture when the service
/// has one for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileLink {
    /// The service's name ("Discord").
    pub service: String,
    /// The account's unique name there, without the `@`.
    pub handle: String,
    /// The account's picture as a small `data:` URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// The read action a connector's workspace record publishes, answering a
/// [`Reading`] for the person who reads it.
pub const READ_ACTION: &str = "my-link";

/// A connector's answer to [`READ_ACTION`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Reading {
    /// The service's name ("Discord").
    pub service: String,
    /// The workspace is connected to the service (a server is bridged).
    pub connected: bool,
    #[serde(default)]
    pub account: Option<AccountName>,
    /// The linked account's picture, small, as a `data:` URL: the reader's
    /// Tilo picture until they upload their own.
    #[serde(default)]
    pub picture: Option<String>,
    /// The action that starts signing in on the service's consent page,
    /// answering a [`LinkStart`]; none when the host offers no sign-in.
    #[serde(default)]
    pub connect: Option<String>,
    /// How to link from the service's side instead ("In the Discord server,
    /// type /link."), when it offers that.
    #[serde(default)]
    pub elsewhere: Option<String>,
    /// The action that unlinks the reader's account, when they linked one.
    #[serde(default)]
    pub unlink: Option<String>,
    /// The read that answers the [`OfferReading`] of a link token
    /// (`{token}`).
    #[serde(default)]
    pub offer: String,
    /// The action that links what a link token offers (`{token}`).
    #[serde(default)]
    pub accept: String,
}

/// How a service names an account: its unique name, and the name it shows
/// when that is another.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct AccountName {
    pub user_name: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

impl AccountName {
    /// The account as a line shows it: the name it shows and its handle
    /// when they differ ("Ada L · @ada.l"), else the handle alone.
    #[must_use]
    pub fn label(&self) -> String {
        match &self.display_name {
            Some(shown) if *shown != self.user_name => format!("{shown} · @{}", self.user_name),
            _ => self.handle(),
        }
    }

    /// The unique name as a handle: `@ada.l`.
    #[must_use]
    pub fn handle(&self) -> String {
        format!("@{}", self.user_name)
    }
}

/// What the connect action answers: the service's consent page to go to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkStart {
    pub url: String,
}

/// What the offer read answers: the account a link token offers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct OfferReading {
    /// The service's name ("Discord").
    pub service: String,
    pub account: AccountName,
    /// The person started it here (signing in on the consent page), so it
    /// needs no second yes.
    #[serde(default)]
    pub started_here: bool,
}

/// The invocation that asks a host to run `action` of `app`'s workspace
/// record with `arguments`: the record's own resource, as the app's API
/// offers it. The receipt is held until the action settles, so a reading
/// answers at once and one that went elsewhere answers once it is back.
#[must_use]
pub fn record_invocation(
    invocation: tilo_actions::InvocationId,
    app: &str,
    action: &str,
    arguments: serde_json::Map<String, serde_json::Value>,
) -> tilo_actions::remote::InvokeRequest {
    use tilo_actions::remote::{InvokeArgument, MAX_REMOTE_WAIT, RemoteActionTarget};

    tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation,
        target: RemoteActionTarget {
            provider: app.to_owned(),
            address: tilo_actions::ActionAddress::new("", action),
        },
        argument: if arguments.is_empty() {
            InvokeArgument::None
        } else {
            InvokeArgument::Json(arguments)
        },
        // Nothing else is the caller's to say: the host decides it as the
        // person whose session asked.
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: Some(u32::try_from(MAX_REMOTE_WAIT.as_millis()).unwrap_or(u32::MAX)),
        appearance: None,
        signed: None,
    }
}
