//! A record a member asks a workspace to take in, where they may not write it themselves.
//!
//! Moving or copying a record into a workspace is the mover's write there, so a member who may
//! only read it is refused. Instead they ask: the record goes, as it stands, into the workspace's
//! record of what its members asked it to take in ([`RecordOffers`]), which every member may
//! write an ask into and take their own ask back from, and nothing more
//! ([`tilo_action_policy::roles::offering`]). Whoever may write the record's kind there answers
//! it: taking it in founds the record there as their own write, under the move verb, with its
//! history and undo ([`crate::workspaces::Workspaces::accept_offer`]); turning it down tells the
//! one who asked. The one who asked takes the ask out of the record once it is answered
//! ([`crate::workspaces::Workspaces::settle_offer`]): a move taken in leaves the workspace it
//! came from then, as their own removal there, and only when the record arrived.
//!
//! While it waits, what the record held is in the ask, so everyone in the workspace it is
//! offered to can read it: asking is showing it to them.

use tilo_resource::{ActionCx, Atom, Map, MemberId, Model, Refusal, resource};

pub use tilo_action_policy::roles::{OFFERS_APP as APP, OFFERS_KIND as KIND};

/// The id of each workspace's one record of asks.
#[must_use]
pub fn record() -> String {
    collab_types::workspace_document_id(KIND)
}

/// An ask that waits for its answer.
pub const ASKED: &str = "asked";
/// An ask whose record was taken in: it is in the workspace now.
pub const ACCEPTED: &str = "accepted";
/// An ask turned down.
pub const DECLINED: &str = "declined";
/// An ask its asker took back before anyone answered it.
pub const WITHDRAWN: &str = "withdrawn";

/// The most bytes an ask's short values take: ids, names and titles.
const MAX_FIELD: usize = 256;

/// What the members of a workspace asked it to take in, by the id of each ask.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct RecordOffers {
    /// The asks a workspace was asked, which the actions below alone write: a viewer offers a
    /// record, and whoever may write it there answers, as those actions decide.
    #[model(readonly)]
    pub offers: Map<RecordOffer>,
}

/// One ask: the record as it stood, where it comes from, and how it was answered.
#[derive(Model, Debug, Clone, PartialEq)]
pub struct RecordOffer {
    /// Who asked: the only one who takes it back or out.
    pub from: MemberId,
    /// The workspace the record is in, by id, and what the asker calls it.
    pub from_workspace: Atom,
    pub from_name: Atom,
    /// The record's app and kind, its id where it is, and what it is called.
    pub app: Atom,
    pub kind: Atom,
    pub record: Atom,
    pub title: Atom,
    /// Whether the record stays where it is (a copy) or leaves it once taken in (a move).
    pub keep: bool,
    /// What the record held when it was offered, as an Automerge document, base64; empty once
    /// the ask is answered.
    pub content: Atom,
    /// When it was asked, ms since the epoch.
    pub offered_at: i64,
    /// [`ASKED`], [`ACCEPTED`], [`DECLINED`] or [`WITHDRAWN`].
    pub state: Atom,
    /// Who answered it.
    pub answered_by: Option<MemberId>,
    /// The id the record was founded under, once taken in.
    pub founded: Atom,
    /// Why it was turned down, as the one who did says it; empty for no reason given.
    pub reason: Atom,
}

impl RecordOffer {
    /// Whether it still waits for its answer.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.state.0 == ASKED
    }
}

/// What an ask carries, as the one asking hands it over.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct Offered {
    /// The ask's id, made by the one asking.
    pub id: String,
    pub from_workspace: String,
    pub from_name: String,
    pub app: String,
    pub kind: String,
    pub record: String,
    pub title: String,
    pub keep: bool,
    /// What the record holds, as an Automerge document, base64.
    pub content: String,
}

/// How an ask was answered.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct Answered {
    pub id: String,
    /// Whether the record was taken in.
    pub accepted: bool,
    /// The id it was founded under, when it was.
    pub founded: String,
    /// Why not, when it was turned down.
    pub reason: String,
}

