//! The IMAP origin: keeps a package's types of the `imap` kinds (`type Message (origin:
//! imap.message)`) in step with the servers of the workspace's mail accounts, through the
//! connector (`super::connector`), and carries out `smtp.send`, `imap.check`, `imap.search`,
//! `imap.save_draft` and `imap.purge`.
//!
//! - What a server holds is written into the package's records as changes of the origin: an
//!   account's mailboxes, its conversations and their messages, keyed by the server's ids so
//!   nothing appears twice.
//! - What people change in the fields people change (a message's `unread`, `flagged` and
//!   `mailbox`) applies at once in the record and is handed to the server; a refusal puts the
//!   field back and says why on the account.
//! - A send waits in the outbox until the server took it; while it has not, the outbox keeps it
//!   with the reason.
//! - A person asking for their mail again (`imap.check`) asks the account's server now, and the
//!   connector reports how it answered as this device's row of the account's sync.
//! - Mail that comes to an inbox the workspace already read is marked on its conversation
//!   (`arrived`), for the app to tell the people who read it. A search finds mail the workspace
//!   does not hold. A draft put in the server's Drafts folder, and a message deleted for good,
//!   are asked of the server, and what it answers is written here.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value as Json;
use tilolang_tilo::host::Host;
use tilolang_tilo::origin::{Origin, OriginCx, OriginType, Polled, origin_types};
use tilolang_tilo::runtime::RuntimeError;
use tilolang_tilo::runtime::origin::{OriginChange, OriginWrite, Unwritten};
use tilolang_tilo::runtime::store::{ANY_FIELD, FieldKey, Store as _};
use tilolang_tilo::runtime::{Delivery, ResourceRef, Value};

use super::connector::{
    Changes, Event, ImapMessage, MailConnector, Outgoing, Part, Request, Unmade,
};

/// The mailboxes every account shows, in order: key, name, role.
pub const MAILBOXES: &[(&str, &str)] = &[
    ("inbox", "Inbox"),
    ("archive", "Archive"),
    ("sent", "Sent"),
    ("drafts", "Drafts"),
    ("junk", "Junk"),
    ("trash", "Trash"),
];

/// The mailboxes whose changes are asked for when an account is first seen.
const SYNCED: &[&str] = &["inbox", "archive", "sent", "drafts", "junk", "trash"];

/// What people change of a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct People {
    unread: bool,
    flagged: bool,
    mailbox: String,
}

struct Msg {
    record: ResourceRef,
    thread: String,
    received: u64,
    from_name: String,
    snippet: String,
    /// What the server holds, as far as it was told.
    confirmed: People,
}

struct Thr {
    record: ResourceRef,
    keys: Vec<String>,
}

struct Acct {
    record: ResourceRef,
    boxes: HashMap<String, ResourceRef>,
    threads: HashMap<String, Thr>,
    messages: HashMap<String, Msg>,
}

#[derive(Clone)]
struct Types {
    /// The root's collection of accounts.
    accounts_field: String,
    account: OriginType,
    mailbox: OriginType,
    thread: OriginType,
    message: OriginType,
}

struct State {
    types: Types,
    root: ResourceRef,
    accounts: HashMap<String, Acct>,
    /// The account and key of each message record, by its id.
    by_record: HashMap<String, (String, String)>,
}

/// A request handed to a server and not answered yet.
enum Pending {
    Send(String),
    Write {
        account: String,
        key: String,
        before: People,
    },
    /// A message being deleted from its server for good: its account, which says why a server
    /// would not, and its key, so what the server says of it meanwhile is no news of it.
    Purge {
        account: String,
        key: String,
    },
}

enum Sending {
    Going,
    Gone,
    /// It went, and its account's server kept no copy in Sent: why.
    GoneUnfiled(String),
    Refused(String),
    /// The server could not be reached: the message waits to go online.
    Unsent(String),
}

/// A step of the sync the workspace could not take, kept to be written again by the next poll:
/// what a server said is not lost with the poll that could not keep it.
enum Step {
    /// What a server said changed in an account.
    In(Changes),
    /// A message's fields put back as the server holds them, after the server refused them.
    Back {
        account: String,
        key: String,
        before: People,
    },
    /// The summaries of the conversations a person's change touched.
    Summaries {
        account: String,
        threads: BTreeSet<String>,
    },
}

impl Step {
    fn account(&self) -> &str {
        match self {
            Self::In(changes) => &changes.account,
            Self::Back { account, .. } | Self::Summaries { account, .. } => account,
        }
    }
}

/// What the workspace made of one step of the sync.
enum Taken {
    /// It was written.
    Wrote,
    /// There was nothing left to write: the step is done with.
    Nothing,
    /// The workspace could not take it: it waits for the next poll, and the account says why.
    Refused,
}

impl Taken {
    /// Whether it is done with, waiting for no poll.
    fn done(&self) -> bool {
        !matches!(self, Self::Refused)
    }

    /// Whether the step wrote: a refused one left nothing of itself behind, and the reason its
    /// account gives is written with the account's state.
    fn wrote(&self) -> bool {
        matches!(self, Self::Wrote)
    }
}

/// The origin polling, until dropped.
struct Polling(Rc<std::cell::Cell<bool>>);

impl Polling {
    fn start(polling: &Rc<std::cell::Cell<bool>>) -> Self {
        polling.set(true);
        Self(Rc::clone(polling))
    }
}

impl Drop for Polling {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// The origin. See the module docs.
pub struct ImapOrigin {
    connector: Box<dyn MailConnector>,
    /// Set when the connector has an answer, from the thread it answers on.
    woken: Arc<AtomicBool>,
    state: Option<State>,
    /// Whether the workspace must be read again before anything is taken into it: a step it
    /// could not take wrote into `state` what the workspace does not hold.
    reload: bool,
    /// What the workspace's store said of what the origin could not write or read on this poll,
    /// when it has not answered yet: no refusal, and asked again once it answers.
    store_unanswered: Option<String>,
    /// Whether the settings name an account the workspace was not read as holding yet: the
    /// next poll asks again, once its index lists all of what it holds.
    accounts_waiting: bool,
    /// What changed in the room since the last poll, as the store told it.
    changed: Rc<RefCell<Vec<FieldKey>>>,
    /// The messages a person deleted for good, whose server copy is no mail of theirs again
    /// while its server still lists it: what the fetch in flight carries is passed over.
    purged: std::collections::HashSet<(String, String)>,
    /// Whether what changes in the workspace is being watched: the store is asked once, however
    /// many times the workspace is read.
    subscribed: bool,
    /// Set while the origin polls: what the store tells then is its own writing.
    polling: Rc<std::cell::Cell<bool>>,
    pending: BTreeMap<Request, Pending>,
    sends: HashMap<String, Sending>,
    /// Why the copy of the send asked as `Request` could not be kept in Sent, until that send
    /// is answered.
    unfiled: HashMap<Request, String>,
    /// Why each account's mail could not be written into the workspace, until it can be.
    unsaved: HashMap<String, String>,
    /// The accounts whose server could not be reached, until it can: what the connector reports
    /// to the workspace's accounts, which a window reads, and what is asked again when the
    /// device comes online.
    unreachable: BTreeSet<String>,
    /// The steps the workspace could not take, oldest first.
    unwritten: Unwritten<Step>,
    /// Accounts whose changes to take in, with the mailboxes to ask for.
    due: Vec<(String, String)>,
    /// Set when the device came online again: servers that could not be reached are asked
    /// again, and messages waiting to go online are sent.
    reconnected: Arc<AtomicBool>,
}

impl ImapOrigin {
    /// The origin over `connector`, which sets `woken` when it has an answer.
    #[must_use]
    pub fn new(connector: Box<dyn MailConnector>, woken: Arc<AtomicBool>) -> Self {
        Self {
            connector,
            woken,
            state: None,
            reload: false,
            store_unanswered: None,
            polling: Rc::default(),
            accounts_waiting: false,
            changed: Rc::default(),
            purged: std::collections::HashSet::new(),
            subscribed: false,
            pending: BTreeMap::new(),
            sends: HashMap::new(),
            unfiled: HashMap::new(),
            unsaved: HashMap::new(),
            unreachable: BTreeSet::new(),
            unwritten: Unwritten::new(),
            due: Vec::new(),
            reconnected: Arc::default(),
        }
    }

    /// Online again, when it is: each server that could not be reached is asked what changed,
    /// and what waits to go online is sent. Whether the outbox is to be settled.
    fn reconnect(&mut self, host: &Host) -> bool {
        if !self.reconnected.swap(false, Ordering::AcqRel) {
            return false;
        }
        for account in &self.unreachable {
            self.due.push((account.clone(), "inbox".to_owned()));
        }
        host.runtime().retry_waiting();
        true
    }

