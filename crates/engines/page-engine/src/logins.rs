//! A page's logins: the engine finds the forms and reads what a person typed into one, and the
//! workspace's vault keeps the logins. A window's page asks both, so a password goes between the
//! engine and the vault and nowhere else: never into the app's actions, its records or a note.
//!
//! The site every vault call names is the one the engine says the page is at, read in the same
//! status the session asks for the page's document; the app's own word for it only starts that
//! status. So a login is handed only for the site the page is at, and the engine fills it only
//! while the page is still there.

use std::collections::HashMap;

use tilo_clock::time::{Duration, Instant};
use tilo_webview::sessions::SessionCookies;
use tilo_webview::{
    CredentialAction, CredentialReply, CredentialRequest, FillInto, PageFailure, PageNavigation,
    PageReply, PageRequest, PageResourceNote, ReleasedText, WebViewCommand, WebViewEvent,
};

use crate::{PageSession, codec};

/// The UUID of the admitted invocation the runtime stamped on a request. The window
/// hands it to the vault on each step, including the fresh listing after a save.
pub type LoginInvocation = uuid::Uuid;

/// What the app asks of its page's logins: one of the engine's own credential actions, or one the
/// vault answers.
#[derive(Debug, Clone, PartialEq)]
pub enum LoginAsk {
    /// The engine's own: find the forms, read what was typed, fill an address.
    Engine(CredentialAction),
    /// The logins the vault keeps for the page's site.
    List,
    /// Keep what the person typed into a form, the capture the engine took of it, as a new login.
    Save { capture: String },
    /// Keep it in place of the login `item` names.
    Update { capture: String, item: String },
    /// Fill the form `form` with the login `item` names.
    Fill { form: String, item: String },
    /// Fill the field `element` with the secret of the login `item` names, straight from the
    /// vault into the page: the engine writes it only while its own document is at the site the
    /// vault released it for.
    FillField { element: String, item: String },
    /// Forget the login `item` names.
    Delete { item: String },
}

impl LoginAsk {
    /// The word the app's note names the action by.
    #[must_use]
    pub fn did(&self) -> &'static str {
        match self {
            Self::Engine(action) => action.name(),
            Self::List => "list",
            Self::Save { .. } => "save",
            Self::Update { .. } => "update",
            Self::Fill { .. } => "fill",
            Self::FillField { .. } => "fill_field",
            Self::Delete { .. } => "delete",
        }
    }
}

/// One login the vault keeps for the page's site: what is safe to say of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultLogin {
    /// The item's reference (`vault.item:<id>`), which filling, replacing and forgetting name.
    pub item: String,
    pub title: String,
    pub username: String,
    /// Whether the app kept it itself, so filling it asks nobody.
    pub own: bool,
}

/// What a vault call answers, once it has: its refusal in the person's words, or what it said.
pub type Answered<T> = Box<dyn FnOnce(Result<T, String>) + Send>;

/// The workspace's vault, as a window asks it for its page's logins on the window's own
/// connection. Each call answers through `done`, from any thread, once the vault has; whoever
/// implements it wakes the window then. Every login operation is decided as whoever made the
/// running call `asked_by` names as well as the app. Profile startup is separate.
pub trait LoginVault {
    /// The logins the vault keeps for `site`.
    fn logins(&self, site: &str, asked_by: LoginInvocation, done: Answered<Vec<VaultLogin>>);
    /// Keep `password`, signing in as `username` at `site`, in place of `replacing` if given.
    fn keep(
        &self,
        site: &str,
        username: &str,
        password: ReleasedText,
        replacing: Option<&str>,
        asked_by: LoginInvocation,
        done: Answered<()>,
    );
    /// Forget the login `item` names, answering the logins that remain for `site`.
    fn forget(
        &self,
        site: &str,
        item: &str,
        asked_by: LoginInvocation,
        done: Answered<Vec<VaultLogin>>,
    );
    /// The name and password of the login `item` names, for a page at `site`, decided as
    /// whoever made the running call `asked_by` names as well as the app.
    fn fill(
        &self,
        site_and_item: (&str, &str),
        asked_by: LoginInvocation,
        done: Answered<(String, ReleasedText)>,
    );
    /// The website sign-ins the person brought from a browser of theirs, all but those `held`
    /// names (each its id and digest), each with the name the window holds it by once its
    /// profile took it. Only Browser's window is answered them.
    fn website_sign_ins(&self, held: Vec<String>, done: Answered<Vec<(String, SessionCookies)>>);
    /// The website accounts of the person's that open in a window of their own (Slack,
    /// Discord), each on a profile of its own. Only Browser's window is answered them.
    fn website_accounts(&self, done: Answered<Vec<crate::WebsiteAccount>>);
    /// Remove the person's website account `account` from the workspace, its cookies with it,
    /// answering the accounts that remain. Only Browser's window is answered it.
    fn forget_website_account(&self, account: &str, done: Answered<Vec<crate::WebsiteAccount>>);
}

