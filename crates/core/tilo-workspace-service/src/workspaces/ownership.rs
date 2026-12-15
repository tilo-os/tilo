//! A workspace this host makes for a person is theirs.
//!
//! The host founds it, as it founds every workspace, and hands it to the
//! person in the same step ([`Workspaces::create_for`]): from then on its
//! governance names them as its owner on every device, and this host stays
//! in it as one of its administrators, the grant every member reads and its
//! owner may withdraw. That grant is what the host serves the workspace with:
//! it admits whom invitations name, names its own address, signs the
//! workspace's checkpoints and relays what its members write.

use super::{HostedWorkspace, Workspaces};

/// The root's word a person's own workspace founded here is kept for them on, with its
/// generation, by workspace, held only while the founding runs ([`Workspaces::give_ownership`]).
#[derive(Default)]
pub(crate) struct RootWords(
    pub(crate) std::sync::Mutex<std::collections::BTreeMap<String, (u64, String)>>,
);

impl Workspaces {
    /// Hand `hosted`, a workspace this host owns, to `person`: one
    /// governance change, which leaves this host its administrator, and the
    /// name `name` for them when one is given, until they rename themselves.
    /// Nothing when it is theirs already, under that name, or `person` is
    /// this host's own.
    pub(super) async fn give_ownership(
        &self,
        hosted: &mut HostedWorkspace,
        person: [u8; 32],
        name: Option<&str>,
    ) -> Result<(), String> {
        if person == self.inner.host.cert.user_public_key {
            return Ok(());
        }
        let key = &self.inner.host.key;
        let now = tilo_clock::wall();
        let mut candidate = hosted.peer().clone();
        let handed = candidate
            .governance_mut()
            .transfer_ownership(person, key, now)?;
        // A site the person's root has keep their own workspace for them says so in the same
        // step ([`tilo_action_policy::Change::SetKeptFor`]): it is never theirs and unkept here.
        let word = tilo_lock::MutexRecover::lock_recover(&self.kept::<RootWords>().0)
            .remove(hosted.workspace());
        let host = hex::encode(self.inner.host.cert.device_public_key);
        let word = word.map(
            |(generation, word)| tilo_action_policy::Change::SetKeptFor {
                host,
                generation,
                word: Some(word),
            },
        );
        let worded = word.map(|word| {
            candidate
                .governance_mut()
                .change_member_list(word, key, now)
        });
        let worded = worded.transpose()?.unwrap_or(false);
        let named = match name {
            Some(name) => candidate
                .governance_mut()
                .name_person(person, name, key, now)?,
            None => false,
        };
        if !(handed || named || worded) {
            return Ok(());
        }
        let state = hosted.collaboration().clone();
        hosted.keep(candidate, key, now, |_, _| Ok(state))?;
        self.settle(hosted).await
    }

    /// Have this site keep `workspace`, the person's own, for them again on `word`, their root's
    /// word, read in `language`: a word of a later generation than one they took back, or the
    /// first one a workspace kept here before words were given. A copy this site let go of is
    /// taken up again from the files it kept ([`Self::keeps_released_again`]). Nothing more while a
    /// word of theirs stands for it. Whether it keeps it here now: `false` where it has no copy of
    /// it, held or let go of.
    ///
    /// # Errors
    ///
    /// They took this site out of the workspace, or the word is dated no later than the one they
    /// took back, as a device whose clock is behind dates it: they read which. Or the copy kept
    /// here does not open, or refuses the word.
    pub(super) async fn keeps_own_again(
        &self,
        workspace: &str,
        (generation, word): (u64, String),
        language: Option<&str>,
    ) -> Result<bool, String> {
        // Decided and written while no release of it runs: one that starts after reads the word,
        // and one that ran before left the copy let go of here.
        let _releasing = self.inner.releasing.lock().await;
        let word = (generation, word);
        if self
            .keeps_released_again(workspace, word.clone(), language)
            .await?
        {
            return Ok(true);
        }
        let Ok(hosted) = self.workspace(workspace).await else {
            return Ok(false);
        };
        let site = self.inner.host.cert.device_public_key;
        let stands = {
            let hosted = hosted.lock().await;
            Self::takes_word_again(&hosted, (site, generation), language)?
        };
        if stands {
            return Ok(true);
        }
        let word = tilo_action_policy::Change::SetKeptFor {
            host: hex::encode(site),
            generation,
            word: Some(word.1),
        };
        self.name_host(workspace, |governance, key, now| {
            governance.change_member_list(word, key, now)
        })
        .await
        .map(|()| true)
    }

