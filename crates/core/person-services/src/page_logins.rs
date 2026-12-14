//! The logins a page in a window of an app's own signs in with, kept in the workspace's vault
//! ([`workspace_vault::PAGE_LOGINS`]).
//!
//! A browser's window holds its page's engine, and only the engine reads what a person typed
//! into a login form or writes into one. So the window itself asks the vault, on its own
//! connection, which the device's daemon knows by the process it started ([`AppProcess`]); the
//! site is the one the window's engine says its page is at. A secret travels between that window
//! and the vault alone: never through the app's actions, its records or a tilolang process.
//!
//! - Listing the logins a site has answers what is safe to say of each: its title, the name it
//!   signs in with and where it belongs. A login the workspace withholds is left out.
//! - Keeping a login the page sent writes it as the app's own, for signing in
//!   ([`workspace_vault::SIGN_IN`]): the item is tagged with its app and purpose
//!   ([`workspace_vault::app_tag`]), as every item an app keeps for itself is.
//! - Filling hands one login's name and secret to the window, for that site alone. A login the app
//!   kept itself is filled unasked unless a rule says otherwise. Any other is filled only where a grant of the workspace's
//!   lets the app fill that one item; with none, its person is asked once, as an asked record
//!   whose "Approve and grant" covers exactly that item, and nothing is filled until they allow it.
//! - Replacing or forgetting a login is held to the same rule: the app's own, or one it may fill.
//!
//! Every use is written into the item first, naming the app, never the secret.

use accounts::vault_items::{
    self, Allowance, ItemFacts, ItemId, NewItem, Place, SiteLogin, UsedFor,
};
use serde_json::Value;
use tilo_action_policy::{
    Answer, Basis, Context, GrantId, Grantee, Party, TreePath, WorkspacePolicy,
};
use tilo_action_types::{ActionKind, Lifetime};
use tilo_actions::remote::asked::{AskedFacts, Fact};
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};

use crate::person_vault::asked_of;
use crate::vault_release::{AppProcess, VAULT_ASKS, device_may_not_read};
use tilo_workspace_records::vault::{
    self as workspace_vault, ItemRef, PageFilled, PageLogin, PageLogins, VaultAction,
};

/// What a page login action that reached the vault's provider, rather than the window it would
/// be answered to, is refused with.
pub const NOT_A_WINDOW: &str = "A page's logins are answered only to the window of an app's own \
                                that shows the page, on that window's own connection: a person \
                                reads their logins in Passwords.";

/// What a window of another app than Browser asking for the person's website sign-ins is refused
/// with.
pub const NOT_BROWSER: &str = "The website sign-ins you brought open only in your Browser";

/// What is written into an item each time a window is handed it to fill a page.
const PAGE_FILL_USE: &str = "tilo.vault/page-fill";

/// What a fill no running call of the app's asked for is refused with.
pub const ASKED_BY_NOBODY: &str = "A login fills a page only for a call of the app's action that \
                                   still runs, decided as whoever made that call; this fill names \
                                   none.";

/// What a fill asked by someone the workspace grants nothing of the login is refused with.
#[must_use]
pub fn not_granted(who: &str) -> String {
    format!(
        "{who} holds no grant for this login, so it fills no page with it. Its person grants it \
         this login in Passwords."
    )
}

/// What a page login action asked from a tilolang process is refused with.
#[must_use]
pub fn from_a_tilolang_process(app: &str) -> String {
    format!(
        "{app} asked from a tilolang process, which runs the code every app shares. A page's \
         logins are answered only to the window of {app}'s own that shows the page."
    )
}

/// What a fill waits on while its person is asked whether the app may fill that login.
#[must_use]
pub fn asked_first(app: &str) -> String {
    format!(
        "{app} may not fill this login yet: your person is asked whether it may, once. Nothing \
         was filled; fill it again once they allowed it."
    )
}

/// What replacing or forgetting a login the app may not fill is refused with.
#[must_use]
pub fn not_its_own(app: &str) -> String {
    format!(
        "{app} neither kept this login nor may fill it, so it does not change it. Change it in \
         Passwords, or let {app} fill it first."
    )
}

/// What a site the window names that is no web origin is refused with.
const NOT_A_SITE: &str = "A page's site is its web origin, such as https://example.com";