/// What a vault call answered, for the session to carry on with on the window's thread.
pub(crate) enum VaultAnswer {
    /// One step of a login on the current document. Its number is never reused on navigation.
    Login(u32, LoginAnswer),
    /// The website sign-ins the person brought that the page's profile does not hold yet.
    SignIns(Result<Vec<(String, SessionCookies)>, String>),
    /// The website accounts of the person's that open in a window of their own.
    Accounts(Result<Vec<crate::WebsiteAccount>, String>),
}

pub(crate) enum LoginAnswer {
    /// The logins of a site, for the action `did`.
    Listed {
        message: &'static str,
        result: Result<Vec<VaultLogin>, String>,
    },
    /// A login kept, for the action `did`, at `site`.
    Kept {
        site: String,
        result: Result<(), String>,
    },
    /// A login handed over to fill `form` of the document `document` at `site`.
    Filled {
        form: String,
        site: String,
        document: String,
        result: Result<(String, ReleasedText), String>,
    },
    /// A login's secret handed over to fill the field `element` of a page at `site`.
    FieldReleased {
        element: String,
        site: String,
        result: Result<(String, ReleasedText), String>,
    },
}

/// What a page that has no vault to ask answers: a private window is offered no saved logins.
pub(crate) const PRIVATE: &str = "A private window is not offered your saved logins";
/// What a window that cannot reach the workspace's vault answers.
pub(crate) const NO_VAULT: &str = "This window cannot reach your workspace's vault, so it \
                                   neither offers nor keeps logins";

/// One budget for the status, the vault and the write, inside the remote call's ten seconds.
const LOGIN_WAIT: Duration = Duration::from_secs(8);
const NO_CALL: &str = "The page named no call that asked for this login.";
const PAGE_CHANGED: &str = "The page changed. Ask for its logins again.";
const CANCELLED: &str = "The login request was cancelled.";
const TIMED_OUT: &str = "The login request timed out. Try again.";

/// Every step has exactly one respondent. A reply only consumes its own step, including when
/// two status checks return out of order or a cancelled request answers after the next one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Ticket {
    Engine(u32),
    Vault(u32),
    Field(u32),
}

enum Then {
    /// The helper must identify a secure document before the action can start.
    Start(LoginAsk),
    /// The helper validated a capture, ready to hand to the vault.
    Keep(Option<String>),
    Report,
}

/// Keep the page action and the invocation that authorized it together through every step.
#[derive(Clone, Copy)]
struct Running {
    action: u32,
    asked_by: LoginInvocation,
}

struct Pending {
    did: &'static str,
    running: Option<Running>,
    /// A save has committed, but its separately authorized refresh has not answered.
    saved: bool,
    deadline: Instant,
    then: Then,
}

#[derive(Default)]
pub(crate) struct Logins {
    next: u32,
    pending: HashMap<Ticket, Pending>,
    /// A document with a requested or displayed login must clear the app's records on leaving.
    requested: bool,
    document: Option<(String, String)>,
    /// Kept separately so a navigation can discard a queued username or capture before delivery.
    pub(crate) notes: Vec<String>,
}