#[resource(kind = "tilo.workspace.offers", read_content = tilo_resource::read::fields)]
impl RecordOffers {
    /// Offer a record.
    ///
    /// A record of another workspace, as it stands, for whoever may write its kind here to take in.
    #[action]
    pub fn offer_record(
        &mut self,
        cx: &mut ActionCx,
        #[param(flatten)] offered: Offered,
    ) -> Result<(), Refusal> {
        let from = author(cx)?;
        let short = [
            &offered.id,
            &offered.from_workspace,
            &offered.from_name,
            &offered.app,
            &offered.kind,
            &offered.record,
            &offered.title,
        ];
        if short.iter().any(|value| {
            value.is_empty() || value.len() > MAX_FIELD || value.contains(char::is_control)
        }) {
            return Err(Refusal::new(
                "an ask names its record, its workspace and what it is called",
            ));
        }
        if offered.content.is_empty() {
            return Err(Refusal::new("an ask carries what the record holds"));
        }
        if self.offers.contains_key(&offered.id) {
            return Err(Refusal::new("that ask was made already"));
        }
        self.offers.insert(
            offered.id,
            RecordOffer {
                from,
                from_workspace: Atom(offered.from_workspace),
                from_name: Atom(offered.from_name),
                app: Atom(offered.app),
                kind: Atom(offered.kind),
                record: Atom(offered.record),
                title: Atom(offered.title),
                keep: offered.keep,
                content: Atom(offered.content),
                offered_at: cx.now_ms(),
                state: Atom(ASKED.to_owned()),
                answered_by: None,
                founded: Atom::default(),
                reason: Atom::default(),
            },
        );
        Ok(())
    }

    /// Withdraw an offer.
    ///
    /// One you made, before anyone answered it.
    #[action]
    pub fn withdraw_offer(
        &mut self,
        cx: &mut ActionCx,
        #[param("The ask's id")] id: String,
    ) -> Result<(), Refusal> {
        let me = author(cx)?;
        let offer = self.offers.get(&id).cloned().ok_or_else(|| no_such(&id))?;
        if offer.from != me {
            return Err(Refusal::new("only whoever asked takes an ask back"));
        }
        if !offer.waits() {
            return Err(Refusal::new("that ask was answered already"));
        }
        self.offers.insert(
            id,
            RecordOffer {
                state: Atom(WITHDRAWN.to_owned()),
                content: Atom::default(),
                ..offer
            },
        );
        Ok(())
    }

    /// Accept or decline an offer.
    ///
    /// Taken in, under the id it was founded under, or turned down.
    #[action]
    pub fn answer_offer(
        &mut self,
        cx: &mut ActionCx,
        #[param(flatten)] answered: Answered,
    ) -> Result<(), Refusal> {
        let me = author(cx)?;
        let offer = self
            .offers
            .get(&answered.id)
            .cloned()
            .ok_or_else(|| no_such(&answered.id))?;
        if !offer.waits() {
            return Err(Refusal::new("that ask was answered or taken back already"));
        }
        if answered.accepted == answered.founded.is_empty()
            || answered.founded.len() > MAX_FIELD
            || answered.reason.len() > MAX_FIELD
        {
            return Err(Refusal::new(
                "an ask taken in names the record it founded, and one turned down none",
            ));
        }
        let state = if answered.accepted {
            ACCEPTED
        } else {
            DECLINED
        };
        self.offers.insert(
            answered.id,
            RecordOffer {
                state: Atom(state.to_owned()),
                answered_by: Some(me),
                founded: Atom(answered.founded),
                reason: Atom(answered.reason),
                content: Atom::default(),
                ..offer
            },
        );
        Ok(())
    }

    /// Clear an answered offer.
    ///
    /// One you made, once it was answered or taken back.
    #[action]
    pub fn settle_offer(
        &mut self,
        cx: &mut ActionCx,
        #[param("The ask's id")] id: String,
    ) -> Result<(), Refusal> {
        let me = author(cx)?;
        let offer = self.offers.get(&id).ok_or_else(|| no_such(&id))?;
        if offer.from != me {
            return Err(Refusal::new("only whoever asked takes an ask out"));
        }
        if offer.waits() {
            return Err(Refusal::new("that ask waits for its answer"));
        }
        self.offers.remove(&id);
        Ok(())
    }
}

fn author(cx: &ActionCx) -> Result<MemberId, Refusal> {
    cx.author()
        .cloned()
        .ok_or_else(|| Refusal::new("an ask is always someone's"))
}

fn no_such(id: &str) -> Refusal {
    Refusal::new(format!("there is no ask {id}"))
}

#[cfg(test)]
mod tests {
    /// The record's type is the kind the workspace's roles let every member ask in.
    #[test]
    fn its_kind_is_the_one_every_member_asks_in() {
        assert_eq!(
            <super::RecordOffers as tilo_resource::Resource>::KIND,
            super::KIND
        );
    }
}