/// Where the item's own read rules stand. A grant to fill it names the action below this.
fn login_scope(workspace: &str, item: &ItemRef) -> TreePath {
    TreePath::workspace(workspace)
        .app(workspace_vault::PROVIDER)
        .kind(workspace_vault::ITEM_KIND)
        .resource(item.to_string())
}

/// The site `text` names, when it is a web origin.
fn site(text: &str) -> Result<Place, ActionCallError> {
    Place::parse(text)
        .ok()
        .filter(Place::is_web)
        .ok_or_else(|| ActionCallError::InvalidRequest {
            reason: NOT_A_SITE.to_owned(),
        })
}

/// The tags a login `app` keeps for signing in carries: its app and its purpose, as the vault
/// names an app's own items.
fn own_tags(app: &str) -> [String; 2] {
    [
        workspace_vault::app_tag(app),
        workspace_vault::purpose_tag(workspace_vault::SIGN_IN),
    ]
}

/// Whether `app` kept the login `facts` describe for signing in.
fn kept_by(facts: &ItemFacts, app: &str) -> bool {
    own_tags(app).iter().all(|tag| facts.tags.contains(tag))
}

/// What a window is told of `facts`, the asking app being `app`.
fn shown(SiteLogin { facts, username }: SiteLogin, app: &str) -> Option<PageLogin> {
    Some(PageLogin {
        reference: ItemRef::from_id(facts.id.as_str())?,
        own: kept_by(&facts, app),
        title: facts.title,
        username,
        belongs_to: facts
            .places
            .iter()
            .map(|place| place.as_str().to_owned())
            .collect(),
    })
}

fn answer<T: serde::Serialize>(value: &T) -> Result<Value, ActionCallError> {
    serde_json::to_value(value).map_err(|_| ActionCallError::Unavailable {
        reason: "the answer could not be written".into(),
    })
}

fn refused(error: impl std::fmt::Display) -> ActionCallError {
    ActionCallError::refused(error.to_string())
}

/// The people allowed to see a login include the person at the device and whoever made the
/// running call. An agent needs a grant of its own as well. Decide them against one copy of
/// the policy, including when the window asks for a list of many logins.
struct Readers<'a> {
    workspace: &'a str,
    people: Vec<Party<'a>>,
    agent: Option<(&'a str, Party<'a>)>,
    app: &'a str,
    window: Party<'a>,
}

/// A fill the people and any agent behind it may request, with what the app itself may do.
/// Reading the names in a list spends no grant to fill a password.
struct Fill<'a> {
    window: Option<Answer>,
    once: Vec<&'a GrantId>,
}

impl Fill<'_> {
    fn allowed(&self, own: bool) -> bool {
        self.window == Some(Answer::Allow) || (own && self.window.is_none())
    }

    /// Claim an approval only once the page and login match, before opening its secret.
    async fn spend(
        self,
        services: &crate::PersonServices,
        workspace: &str,
        own: bool,
    ) -> Result<Option<Allowance>, ActionCallError> {
        if self.once.is_empty() {
            return Ok((!own).then_some(Allowance::Always));
        }
        for grant in self.once {
            services
                .spend_once(workspace, grant)
                .await
                .map_err(refused)?;
        }
        Ok(Some(Allowance::Once))
    }
}

impl<'a> Readers<'a> {
    fn new(
        policy: &'a WorkspacePolicy,
        app: &'a str,
        person: &str,
        asked_by: Option<&'a Caller>,
    ) -> Result<Self, ActionCallError> {
        let mut people = vec![policy.party(person)];
        let mut agent = None;
        if let Some(caller) = asked_by {
            let acting = caller.acting();
            let other = if let Some((id, owner)) =
                tilo_workspace_service::workspaces::workspace_stores::agent_of(caller)
            {
                agent = Some((id, policy.party_of_agent(id, owner)));
                Some(owner)
            } else if acting.by.app().is_some_and(|by| by.as_str() == app) {
                caller.acting_for_person()
            } else {
                Some(acting.person_id().ok_or_else(|| refused(ASKED_BY_NOBODY))?)
            };
            if let Some(other) = other.filter(|other| *other != person) {
                // The device's own membership was checked by `using_vault`. Someone else's
                // running call must also be allowed to read Passwords in this workspace.
                let party = policy.party(other);
                let vault = collab_types::document_node(
                    &policy.workspace,
                    tilo_workspace_service::workspaces::vault::APP,
                    tilo_app_id::passwords::VAULT_RECORD,
                );
                let cx = Context::at(tilo_clock::unix_now_ms());
                if party.decide(&vault, ActionKind::Read, &cx).answer != Answer::Allow {
                    return Err(refused(vault_items::ItemError::NotFound));
                }
                people.push(party);
            }
        }
        Ok(Self {
            workspace: &policy.workspace,
            people,
            agent,
            app,
            window: policy.party_of(Grantee::app(app)),
        })
    }