impl PageSession {
    /// Ask for a login on the current page. Every vault action waits for an answer so that
    /// the caller remains admitted. Engine-only operations report their result as a note.
    ///
    /// # Errors
    /// A private or visitor page cannot use logins. A vault operation requires both a
    /// connected vault and the runtime's stamp of the running invocation.
    pub fn login(
        &mut self,
        origin: &str,
        ask: LoginAsk,
        asked_by: Option<LoginInvocation>,
    ) -> Result<Option<u32>, &'static str> {
        let did = ask.did();
        if self.is_private() {
            return Err(PRIVATE);
        }
        if matches!(ask, LoginAsk::Engine(CredentialAction::Cancel)) {
            self.clear_logins(CANCELLED);
        }
        self.logins.requested = true;
        let running = if matches!(ask, LoginAsk::Engine(_)) {
            None
        } else {
            if self.vault.is_none() {
                self.login_note(did, false, NO_VAULT);
                return Err(NO_VAULT);
            }
            let Some(asked_by) = asked_by.filter(|id| !id.is_nil()) else {
                self.login_note(did, false, NO_CALL);
                return Err(NO_CALL);
            };
            self.next = self.next.wrapping_add(1);
            Some(Running {
                action: self.next,
                asked_by,
            })
        };
        let (command, then) = match ask {
            LoginAsk::Engine(command @ (CredentialAction::Status | CredentialAction::Cancel)) => {
                (command, Then::Report)
            }
            ask => (CredentialAction::Status, Then::Start(ask)),
        };
        let now = tilo_clock::now();
        let pending = Pending {
            did,
            running,
            saved: false,
            deadline: now.checked_add(LOGIN_WAIT).unwrap_or(now),
            then,
        };
        self.send_credential(origin, "", command, pending);
        Ok(running.map(|call| call.action))
    }

    /// Earliest deadline for a login if neither the engine nor the vault wakes the window.
    #[must_use]
    pub fn login_deadline(&self) -> Option<Instant> {
        self.logins
            .pending
            .values()
            .map(|login| login.deadline)
            .min()
    }

    pub(crate) fn waiting_for_login(&self, action: u32) -> bool {
        self.logins
            .pending
            .values()
            .any(|login| login.running.is_some_and(|call| call.action == action))
    }

    /// A new document cannot inherit the previous document's forms, capture or vault replies.
    pub fn reset_logins(&mut self) {
        self.clear_logins(PAGE_CHANGED);
    }

    fn clear_logins(&mut self, why: &'static str) {
        if !std::mem::take(&mut self.logins.requested) {
            return;
        }
        self.logins.document = None;
        self.logins.notes.clear();
        self.login_note("reset", true, "");
        for (ticket, pending) in std::mem::take(&mut self.logins.pending) {
            self.stop_field(ticket);
            self.answer_login(&pending, Err(PageFailure::new("cancelled", why)));
        }
    }

    /// The caller has stopped listening. Remove its continuation before any late callback
    /// can hand the page a password. A page write already sent has its own cancellation.
    pub(crate) fn cancel_login(&mut self, action: u32) -> bool {
        let Some(ticket) = self.logins.pending.iter().find_map(|(ticket, login)| {
            (login.running.is_some_and(|call| call.action == action)).then_some(*ticket)
        }) else {
            return false;
        };
        self.logins.pending.remove(&ticket);
        self.stop_field(ticket);
        true
    }

    fn stop_field(&mut self, ticket: Ticket) {
        if let Ticket::Field(request_id) = ticket
            && self.waiting.remove(&request_id)
        {
            self.engine.send(WebViewCommand::CancelPage { request_id });
        }
    }

    pub(crate) fn poll_logins(&mut self, events: &[WebViewEvent]) {
        if !self.logins.requested {
            return;
        }
        if events.iter().any(|event| {
            matches!(
                event,
                WebViewEvent::UriChanged(_)
                    | WebViewEvent::LoadFinished
                    | WebViewEvent::LoadFinishedAt { .. }
                    | WebViewEvent::LoadFailed { .. }
                    | WebViewEvent::NavigationOutcome { .. }
                    | WebViewEvent::RendererTerminated
                    | WebViewEvent::TabClosed
                    | WebViewEvent::TabDetached
            )
        }) {
            self.reset_logins();
            return;
        }
        if !self.logins.pending.is_empty() {
            self.expire_logins(tilo_clock::now());
        }
    }

    /// Settle requests whose helper or vault never answered, even if the window only woke
    /// to serve its deadline. Return whether there is now an answer or note to deliver.
    pub fn expire_logins(&mut self, now: Instant) -> bool {
        let expired: Vec<_> = self
            .logins
            .pending
            .extract_if(|_, login| login.deadline <= now)
            .collect();
        let changed = !expired.is_empty();
        for (ticket, pending) in expired {
            self.stop_field(ticket);
            self.login_note(pending.did, false, TIMED_OUT);
            self.answer_login(&pending, Err(PageFailure::new("timeout", TIMED_OUT)));
        }
        changed
    }

    fn login_note(&mut self, did: &str, ok: bool, message: &str) {
        self.logins.notes.push(codec::credential_note(
            did,
            ok,
            message,
            &[],
            &[],
            None,
            None,
            false,
        ));
    }

    fn answer_login(&mut self, pending: &Pending, result: Result<(), PageFailure>) {
        if let Some(running) = pending.running {
            // A failed or interrupted refresh cannot undo a save the vault already confirmed.
            let result = if pending.saved { Ok(()) } else { result };
            // Never pass along a page result, even its record. A field write can include
            // unrelated page data that the login caller did not ask to read.
            self.answers.push((
                running.action,
                result.map(|()| PageReply {
                    url: String::new(),
                    message: match pending.did {
                        "fill" | "fill_field" => "Filled from your vault",
                        "delete" => "Forgotten",
                        _ if pending.saved => "Saved in your vault",
                        _ => "",
                    }
                    .to_owned(),
                    outline: None,
                    data: None,
                    image: None,
                    navigation: PageNavigation::None,
                    loading: false,
                    record: PageResourceNote::default(),
                }),
            ));
        }
    }

    fn refused_login(&mut self, pending: &Pending, why: &str) {
        self.login_note(pending.did, false, why);
        self.answer_login(pending, Err(PageFailure::new("refused", why)));
    }

    fn send_credential(
        &mut self,
        origin: &str,
        document: &str,
        action: CredentialAction,
        pending: Pending,
    ) {
        self.logins.next = self.logins.next.wrapping_add(1).max(1);
        let request_id = self.logins.next;
        self.logins
            .pending
            .insert(Ticket::Engine(request_id), pending);
        self.engine
            .send(WebViewCommand::Credentials(CredentialRequest {
                request_id,
                origin: origin.to_owned(),
                document: document.to_owned(),
                action,
            }));
    }

    pub(crate) fn engine_answered(&mut self, reply: &CredentialReply) {
        let ticket = Ticket::Engine(reply.request_id);
        let Some(mut pending) = self.logins.pending.remove(&ticket) else {
            return;
        };
        let expected = match &pending.then {
            Then::Start(_) => "status",
            Then::Keep(_) => "take",
            Then::Report => pending.did,
        };
        if reply.action != expected {
            self.logins.pending.insert(ticket, pending);
            return;
        }
        if reply.late {
            self.answer_login(&pending, Err(PageFailure::new("cancelled", PAGE_CHANGED)));
            return;
        }
        if !reply.success {
            self.refused_login(&pending, &reply.message);
            return;
        }
        if expected != "cancel" {
            if !reply.origin.starts_with("https://") || reply.document.is_empty() {
                self.refused_login(&pending, "Secure form access is unavailable on this page.");
                return;
            }
            let document = (reply.origin.clone(), reply.document.clone());
            if self
                .logins
                .document
                .as_ref()
                .is_some_and(|previous| previous != &document)
            {
                self.reset_logins();
                self.answer_login(&pending, Err(PageFailure::new("cancelled", PAGE_CHANGED)));
                return;
            }
            self.logins.document = Some(document);
        }
        match std::mem::replace(&mut pending.then, Then::Report) {
            Then::Start(ask) => self.go_on(pending, ask, reply),
            Then::Keep(replacing) => {
                let (Some(password), Some(username), Some(vault), Some(running)) = (
                    &reply.password,
                    &reply.username,
                    &self.vault,
                    pending.running,
                ) else {
                    self.refused_login(&pending, "The login could not be saved.");
                    return;
                };
                let site = reply.origin.clone();
                let id = reply.request_id;
                let sender = self.vault_answers.0.clone();
                self.logins.pending.insert(Ticket::Vault(id), pending);
                vault.keep(
                    &reply.origin,
                    username,
                    password.clone(),
                    replacing.as_deref(),
                    running.asked_by,
                    Box::new(move |result| {
                        let _ =
                            sender.send(VaultAnswer::Login(id, LoginAnswer::Kept { site, result }));
                    }),
                );
            }
            Then::Report => {
                self.logins.notes.push(codec::credential_note(
                    pending.did,
                    true,
                    &reply.message,
                    &reply.forms,
                    &[],
                    reply.capture.as_deref(),
                    reply.username.as_deref(),
                    false,
                ));
                self.answer_login(&pending, Ok(()));
            }
        }
    }

    /// The engine identified the document. The vault is always asked for that document's site.
    fn go_on(&mut self, mut pending: Pending, ask: LoginAsk, reply: &CredentialReply) {
        let site = &reply.origin;
        let document = &reply.document;
        let id = reply.request_id;
        let (Some(vault), Some(running)) = (self.vault.clone(), pending.running) else {
            if let LoginAsk::Engine(action) = ask {
                self.send_credential(site, document, action, pending);
            } else {
                self.refused_login(&pending, NO_VAULT);
            }
            return;
        };
        let sender = self.vault_answers.0.clone();
        match ask {
            LoginAsk::List => {
                self.logins.pending.insert(Ticket::Vault(id), pending);
                vault.logins(site, running.asked_by, listed(sender, id, ""));
            }
            LoginAsk::Delete { item } => {
                self.logins.pending.insert(Ticket::Vault(id), pending);
                vault.forget(
                    site,
                    &item,
                    running.asked_by,
                    listed(sender, id, "Forgotten"),
                );
            }
            LoginAsk::Save { capture } => {
                pending.then = Then::Keep(None);
                self.send_credential(site, document, CredentialAction::Take { capture }, pending);
            }
            LoginAsk::Update { capture, item } => {
                pending.then = Then::Keep(Some(item));
                self.send_credential(site, document, CredentialAction::Take { capture }, pending);
            }
            LoginAsk::Fill { form, item } => {
                let (origin, document) = (site.clone(), document.clone());
                self.logins.pending.insert(Ticket::Vault(id), pending);
                vault.fill(
                    (site, &item),
                    running.asked_by,
                    Box::new(move |result| {
                        let _ = sender.send(VaultAnswer::Login(
                            id,
                            LoginAnswer::Filled {
                                form,
                                site: origin,
                                document,
                                result,
                            },
                        ));
                    }),
                );
            }
            LoginAsk::FillField { element, item } => {
                let origin = site.clone();
                self.logins.pending.insert(Ticket::Vault(id), pending);
                vault.fill(
                    (site, &item),
                    running.asked_by,
                    Box::new(move |result| {
                        let _ = sender.send(VaultAnswer::Login(
                            id,
                            LoginAnswer::FieldReleased {
                                element,
                                site: origin,
                                result,
                            },
                        ));
                    }),
                );
            }
            LoginAsk::Engine(action) => self.send_credential(site, document, action, pending),
        }
    }

    pub(crate) fn login_answered(&mut self, id: u32, answer: LoginAnswer) {
        let Some(mut pending) = self.logins.pending.remove(&Ticket::Vault(id)) else {
            return;
        };
        match answer {
            LoginAnswer::Listed { message, result } => match result {
                Ok(logins) => {
                    self.logins.notes.push(codec::credential_note(
                        pending.did,
                        true,
                        message,
                        &[],
                        &logins,
                        None,
                        None,
                        false,
                    ));
                    self.answer_login(&pending, Ok(()));
                }
                Err(why) => self.refused_login(&pending, &why),
            },
            LoginAnswer::Kept { site, result } => match result {
                Ok(()) => {
                    self.login_note(pending.did, true, "Saved in your vault");
                    pending.saved = true;
                    if let (Some(vault), Some(running)) = (&self.vault, pending.running) {
                        pending.did = "list";
                        self.logins.pending.insert(Ticket::Vault(id), pending);
                        vault.logins(
                            &site,
                            running.asked_by,
                            listed(self.vault_answers.0.clone(), id, ""),
                        );
                    } else {
                        self.answer_login(&pending, Ok(()));
                    }
                }
                Err(why) => self.refused_login(&pending, &why),
            },
            LoginAnswer::Filled {
                form,
                site,
                document,
                result,
            } => match result {
                Ok((username, password)) => self.send_credential(
                    &site,
                    &document,
                    CredentialAction::Fill {
                        form,
                        username,
                        password,
                    },
                    pending,
                ),
                Err(why) => self.refused_login(&pending, &why),
            },
            LoginAnswer::FieldReleased {
                element,
                site,
                result,
            } => match result {
                Ok((_, secret)) => {
                    // The element names one document. The engine also checks the released
                    // origin and the field's type in the step that writes it.
                    let field = self.ask(
                        None,
                        PageRequest::FillReleased {
                            element,
                            text: secret,
                            at: site,
                            into: FillInto::Password,
                        },
                    );
                    self.logins.pending.insert(Ticket::Field(field), pending);
                }
                Err(why) => self.refused_login(&pending, &why),
            },
        }
    }

    pub(crate) fn field_answered(
        &mut self,
        id: u32,
        result: &Result<PageReply, PageFailure>,
    ) -> bool {
        let Some(pending) = self.logins.pending.remove(&Ticket::Field(id)) else {
            return false;
        };
        self.waiting.remove(&id);
        match result {
            Ok(_) => {
                self.login_note(pending.did, true, "Filled from your vault");
                self.answer_login(&pending, Ok(()));
            }
            Err(why) => self.refused_login(&pending, &why.message),
        }
        true
    }
}

fn listed(
    sender: std::sync::mpsc::Sender<VaultAnswer>,
    id: u32,
    message: &'static str,
) -> Answered<Vec<VaultLogin>> {
    Box::new(move |result| {
        let _ = sender.send(VaultAnswer::Login(
            id,
            LoginAnswer::Listed { message, result },
        ));
    })
}
