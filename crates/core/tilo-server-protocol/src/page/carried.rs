//! The line between a page's shell and the device that serves the page, when the page shows a
//! person their own desktop on another member's computer.
//!
//! The shell keeps each person's desktop in a record of their own workspace, which only their own
//! devices hold. A page of theirs on someone else's computer runs its shell on that process's
//! memory alone: it never connects to the computer's broker and never joins the workspace. What it
//! reads and writes goes over this line instead, one ask at a time:
//!
//! - its person's own record ([`CarriedAsk::OwnRecord`]): the device has the browser that shows
//!   the page sign the call, carries it to the person's own devices and hands back their answer
//!   as they gave it, keeping nothing;
//! - what the workspace's members share and the device holds as one of them, such as the apps the
//!   launcher lists ([`CarriedAsk::Catalogue`]): answered where the page is served, as the page's
//!   person.
//!
//! Each message is one frame of JSON, framed as the page's window link frames its own
//! ([`super::window::send`], [`super::window::receive`]).

use serde::{Deserialize, Serialize};

/// What the shell asks over the line, under a number of its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CarriedRequest {
    pub id: u64,
    pub ask: CarriedAsk,
}

/// One thing the shell asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CarriedAsk {
    /// A call on its person's own shell record for the page's workspace, by its action
    /// (`own-record.read`, `own-record.write`) and its argument: signed in their browser and
    /// answered by their own devices.
    OwnRecord {
        action: String,
        argument: tilo_actions::remote::InvokeArgument,
    },
    /// The page's workspace's catalogue, as the page's person may read it there.
    Catalogue(Box<tilo_actions::remote::CatalogueQuery>),
}

/// What the device answered to the request `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CarriedAnswer {
    pub id: u64,
    pub answer: Result<CarriedReply, tilo_actions::remote::ActionCallError>,
}

/// An answer that came.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CarriedReply {
    /// The receipt of a call on the person's own record, as their device gave it.
    Receipt(Box<tilo_actions::remote::InvocationReceipt>),
    /// The catalogue's page.
    Catalogue(Box<tilo_actions::remote::CataloguePage>),
}