    /// A new login has no item to decide against yet. Its writer must be able
    /// to add to Passwords. A grant to fill one existing item cannot do that.
    async fn allow_creation(
        &self,
        services: &crate::PersonServices,
    ) -> Result<(), ActionCallError> {
        use tilo_workspace_service::workspaces::workspace_stores::Store;
        let node = Store::VAULT.node(self.workspace, workspace_vault::KEEP_PAGE_LOGIN);
        let service = Store::VAULT.service_node(self.workspace, workspace_vault::KEEP_PAGE_LOGIN);
        let cx = Context::at(tilo_clock::unix_now_ms());
        let mut once = Vec::new();
        for party in self
            .people
            .iter()
            .chain(self.agent.iter().map(|(_, party)| party))
        {
            let decision = party.decide(&node, ActionKind::Undoable, &cx);
            if decision.answer != Answer::Allow {
                return Err(ActionCallError::NotPermitted);
            }
            if let Some(grant) = decision.grant()
                && grant.lifetime == Lifetime::Once
                && !once.contains(&&grant.id)
            {
                once.push(&grant.id);
            }
        }
        let app = self.window.decide(&service, ActionKind::Undoable, &cx);
        if !matches!(app.basis, Basis::NoGrant) && app.answer != Answer::Allow {
            return Err(ActionCallError::NotPermitted);
        }
        if let Some(grant) = app.grant()
            && grant.lifetime == Lifetime::Once
            && !once.contains(&&grant.id)
        {
            once.push(&grant.id);
        }
        for id in once {
            services
                .spend_once(self.workspace, id)
                .await
                .map_err(refused)?;
        }
        Ok(())
    }

    /// A personal denial on the item itself also hides it when a more specific grant names
    /// the fill action. For an app, distinguish an explicit refusal from the absence of a
    /// grant: only the latter lets it use its own login without asking.
    fn check(&self, item: &ItemRef, action: &str) -> Result<Fill<'a>, ActionCallError> {
        let node = login_scope(self.workspace, item);
        let fill = node.clone().action(workspace_vault::PAGE_FILL);
        let cx = Context::at(tilo_clock::unix_now_ms());
        let denied = |choice: tilo_action_policy::Decision<'_>| {
            choice.answer == Answer::Deny && !matches!(choice.basis, Basis::NoGrant)
        };
        // A page-fill grant governs access to the entry as a read. A separate refusal of
        // the operation itself (for example an edit) must also stand.
        let operation = node.clone().action(action);
        let kind = match action {
            workspace_vault::PAGE_FILL => ActionKind::Outside,
            workspace_vault::PAGE_LOGINS => ActionKind::Read,
            _ => ActionKind::Undoable,
        };
        if self
            .people
            .iter()
            .chain(self.agent.iter().map(|(_, party)| party))
            .chain([&self.window])
            .any(|party| denied(party.decide(&operation, kind, &cx)))
        {
            return Err(refused(vault_items::ItemError::NotFound));
        }
        let mut once = Vec::new();
        let mut check = |party: &Party<'a>| {
            let reading = party.decide(&node, ActionKind::Read, &cx);
            let filling = party.decide(&fill, ActionKind::Read, &cx);
            for choice in [reading, filling] {
                if let Some(grant) = choice.grant()
                    && grant.lifetime == Lifetime::Once
                    && !once.contains(&&grant.id)
                {
                    once.push(&grant.id);
                }
            }
            (reading, filling)
        };
        for person in &self.people {
            let (read, use_it) = check(person);
            if read.answer != Answer::Allow || use_it.answer != Answer::Allow {
                return Err(refused(vault_items::ItemError::NotFound));
            }
        }
        if let Some((agent, party)) = &self.agent {
            let (read, use_it) = check(party);
            if denied(read) || use_it.answer != Answer::Allow || use_it.grant().is_none() {
                return Err(refused(not_granted(agent)));
            }
        }
        let (read, use_it) = check(&self.window);
        if denied(read) || denied(use_it) {
            return Err(refused(not_granted(self.app)));
        }
        Ok(Fill {
            window: use_it.grant().map(|_| use_it.answer),
            once,
        })
    }
}

