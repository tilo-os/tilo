//! Asks to take a record in ([`crate::workspaces::record_offers`]), as this device carries them
//! out for whoever calls: each step judged as that caller, and each write of the record of asks
//! made as them, so every holder decides it as it decides the same call made on their own device.

use tilo_actions::remote::Caller;
use tilo_resource::Invoke;

use super::super::Workspaces;
use super::super::person_workspace;
use super::super::record_offers::{
    self, ACCEPTED, APP, Answered, KIND, Offered, RecordOffer, RecordOffers,
};
use super::record_changes::{kind_of, written_afresh};

/// The verb that answers an ask, which only whoever may write the workspace's records holds.
const ANSWER_VERB: &str = tilo_action_policy::roles::ANSWER_OFFER_VERB;
/// The verb that makes one, which every member holds.
const OFFER_VERB: &str = "offer-record";

impl Workspaces {
    /// Ask `to` to take in `app`'s record `record` of `from`, as `caller`, under the ask id
    /// `offer`: what it holds now goes into `to`'s record of asks, titled `title`, with `from`
    /// named `from_name` and, when `keep`, as a copy that leaves the record where it is. Judged as
    /// the caller taking the record out of `from`, as a move is, and as their ask in `to`.
    ///
    /// # Errors
    /// The record is not here, `from` refuses it leaving, `to` refuses the ask, or the ask could
    /// not be kept.
    pub async fn offer_record(
        &self,
        (from, to): (&str, &str),
        (app, record): (&str, &str),
        (offer, keep): (&str, bool),
        (title, from_name): (&str, &str),
        caller: &Caller,
    ) -> Result<(), String> {
        if from == to {
            return Err("a record is offered to another workspace than its own".to_owned());
        }
        let device = self.member_identity()?;
        let stamp = Self::move_stamp(&device, caller);
        let (kind, held) = self
            .taken_out(from, (app, record), (caller, device.device()), &stamp)
            .await?;
        // The ask carries what the record holds as it is: the workspace it is taken into founds
        // it there, on the founding every holder of that workspace derives.
        let content = written_afresh(held.as_deref(), None, None)?.save();
        self.may(to, caller, OFFER_VERB)
            .await
            .map_err(|_| format!("{to} does not let you ask it to take a record in"))?;
        let offered = Offered {
            id: offer.to_owned(),
            from_workspace: from.to_owned(),
            from_name: from_name.to_owned(),
            app: app.to_owned(),
            kind,
            record: record.to_owned(),
            title: title.to_owned(),
            keep,
            content: hex::encode(content),
        };
        self.write_asks(to, caller, RecordOffers::OFFER_RECORD.with(offered))
            .await
    }

    /// Take in what the ask `offer` of `workspace` offers, as `caller`: the record founded there
    /// as their write, under the move verb and a new id, which this answers, and the ask answered
    /// with it. Whoever may not answer asks there, or may not write the record's kind, takes
    /// nothing in.
    ///
    /// # Errors
    /// There is no such ask, it was answered or taken back, or the caller may not take it in.
    pub async fn accept_offer(
        &self,
        workspace: &str,
        offer: &str,
        caller: &Caller,
    ) -> Result<String, String> {
        let asked = self.offer_of(workspace, offer).await?;
        if !asked.waits() {
            return Err(format!(
                "the ask {offer} was answered or taken back already"
            ));
        }
        let (app, kind) = (asked.app.0.as_str(), asked.kind.0.as_str());
        if !self
            .inner
            .host
            .surfaces
            .kinds_of(app)
            .iter()
            .any(|declared| declared == kind)
        {
            return Err(format!("{app} keeps no records of the kind {kind}"));
        }
        self.may(workspace, caller, ANSWER_VERB)
            .await
            .map_err(|_| format!("{workspace} does not let you answer what is asked of it"))?;
        let held = hex::decode(&asked.content.0)
            .map_err(|error| format!("the ask {offer} carries no record: {error}"))?;
        let device = self.member_identity()?;
        let stamp = Self::move_stamp(&device, caller);
        let founded = collab_types::document::DocumentId::minted()
            .as_str()
            .to_owned();
        let destination = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let founding = {
            let mut hosted = destination.lock().await;
            self.store_of(&mut hosted)
                .founding(kind, &founded)
                .map_err(|error| error.to_string())?
        };
        let content = written_afresh(Some(&held), Some(&stamp), founding)?
            .get_changes(&[])
            .into_iter()
            .collect();
        let author = device.device();
        self.found_moved(
            (destination, device),
            (app, workspace),
            (kind, &founded),
            (stamp, content),
            (caller, author),
        )
        .await?;
        let answered = Answered {
            id: offer.to_owned(),
            accepted: true,
            founded: founded.clone(),
            reason: String::new(),
        };
        self.write_asks(workspace, caller, RecordOffers::ANSWER_OFFER.with(answered))
            .await?;
        Ok(founded)
    }