    /// Take up again `workspace`, the person's own this site let go of, from the files it kept,
    /// on `word`, their root's word of a later generation, read in `language`, while no release
    /// runs ([`Self::keeps_own_again`]): the word goes into the copy as it stands, which the site
    /// then serves and carries to the person's other devices it names. Whether it was let go of
    /// here.
    async fn keeps_released_again(
        &self,
        workspace: &str,
        (generation, word): (u64, String),
        language: Option<&str>,
    ) -> Result<bool, String> {
        let path = self.inner.dir.join(format!("{workspace}.workspace"));
        let marker = path.with_extension(super::RELEASED);
        if !marker.exists() {
            return Ok(false);
        }
        // Taken out of the workspace as it let it go, the site keeps a copy that no longer opens
        // as one of its own: what it said of it is enough.
        if std::fs::read(&marker).is_ok_and(|said| said == super::TAKEN_OUT) {
            return Err(Self::site_removed(language));
        }
        let hosted = HostedWorkspace::open(path, self.device_keys().as_ref())?;
        if hosted.member.is_some() {
            return Ok(false);
        }
        let site = self.inner.host.cert.device_public_key;
        // A word of theirs that stands in the copy kept here needs none more.
        if Self::takes_word_again(&hosted, (site, generation), language)? {
            Box::pin(super::servers::keeping::serve_released(
                self, workspace, hosted,
            ))
            .await?;
            return Ok(true);
        }
        let (key, now) = (&self.inner.host.key, tilo_clock::wall());
        let mut candidate = hosted.peer().clone();
        let word = tilo_action_policy::Change::SetKeptFor {
            host: hex::encode(site),
            generation,
            word: Some(word),
        };
        candidate
            .governance_mut()
            .change_member_list(word, key, now)?;
        let mut hosted = hosted;
        let state = hosted.collaboration().clone();
        hosted.keep(candidate, key, now, |_, _| Ok(state))?;
        Box::pin(super::servers::keeping::serve_released(
            self, workspace, hosted,
        ))
        .await?;
        Ok(true)
    }

    /// Whether `hosted`, a copy of a person's own workspace here, takes their word for `site`
    /// at `generation` again: `true` while one of theirs stands, `false` to write it.
    ///
    /// # Errors
    ///
    /// They took this site out of the workspace, which only adding it again undoes, or the word
    /// is dated no later than the one they took back: they read which, in `language`.
    fn takes_word_again(
        hosted: &HostedWorkspace,
        (site, generation): ([u8; 32], u64),
        language: Option<&str>,
    ) -> Result<bool, String> {
        let listed = hosted.peer().governance().lists_host(&site);
        // Read from its governance: with the word taken back, this site holds no role in it to
        // read its policy as.
        let policy = hosted.peer().governance().member_policy()?;
        // Taken out, the site keeps nothing on any word: only being added again has it keep it.
        if !listed {
            return Err(Self::site_removed(language));
        }
        if policy.kept_for_owner(&site) {
            return Ok(true);
        }
        if policy
            .kept_for_generation(&site)
            .is_some_and(|held| held >= generation)
        {
            return Err(Self::word_not_later(language));
        }
        Ok(false)
    }

    /// What a person reads who signs in again on a site they took out of their own workspace, in
    /// `language`.
    fn site_removed(language: Option<&str>) -> String {
        let words = tilo_history::FluentArgs::new();
        crate::i18n::message(language, "workspace-site-removed", &words)
    }

    /// What a person reads whose word for this site is dated no later than the one they took
    /// back, in `language`.
    fn word_not_later(language: Option<&str>) -> String {
        let words = tilo_history::FluentArgs::new();
        crate::i18n::message(language, "workspace-word-not-later", &words)
    }

    /// Whether this device, the owner's, takes back a word of their root's that stands for
    /// `device` to keep `workspace`, with the place, roles and grants of the device's person, as
    /// it takes the device out ([`tilo_peer_state::PeerGovernanceMut::take_back_word`]).
    pub(super) async fn takes_back_word(
        &self,
        workspace: &str,
        device: [u8; 32],
    ) -> Result<bool, String> {
        let policy = self.policy_of(workspace).await;
        let policy = policy.ok_or("the workspace reads no policy here")?;
        let me = hex::encode(self.inner.host.cert.user_public_key);
        Ok(policy.is_owner(&me) && policy.kept_for_owner(&device))
    }

    /// The name of the server `named` ([`Self::remove_server`]) when it keeps `workspace` on the
    /// word of its owner's root: taking it out takes that word back.
    pub(super) async fn kept_on_word(&self, workspace: &str, named: &str) -> Option<String> {
        let policy = self.policy_of(workspace).await?;
        let holders = self.keeping_devices(workspace).await.ok()?;
        let named = named.trim();
        let holder =
            (holders.into_iter()).find(|holder| holder.device == named || holder.label == named)?;
        let device = super::hosts::device_key(&holder.device)?;
        policy.kept_for_owner(&device).then_some(holder.label)
    }

    /// What the person reads who took back their word for the server `label` keeping their own
    /// workspace.
    pub(super) fn word_taken_back(label: String) -> String {
        let mut words = tilo_history::FluentArgs::new();
        words.set("server", label);
        crate::i18n::message(None, "workspace-word-taken-back", &words)
    }

    /// The name the server `named` keeping `workspace` is listed under, as the person reads it:
    /// `named` itself where none lists it.
    pub(super) async fn server_label(&self, workspace: &str, named: &str) -> String {
        let named = named.trim();
        let holders = self.keeping_devices(workspace).await.unwrap_or_default();
        let holder = holders
            .into_iter()
            .find(|holder| holder.device == named || holder.label == named);
        holder.map_or_else(|| named.to_owned(), |holder| holder.label)
    }

    /// What the person reads whose removal of the server `label` waits for it to hand what it
    /// keeps on.
    pub(super) fn still_handing_on(label: String) -> String {
        let mut words = tilo_history::FluentArgs::new();
        words.set("server", label);
        crate::i18n::message(None, "workspace-server-handing-on", &words)
    }
}