impl crate::PersonServices {
    /// Answer `request`, one of the page login actions ([`workspace_vault::PAGE_LOGIN_ACTIONS`]), for
    /// `process`, a process of `app`'s own in `workspace` as the daemon that started it vouches
    /// for it, on its connection alone. A fill is decided as `asked_by` too: whoever made the
    /// call of the app's action that asked for it, which still runs (`None` where the fill names
    /// no such call).
    ///
    /// # Errors
    /// Refused, in words a person reads, for a tilolang process, a device that may not read the
    /// vault for the app, a site that is no web origin, a login that belongs elsewhere or that the
    /// vault does not keep, a fill no running call asked for or whose caller holds no grant for
    /// the login, and a login the app neither kept nor may fill (whose fill asks its person
    /// first).
    pub async fn page_login(
        &self,
        (app, workspace): (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
        asked_by: Option<&Caller>,
    ) -> Result<Value, ActionCallError> {
        let first = self.answered_first((app, workspace), process, request);
        if let Some(answered) = first.await {
            return answered;
        }
        let cert = self.device_cert();
        let device = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace);
        self.using_vault(workspace, &device, Some(app), false)
            .await
            .map_err(|why| refused(device_may_not_read(app, &why)))?;
        if request.on_behalf_of.is_some() && asked_by.is_none() {
            return Err(refused(ASKED_BY_NOBODY));
        }
        let policy = self
            .policy_of(workspace)
            .await
            .ok_or_else(|| refused(ASKED_BY_NOBODY))?;
        let readers = Readers::new(&policy, app, &hex::encode(cert.user_public_key), asked_by)?;
        let caller = self.app_asking(app, workspace);
        match asked_of(request)? {
            VaultAction::PageLogins { site: at } => {
                answer(&self.logins_at(&readers, &site(&at)?).await?)
            }
            VaultAction::KeepPageLogin {
                site: at,
                username,
                secret,
                replacing,
            } => {
                let place = site(&at)?;
                let replacing = match &replacing {
                    Some(item) => Some(
                        self.usable(&readers, item, &place, workspace_vault::KEEP_PAGE_LOGIN)
                            .await?,
                    ),
                    None => {
                        readers.allow_creation(self).await?;
                        None
                    }
                };
                let item = NewItem::new(
                    vault_items::ItemKind::Login,
                    vec![place],
                    username.clone(),
                    secret,
                );
                let kept = self
                    .changing_vault(workspace, (Some(caller.acting()), Some(request)), |items| {
                        items.keep_tagged(&own_tags(app), replacing.as_ref(), item, "")
                    })
                    .await
                    .map_err(refused)?;
                let kept = SiteLogin {
                    facts: kept,
                    username,
                };
                answer(&shown(kept, app).ok_or_else(|| refused("the kept login has no reference"))?)
            }
            VaultAction::ForgetPageLogin { site: at, item } => {
                let place = site(&at)?;
                let id = self
                    .usable(&readers, &item, &place, workspace_vault::FORGET_PAGE_LOGIN)
                    .await?;
                self.changing_vault(workspace, (Some(caller.acting()), Some(request)), |items| {
                    Ok(items.remove(&id))
                })
                .await
                .map_err(refused)?;
                answer(&self.logins_at(&readers, &place).await?)
            }
            VaultAction::PageFill { site: at } => {
                self.fill_page(&readers, &caller, request, site(&at)?, asked_by)
                    .await
            }
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    /// Inspect the addressed login only after checking who may see it, then ask or
    /// record the use and release it to the window for its current site.
    async fn fill_page(
        &self,
        readers: &Readers<'_>,
        caller: &Caller,
        request: &InvokeRequest,
        place: Place,
        asked_by: Option<&Caller>,
    ) -> Result<Value, ActionCallError> {
        let (workspace, app) = (readers.workspace, readers.app);
        let item =
            ItemRef::addressed(&request.target, workspace_vault::PAGE_FILL).ok_or_else(|| {
                ActionCallError::InvalidRequest {
                    reason: "a fill is addressed at the login it fills: vault.item:<id>#page-fill"
                        .to_owned(),
                }
            })?;
        let asked_by = asked_by.ok_or_else(|| refused(ASKED_BY_NOBODY))?;
        let fill = readers.check(&item, workspace_vault::PAGE_FILL)?;
        let login = self.kept_login(workspace, &item, &place).await?;
        let facts = &login.facts;
        let own = kept_by(facts, app);
        if !fill.allowed(own) {
            self.ask_fill(workspace, caller, request, &login, &place, asked_by)
                .map_err(refused)?;
            return Err(refused(asked_first(app)));
        }
        let allowed = fill.spend(self, workspace, own).await?;
        let what = format!("{app}'s page at {place}");
        let released = self
            .changing_vault(workspace, (Some(caller.acting()), Some(request)), |items| {
                items.use_for(
                    &facts.id,
                    vault_items::ItemKind::Login,
                    std::slice::from_ref(&place),
                    app,
                    UsedFor {
                        using: PAGE_FILL_USE,
                        what: &what,
                        allowed,
                    },
                )
            })
            .await
            .map_err(refused)?;
        answer(&PageFilled {
            username: released.username.clone(),
            secret: String::clone(&released.secret),
        })
    }

    /// What `request` is answered before anything else, where it is: refused for a tilolang
    /// process, and the person's website sign-ins for Browser's window alone. `None` for every
    /// other call of a window of the app's own.
    ///
    /// A window of an app's own exists only where the device serves apps, so the website sign-ins
    /// are answered in those builds alone.
    async fn answered_first(
        &self,
        at: (&str, &str),
        process: &AppProcess,
        request: &InvokeRequest,
    ) -> Option<Result<Value, ActionCallError>> {
        if matches!(process, AppProcess::Tilolang | AppProcess::OwnTilolang) {
            return Some(Err(refused(from_a_tilolang_process(at.0))));
        }
        match asked_of(request) {
            #[cfg(feature = "apps")]
            Ok(
                asked @ (VaultAction::WebsiteSignIns { .. }
                | VaultAction::WebsiteAccounts {}
                | VaultAction::WebsiteAccount { .. }
                | VaultAction::ForgetWebsiteAccount { .. }),
            ) => Some(Box::pin(self.for_browsers_window(at, asked)).await),
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        }
    }

    /// What the person brought from a browser of theirs, for `app`'s window in `workspace`: the
    /// sites they open signed in in their own Browser, and the website accounts it opens a window
    /// of its own for, and in no other app's window.
    #[cfg(feature = "apps")]
    async fn for_browsers_window(
        &self,
        (app, workspace): (&str, &str),
        asked: VaultAction,
    ) -> Result<Value, ActionCallError> {
        if app != tilo_app_id::apps::BROWSER {
            return Err(refused(NOT_BROWSER));
        }
        let cert = self.device_cert();
        let device = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .in_workspace(workspace);
        self.using_vault(workspace, &device, Some(app), false)
            .await
            .map_err(|why| refused(device_may_not_read(app, &why)))?;
        let person = cert.user_public_key;
        match asked {
            VaultAction::WebsiteSignIns { held } => answer(
                &Box::pin(self.website_sign_ins(workspace, person, &held))
                    .await
                    .map_err(refused)?,
            ),
            VaultAction::WebsiteAccounts {} => answer(
                &Box::pin(self.website_accounts(workspace, person))
                    .await
                    .map_err(refused)?,
            ),
            VaultAction::WebsiteAccount { account } => answer(
                &Box::pin(self.website_account(workspace, person, &account))
                    .await
                    .map_err(refused)?,
            ),
            VaultAction::ForgetWebsiteAccount { account } => answer(
                &Box::pin(self.forget_website_account(workspace, person, &account))
                    .await
                    .map_err(refused)?,
            ),
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    /// The logins `workspace`'s vault keeps for `site`, as `app`'s window is told them.
    async fn logins_at(
        &self,
        readers: &Readers<'_>,
        site: &Place,
    ) -> Result<PageLogins, ActionCallError> {
        let opened = self.open_vault(readers.workspace).await.map_err(refused)?;
        let mut logins: Vec<PageLogin> = opened
            .items()
            .logins_at(site)
            .into_iter()
            .filter_map(|facts| shown(facts, readers.app))
            .filter(|login| {
                readers
                    .check(&login.reference, workspace_vault::PAGE_LOGINS)
                    .is_ok()
            })
            .collect();
        // By the name each signs in with, so the page lists them the same way every time.
        logins.sort_by(|a, b| (&a.username, &a.title).cmp(&(&b.username, &b.title)));
        Ok(PageLogins { logins })
    }

    /// What is safe to say of `item`, a login the vault keeps for `site`.
    async fn kept_login(
        &self,
        workspace: &str,
        item: &ItemRef,
        site: &Place,
    ) -> Result<SiteLogin, ActionCallError> {
        let id =
            ItemId::parse(item.id()).ok_or_else(|| refused(vault_items::ItemError::NotFound))?;
        let items = self.open_vault(workspace).await.map_err(refused)?.items();
        match items
            .logins_at(site)
            .into_iter()
            .find(|listed| listed.facts.id == id)
        {
            Some(login) => Ok(login),
            None => Err(refused(
                items
                    .belongs_at(&id, site)
                    .err()
                    .unwrap_or(vault_items::ItemError::WrongKind),
            )),
        }
    }

    /// The id of a login the app may change. Approving one fill permits no change.
    async fn usable(
        &self,
        readers: &Readers<'_>,
        item: &ItemRef,
        site: &Place,
        action: &str,
    ) -> Result<ItemId, ActionCallError> {
        let fill = readers.check(item, action)?;
        let login = self.kept_login(readers.workspace, item, site).await?;
        if !fill.once.is_empty() || !fill.allowed(kept_by(&login.facts, readers.app)) {
            return Err(refused(not_its_own(readers.app)));
        }
        Ok(login.facts.id)
    }

    /// Ask the person `caller` acts for whether its app may fill pages from the login `facts`
    /// describe, as an asked record whose "Approve and grant" writes the grant on that item
    /// alone: unless one asks already.
    fn ask_fill(
        &self,
        workspace: &str,
        caller: &Caller,
        request: &InvokeRequest,
        SiteLogin { facts, username }: &SiteLogin,
        place: &Place,
        asked_by: &Caller,
    ) -> Result<(), String> {
        let (store, _) = self
            .vault_asks()
            .ok_or("This device keeps no asked records, so nobody can be asked")?;
        let app = caller.acting().app().map(ToString::to_string);
        // A local question has no durable copy to look up. Match the dispatch's exact
        // target to this person's outstanding question, including the asking app.
        let pending = store.asked_by(VAULT_ASKS);
        let waits = store
            .waiting_for_caller(workspace, caller)
            .into_iter()
            .any(|waiting| {
                waiting.caller.acting().app() == caller.acting().app()
                    && pending.iter().any(|(at, target, _)| {
                        at == &waiting.asked.record && target == &request.target
                    })
            });
        if waits {
            return Ok(());
        }
        let app = app.unwrap_or_default();
        let title = if facts.title.trim().is_empty() {
            "a login".to_owned()
        } else {
            facts.title.clone()
        };
        let places: Vec<&str> = facts.places.iter().map(Place::as_str).collect();
        let mut shown = vec![Fact::new("Belongs to", places.join(" "))];
        if !username.is_empty() {
            shown.insert(0, Fact::new("Signs in as", username.clone()));
        }
        if let Some(agent) = asked_by.acting().agent_id() {
            shown.push(Fact::new(
                "Requested by",
                asked_by.agent_called().unwrap_or(agent),
            ));
        }
        let asked = AskedFacts {
            words: format!(
                "{app} asks to fill {title} at {place}. Approve once and try again, or approve \
                 and grant to let {app} fill this login at the listed sites in future."
            ),
            on: Some(title),
            facts: shown,
            name: tilo_actions::action_label(&request.target.address.action),
            verb: "fill".to_owned(),
            plural: Some("this login".to_owned()),
            kind: workspace_vault::ITEM_KIND.to_owned(),
            effect: Some(tilo_actions::ActionKind::Read),
            ..AskedFacts::by(tilo_workspace_service::workspaces::asking::asked_by(caller))
        };
        // The grant needs the canonical item target, and the person needs the name and
        // site to decide. Keep the entire question on the device that showed the page.
        store
            .ask_here(VAULT_ASKS, workspace, caller, request, &asked)
            .map(drop)
    }
}

#[cfg(all(test, feature = "agents"))]
#[path = "page_login_tests.rs"]
pub(crate) mod page_login_tests;