    /// Take the answered ask `offer` out of `workspace`'s record of asks, as `caller`, who made
    /// it: a move taken in leaves the workspace it came from first, as their removal there, once
    /// the record it founded reached this device.
    ///
    /// # Errors
    /// There is no such ask, it is someone else's or waits, the record it founded has not reached
    /// this device yet, or the workspace it came from refuses it leaving.
    pub async fn settle_offer(
        &self,
        workspace: &str,
        offer: &str,
        caller: &Caller,
    ) -> Result<(), String> {
        let asked = self.offer_of(workspace, offer).await?;
        if !matches!(&caller.acting().by, tilo_actions::Actor::Member(member) if *member == asked.from)
        {
            return Err("only whoever asked takes an ask out".to_owned());
        }
        if asked.state.0 == ACCEPTED && !asked.keep {
            let (app, kind) = (asked.app.0.as_str(), asked.kind.0.as_str());
            if !self.holds(workspace, (app, kind), &asked.founded.0).await? {
                return Err(format!(
                    "{} has not reached this device yet",
                    asked.founded.0
                ));
            }
            let from = asked.from_workspace.0.as_str();
            if self.holds(from, (app, kind), &asked.record.0).await? {
                let device = self.member_identity()?;
                let stamp = Self::move_stamp(&device, caller);
                self.remove_moved(
                    from,
                    (app, kind, &asked.record.0),
                    (caller, &device),
                    &stamp,
                )
                .await?;
            }
        }
        self.write_asks(
            workspace,
            caller,
            RecordOffers::SETTLE_OFFER.with(offer.to_owned()),
        )
        .await
    }

    /// The ask `offer` of `workspace`, as this device holds it.
    async fn offer_of(&self, workspace: &str, offer: &str) -> Result<RecordOffer, String> {
        let asks = person_workspace::read_on::<RecordOffers>(
            self,
            workspace,
            (APP, &record_offers::record()),
        )
        .await?;
        asks.offers
            .get(offer)
            .cloned()
            .ok_or_else(|| format!("there is no ask {offer} in {workspace}"))
    }

    /// Whether `workspace`'s store holds `app`'s record `record` of `kind`.
    async fn holds(
        &self,
        workspace: &str,
        (app, kind): (&str, &str),
        record: &str,
    ) -> Result<bool, String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = state.lock().await;
        let store = self.store_of(&mut hosted);
        Ok(kind_of(&self.inner.host.surfaces, &store, app, Some(kind), record).is_some())
    }

    /// Whether `caller` may `verb` on `workspace`'s record of asks.
    async fn may(&self, workspace: &str, caller: &Caller, verb: &str) -> Result<(), String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let hosted = state.lock().await;
        super::caller_may(&hosted, caller, APP, &[(KIND.to_owned(), verb.to_owned())])
    }

    /// Apply `action` to `workspace`'s record of asks, as `caller` invokes it on this device.
    async fn write_asks(
        &self,
        workspace: &str,
        caller: &Caller,
        action: Invoke<RecordOffers>,
    ) -> Result<(), String> {
        let cert = self.device_cert().clone();
        let acting = caller.acting().clone();
        let record = record_offers::record();
        let keeps = format!("{workspace}/{APP}/{record}");
        Box::pin(
            self.author_record_kept(workspace, (APP, KIND, &record), move |doc| {
                person_workspace::invoke_acting(doc, (&cert, acting), APP, action, &keeps)
            }),
        )
        .await
    }
}