    /// The account's server asked now what changed, as a person asking for their mail again
    /// does: its inbox is read again, and the account says how the server stands once it
    /// answers, as it does when the device comes online.
    fn check_now(&mut self, account: &str) -> Delivery {
        let known = self
            .state
            .as_ref()
            .is_some_and(|state| state.accounts.contains_key(account));
        if !known {
            return Delivery::Rejected(format!("no mail account {account} on this device"));
        }
        self.due.push((account.to_owned(), "inbox".to_owned()));
        // The ask is taken: what the server says of itself arrives as its mail does, on the
        // poll it wakes, and the account's own fields say how it stands.
        Delivery::Delivered
    }

    /// Deletes messages from the account's server for good, its trash emptied of them: what a
    /// person deleting a trashed conversation permanently does. The payload is `(account, [key
    /// …])`. A key the account's mail no longer names is passed over, so deleting again what is
    /// already gone changes nothing. The records leave the workspace once the server says the
    /// messages are gone, so a deletion the server refused keeps them here.
    fn purge(&mut self, payload: &Json) -> Delivery {
        let account = payload.get(0).and_then(Json::as_str).unwrap_or_default();
        let keys: Vec<String> = payload
            .get(1)
            .and_then(Json::as_array)
            .map(|keys| {
                keys.iter()
                    .filter_map(Json::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let Some(state) = self.state.as_ref() else {
            return Delivery::Rejected(format!("no mail account {account} on this device"));
        };
        if !state.accounts.contains_key(account) {
            return Delivery::Rejected(format!("no mail account {account} on this device"));
        }
        let account_id = account.to_owned();
        for key in keys {
            let held = self
                .state
                .as_ref()
                .and_then(|state| state.accounts.get(account))
                .is_some_and(|acct| acct.messages.contains_key(&key));
            if !held {
                continue;
            }
            if let Some(request) = self.connector.purge(&account_id, &key) {
                self.pending.insert(
                    request,
                    Pending::Purge {
                        account: account_id.clone(),
                        key: key.clone(),
                    },
                );
                self.purged.insert((account_id.clone(), key));
            }
        }
        Delivery::Delivered
    }

    /// What the connector reported since the last frame: what changed, what
    /// became unreachable and how what was asked of it ended.
    fn take_events(&mut self, host: &Host, now: &str) -> Polled {
        let mut polled = Polled::default();
        for event in self.connector.events() {
            match event {
                Event::Changes(changes) => {
                    // The server answered with its mail: it can be reached again.
                    self.unreachable.remove(&changes.account);
                    polled.wrote |= self.take_changes(host, now, changes).wrote();
                }
                Event::Found { account, messages } => {
                    self.unreachable.remove(&account);
                    let changes = Changes {
                        account,
                        mailbox: String::new(),
                        messages,
                        flags: Vec::new(),
                        removed: Vec::new(),
                        more: None,
                        reset: false,
                    };
                    polled.wrote |= self.take_changes(host, now, changes).wrote();
                }
                Event::Arrived { account } => {
                    if self.connector.changes(&account, "inbox").is_none() {
                        tracing::warn!(account, "new mail arrived and was not asked for");
                    }
                }
                // Why, and of what kind, is the connector's to report as this device's row of
                // the account's sync; the origin asks it again when the device comes online.
                Event::Unreachable { account, .. } => {
                    self.unreachable.insert(account);
                }
                Event::Unfiled { request, reason } => {
                    self.unfiled.insert(request, reason);
                }
                Event::Accepted(request) => match self.pending.remove(&request) {
                    Some(Pending::Send(payload)) => {
                        // What a copy the server kept none of said goes with it, so the message
                        // reads sent and says why its Sent folder holds none.
                        let sending = match self.unfiled.remove(&request) {
                            Some(reason) => Sending::GoneUnfiled(reason),
                            None => Sending::Gone,
                        };
                        self.sends.insert(payload, sending);
                        polled.settle = true;
                    }
                    Some(Pending::Purge { account, key }) => {
                        polled.wrote |= self.purged(host, now, &account, &key);
                        self.purged.remove(&(account, key));
                    }
                    Some(Pending::Write { .. }) | None => {}
                },
                Event::Refused { request, reason } => match self.pending.remove(&request) {
                    Some(Pending::Send(payload)) => {
                        self.sends.insert(payload, Sending::Refused(reason));
                        polled.settle = true;
                    }
                    Some(Pending::Write {
                        account,
                        key,
                        before,
                    }) => {
                        tracing::info!(%account, %reason, "the server refused a change's write");
                        polled.wrote |= self.write_back(host, now, account, key, before);
                    }
                    // A message deleted here stays deleted here: the server's next mail brings
                    // it back if it keeps it.
                    Some(Pending::Purge { account, .. }) => {
                        tracing::info!(%account, %reason, "the server refused a deletion");
                    }
                    None => {}
                },
                Event::Unsent { request, reason } => match self.pending.remove(&request) {
                    Some(Pending::Send(payload)) => {
                        self.sends.insert(payload, Sending::Unsent(reason));
                        polled.settle = true;
                    }
                    Some(Pending::Write {
                        account,
                        key,
                        before,
                    }) => {
                        tracing::info!(%account, %reason, "the device was offline for a change's write");
                        polled.wrote |= self.write_back(host, now, account, key, before);
                    }
                    Some(Pending::Purge { account, .. }) => {
                        tracing::info!(%account, %reason, "the device was offline for a deletion");
                    }
                    None => {}
                },
            }
        }
        polled
    }

    /// This origin, trying again what could not reach its server whenever `reconnected` is set
    /// (the device came online again) and it is woken.
    #[must_use]
    pub fn reconnecting_on(mut self, reconnected: Arc<AtomicBool>) -> Self {
        self.reconnected = reconnected;
        self
    }

    /// Whether the origin still waits on a server: a request in flight, a message on its way,
    /// or mail due to be asked for. What a test settles by, and a frame may poll on.
    #[must_use]
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
            || !self.sends.is_empty()
            || !self.due.is_empty()
            || self.woken.load(Ordering::Acquire)
            || self.reconnected.load(Ordering::Acquire)
    }

    /// Note `error`, which stopped a write or a read: whether it waits on the workspace's store.
    fn heard(&mut self, error: &impl std::fmt::Display) {
        let why = error.to_string();
        if tilolang_tilo::runtime::store::not_answered(&why) {
            self.store_unanswered = Some(why);
        }
    }

    /// Why what the connector said is not all in the workspace: the workspace not read, or not
    /// read whole, no account made, or a step of an account's mail waiting for the next poll.
    /// `None` once all of it is written.
    pub(crate) fn not_taken_in(&self) -> Option<String> {
        // What waits on a store that has not answered is not refused, and is said as such: the
        // seed that asked is asked again once the store answers.
        if let Some(why) = &self.store_unanswered {
            return Some(why.clone());
        }
        let Some(state) = self.state.as_ref() else {
            return Some("the workspace's mail was not read".to_owned());
        };
        if self.accounts_waiting {
            return Some("the workspace was not read whole, so no account was made".to_owned());
        }
        if state.accounts.is_empty() {
            return Some("no account was made".to_owned());
        }
        if let Some(why) = self.unsaved.values().next() {
            return Some(why.clone());
        }
        if !self.unwritten.is_empty() {
            return Some("a step of the mail waits to be written".to_owned());
        }
        None
    }
}

fn text(s: &str) -> Value {
    Value::text(s)
}

/// What an account is identified by: its address and its server, as the settings say them,
/// without the case and the spaces mail addresses are written with.
fn identity(s: &str) -> String {
    s.trim().to_lowercase()
}

fn put(ty: &OriginType, fields: &mut Vec<(String, Value)>, name: &str, value: Value) {
    if let Some(id) = ty.field(name) {
        fields.push((id.to_owned(), value));
    }
}

fn read(host: &Host, at: &ResourceRef, ty: &OriginType, name: &str) -> Option<Value> {
    try_read(host, at, ty, name).ok().flatten()
}

/// What the field `name` of `at` holds, when the type declares it.
///
/// # Errors
///
/// The store could not answer for it: a read that failed is never read as a field that holds
/// nothing (`NotFound` while the store's index has not caught up with the resource).
fn try_read(
    host: &Host,
    at: &ResourceRef,
    ty: &OriginType,
    name: &str,
) -> Result<Option<Value>, String> {
    let Some(field) = ty.field(name) else {
        return Ok(None);
    };
    host.runtime()
        .read(at, field)
        .map(Some)
        .map_err(|error| error.to_string())
}

fn read_text(host: &Host, at: &ResourceRef, ty: &OriginType, name: &str) -> String {
    try_read_text(host, at, ty, name).unwrap_or_default()
}

/// [`read_text`], saying when the store could not answer.
fn try_read_text(
    host: &Host,
    at: &ResourceRef,
    ty: &OriginType,
    name: &str,
) -> Result<String, String> {
    Ok(match try_read(host, at, ty, name)? {
        Some(Value::Text(t)) => t,
        _ => String::new(),
    })
}

fn read_bool(host: &Host, at: &ResourceRef, ty: &OriginType, name: &str) -> bool {
    try_read_bool(host, at, ty, name).unwrap_or_default()
}

/// [`read_bool`], saying when the store could not answer.
fn try_read_bool(
    host: &Host,
    at: &ResourceRef,
    ty: &OriginType,
    name: &str,
) -> Result<bool, String> {
    Ok(match try_read(host, at, ty, name)? {
        Some(Value::Bool(b)) => b,
        Some(Value::Int(i)) => i != 0,
        _ => false,
    })
}

/// The items the collection `field` of `at` holds, saying when the store could not answer.
fn try_items(host: &Host, at: &ResourceRef, field: &str) -> Result<Vec<ResourceRef>, String> {
    Ok(
        match host
            .runtime()
            .read(at, field)
            .map_err(|error| error.to_string())?
        {
            Value::List(items) => items
                .into_iter()
                .filter_map(|v| match v {
                    Value::Ref(r) => Some((*r.target).clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        },
    )
}

fn snippet_of(body: &str) -> String {
    let flat: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(140).collect()
}

fn types_of(host: &Host, app: &str) -> Option<(Types, String)> {
    let package = host.package(app)?;
    let found = origin_types(&package.meta, "imap");
    let kind = |k: &str| found.iter().find(|t| t.kind == k).cloned();
    let account = kind("imap.account")?;
    let (_, root_ty) = package.main()?;
    let account_name = package
        .meta
        .types
        .iter()
        .find(|t| t.id == account.ty)?
        .name
        .clone();
    let root = package.meta.types.iter().find(|t| t.id == root_ty)?;
    let want = format!("Collection<{account_name}>");
    let accounts_field = root.fields.iter().find(|f| f.ty == want)?.id.clone();
    Some((
        Types {
            accounts_field,
            account,
            mailbox: kind("imap.mailbox")?,
            thread: kind("imap.thread")?,
            message: kind("imap.message")?,
        },
        root_ty,
    ))
}

impl ImapOrigin {
    /// The workspace's records read once: what was taken in before stays as it is.
    ///
    /// The accounts are the ones the workspace lists and the ones `known` names by their
    /// records: the workspace does not remove an account, so a listing that does not show one
    /// yet is behind what it holds, and the account is read by its own record.
    ///
    /// # Errors
    ///
    /// The store could not answer for a record (a `NotFound` while its index has not caught up
    /// with the workspace): then nothing is read, and no account is taken as gone.
    fn load(
        host: &Host,
        types: Types,
        root: ResourceRef,
        known: BTreeMap<String, ResourceRef>,
    ) -> Result<State, String> {
        let mut records = known;
        let mut state = State {
            types,
            root,
            accounts: HashMap::new(),
            by_record: HashMap::new(),
        };
        let t = &state.types;
        for record in try_items(host, &state.root, &t.accounts_field)? {
            let key = try_read_text(host, &record, &t.account, "key")?;
            records.insert(key, record);
        }
        for (key, record) in records {
            let acct = Self::read_account(host, t, &key, &record, &mut state.by_record)?;
            state.accounts.insert(key, acct);
        }
        Ok(state)
    }

    /// The account `key` holds, read from its record `record`: its mailboxes, conversations and
    /// the messages of each, and where each message's record is.
    fn read_account(
        host: &Host,
        t: &Types,
        key: &str,
        record: &ResourceRef,
        by_record: &mut HashMap<String, (String, String)>,
    ) -> Result<Acct, String> {
        let mut acct = Acct {
            record: record.clone(),
            boxes: HashMap::new(),
            threads: HashMap::new(),
            messages: HashMap::new(),
        };
        if let Some(field) = t.account.field("mailboxes") {
            for b in try_items(host, record, field)? {
                acct.boxes
                    .insert(try_read_text(host, &b, &t.mailbox, "key")?, b);
            }
        }
        if let Some(field) = t.account.field("threads") {
            for th in try_items(host, record, field)? {
                let tkey = try_read_text(host, &th, &t.thread, "key")?;
                let mut keys = Vec::new();
                if let Some(mfield) = t.thread.field("messages") {
                    for m in try_items(host, &th, mfield)? {
                        let mkey = try_read_text(host, &m, &t.message, "key")?;
                        let confirmed = People {
                            unread: try_read_bool(host, &m, &t.message, "unread")?,
                            flagged: try_read_bool(host, &m, &t.message, "flagged")?,
                            mailbox: try_read_text(host, &m, &t.message, "mailbox")?,
                        };
                        let received = match try_read(host, &m, &t.message, "received")? {
                            Some(Value::Text(at)) => seconds_of(&at),
                            _ => 0,
                        };
                        by_record.insert(m.id_string(), (key.to_owned(), mkey.clone()));
                        acct.messages.insert(
                            mkey.clone(),
                            Msg {
                                record: m.clone(),
                                thread: tkey.clone(),
                                received,
                                from_name: try_read_text(host, &m, &t.message, "from_name")?,
                                snippet: try_read_text(host, &m, &t.message, "snippet")?,
                                confirmed,
                            },
                        );
                        keys.push(mkey);
                    }
                }
                acct.threads.insert(tkey, Thr { record: th, keys });
            }
        }
        Ok(acct)
    }

    /// Each account of the settings has its record and its mailboxes, made as one change of the
    /// origin, and its servers are asked what they hold. An account the workspace holds already
    /// is not made again, by its key or by its address: an account is identified by where its
    /// mail is, so adding one twice adds nothing. A change the workspace cannot take leaves no
    /// account without its mailboxes behind: the next poll makes it again.
    fn add_accounts(&mut self, host: &Host, now: &str) -> bool {
        let Some(state) = self.state.as_mut() else {
            return false;
        };
        // An account is only missing when the workspace was read whole: until its index lists
        // all of what it holds, a listing does not say an account is not there, and the next
        // poll asks again.
        if !host.store().settled() {
            self.accounts_waiting = true;
            return false;
        }
        self.accounts_waiting = false;
        let t = &state.types;
        let mut writes = Vec::new();
        let mut new_accounts = Vec::new();
        // What the workspace holds, by the key an account is known by and by its address.
        let mut held: BTreeSet<String> = BTreeSet::new();
        for (key, acct) in &state.accounts {
            held.insert(identity(key));
            held.insert(identity(&read_text(
                host,
                &acct.record,
                &t.account,
                "address",
            )));
        }
        for a in self.connector.accounts() {
            // The account's address, and the key the connector names it by: `key` is where its
            // mail is, so a change in the key a record was made under adds nothing either.
            let ids = [identity(&a.id), identity(&a.address)];
            if ids.iter().any(|id| held.contains(id)) {
                continue;
            }
            let mut fields = Vec::new();
            put(&t.account, &mut fields, "key", text(&a.id));
            put(&t.account, &mut fields, "address", text(&a.address));
            put(&t.account, &mut fields, "name", text(&a.name));
            put(
                &t.account,
                &mut fields,
                "identities",
                text(&a.identities.join("\n")),
            );
            writes.push(OriginWrite::Insert {
                owner: state.root.clone(),
                field: t.accounts_field.clone(),
                ty: t.account.ty.clone(),
                fields,
            });
            held.extend(ids);
            new_accounts.push(a.id);
        }
        if writes.is_empty() {
            return false;
        }
        let made = match Self::write_accounts(host, now, t, writes, new_accounts) {
            Ok(made) => made,
            Err(error) => {
                // There is no account's record to say it on: it is said here, and the next poll
                // makes the accounts again.
                tracing::warn!(%error, "the mail accounts could not be written");
                self.heard(&error);
                return false;
            }
        };
        let mut new = Vec::new();
        for (id, acct) in made {
            state.accounts.insert(id.clone(), acct);
            new.push(id);
        }
        for id in new {
            for mailbox in SYNCED {
                self.due.push((id.clone(), (*mailbox).to_owned()));
            }
            self.connector.watch(&id);
        }
        true
    }

    /// The records of the accounts `new_accounts` and their mailboxes, written as one change of
    /// the origin: each account with the mailboxes every account shows.
    fn write_accounts(
        host: &Host,
        now: &str,
        t: &Types,
        writes: Vec<OriginWrite>,
        new_accounts: Vec<String>,
    ) -> Result<Vec<(String, Acct)>, RuntimeError> {
        host.runtime()
            .write_origin("imap", Some(now.to_owned()), |change| {
                let records = change.write(writes)?;
                let mut accounts: Vec<(String, Acct)> = Vec::new();
                for (id, record) in new_accounts.into_iter().zip(records) {
                    let Some(record) = record else { continue };
                    let mut boxes = Vec::new();
                    if let Some(field) = t.account.field("mailboxes") {
                        let mut box_writes = Vec::new();
                        let mut keys = Vec::new();
                        for (key, name) in MAILBOXES {
                            let mut fields = Vec::new();
                            put(&t.mailbox, &mut fields, "key", text(key));
                            put(&t.mailbox, &mut fields, "name", text(name));
                            put(&t.mailbox, &mut fields, "role", text(key));
                            box_writes.push(OriginWrite::Insert {
                                owner: record.clone(),
                                field: field.to_owned(),
                                ty: t.mailbox.ty.clone(),
                                fields,
                            });
                            keys.push((*key).to_owned());
                        }
                        let records = change.write(box_writes)?;
                        for (key, record) in keys.into_iter().zip(records) {
                            if let Some(record) = record {
                                boxes.push((key, record));
                            }
                        }
                    }
                    accounts.push((
                        id,
                        Acct {
                            record,
                            boxes: boxes.into_iter().collect(),
                            threads: HashMap::new(),
                            messages: HashMap::new(),
                        },
                    ));
                }
                Ok(accounts)
            })
    }

    /// What a server said changed, written into the account's conversations. A step the
    /// workspace cannot take leaves nothing of itself behind and gives why: what the step wrote
    /// in memory is not what the workspace holds, so the workspace is read again before anything
    /// else is taken into it, and no message of the step is known until then.
    fn take_in(&mut self, host: &Host, now: &str, changes: &Changes) -> Result<bool, RuntimeError> {
        if self.reload {
            // A store that has not answered refused nothing: the step waits for its answer.
            if let Some(why) = &self.store_unanswered {
                return Err(RuntimeError::Store(
                    tilolang_tilo::runtime::store::StoreError::Pending(why.clone()),
                ));
            }
            return Err(RuntimeError::NotFound(
                "the mail is taken in once the workspace is read again".into(),
            ));
        }
        let Some(state) = self.state.as_mut() else {
            return Ok(false);
        };
        // A change of a person's the server answered nothing to yet: what a server says of that
        // message's fields was read before it was told of them, so it is no news of them.
        let waiting = |account: &str, key: &str| {
            self.pending.values().any(|pending| match pending {
                Pending::Write {
                    account: asked_of,
                    key: asked,
                    ..
                }
                | Pending::Purge {
                    account: asked_of,
                    key: asked,
                } => asked_of == account && asked == key,
                Pending::Send(_) => false,
            })
        };
        match take_in_step(host, now, state, changes, waiting) {
            Ok(wrote) => Ok(wrote),
            Err(error) => {
                // Read again by [`Origin::poll`], which reads the workspace whole or not at all.
                self.reload = true;
                self.heard(&error);
                Err(error)
            }
        }
    }

    /// What a server said, taken in, or kept for the next poll with the account saying why it
    /// could not be: a step is never dropped because the workspace would not take it.
    fn take_step(&mut self, host: &Host, now: &str, changes: &Changes) -> Taken {
        match self.take_in(host, now, changes) {
            Ok(wrote) => {
                self.settled(&changes.account);
                if wrote { Taken::Wrote } else { Taken::Nothing }
            }
            // The workspace's store has not answered yet: the step is kept for the next poll, and
            // the account says nothing of it, since nothing was refused.
            Err(error) if is_not_answered(&error) => Taken::Refused,
            // Mail of an account the origin has not made or read yet waits for its account: the
            // workspace refused nothing, so the account has nothing to say of it.
            Err(_)
                if self
                    .state
                    .as_ref()
                    .is_some_and(|state| !state.accounts.contains_key(&changes.account)) =>
            {
                Taken::Refused
            }
            Err(error) => {
                tracing::warn!(account = %changes.account, %error, "what a mail server said could not be written");
                self.unsaved.insert(
                    changes.account.clone(),
                    format!("The mail could not be saved: {error}"),
                );
                Taken::Refused
            }
        }
    }

    /// What a server said changed, written if the workspace takes it, and kept — behind what the
    /// server said before — if it does not.
    fn take_changes(&mut self, host: &Host, now: &str, mut changes: Changes) -> Taken {
        // A message a person deleted for good is not their mail again because the fetch in
        // flight still lists it: its server has not answered the deletion yet.
        let account = changes.account.clone();
        changes.messages.retain(|message| {
            !self
                .purged
                .contains(&(account.clone(), message.key.clone()))
        });
        let taken = self.take_step(host, now, &changes);
        if !taken.done() {
            self.keep(changes);
        }
        taken
    }

    /// Keep what a server said for the next poll: one step waits per account, holding what the
    /// server said before it too, so the mail is taken in in the order the server gave it.
    fn keep(&mut self, changes: Changes) {
        let account = changes.account.clone();
        let Some(Step::In(held)) = self
            .unwritten
            .waiting_mut(|step| matches!(step, Step::In(held) if held.account == account))
        else {
            self.unwritten.keep(Step::In(changes));
            return;
        };
        for message in changes.messages {
            if !held.messages.iter().any(|known| known.key == message.key) {
                held.messages.push(message);
            }
        }
        for flag in changes.flags {
            if !held.flags.iter().any(|known| known.0 == flag.0) {
                held.flags.push(flag);
            }
        }
        // A folder that started over is not news however the steps are merged.
        held.reset |= changes.reset;
    }

    /// The account's mail is written: while no step of it waits, the account says nothing.
    fn settled(&mut self, account: &str) {
        if !self.unwritten.waits(|step| step.account() == account) {
            self.unsaved.remove(account);
        }
    }

    /// The steps the workspace could not take, taken again: what is written no longer waits, and
    /// what is not stays for the next poll, its account saying why.
    fn take_again(&mut self, host: &Host, now: &str) -> bool {
        let mut wrote = false;
        let mut unwritten = std::mem::take(&mut self.unwritten);
        unwritten.take_again(|step| {
            let taken = self.write_step(host, now, step);
            wrote |= taken.wrote();
            taken.done()
        });
        self.unwritten = unwritten;
        wrote
    }

    /// One step of the sync, written as one change of the origin: a step the workspace does not
    /// take leaves nothing of itself behind, and says on its account why the mail is not saved.
    fn write_step(&mut self, host: &Host, now: &str, step: &mut Step) -> Taken {
        match step {
            Step::In(changes) => self.take_step(host, now, changes),
            Step::Back {
                account,
                key,
                before,
            } => self.put_back(host, now, account, key, before),
            Step::Summaries { account, threads } => {
                self.write_summaries(host, now, account, threads)
            }
        }
    }

    /// What `threads` of `account` add up to, written. Not written, the account says why and the
    /// step waits for the next poll.
    fn write_summaries(
        &mut self,
        host: &Host,
        now: &str,
        account: &str,
        threads: &BTreeSet<String>,
    ) -> Taken {
        let writes = {
            let Some(state) = self.state.as_ref() else {
                return Taken::Nothing;
            };
            let Some(acct) = state.accounts.get(account) else {
                return Taken::Nothing;
            };
            summarize(host, &state.types, acct, threads)
        };
        if writes.is_empty() {
            return Taken::Nothing;
        }
        match host
            .runtime()
            .apply_origin("imap", writes, Some(now.to_owned()))
        {
            Ok(_) => {
                self.settled(account);
                Taken::Wrote
            }
            Err(error) => {
                tracing::warn!(account, %error, "what a conversation adds up to was not written");
                self.unsaved.insert(
                    account.to_owned(),
                    format!("What the mail adds up to could not be saved: {error}"),
                );
                Taken::Refused
            }
        }
    }

    /// What people changed in the fields people change, handed to the servers.
    fn push(&mut self, host: &Host, now: &str) -> bool {
        // A workspace not read yet has nobody's change to take: what it holds waits for the
        // poll that reads it.
        if self.state.is_none() {
            return false;
        }
        let mut keys: Vec<FieldKey> = std::mem::take(&mut *self.changed.borrow_mut());
        let touched = {
            let Some(state) = self.state.as_mut() else {
                return false;
            };
            // A step through history named no message: each is read for what it says now.
            if keys.iter().any(|key| key.resource.is_empty()) {
                keys = state
                    .by_record
                    .keys()
                    .map(|resource| FieldKey {
                        resource: resource.clone(),
                        field: ANY_FIELD.to_owned(),
                    })
                    .collect();
            }
            let t = &state.types;
            let people: BTreeSet<&str> = ["unread", "flagged", "mailbox"]
                .iter()
                .filter_map(|n| t.message.field(n))
                .collect();
            let mut seen = BTreeSet::new();
            let mut touched: HashMap<String, BTreeSet<String>> = HashMap::new();
            for key in keys {
                if !people.contains(key.field.as_str()) && key.field != "*" {
                    continue;
                }
                if !seen.insert(key.resource.clone()) {
                    continue;
                }
                let Some((account, mkey)) = state.by_record.get(&key.resource).cloned() else {
                    continue;
                };
                let Some(acct) = state.accounts.get_mut(&account) else {
                    continue;
                };
                let Some(held) = acct.messages.get_mut(&mkey) else {
                    continue;
                };
                let now_people = People {
                    unread: read_bool(host, &held.record, &t.message, "unread"),
                    flagged: read_bool(host, &held.record, &t.message, "flagged"),
                    mailbox: read_text(host, &held.record, &t.message, "mailbox"),
                };
                if now_people == held.confirmed {
                    continue;
                }
                let before = held.confirmed.clone();
                if (now_people.unread != before.unread || now_people.flagged != before.flagged)
                    && let Some(request) =
                        self.connector
                            .flag(&account, &mkey, now_people.unread, now_people.flagged)
                {
                    self.pending.insert(
                        request,
                        Pending::Write {
                            account: account.clone(),
                            key: mkey.clone(),
                            before: before.clone(),
                        },
                    );
                }
                if now_people.mailbox != before.mailbox
                    && let Some(request) =
                        self.connector.move_to(&account, &mkey, &now_people.mailbox)
                {
                    self.pending.insert(
                        request,
                        Pending::Write {
                            account: account.clone(),
                            key: mkey.clone(),
                            before: before.clone(),
                        },
                    );
                }
                held.confirmed = now_people;
                touched
                    .entry(account)
                    .or_default()
                    .insert(held.thread.clone());
            }
            touched.into_iter().collect::<Vec<_>>()
        };
        let mut wrote = false;
        for (account, threads) in touched {
            let taken = self.write_summaries(host, now, &account, &threads);
            if !taken.done() {
                self.unwritten.keep(Step::Summaries { account, threads });
            }
            wrote |= taken.wrote();
        }
        wrote
    }

    /// A write the server refused or could not be reached for: the message is put back as the
    /// server holds it, and the step waits for the next poll if the workspace cannot take it.
    fn write_back(
        &mut self,
        host: &Host,
        now: &str,
        account: String,
        key: String,
        before: People,
    ) -> bool {
        let taken = self.put_back(host, now, &account, &key, &before);
        if !taken.done() {
            self.unwritten.keep(Step::Back {
                account,
                key,
                before,
            });
        }
        taken.wrote()
    }

    /// A write the server refused: the message is put back as the server holds it. A workspace
    /// that cannot take it says why on the account, and the step waits for the next poll.
    fn put_back(
        &mut self,
        host: &Host,
        now: &str,
        account: &str,
        key: &str,
        before: &People,
    ) -> Taken {
        let writes = {
            let Some(state) = self.state.as_mut() else {
                return Taken::Nothing;
            };
            let t = &state.types;
            let Some(acct) = state.accounts.get_mut(account) else {
                return Taken::Nothing;
            };
            let Some(held) = acct.messages.get_mut(key) else {
                return Taken::Nothing;
            };
            held.confirmed = before.clone();
            let mut writes = vec![people_write(t, &held.record, before)];
            let thread = held.thread.clone();
            writes.extend(summarize(host, t, acct, &BTreeSet::from([thread])));
            writes
        };
        match host
            .runtime()
            .apply_origin("imap", writes, Some(now.to_owned()))
        {
            Ok(_) => {
                self.settled(account);
                Taken::Wrote
            }
            Err(error) => {
                tracing::warn!(account, key, %error, "what the server refused was not put back");
                self.unsaved.insert(
                    account.to_owned(),
                    format!("A message could not be put back as the server holds it: {error}"),
                );
                Taken::Refused
            }
        }
    }

    /// What each account says of itself is written, and whether it was: what the window reads.
    fn write_account_state(&self, host: &Host, now: &str) -> bool {
        let states = self.account_state(host);
        if states.is_empty() {
            return false;
        }
        // The next poll writes it again: what the account says of itself is read back from it
        // first.
        match host
            .runtime()
            .apply_origin("imap", states, Some(now.to_owned()))
        {
            Ok(_) => true,
            Err(error) => {
                tracing::warn!(%error, "what an account says of itself was not written");
                false
            }
        }
    }

    /// Each account carries the names and addresses it sends as, which the settings' account
    /// says. How its server stands is no field of the record's: the connector reports that as
    /// this device's row of the account's sync, which a window reads.
    fn account_state(&self, host: &Host) -> Vec<OriginWrite> {
        let Some(state) = self.state.as_ref() else {
            return Vec::new();
        };
        let t = &state.types;
        let accounts = self.connector.accounts();
        let mut writes = Vec::new();
        for (id, acct) in &state.accounts {
            let identities = accounts
                .iter()
                .find(|a| &a.id == id)
                .map(|a| a.identities.join("\n"))
                .unwrap_or_default();
            if read_text(host, &acct.record, &t.account, "identities") != identities {
                let mut fields = Vec::new();
                put(&t.account, &mut fields, "identities", text(&identities));
                writes.push(OriginWrite::Set {
                    target: acct.record.clone(),
                    fields,
                });
            }
        }
        writes
    }

    /// The message `key` of `account` is gone from its server for good: its record leaves the
    /// conversation, and a conversation left with nothing leaves the account. Whether it was
    /// written.
    fn purged(&mut self, host: &Host, now: &str, account: &str, key: &str) -> bool {
        let Some(state) = self.state.as_mut() else {
            return false;
        };
        let Some(threads_field) = state.types.account.field("threads").map(str::to_owned) else {
            return false;
        };
        let Some(messages_field) = state.types.thread.field("messages").map(str::to_owned) else {
            return false;
        };
        let Some(acct) = state.accounts.get_mut(account) else {
            return false;
        };
        let Some(msg) = acct.messages.get(key) else {
            return false;
        };
        let Some(thread_record) = acct.threads.get(&msg.thread).map(|t| t.record.clone()) else {
            return false;
        };
        let (msg_record, thread_key) = (msg.record.clone(), msg.thread.clone());
        acct.messages.remove(key);
        state.by_record.remove(&msg_record.id_string());
        let mut writes = vec![OriginWrite::Remove {
            owner: thread_record,
            field: messages_field,
            item: msg_record,
        }];
        let touched = BTreeSet::from([thread_key.clone()]);
        if let Some(thread) = acct.threads.get_mut(&thread_key) {
            thread.keys.retain(|known| known != key);
            if thread.keys.is_empty()
                && let Some(gone) = acct.threads.remove(&thread_key)
            {
                writes.push(OriginWrite::Remove {
                    owner: acct.record.clone(),
                    field: threads_field,
                    item: gone.record,
                });
            }
        }
        // What the conversations left say, and each mailbox's counts.
        writes.extend(summarize(host, &state.types, acct, &touched));
        match host
            .runtime()
            .apply_origin("imap", writes, Some(now.to_owned()))
        {
            Ok(_) => true,
            Err(error) => {
                // Read again by [`Origin::poll`], which reads the workspace whole or not at all.
                tracing::warn!(account, key, %error, "a deleted message could not be taken out");
                self.reload = true;
                self.heard(&error);
                false
            }
        }
    }
}

/// One step of the sync: the conversations a server's answer starts, the messages it read and
/// what they add up to, written as one change of the origin, so the workspace keeps all of the
/// step or none of it.
///
/// # Errors
///
/// A store that cannot take the change; then the change is taken back, and the workspace is read
/// again by [`ImapOrigin::take_in`] with nothing of the step known.
#[expect(
    clippy::too_many_lines,
    reason = "one step of the sync: the conversations it starts, the messages it read, the \
              removals and what each conversation left says, written as one change"
)]
fn take_in_step(
    host: &Host,
    now: &str,
    state: &mut State,
    changes: &Changes,
    waiting: impl Fn(&str, &str) -> bool,
) -> Result<bool, RuntimeError> {
    let t = &state.types;
    let Some(threads_field) = t.account.field("threads") else {
        return Ok(false);
    };
    let Some(acct) = state.accounts.get_mut(&changes.account) else {
        // The workspace holds an account the origin has not read: what a server said of it is
        // kept for the next poll, never taken as nothing to write.
        return Err(RuntimeError::NotFound(format!(
            "no mail account {} in the workspace as it was read",
            changes.account
        )));
    };
    // The messages inserted, by their record and the server's key, to be known by their record
    // once the change is kept.
    let mut inserted: Vec<(String, String)> = Vec::new();
    // The records of the messages the server no longer has, forgotten once the change is kept.
    let mut gone_records: Vec<String> = Vec::new();
    host.runtime()
        .write_origin("imap", Some(now.to_owned()), |change| {
            let mut touched: BTreeSet<String> = BTreeSet::new();
            // New conversations first: their messages go inside them.
            take_in_threads(change, t, acct, threads_field, changes)?;
            // Then the messages: new ones inserted, known ones brought to what the server says
            // unless someone changed them here and the server has not been told yet.
            let mut writes = Vec::new();
            let mut new_messages: Vec<&ImapMessage> = Vec::new();
            for m in &changes.messages {
                if let Some(held) = acct.messages.get_mut(&m.key) {
                    let server = People {
                        unread: m.unread,
                        flagged: m.flagged,
                        mailbox: m.mailbox.clone(),
                    };
                    // An answer about a message the server has not answered the person's change
                    // to was read before it was told of that change: it is no news of it.
                    if !waiting(&changes.account, &m.key) && held.confirmed != server {
                        held.confirmed = server.clone();
                        writes.push(people_write(t, &held.record, &server));
                        touched.insert(held.thread.clone());
                    }
                    continue;
                }
                let Some(thread) = acct.threads.get(&m.thread) else {
                    continue;
                };
                let Some(messages_field) = t.thread.field("messages") else {
                    continue;
                };
                let mut fields = message_fields(&t.message, m);
                put(&t.message, &mut fields, "account", text(&changes.account));
                writes.push(OriginWrite::Insert {
                    owner: thread.record.clone(),
                    field: messages_field.to_owned(),
                    ty: t.message.ty.clone(),
                    fields,
                });
                new_messages.push(m);
            }
            take_in_flags(t, acct, changes, &waiting, &mut writes, &mut touched);
            // The inserts are in `writes` interleaved with updates; find their results by order.
            let made = change.write(writes)?;
            // Mail that came to an inbox the workspace already read is news: the conversation
            // holds the moment it came, and its announcement tells the people who read it. A
            // folder starting over, or read for the first time, is not news.
            let mut arrived: BTreeMap<String, u64> = BTreeMap::new();
            let mut made_iter = made.into_iter().flatten();
            for m in new_messages {
                let Some(record) = made_iter.next() else {
                    break;
                };
                if !changes.reset && changes.mailbox == "inbox" && m.unread {
                    let at = arrived.entry(m.thread.clone()).or_default();
                    *at = (*at).max(m.received);
                }
                inserted.push((record.id_string(), m.key.clone()));
                if let Some(thread) = acct.threads.get_mut(&m.thread) {
                    thread.keys.push(m.key.clone());
                }
                touched.insert(m.thread.clone());
                acct.messages.insert(
                    m.key.clone(),
                    Msg {
                        record,
                        thread: m.thread.clone(),
                        received: m.received,
                        from_name: m.from_name.clone(),
                        snippet: snippet_of(&m.body),
                        confirmed: People {
                            unread: m.unread,
                            flagged: m.flagged,
                            mailbox: m.mailbox.clone(),
                        },
                    },
                );
            }
            // What the server no longer has leaves the workspace, after what it brought: the
            // message, and the conversation it was the last of. The mailbox says too whether
            // its server holds mail older than what is held, so a window can offer the page
            // before it.
            remove_gone(
                change,
                host,
                t,
                acct,
                threads_field,
                changes,
                &mut gone_records,
            )?;
            change.write(summarize(host, t, acct, &touched))?;
            let mut announcements = Vec::new();
            for (key, at) in &arrived {
                let Some(thread) = acct.threads.get(key) else {
                    continue;
                };
                let mut fields = Vec::new();
                put(
                    &t.thread,
                    &mut fields,
                    "arrived",
                    Value::Opt(Some(Box::new(text(&tilolang_tilo::clock::iso_utc(*at))))),
                );
                announcements.push(OriginWrite::Set {
                    target: thread.record.clone(),
                    fields,
                });
            }
            change.write(announcements)?;
            Ok(())
        })?;
    for (record, key) in inserted {
        state
            .by_record
            .insert(record, (changes.account.clone(), key));
    }
    for record in gone_records {
        state.by_record.remove(&record);
    }
    Ok(true)
}

/// The flags a server reported of the messages held: each one's unread and flagged brought to
/// what the server says, unless someone changed them here and the server has not been told yet.
fn take_in_flags(
    t: &Types,
    acct: &mut Acct,
    changes: &Changes,
    waiting: &dyn Fn(&str, &str) -> bool,
    writes: &mut Vec<OriginWrite>,
    touched: &mut BTreeSet<String>,
) {
    for (key, unread, flagged) in &changes.flags {
        if let Some(held) = acct.messages.get_mut(key) {
            let server = People {
                unread: *unread,
                flagged: *flagged,
                mailbox: held.confirmed.mailbox.clone(),
            };
            if !waiting(&changes.account, key) && held.confirmed != server {
                held.confirmed = server.clone();
                writes.push(people_write(t, &held.record, &server));
                touched.insert(held.thread.clone());
            }
        }
    }
}

/// The messages `changes.removed` names leave the workspace with the conversation each was the
/// last one of, written in `change`: their records are forgotten here too, and `gone_records`
/// keeps them for the state once the change is kept. The mailbox also says whether its server
/// holds mail older than what is held, so a window can offer the page before it.
fn remove_gone(
    change: &mut OriginChange<'_>,
    host: &Host,
    t: &Types,
    acct: &mut Acct,
    threads_field: &str,
    changes: &Changes,
    gone_records: &mut Vec<String>,
) -> Result<(), RuntimeError> {
    let mut writes = Vec::new();
    let mut emptied: BTreeSet<String> = BTreeSet::new();
    for key in &changes.removed {
        let Some(held) = acct.messages.remove(key) else {
            continue;
        };
        gone_records.push(held.record.id_string());
        if let Some(thread) = acct.threads.get_mut(&held.thread) {
            thread.keys.retain(|kept| kept != key);
            if thread.keys.is_empty() {
                emptied.insert(held.thread.clone());
            }
        }
        if let (Some(field), Some(owner)) = (
            t.thread.field("messages"),
            acct.threads
                .get(&held.thread)
                .map(|thread| thread.record.clone()),
        ) {
            writes.push(OriginWrite::Remove {
                owner,
                field: field.to_owned(),
                item: held.record,
            });
        }
    }
    for key in emptied {
        if let Some(thread) = acct.threads.remove(&key) {
            writes.push(OriginWrite::Remove {
                owner: acct.record.clone(),
                field: threads_field.to_owned(),
                item: thread.record,
            });
        }
    }
    if let Some(more) = changes.more
        && let Some(record) = acct.boxes.get(&changes.mailbox)
        && t.mailbox.field("more").is_some()
        && read_bool(host, record, &t.mailbox, "more") != more
    {
        let mut fields = Vec::new();
        put(&t.mailbox, &mut fields, "more", Value::Bool(more));
        writes.push(OriginWrite::Set {
            target: record.clone(),
            fields,
        });
    }
    change.write(writes)?;
    Ok(())
}

/// The conversations a server's changes start, each a record in its account, in `change`.
fn take_in_threads(
    change: &mut OriginChange<'_>,
    t: &Types,
    acct: &mut Acct,
    threads_field: &str,
    changes: &Changes,
) -> Result<(), RuntimeError> {
    let mut new_threads: Vec<String> = Vec::new();
    let mut writes = Vec::new();
    for m in &changes.messages {
        if acct.messages.contains_key(&m.key)
            || acct.threads.contains_key(&m.thread)
            || new_threads.contains(&m.thread)
        {
            continue;
        }
        let mut fields = Vec::new();
        put(&t.thread, &mut fields, "key", text(&m.thread));
        put(&t.thread, &mut fields, "account", text(&changes.account));
        put(&t.thread, &mut fields, "subject", text(&m.subject));
        writes.push(OriginWrite::Insert {
            owner: acct.record.clone(),
            field: threads_field.to_owned(),
            ty: t.thread.ty.clone(),
            fields,
        });
        new_threads.push(m.thread.clone());
    }
    let made = change.write(writes)?;
    for (key, record) in new_threads.into_iter().zip(made) {
        if let Some(record) = record {
            acct.threads.insert(
                key,
                Thr {
                    record,
                    keys: Vec::new(),
                },
            );
        }
    }
    Ok(())
}

fn people_write(t: &Types, record: &ResourceRef, p: &People) -> OriginWrite {
    let mut fields = Vec::new();
    put(&t.message, &mut fields, "unread", Value::Bool(p.unread));
    put(&t.message, &mut fields, "flagged", Value::Bool(p.flagged));
    put(&t.message, &mut fields, "mailbox", text(&p.mailbox));
    OriginWrite::Set {
        target: record.clone(),
        fields,
    }
}

fn message_fields(ty: &OriginType, m: &ImapMessage) -> Vec<(String, Value)> {
    let mut f = Vec::new();
    put(ty, &mut f, "key", text(&m.key));
    put(ty, &mut f, "subject", text(&m.subject));
    put(ty, &mut f, "from", text(&m.from));
    put(ty, &mut f, "from_name", text(&m.from_name));
    put(ty, &mut f, "to", text(&m.to));
    put(ty, &mut f, "cc", text(&m.cc));
    put(
        ty,
        &mut f,
        "received",
        text(&tilolang_tilo::clock::iso_utc(m.received)),
    );
    put(ty, &mut f, "snippet", text(&snippet_of(&m.body)));
    put(ty, &mut f, "body", text(&m.body));
    put(ty, &mut f, "message_id", text(&m.message_id));
    put(ty, &mut f, "references", text(&m.references));
    put(ty, &mut f, "html", text(&m.html));
    put(ty, &mut f, "attachments", files(&m.attachments));
    put(ty, &mut f, "unread", Value::Bool(m.unread));
    put(ty, &mut f, "flagged", Value::Bool(m.flagged));
    put(ty, &mut f, "mailbox", text(&m.mailbox));
    f
}

/// The files a message carries as the package's `File`s: what each is called, its media type, its
/// size and the reference its bytes are kept under, empty for one not on this device.
fn files(parts: &[Part]) -> Value {
    Value::List(
        parts
            .iter()
            .map(|p| {
                Value::file(tilolang_tilo::runtime::FileValue::new(
                    p.name.as_str(),
                    p.media.as_str(),
                    i64::try_from(p.size).unwrap_or(i64::MAX),
                    p.content.as_str(),
                ))
            })
            .collect(),
    )
}

/// The files a send takes along, as the package hands them (`d.attachments`, each a `File` as
/// it is stored): what each is called, its media type, its size and its reference.
/// The message an `outside` payload carries: `(account, from, to, cc, bcc, subject, body, the
/// Message-ID it answers, the References it continues, the calendar invitation[, files, whether
/// it goes as plain text])`, what `smtp.send` and `imap.save_draft` take. A draft kept on the
/// server names no files, so it says plain text where the files would stand. The formatted
/// alternative is written from the words, as every mail keeps one beside them, unless the message
/// asks for plain text.
fn outgoing(payload: &Json) -> Outgoing {
    let field = |i: usize| -> String {
        payload
            .get(i)
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let body = field(6);
    // A message written as plain text goes as its words alone: no formatted alternative is
    // written beside them, as a person writing plain words asks. A page hands a flag as `true`
    // or as one, and either says so.
    let plain_flag = |flag: Option<&Json>| {
        flag.is_some_and(|flag| match flag {
            Json::Bool(on) => *on,
            Json::Number(number) => number.as_i64().is_some_and(|on| on != 0),
            _ => false,
        })
    };
    // A send hands its files after the invitation, as it always has, and says whether it goes
    // as plain text after them; a draft kept in the server's Drafts names no files and says it
    // where the files would stand. A package that names neither is a message as it was written,
    // and the place files have always stood still holds them.
    let (files, plain) = match payload.get(10) {
        Some(files @ Json::Array(_)) => (Some(files), plain_flag(payload.get(11))),
        other => (None, plain_flag(other)),
    };
    Outgoing {
        from: field(1),
        to: field(2),
        cc: field(3),
        bcc: field(4),
        subject: field(5),
        html_body: if plain {
            String::new()
        } else {
            crate::html::of_markdown(&body)
        },
        body,
        in_reply_to: field(7),
        references: field(8),
        calendar_ics: field(9),
        files: parts_of(files),
    }
}

fn parts_of(files: Option<&Json>) -> Vec<Part> {
    let Some(files) = files.and_then(Json::as_array) else {
        return Vec::new();
    };
    files
        .iter()
        .filter_map(|item| {
            let file = item.get("file").unwrap_or(item);
            let said = |key: &str| file.get(key).and_then(Json::as_str).map(str::to_owned);
            Some(Part {
                name: said("name")?,
                media: said("media").unwrap_or_default(),
                size: file.get("size").and_then(Json::as_u64).unwrap_or_default(),
                content: said("hash")?,
                inline_id: String::new(),
            })
        })
        .collect()
}

/// What each touched conversation says of its messages: its newest, who wrote, how many,
/// whether one is unread or flagged and which mailboxes they are in; and each mailbox's counts.
fn summarize(host: &Host, t: &Types, acct: &Acct, threads: &BTreeSet<String>) -> Vec<OriginWrite> {
    let mut writes = Vec::new();
    for key in threads {
        let Some(thread) = acct.threads.get(key) else {
            continue;
        };
        let mut msgs: Vec<&Msg> = thread
            .keys
            .iter()
            .filter_map(|k| acct.messages.get(k))
            .collect();
        msgs.sort_by_key(|m| m.received);
        let Some(&newest) = msgs.last() else {
            continue;
        };
        let mut senders: Vec<&str> = Vec::new();
        for m in msgs.iter().rev() {
            if !senders.contains(&m.from_name.as_str()) {
                senders.push(&m.from_name);
            }
        }
        let boxes: BTreeSet<&str> = msgs.iter().map(|m| m.confirmed.mailbox.as_str()).collect();
        let mut fields = Vec::new();
        put(
            &t.thread,
            &mut fields,
            "latest",
            text(&tilolang_tilo::clock::iso_utc(newest.received)),
        );
        put(&t.thread, &mut fields, "snippet", text(&newest.snippet));
        put(&t.thread, &mut fields, "senders", text(&senders.join(", ")));
        put(
            &t.thread,
            &mut fields,
            "count",
            Value::Int(i64::try_from(msgs.len()).unwrap_or(i64::MAX)),
        );
        put(
            &t.thread,
            &mut fields,
            "unread",
            Value::Bool(msgs.iter().any(|m| m.confirmed.unread)),
        );
        put(
            &t.thread,
            &mut fields,
            "flagged",
            Value::Bool(msgs.iter().any(|m| m.confirmed.flagged)),
        );
        put(
            &t.thread,
            &mut fields,
            "boxes",
            Value::List(boxes.iter().map(|b| text(b)).collect()),
        );
        writes.push(OriginWrite::Set {
            target: thread.record.clone(),
            fields,
        });
    }
    // The mailboxes' counts.
    let mut unread: BTreeMap<&str, i64> = BTreeMap::new();
    let mut total: BTreeMap<&str, i64> = BTreeMap::new();
    for m in acct.messages.values() {
        let n = total.entry(m.confirmed.mailbox.as_str()).or_default();
        *n = n.saturating_add(1);
        if m.confirmed.unread {
            let u = unread.entry(m.confirmed.mailbox.as_str()).or_default();
            *u = u.saturating_add(1);
        }
    }
    for (key, record) in &acct.boxes {
        let u = unread.get(key.as_str()).copied().unwrap_or(0);
        let n = total.get(key.as_str()).copied().unwrap_or(0);
        let have_u = match read(host, record, &t.mailbox, "unread") {
            Some(Value::Int(i)) => i,
            _ => -1,
        };
        let have_n = match read(host, record, &t.mailbox, "total") {
            Some(Value::Int(i)) => i,
            _ => -1,
        };
        if have_u != u || have_n != n {
            let mut fields = Vec::new();
            put(&t.mailbox, &mut fields, "unread", Value::Int(u));
            put(&t.mailbox, &mut fields, "total", Value::Int(n));
            writes.push(OriginWrite::Set {
                target: record.clone(),
                fields,
            });
        }
    }
    writes
}

/// Seconds since the epoch of an ISO time `YYYY-MM-DDTHH:MM:SSZ`; 0 for anything else, which
/// is said: the record holds a time the origin did not write.
fn seconds_of(iso: &str) -> u64 {
    match iso.parse::<jiff::Timestamp>() {
        // Before the epoch is the epoch.
        Ok(at) => u64::try_from(at.as_second()).unwrap_or(0),
        Err(error) => {
            tracing::warn!(iso, %error, "a message's received time is not a time");
            0
        }
    }
}

impl Origin for ImapOrigin {
    fn name(&self) -> &'static str {
        "imap"
    }

    fn serves(&self, capability: &str) -> bool {
        matches!(
            capability,
            "smtp.send"
                | "imap.check"
                | "imap.older"
                | "imap.search"
                | "imap.save_draft"
                | "imap.purge"
        )
    }

    /// A step the workspace would not take is not a reason to poll: it is taken again with the
    /// next poll something else asks for (the server's next answer, the person checking now, a
    /// change in the workspace), never on every frame while the workspace refuses it.
    fn due(&self) -> bool {
        self.state.is_none()
            || self.accounts_waiting
            || self.woken.load(Ordering::Acquire)
            || self.reconnected.load(Ordering::Acquire)
            || !self.due.is_empty()
            || !self.changed.borrow().is_empty()
    }

    fn poll(&mut self, cx: &OriginCx<'_>) -> Polled {
        // What the store tells while the origin writes is its own writing (and its taking back
        // what the workspace would not take), never a change of a person's to hand on.
        let _polling = Polling::start(&self.polling);
        self.woken.store(false, Ordering::Release);
        // What waits on the store is what this poll meets: one an earlier poll met was asked
        // again here.
        self.store_unanswered = None;
        let mut polled = Polled::default();
        // The workspace, read whole or not at all: the first time, and again once a step it
        // could not take left what it wrote in memory not what the workspace holds.
        if self.state.is_none() || self.reload {
            let Some((types, _)) = types_of(cx.host, cx.app) else {
                return polled;
            };
            let root = match cx.host.root_of(cx.app) {
                Ok(root) => root,
                Err(error) => {
                    self.heard(&error);
                    return polled;
                }
            };
            // The accounts the origin knows, by their records: the workspace lists them too,
            // unless its listing is behind what it holds.
            let known = self.state.as_ref().map_or_else(BTreeMap::new, |state| {
                state
                    .accounts
                    .iter()
                    .map(|(key, acct)| (key.clone(), acct.record.clone()))
                    .collect()
            });
            let state = match Self::load(cx.host, types, root.clone(), known) {
                Ok(state) => state,
                Err(error) => {
                    // The workspace could not be read: its accounts are not known, and none of
                    // them is taken as gone. Nothing is taken into it, and the next poll (`due`)
                    // reads it again; what each account already says of itself still stands.
                    tracing::warn!(%error, "the mail accounts could not be read");
                    self.heard(&error);
                    if self.state.is_some() {
                        polled.wrote |= self.write_account_state(cx.host, &cx.now);
                    }
                    return polled;
                }
            };
            if !self.subscribed {
                let changed = Rc::clone(&self.changed);
                let polling = Rc::clone(&self.polling);
                let mut store = cx.host.store().clone();
                store.subscribe(
                    &root.doc,
                    Box::new(move |summary| {
                        if polling.get() {
                            return;
                        }
                        let mut changed = changed.borrow_mut();
                        // A person's step through history (an undo, a redo, a restore) names
                        // no fields: any message's may have moved back, and the server is told
                        // what it now says, as of any change of theirs.
                        if summary.fields.is_empty() && summary.by.is_some() {
                            changed.push(FieldKey {
                                resource: String::new(),
                                field: ANY_FIELD.to_owned(),
                            });
                        }
                        changed.extend(summary.fields.iter().cloned());
                    }),
                );
                self.subscribed = true;
            }
            // Reading the workspace writes nothing into it: a poll that only read it again
            // (after a step the workspace would not take) has nothing to hand the server, and the
            // window does not turn again for it until something wakes it.
            self.state = Some(state);
            self.reload = false;
        }
        // What people changed is handed to the servers before what the servers say is taken in:
        // an answer already on its way was read before the change was told, so taking it in
        // first would put the change back. It is handed on whatever the workspace refuses of
        // the sync, so a person's change never stays owed while a step waits.
        polled.wrote |= self.push(cx.host, &cx.now);
        // What the workspace could not take last time, before anything newer: a step waits
        // until it is written, never behind newer mail.
        polled.wrote |= self.take_again(cx.host, &cx.now);
        let events = self.take_events(cx.host, &cx.now);
        polled.wrote |= events.wrote;
        polled.settle |= events.settle;
        // The accounts as the connector says them now (one in another process says them with
        // its first answers, often with mail of them). They are made even after a step the
        // workspace could not take: what such a step leaves unknown is the accounts' mail,
        // never which accounts the workspace holds, and a server's mail of an account not made
        // yet waits for it, so it would otherwise wait for good.
        polled.wrote |= self.add_accounts(cx.host, &cx.now);
        if self.reload {
            // A step the workspace could not take leaves the state unknown: each account still
            // says what it says of itself, and the next poll reads the workspace before
            // anything else is done with it.
            polled.wrote |= self.write_account_state(cx.host, &cx.now);
            return polled;
        }
        polled.settle |= self.reconnect(cx.host);
        for (account, mailbox) in std::mem::take(&mut self.due) {
            if self.connector.changes(&account, &mailbox).is_none() {
                tracing::warn!(
                    account,
                    mailbox,
                    "the mail connector took no request for the account"
                );
            }
        }
        polled.wrote |= self.write_account_state(cx.host, &cx.now);
        polled
    }

    fn deliver(&mut self, capability: &str, payload: &Json) -> Delivery {
        let field = |i: usize| -> String {
            payload
                .get(i)
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match capability {
            "imap.check" => return self.check_now(payload.as_str().unwrap_or_default()),
            "imap.older" => {
                let (account, mailbox) = (field(0), field(1));
                let known = self
                    .state
                    .as_ref()
                    .is_some_and(|state| state.accounts.contains_key(&account));
                if !known {
                    return Delivery::Rejected(format!("no mail account {account} on this device"));
                }
                return match self.connector.older(&account, &mailbox) {
                    // The page arrives as the server's answers do, on the poll it wakes.
                    Some(_) => Delivery::Delivered,
                    None => {
                        Delivery::Rejected(format!("there is no older mail to read in {mailbox}"))
                    }
                };
            }
            "imap.search" => {
                let account = field(0);
                let text = field(1);
                if text.trim().is_empty() {
                    return Delivery::Rejected("a search says what it looks for".to_owned());
                }
                // What it finds arrives as `Event::Found`, taken in as mail of the account.
                return match self.connector.search(&account, &text) {
                    Some(_) => Delivery::Delivered,
                    None => Delivery::Rejected(format!("no mail account {account} on this device")),
                };
            }
            "imap.save_draft" => {
                let account = field(0);
                return match self.connector.save_draft(&account, outgoing(payload)) {
                    Some(_) => Delivery::Delivered,
                    None => Delivery::Rejected(format!("no mail account {account} on this device")),
                };
            }
            "imap.purge" => {
                return self.purge(payload);
            }
            "smtp.send" => {}
            _ => {
                return Delivery::Rejected(format!(
                    "the mail connector does not carry out {capability}"
                ));
            }
        }
        // A send this connector already has is answered, never handed to the server twice.
        if let Some(delivery) = self.outcome(capability, payload) {
            return delivery;
        }
        let key = payload.to_string();
        let account = field(0);
        let message = outgoing(payload);
        match self.connector.send(&account, message) {
            Ok(request) => {
                // Resolved by the connector's answer to `request` (`Accepted`, `Refused` or
                // `Unsent`, which it gives for every request, the engine stopping included):
                // the poll that takes it in settles again.
                self.pending.insert(request, Pending::Send(key.clone()));
                self.sends.insert(key, Sending::Going);
                Delivery::Pending
            }
            Err(Unmade::NoAccount) => {
                Delivery::Rejected(format!("no mail account {account} on this device"))
            }
            // The message never left: it waits to go online, as one the server was not reached
            // for does.
            Err(Unmade::EngineStopped) => Delivery::Offline("the mail engine stopped".to_owned()),
            Err(Unmade::Missing(reason)) => Delivery::Rejected(reason),
        }
    }

    fn outcome(&mut self, capability: &str, payload: &Json) -> Option<Delivery> {
        if capability != "smtp.send" {
            return None;
        }
        let key = payload.to_string();
        Some(match self.sends.get(&key)? {
            // The server has it and has not answered yet.
            Sending::Going => return None,
            Sending::Gone => {
                self.sends.remove(&key);
                Delivery::Delivered
            }
            Sending::GoneUnfiled(reason) => {
                let reason = reason.clone();
                self.sends.remove(&key);
                Delivery::DeliveredWith(reason)
            }
            Sending::Refused(reason) => {
                let reason = reason.clone();
                self.sends.remove(&key);
                Delivery::Rejected(reason)
            }
            Sending::Unsent(reason) => {
                let reason = reason.clone();
                self.sends.remove(&key);
                Delivery::Offline(reason)
            }
        })
    }
}

/// Whether `error` is a read or write the workspace's store has not answered yet: it waits for
/// the answer, never a refusal.
fn is_not_answered(error: &RuntimeError) -> bool {
    tilolang_tilo::runtime::store::not_answered(&error.to_string())
}

#[cfg(test)]
mod payload_tests {
    use super::outgoing;
    use serde_json::{Value, json};

    fn message(rest: Vec<Value>) -> Value {
        let mut fields = json!([
            "me@example.org",
            "",
            "them@example.org",
            "",
            "",
            "Subject",
            "Words."
        ]);
        fields.as_array_mut().expect("a list").extend(rest);
        fields
    }

    fn lease() -> Value {
        json!([{
            "name": "Lease 2026.pdf",
            "media": "application/pdf",
            "size": 16,
            "hash": "tilo.content:abc",
        }])
    }

    #[test]
    fn a_send_keeps_its_files_where_they_stood_and_says_plain_text_after_them() {
        // The eight fields every message has, the Message-ID it answers, its References and its
        // invitation, empty; then the files, then whether it goes as plain text.
        let sent = message(vec![json!(""), json!(""), json!(""), lease(), json!(false)]);
        let outgoing = outgoing(&sent);
        assert_eq!(outgoing.files.len(), 1, "the file goes along");
        assert!(
            outgoing.html_body.contains("Words."),
            "a formatted message keeps the alternative written from its words: {}",
            outgoing.html_body
        );
    }

    #[test]
    fn a_plain_send_keeps_its_files_and_writes_no_alternative() {
        let sent = message(vec![json!(""), json!(""), json!(""), lease(), json!(true)]);
        let outgoing = outgoing(&sent);
        assert_eq!(outgoing.files.len(), 1, "the file goes along");
        assert_eq!(outgoing.html_body, "", "plain words go alone");
    }

    #[test]
    fn an_older_send_files_still_stand_where_they_always_have() {
        // No word of plain text: the tenth place is the files, as an older package hands them.
        let sent = message(vec![json!(""), json!(""), json!(""), lease()]);
        let outgoing = outgoing(&sent);
        assert_eq!(outgoing.files.len(), 1, "the file still goes along");
        assert!(!outgoing.html_body.is_empty(), "the alternative is written");
    }

    #[test]
    fn a_kept_draft_says_plain_text_where_files_would_stand() {
        let draft = message(vec![json!(""), json!(""), json!(""), json!(true)]);
        let outgoing = outgoing(&draft);
        assert!(outgoing.files.is_empty(), "a kept draft names no files");
        assert_eq!(outgoing.html_body, "", "plain words go alone");
    }
}
