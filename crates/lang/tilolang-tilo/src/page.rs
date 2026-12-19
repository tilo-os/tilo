//! The page a window shows: `page.call` carried to the window that draws it, and answered there.
//!
//! The engine belongs to the window, and the app's actions run here: a page call is one message
//! to the window and one answer back, on the same connection the view travels on. A call waits
//! for its own answer, and whatever the person did meanwhile is kept in the order it came and
//! taken as the instance's next turn sees it.
//!
//! A call that answers a sign-in the person approved names no credentials of its own
//! (`"typed": true`): what the person typed is filled in here, from the approve the call was
//! delivered with, on its way to the window. It never becomes a value of the run, so its journal,
//! the action's record and history never keep it.
//!
//! A call an action makes of another app's action names a secret the same way, by where it is
//! rather than what it is ([`fill_secrets`]): `{"$typed": n}`, the nth thing the person typed on
//! the card for the call being run, or `{"$held": "<token>"}`, one the host read for the app from
//! what the person chose (a file they import) and holds under a token ([`hold`]). A call that
//! says `"$hold": true` has the text of its answer held the same way ([`keep_answer`]), so the
//! secret it answers reaches only what the host does with it next. One that says `"$show": true`
//! has it kept for the window instead: a view that leaves a capture out (`protect capture`) shows
//! it in the token's place ([`shown_in`]), for [`SHOWN_SECS`] at most, and every other view, the
//! run's journal and history read only the token.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use tilo_actions::{ActionInvoker, ActionKind, Actor, InvocationId};
use tilo_render_protocol::patch::{self as ui, PageAccess, PageInvoker, ToApp, ToUi, Transport};

thread_local! {
    /// The person's approve of the call being run on this thread, while it runs: what a sign-in
    /// it answers is filled from.
    static APPROVED: RefCell<Option<tilo_actions::remote::asked::Approval>> =
        const { RefCell::new(None) };
    /// Only the delivery that supplied the certificate may say where an actor ran.
    static DELIVERY: RefCell<Option<Delivery>> =
        const { RefCell::new(None) };
    /// Whether the call being run on this thread is one the person made with a press the host
    /// attested, while it runs.
    static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether the call being run on this thread is one nobody admitted: no dispatch asked for
    /// it and no press of the person's proves it, so it is decided as its caller's.
    static UNADMITTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The secrets the host holds for the app's code, each under its token, until a call or an
    /// engine takes it: each is taken once.
    static HELD: RefCell<std::collections::HashMap<String, String>> =
        RefCell::new(std::collections::HashMap::new());
    /// The calls whose answers are kept as they arrive, by the id each went out under, with how.
    static HOLDING: RefCell<std::collections::HashMap<String, Keep>> =
        RefCell::new(std::collections::HashMap::new());
    /// The secrets a view that leaves a capture out shows, each under its token, with the second
    /// it lapses at.
    static SHOWN: RefCell<std::collections::HashMap<String, (String, i64)>> =
        RefCell::new(std::collections::HashMap::new());
}

/// How long a secret answered for the window shows, in seconds: then it is hidden again.
pub const SHOWN_SECS: i64 = 30;

/// What stands in a protected view for a secret no longer shown.
const HIDDEN: &str = "••••••••••••";

/// How a call's answer is kept as it arrives ([`fill_secrets`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// As it is: it holds no secret.
    AsIs,
    /// Held for the host ([`hold`]), its code reading tokens.
    Held,
    /// Kept for a view that leaves a capture out ([`shown_in`]), its code reading tokens.
    Shown,
}

/// The most secrets the host holds for one app at once: a file of logins brought in at once.
const MOST_HELD: usize = 100_000;

/// Hold `secret` for the app's code, answering the token its code names it by
/// (`{"$held": "<token>"}`).
///
/// # Errors
/// The host holds as many as it holds for one app.
pub fn hold(secret: String) -> Result<String, String> {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held.len() >= MOST_HELD {
            return Err("too many secrets are waiting to be used".to_owned());
        }
        let token = format!("held:{}", uuid::Uuid::new_v4().simple());
        held.insert(token.clone(), secret);
        Ok(token)
    })
}

/// Take the secret held under `token`: it is held no longer.
#[must_use]
pub fn take_held(token: &str) -> Option<String> {
    HELD.with(|held| held.borrow_mut().remove(token))
}

/// Fill in the secrets `value` names, wherever it names one: `{"$typed": n}` with the nth thing
/// the person typed for the call being run, `{"$held": token}` with what the host holds under
/// it. A top-level `"$hold": true` or `"$show": true` is taken out, and answers how the call's
/// answer is kept ([`keep_answer`]).
///
/// # Errors
/// A secret named that is not there to fill: nothing typed in that place, or no such token.
pub fn fill_secrets(value: &mut serde_json::Value) -> Result<Keep, String> {
    let mut keep = kept_as(value)?;
    // A call by address through the action registry carries the arguments of the action it
    // calls as its own `arguments`.
    if keep == Keep::AsIs
        && let Some(called) = value.get_mut("arguments")
    {
        keep = kept_as(called)?;
    }
    filled_in(value)?;
    Ok(keep)
}

/// How the answer to a call with the arguments `value` is kept, taking out what says so.
fn kept_as(value: &mut serde_json::Value) -> Result<Keep, String> {
    let serde_json::Value::Object(fields) = value else {
        return Ok(Keep::AsIs);
    };
    let yes = Some(serde_json::Value::Bool(true));
    let holds = fields.remove("$hold") == yes;
    let shows = fields.remove("$show") == yes;
    match (holds, shows) {
        (true, true) => Err("a call's answer is held or shown, not both".to_owned()),
        (true, false) => Ok(Keep::Held),
        (false, true) => Ok(Keep::Shown),
        (false, false) => Ok(Keep::AsIs),
    }
}

fn filled_in(value: &mut serde_json::Value) -> Result<(), String> {
    match value {
        serde_json::Value::Object(fields) if fields.len() == 1 => {
            if let Some(place) = fields.get("$typed").and_then(serde_json::Value::as_u64) {
                let typed = with_typed(|typed| {
                    usize::try_from(place)
                        .ok()
                        .and_then(|place| typed.get(place))
                        .map(|typed| (*typed).to_owned())
                })
                .ok_or("Nothing was typed on the card for it")?;
                *value = serde_json::Value::String(typed);
            } else if let Some(token) = fields.get("$held").and_then(serde_json::Value::as_str) {
                let held = take_held(token).ok_or("What was read for it is no longer here")?;
                *value = serde_json::Value::String(held);
            } else {
                for field in fields.values_mut() {
                    filled_in(field)?;
                }
            }
        }
        serde_json::Value::Object(fields) => {
            for field in fields.values_mut() {
                filled_in(field)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                filled_in(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Keep the answer of the call that went out as `call` as `keep` says, as it arrives
/// ([`keep_answer`]).
pub fn keeping(call: &str, keep: Keep) {
    if keep != Keep::AsIs {
        HOLDING.with(|holding| holding.borrow_mut().insert(call.to_owned(), keep));
    }
}

/// `answer`, the answer of the call that went out as `call` and arrived at `now` (seconds since
/// the epoch), with each text in what it answered kept as that call asked ([`keeping`]) and
/// named by its token: held for the host ([`hold`]), or shown in a protected view until
/// [`SHOWN_SECS`] pass ([`shown_in`]). The code that made it reads only tokens.
pub fn keep_answer(call: &str, answer: &mut serde_json::Value, now: i64) {
    let Some(keep) = HOLDING.with(|holding| holding.borrow_mut().remove(call)) else {
        return;
    };
    // An action's output (`{value, resources}`); through the action registry, its value is the
    // invocation record, whose `output` is what the action answered.
    let Some(value) = answer.get_mut("value") else {
        return;
    };
    let answered = match value.get_mut("output") {
        Some(output) => output,
        None => value,
    };
    kept_texts(answered, &|text| match keep {
        Keep::Held => hold(text).ok(),
        Keep::Shown => Some(show(text, now.saturating_add(SHOWN_SECS))),
        Keep::AsIs => Some(text),
    });
}

fn kept_texts(value: &mut serde_json::Value, keep: &dyn Fn(String) -> Option<String>) {
    match value {
        serde_json::Value::String(text) => {
            // Nothing kept is nothing answered.
            *text = keep(std::mem::take(text)).unwrap_or_default();
        }
        serde_json::Value::Object(fields) => fields.values_mut().for_each(|v| kept_texts(v, keep)),
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| kept_texts(v, keep)),
        _ => {}
    }
}

/// Keep `secret` for a protected view until `until`, answering the token the view shows it by.
fn show(secret: String, until: i64) -> String {
    let token = format!("shown:{}", uuid::Uuid::new_v4().simple());
    SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        if shown.len() < MOST_HELD {
            shown.insert(token.clone(), (secret, until));
        }
    });
    token
}

/// Forget each secret shown whose time is up at `now`, answering whether one was: the windows
/// showing it are drawn again, hiding it.
pub fn lapse_shown(now: i64) -> bool {
    SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        let before = shown.len();
        shown.retain(|_, (_, until)| *until > now);
        shown.len() != before
    })
}

/// The second the first secret shown lapses at, if one is shown.
#[must_use]
pub fn next_lapse() -> Option<i64> {
    SHOWN.with(|shown| shown.borrow().values().map(|(_, until)| *until).min())
}

/// `tree`, the tree of a view that leaves a capture out, with each secret it names by its
/// token in the token's place, and each one no longer shown hidden: the one place a secret
/// answered for the window ([`Keep::Shown`]) is read.
pub fn shown_in(tree: &mut tilo_render_protocol::patch::Node) {
    for value in tree.props.values_mut() {
        if let tilo_render_protocol::patch::Value::Text(text) = value
            && text.starts_with("shown:")
        {
            *text = SHOWN
                .with(|shown| {
                    shown
                        .borrow()
                        .get(text.as_str())
                        .map(|(secret, _)| secret.clone())
                })
                .unwrap_or_else(|| HIDDEN.to_owned());
        }
    }
    tree.children.iter_mut().for_each(shown_in);
}

/// Run `run` as the call the person approved with `approval`: a page call it makes that answers
/// a sign-in with what they typed (`"typed": true`) is filled from it. `pressed` where they made
/// it themselves with a press the host attested (a palette's row, a menu's item, a shortcut's
/// key): what its own code calls runs as their act. Nothing of it outlives `run`.
pub fn answering<R>(
    (approval, pressed): (Option<tilo_actions::remote::asked::Approval>, bool),
    run: impl FnOnce() -> R,
) -> R {
    let before = APPROVED.with(|slot| slot.replace(approval));
    let was_pressed = PRESSED.with(|slot| slot.replace(pressed));
    let ran = run();
    APPROVED.with(|slot| slot.replace(before));
    PRESSED.with(|slot| slot.set(was_pressed));
    ran
}

/// A system question, the action the host raises for it, and the page command
/// that answers it. A website's own alert or dialog is an ordinary page operation.
const QUESTIONS: &[(&str, &str, &str)] = &[
    ("permission", "allow_permission", "answer_permission"),
    ("download", "save_download", "answer_download"),
    ("extension", "allow_extension_access", "answer_extension"),
    ("sign_in", "sign_in", "answer_sign_in"),
    ("departure", "let_leave", "answer_held_request"),
];

/// The action and the reply operation of the system question `kind`.
#[must_use]
pub fn prompt_action(kind: &str) -> Option<(&'static str, &'static str)> {
    QUESTIONS
        .iter()
        .find_map(|&(name, action, op)| (name == kind).then_some((action, op)))
}

/// Kept in the host for just the invocation the broker delivered. The app's JSON
/// cannot provide this authority, and nothing claiming approval crosses to the UI.
struct Delivery {
    invocation: InvocationId,
    by: PageInvoker,
    prompt: Option<Prompt>,
}

struct Prompt {
    operation: &'static str,
    id: u32,
    asker: Option<String>,
}

impl Prompt {
    /// The broker drops approvals a caller supplied. It sets the delivery's approval
    /// only when the dispatch readmits the action from the person's own asked record.
    fn of(action: &str, argument: &str) -> Option<Self> {
        let (_, _, operation) = *QUESTIONS.iter().find(|(_, named, _)| *named == action)?;
        let arguments = serde_json::from_str::<serde_json::Value>(argument).ok()?;
        let id = u32::try_from(arguments.get("id")?.as_u64()?).ok()?;
        let asker = if operation == "answer_sign_in" {
            Some(arguments.get("asker")?.as_str()?.to_owned())
        } else {
            None
        };
        Some(Self {
            operation,
            id,
            asker,
        })
    }

    fn matches(
        &self,
        op: &str,
        fields: &serde_json::Map<String, serde_json::Value>,
        typed: bool,
    ) -> bool {
        self.operation == op
            && fields.get("ask_id").and_then(serde_json::Value::as_u64) == Some(self.id.into())
            && match &self.asker {
                Some(asker) => {
                    typed
                        && fields.get("asker").and_then(serde_json::Value::as_str)
                            == Some(asker.as_str())
                        && !fields.contains_key("username")
                        && !fields.contains_key("password")
                }
                None => fields.get("allow") == Some(&serde_json::Value::Bool(true)),
            }
    }
}

/// Run one broker delivery. A device is provenance, never the actor whose grants
/// or vault are used. Bind it to both the delivery and its authenticated actor.
pub fn answering_for<R>(
    invocation: InvocationId,
    invoker: &ActionInvoker,
    local_owner: bool,
    admitted: ActionKind,
    answer: (Option<tilo_actions::remote::asked::Approval>, bool),
    page_action: Option<(&str, &str)>,
    run: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<Delivery>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DELIVERY.set(self.0.take());
        }
    }
    let by = PageInvoker {
        actor: invoker.acting.by.clone(),
        access: match admitted {
            ActionKind::Read => PageAccess::Inspect,
            ActionKind::Undoable | ActionKind::Outside => PageAccess::Operate,
        },
        local_owner,
        device: invoker
            .device
            .as_ref()
            .map(|device| (device.id.clone(), device.name.clone())),
    };
    let prompt = answer
        .0
        .as_ref()
        .and(page_action)
        .and_then(|(verb, args)| Prompt::of(verb, args));
    let _restore = Restore(DELIVERY.replace(Some(Delivery {
        invocation,
        by,
        prompt,
    })));
    answering(answer, run)
}

/// The provenance of the current run alone. Reusing the same actor on a
/// later call does not reuse its predecessor's device or ownership.
fn delivery(actor: &Actor, serving: Option<&str>) -> Option<PageInvoker> {
    let invocation = serving?.parse::<InvocationId>().ok()?;
    DELIVERY.with_borrow(|current| {
        let held = current.as_ref()?;
        (held.invocation == invocation && held.by.actor == *actor).then(|| held.by.clone())
    })
}

/// Whether this delivery was made by the local person. The plan checks that
/// the person is its viewer. A real press can run without any broker delivery.
pub(crate) fn local_owner(actor: &Actor, serving: Option<&str>) -> bool {
    !is_unadmitted()
        && actor.person_id().is_some_and(|person| !person.is_empty())
        && (delivery(actor, serving).is_some_and(|by| by.local_owner && by.device.is_none())
            || (pressed() && DELIVERY.with_borrow(Option::is_none)))
}

/// Run `run` as a call nobody admitted: one no press of the person's proves, on a window whose
/// calls reach no dispatch to ask them first (a window with no workspace). The call is decided
/// as its caller's, so what asks waits for the person's yes rather than running as theirs.
pub fn unadmitted<R>(run: impl FnOnce() -> R) -> R {
    let was = UNADMITTED.with(|slot| slot.replace(true));
    let ran = answering((None, false), run);
    UNADMITTED.with(|slot| slot.set(was));
    ran
}

/// How the call this thread runs was admitted, as [`answering`] and [`unadmitted`] set it. A host
/// that takes the call up again later (a run rolled back because it read what the store had not
/// answered yet) runs it again within this, so the run is the same act and is decided as it was:
/// a press stays the person's press, and a call nobody admitted stays unadmitted.
#[derive(Clone, Debug)]
pub struct Admitted {
    approval: Option<tilo_actions::remote::asked::Approval>,
    pressed: bool,
    unadmitted: bool,
}

impl Admitted {
    /// How the call this thread runs now was admitted.
    #[must_use]
    pub fn now() -> Self {
        Self {
            approval: APPROVED.with(|slot| slot.borrow().clone()),
            pressed: pressed(),
            unadmitted: is_unadmitted(),
        }
    }

    /// Whether the call ran on the person's yes: their press or their approve.
    #[must_use]
    pub fn is_a_yes(&self) -> bool {
        self.pressed || self.approval.is_some()
    }

    /// Run `run` as the call was admitted.
    pub fn again<R>(&self, run: impl FnOnce() -> R) -> R {
        let before = APPROVED.with(|slot| slot.replace(self.approval.clone()));
        let was_pressed = PRESSED.with(|slot| slot.replace(self.pressed));
        let was_unadmitted = UNADMITTED.with(|slot| slot.replace(self.unadmitted));
        let ran = run();
        APPROVED.with(|slot| slot.replace(before));
        PRESSED.with(|slot| slot.set(was_pressed));
        UNADMITTED.with(|slot| slot.set(was_unadmitted));
        ran
    }
}

/// Whether this thread runs a call nobody admitted ([`unadmitted`]).
#[must_use]
pub fn is_unadmitted() -> bool {
    UNADMITTED.with(std::cell::Cell::get)
}

/// Whether this thread runs a call the person made with a press the host attested
/// ([`answering`]): what only their own act changes, as the apps the shell lists.
pub fn pressed() -> bool {
    PRESSED.with(std::cell::Cell::get)
}

/// Whether this thread runs a call the person approved on the system's confirm
/// ([`answering`]).
pub(crate) fn approved() -> bool {
    APPROVED.with(|slot| slot.borrow().is_some())
}

/// Hand `take` what the person typed on the system's card for the call they approved and this
/// thread runs, one entry per take in order: what a host passes straight to where it goes (a
/// page's sign-in, the workspace's vault), so it never becomes a value of the run. Nothing
/// outside such a call.
pub fn with_typed<R>(take: impl FnOnce(&[&str]) -> R) -> R {
    APPROVED.with(|slot| {
        let held = slot.borrow();
        let typed: Vec<&str> = held
            .as_ref()
            .map(|approval| approval.typed.iter().map(|typed| typed.as_str()).collect())
            .unwrap_or_default();
        take(&typed)
    })
}

/// The field of a login request naming the running call that asked for it
/// (`tilo_page_engine::codec::ASKED_BY`).
const ASKED_BY: &str = "on_behalf_of";

/// Exactly the negative answers a window sends when its prompt was
/// declined or withdrawn. A sign-in refusal has no credentials.
pub(crate) fn declines_prompt(request: &str) -> bool {
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(request) else {
        return false;
    };
    if fields.len() != 3 || !fields.get("ask_id").is_some_and(serde_json::Value::is_u64) {
        return false;
    }
    match fields.get("op").and_then(serde_json::Value::as_str) {
        Some(
            "answer_permission" | "answer_download" | "answer_held_request" | "answer_extension",
        ) => fields.get("allow") == Some(&serde_json::Value::Bool(false)),
        Some("answer_sign_in") => fields
            .get("asker")
            .is_some_and(serde_json::Value::is_string),
        _ => false,
    }
}

/// `request` as the window is asked it.
///
/// - What the person typed is filled in where it asks for it (`"typed": true`): the first take
///   is the user name, the second the password. Without an approve that typed both, it names no
///   credentials, which turns the sign-in down.
/// - A login request names `serving`, the invocation this thread serves, as the call that asked
///   for it, in place of anything the app's code wrote there: the vault decides a fill as
///   whoever made that call, so an app's code never names who asked.
fn stamped(
    request: &str,
    serving: Option<String>,
    local_owner: bool,
) -> Result<(std::borrow::Cow<'_, str>, bool, bool), String> {
    let Ok(serde_json::Value::Object(mut fields)) = serde_json::from_str(request) else {
        return Ok((request.into(), false, false));
    };
    // A request can contain arbitrary JSON, but no attribution. The window
    // takes that solely from the typed delivery alongside the request.
    let before = fields.len();
    for key in [
        "actor",
        "invoker",
        "local_owner",
        "device",
        "device_name",
        "access",
    ] {
        fields.remove(key);
    }
    let changed = fields.len() != before;
    let typed = fields.remove("typed") == Some(serde_json::Value::Bool(true));
    let op = fields
        .get("op")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    // Check the actual operation, including calls nested inside an action. An
    // agent may neither grant nor dismiss a decision waiting for the person.
    // Only an approved named action on this page can answer its exact prompt,
    // once. An approval of a raw page call cannot stand in for that action.
    let decision =
        op == "dismiss_permission" || QUESTIONS.iter().any(|(_, _, command)| *command == op);
    let authorized = decision
        && !is_unadmitted()
        && approved()
        && DELIVERY.with_borrow_mut(|current| {
            let Some(delivery) = current.as_mut() else {
                return false;
            };
            if !delivery
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.matches(op, &fields, typed))
            {
                return false;
            }
            delivery.prompt = None;
            true
        });
    if decision && !local_owner && !authorized {
        return Err("This question needs the person's answer".to_owned());
    }
    let private = op == "private";
    let login = op == "credential";
    if !typed && !login && !changed && !authorized {
        return Ok((request.into(), private, false));
    }
    if typed && authorized && op == "answer_sign_in" {
        APPROVED.with(|slot| {
            if let Some(approval) = slot.borrow().as_ref()
                && let [user, password, ..] = approval.typed.as_slice()
            {
                fields.insert("username".to_owned(), user.as_str().into());
                fields.insert("password".to_owned(), password.as_str().into());
            }
        });
    }
    if login {
        fields.remove(ASKED_BY);
        if let Some(serving) = serving {
            fields.insert(ASKED_BY.to_owned(), serving.into());
        }
    }
    Ok((
        serde_json::Value::Object(fields).to_string().into(),
        private,
        authorized,
    ))
}

/// One app window's page: the connection to the window, and what arrived while a call waited.
pub struct PageStation {
    transport: Rc<RefCell<Box<dyn Transport>>>,
    /// The item served by this engine for its whole lifetime, when the app declares one.
    pub(crate) document: std::cell::OnceCell<tilolang_runtime::ResourceRef>,
    /// Bound by the instance, never by an action's arguments.
    pub(crate) owner: Option<Actor>,
    /// A private profile never becomes an ordinary one in the same window.
    pub(crate) private: Cell<bool>,
    /// The window presents sandboxed frames and cannot service engine commands.
    pub(crate) embedded: Cell<bool>,
    /// What the window sent while a call waited for its answer, oldest first.
    waiting: RefCell<VecDeque<ToApp>>,
    /// The id of the last call this station asked about.
    next: Cell<u32>,
    /// The invocation the code that calls now serves, if any: the call a login request is
    /// asked for.
    serving: Box<dyn Fn() -> Option<String>>,
}

impl PageStation {
    /// The page behind `transport`, asked for whatever invocation `serving` says the code that
    /// calls serves at the time.
    #[must_use]
    pub fn new(
        transport: Rc<RefCell<Box<dyn Transport>>>,
        serving: impl Fn() -> Option<String> + 'static,
    ) -> Self {
        Self {
            transport,
            document: std::cell::OnceCell::new(),
            owner: None,
            private: Cell::new(false),
            embedded: Cell::new(false),
            waiting: RefCell::new(VecDeque::new()),
            next: Cell::new(0),
            serving: Box::new(serving),
        }
    }

    /// What the window sent while a call waited, oldest first: the instance takes them as its
    /// next turn sees them.
    pub fn waiting(&self) -> Vec<ToApp> {
        self.waiting.borrow_mut().drain(..).collect()
    }

    /// A local view and a delivered call use the same owner bound by the
    /// instance. A delivery can narrow that authority and never raises it.
    fn invoker(&self, actor: &Actor, admitted: Option<PageInvoker>) -> PageInvoker {
        let local_owner = self.owner.as_ref() == Some(actor)
            && actor.person_id().is_some_and(|id| !id.is_empty())
            && !is_unadmitted();
        if let Some(mut by) = admitted {
            by.local_owner &= local_owner && by.device.is_none();
            return by;
        }
        PageInvoker {
            actor: actor.clone(),
            access: if local_owner {
                PageAccess::Operate
            } else {
                PageAccess::Inspect
            },
            local_owner,
            device: None,
        }
    }

    /// A retained engine can reconnect only to its own local person, outside
    /// any invocation. There is no command to deliver or credential to fill.
    pub(crate) fn resume_owner(&self, actor: &Actor) -> Option<PageInvoker> {
        if self.private.get()
            || (self.serving)().is_some()
            || DELIVERY.with_borrow(Option::is_some)
            || !actor
                .member_id()
                .is_some_and(tilo_actions::MemberId::is_person)
        {
            return None;
        }
        let by = self.invoker(actor, None);
        by.local_owner.then_some(by)
    }

    /// The station already read messages the instance must take on its next turn, even if
    /// nothing else will arrive on the transport to wake it.
    pub(crate) fn has_waiting(&self) -> bool {
        !self.waiting.borrow().is_empty()
    }

    /// A press looks ahead to see if the person moved on while it ran. If a page call took
    /// some of that input, keep the rest behind it for the same turn, in arrival order.
    pub(crate) fn look_ahead(
        &self,
        later: &mut Vec<ToApp>,
        moved_on: impl Fn(&ToApp) -> bool,
    ) -> bool {
        let mut waiting = self.waiting.borrow_mut();
        if waiting.is_empty() {
            return false;
        }
        waiting.extend(std::mem::take(later));
        waiting.iter().any(moved_on)
    }
}

/// The station as the runtime's host: each call is one message to the window and its answer.
pub struct SharedPage(pub Rc<PageStation>);

impl tilolang_runtime::page::PageHost for SharedPage {
    fn serves(&self, target: &tilolang_runtime::ResourceRef) -> bool {
        self.0
            .document
            .get()
            .is_none_or(|page| page.ty != target.ty || page == target)
    }

    fn call(&self, request: &str) -> Result<String, String> {
        self.send(request, None)
    }

    fn call_for(&self, request: &str, actor: &Actor) -> Result<String, String> {
        self.send(request, Some(actor))
    }
}

impl SharedPage {
    fn send(&self, request: &str, actor: Option<&Actor>) -> Result<String, String> {
        let request_id = self.0.next.get().wrapping_add(1);
        self.0.next.set(request_id);
        let serving = (self.0.serving)();
        let admitted = actor.and_then(|actor| delivery(actor, serving.as_deref()));
        if admitted.is_none() && DELIVERY.with_borrow(Option::is_some) {
            return Err("This page call no longer belongs to the running action".to_owned());
        }
        let mut invoker = actor.map(|actor| self.0.invoker(actor, admitted));
        let local_owner = invoker.as_ref().is_some_and(|by| by.local_owner);
        if self.0.private.get() && !local_owner {
            return Err("This page is private".to_owned());
        }
        let (request, private, answered_prompt) = stamped(request, serving, local_owner)?;
        // Only this command matched the still-pending question. The delivery
        // remains at its original ceiling for any subsequent call in the run.
        if answered_prompt && let Some(by) = invoker.as_mut() {
            by.access = PageAccess::AnswerPrompt;
        }
        if private {
            if !local_owner
                || invoker
                    .as_ref()
                    .is_none_or(|by| by.access != PageAccess::Operate)
            {
                return Err("This page is private".to_owned());
            }
            self.0.private.set(true);
        }
        if self.0.embedded.get() {
            // A frame is a presentation option for a local navigation, never an
            // engine acknowledgement, a remote command or a private profile.
            if local_owner
                && !self.0.private.get()
                && invoker
                    .as_ref()
                    .is_some_and(|by| by.access == PageAccess::Operate)
                && serde_json::from_str::<serde_json::Value>(&request)
                    .is_ok_and(|value| value.get("op").is_some_and(|op| op == "navigate"))
            {
                return Ok(serde_json::json!({
                    "code": "web_view_only",
                    "error": "This window can only embed web pages",
                })
                .to_string());
            }
            return Err("this app's window shows no page".to_owned());
        }
        let request = request.into_owned().into_bytes();
        let message = match invoker {
            Some(invoker) => ToUi::PageFor {
                request_id,
                invoker,
                request,
            },
            None => ToUi::Page {
                request_id,
                request,
            },
        };
        let batch = ui::encode_batch(&[message])
            .map_err(|error| format!("the page request did not encode: {error}"))?;
        self.0
            .transport
            .borrow_mut()
            .send(batch)
            .map_err(|error| format!("the window could not be asked: {error}"))?;
        loop {
            // Nothing sent yet is not the window gone: a transport to the window's process
            // waits for its answer, and one that cannot wait keeps only what the window said in
            // the order it said it.
            let mut transport = self.0.transport.borrow_mut();
            let batch = match transport.recv() {
                Ok(Some(batch)) => batch,
                Ok(None) => match transport.wait() {
                    Ok(true) => continue,
                    Ok(false) => return Err("this app's window shows no page".to_owned()),
                    Err(_) => return Err("the window closed".to_owned()),
                },
                Err(error) => return Err(format!("the window could not answer: {error}")),
            };
            drop(transport);
            let messages: Vec<ToApp> = ui::decode_batch(&batch)
                .map_err(|error| format!("the window sent what is no batch: {error}"))?;
            let mut answered = None;
            for message in messages {
                match message {
                    ToApp::PageAnswer {
                        request_id: id,
                        answer,
                    } if id == request_id => answered = Some(answer),
                    other => self.0.waiting.borrow_mut().push_back(other),
                }
            }
            if let Some(answer) = answered {
                if answer.is_empty() {
                    return Err("this app's window shows no page".to_owned());
                }
                return String::from_utf8(answer)
                    .map_err(|_| "the page answered what is no text".to_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilolang_runtime::page::PageHost as _;

    const PASSWORD: &str = "correct horse battery staple";

    /// A window that answers every page call `{"ok":true}` and keeps what it was asked.
    #[derive(Default)]
    struct Window {
        asked: Rc<RefCell<Vec<Vec<u8>>>>,
        invokers: Rc<RefCell<Vec<Option<PageInvoker>>>>,
        answer: Option<Vec<u8>>,
    }

    impl Transport for Window {
        fn send(&mut self, batch: Vec<u8>) -> Result<(), tilo_render_protocol::WireError> {
            for message in ui::decode_batch::<ToUi>(&batch).unwrap() {
                let (request_id, request, by) = match message {
                    ToUi::Page {
                        request_id,
                        request,
                    } => (request_id, request, None),
                    ToUi::PageFor {
                        request_id,
                        invoker,
                        request,
                    } => (request_id, request, Some(invoker)),
                    _ => continue,
                };
                self.invokers.borrow_mut().push(by);
                self.asked.borrow_mut().push(request);
                self.answer = Some(
                    ui::encode_batch(&[ToApp::PageAnswer {
                        request_id,
                        answer: br#"{"ok":true}"#.to_vec(),
                    }])
                    .unwrap(),
                );
            }
            Ok(())
        }

        fn recv(&mut self) -> Result<Option<Vec<u8>>, tilo_render_protocol::WireError> {
            Ok(self.answer.take())
        }
    }

    /// A window whose answer comes with its next frame: nothing is there when the page is
    /// asked, and only waiting for the window brings it.
    #[derive(Default)]
    struct LateWindow {
        answer: Option<Vec<u8>>,
        waited: std::cell::Cell<bool>,
    }

    impl Transport for LateWindow {
        fn send(&mut self, batch: Vec<u8>) -> Result<(), tilo_render_protocol::WireError> {
            for message in ui::decode_batch::<ToUi>(&batch).unwrap() {
                if let ToUi::Page { request_id, .. } | ToUi::PageFor { request_id, .. } = message {
                    self.answer = Some(
                        ui::encode_batch(&[ToApp::PageAnswer {
                            request_id,
                            answer: br#"{"ok":true}"#.to_vec(),
                        }])
                        .unwrap(),
                    );
                }
            }
            Ok(())
        }

        fn recv(&mut self) -> Result<Option<Vec<u8>>, tilo_render_protocol::WireError> {
            Ok(if self.waited.get() {
                self.answer.take()
            } else {
                None
            })
        }

        fn wait(&mut self) -> Result<bool, tilo_render_protocol::WireError> {
            self.waited.set(true);
            Ok(true)
        }
    }

    /// A page call reads again when the window says nothing yet: the answer is the window's next
    /// frame, never "the window closed".
    #[test]
    fn a_page_call_waits_for_the_windows_next_frame() {
        use tilolang_runtime::page::PageHost as _;
        let transport: Box<dyn Transport> = Box::new(LateWindow::default());
        let station = PageStation::new(Rc::new(RefCell::new(transport)), || None);
        assert_eq!(
            SharedPage(Rc::new(station)).call(r#"{"op":"outline"}"#),
            Ok(r#"{"ok":true}"#.to_owned()),
            "the answer the window's next frame brought"
        );
    }

    fn page() -> (SharedPage, Rc<RefCell<Vec<Vec<u8>>>>) {
        serving_page(Rc::default())
    }

    /// A page whose calls are made for the invocation `serving` holds at the time.
    fn serving_page(
        serving: Rc<RefCell<Option<String>>>,
    ) -> (SharedPage, Rc<RefCell<Vec<Vec<u8>>>>) {
        let window = Window::default();
        let asked = Rc::clone(&window.asked);
        let transport: Box<dyn Transport> = Box::new(window);
        let station = PageStation::new(Rc::new(RefCell::new(transport)), move || {
            serving.borrow().clone()
        });
        (SharedPage(Rc::new(station)), asked)
    }

    fn approve(typed: &[&str]) -> tilo_actions::remote::asked::Approval {
        let mut approval = tilo_actions::remote::asked::Approval::new(
            tilo_actions::remote::asked::RecordRef {
                workspace: "w1".into(),
                record: "r1".into(),
                device: None,
            },
            None,
        );
        approval.typed = typed
            .iter()
            .map(|typed| (*typed).to_owned().into())
            .collect();
        approval
    }

    const SIGN_IN: &str = r#"{"op":"answer_sign_in","ask_id":4,"asker":"a1","typed":true}"#;

    #[test]
    fn a_page_never_carries_a_stale_delivery_or_another_actors_device() {
        let window = Window::default();
        let invokers = Rc::clone(&window.invokers);
        let requests = Rc::clone(&window.asked);
        let invocation = InvocationId::new();
        let serving = Rc::new(RefCell::new(Some(invocation.0.to_string())));
        let current = Rc::clone(&serving);
        let page = SharedPage(Rc::new(PageStation::new(
            Rc::new(RefCell::new(Box::new(window))),
            move || current.borrow().clone(),
        )));
        let device = tilo_actions::InvokerDevice::certified([17; 32], "Studio");
        let owner = ActionInvoker::agent("writer", "ada").from_device(Some(device.clone()));
        let other = ActionInvoker::agent("reviewer", "ada");
        let ask = r#"{"op":"changes","actor":"fake","device":"lie","local_owner":true}"#;
        answering_for(
            invocation,
            &owner,
            false,
            ActionKind::Read,
            (None, false),
            None,
            || {
                page.call_for(ask, &owner.acting.by).unwrap();
                assert!(page.call_for(ask, &other.acting.by).is_err());
                serving.replace(Some(InvocationId::new().0.to_string()));
                assert!(page.call_for(ask, &owner.acting.by).is_err());
            },
        );
        serving.replace(Some(invocation.0.to_string()));
        page.call_for(ask, &owner.acting.by).unwrap();
        page.call(ask).unwrap();
        let invokers = invokers.borrow();
        let [Some(first), Some(later), None] = invokers.as_slice() else {
            panic!("only the three calls that match their callers should arrive");
        };
        assert_eq!(first.actor, owner.acting.by);
        assert_eq!(first.device, Some((device.id, device.name)));
        assert!(!later.local_owner && later.device.is_none());
        for request in requests.borrow().iter() {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(request).unwrap(),
                serde_json::json!({"op":"changes"})
            );
        }
    }

    #[test]
    fn embedded_navigation_requires_a_local_owner_and_an_explicit_operation() {
        let owner = ActionInvoker::person("ada");
        let other = ActionInvoker::person("bea");
        let window = Window::default();
        let asked = Rc::clone(&window.asked);
        let mut station = PageStation::new(Rc::new(RefCell::new(Box::new(window))), || None);
        station.owner = Some(owner.acting.by.clone());
        station.embedded.set(true);
        let page = SharedPage(Rc::new(station));
        let navigate = r#"{"op":"navigate","url":"https://garden.example/"}"#;
        let result = page.call_for(navigate, &owner.acting.by).unwrap();
        let answer: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            answer.get("code").and_then(serde_json::Value::as_str),
            Some("web_view_only")
        );
        for request in [
            r#"{"url":"https://garden.example/"}"#,
            r#"{"op":null}"#,
            r#"{"op":"search","text":"oak"}"#,
            r#"{"op":"find_in_page","text":"oak"}"#,
            "[]",
            "bad",
        ] {
            assert!(page.call_for(request, &owner.acting.by).is_err());
        }
        assert!(page.call_for(navigate, &other.acting.by).is_err());
        assert!(unadmitted(|| page.call_for(navigate, &owner.acting.by)).is_err());
        assert!(page.call(navigate).is_err());
        assert!(asked.borrow().is_empty());
    }

    #[test]
    fn only_a_proven_local_person_reaches_the_private_page() {
        let owner = ActionInvoker::person("ada");
        let agent = ActionInvoker::agent("reviewer", "ada");
        let window = Window::default();
        let asked = Rc::clone(&window.asked);
        let mut station = PageStation::new(Rc::new(RefCell::new(Box::new(window))), || None);
        station.owner = Some(owner.acting.by.clone());
        let page = SharedPage(Rc::new(station));
        let read = r#"{"op":"outline","actor":"ada","local_owner":true}"#;
        page.call_for(r#"{"op":"private"}"#, &owner.acting.by)
            .unwrap();
        assert!(page.call(read).is_err());
        assert!(page.call_for(read, &agent.acting.by).is_err());
        assert!(unadmitted(|| page.call_for(read, &owner.acting.by)).is_err());
        let remote = owner
            .clone()
            .from_device(Some(tilo_actions::InvokerDevice::certified(
                [17; 32], "Away",
            )));
        let refused = answering_for(
            InvocationId::new(),
            &remote,
            false,
            ActionKind::Read,
            (None, false),
            None,
            || page.call_for(read, &remote.acting.by),
        );
        assert!(refused.is_err());
        assert_eq!(asked.borrow().len(), 1);
        page.call_for(read, &owner.acting.by).unwrap();
        assert_eq!(asked.borrow().len(), 2);
    }

    #[test]
    fn only_a_denial_can_end_an_unanswered_prompt_outside_a_private_page_action() {
        assert!(declines_prompt(
            r#"{"op":"answer_sign_in","ask_id":7,"asker":"site"}"#
        ));
        assert!(declines_prompt(
            r#"{"op":"answer_download","ask_id":7,"allow":false}"#
        ));
        assert!(!declines_prompt(
            r#"{"op":"answer_download","ask_id":7,"allow":true}"#
        ));
        assert!(!declines_prompt(
            r#"{"op":"answer_sign_in","ask_id":7,"asker":"site","typed":true}"#
        ));
        assert!(!declines_prompt(
            r#"{"op":"outline","ask_id":7,"allow":false}"#
        ));
    }

    #[test]
    fn a_raw_call_cannot_answer_or_dismiss_the_persons_system_questions() {
        let (anonymous, unowned) = page();
        let invocation = InvocationId::new();
        let (page, asked) = serving_page(Rc::new(RefCell::new(Some(invocation.0.to_string()))));
        let agent = ActionInvoker::agent("reader", "ada");
        for op in [
            "answer_permission",
            "answer_held_request",
            "answer_extension",
            "answer_download",
            "answer_sign_in",
            "dismiss_permission",
        ] {
            for allow in [true, false] {
                let command = serde_json::json!({
                    "op":op, "ask_id":7, "allow":allow, "local_owner":true,
                    "actor":"ada", "approved":true, "confirmation":"asked"
                })
                .to_string();
                assert!(anonymous.call(&command).is_err());
                for approval in [None, Some(approve(&[]))] {
                    let result = answering_for(
                        invocation,
                        &agent,
                        false,
                        ActionKind::Read,
                        (approval, false),
                        Some(("ask_page", r#"{"id":7}"#)),
                        || page.call_for(&command, &agent.acting.by),
                    );
                    assert!(result.is_err(), "{op}");
                }
            }
        }
        assert!(asked.borrow().is_empty() && unowned.borrow().is_empty());
        page.call_for(
            r#"{"op":"answer_dialog","ask_id":7,"accept":true}"#,
            &agent.acting.by,
        )
        .unwrap();
        assert_eq!(
            asked.borrow().len(),
            1,
            "a site's own dialog remains an ordinary operation"
        );
    }

    #[test]
    fn an_approved_remote_page_answer_is_bound_to_one_delivery_and_one_question() {
        let invocation = InvocationId::new();
        let serving = Rc::new(RefCell::new(Some(invocation.0.to_string())));
        let (page, asked) = serving_page(Rc::clone(&serving));
        let agent = ActionInvoker::agent("reader", "ada").from_device(Some(
            tilo_actions::InvokerDevice::certified([17; 32], "Studio"),
        ));
        let send = |command| page.call_for(command, &agent.acting.by);
        let yes = r#"{"op":"answer_held_request","ask_id":7,"allow":true}"#;
        let target = Some(("let_leave", r#"{"id":7}"#));
        answering_for(
            invocation,
            &agent,
            false,
            ActionKind::Read,
            (None, false),
            target,
            || {
                assert!(send(yes).is_err());
            },
        );
        answering_for(
            invocation,
            &agent,
            false,
            ActionKind::Read,
            (Some(approve(&[])), false),
            target,
            || {
                assert!(send(r#"{"op":"answer_held_request","ask_id":8,"allow":true}"#).is_err());
                assert!(send(r#"{"op":"answer_permission","ask_id":7,"allow":true}"#).is_err());
                assert!(send(r#"{"op":"answer_held_request","ask_id":7,"allow":false}"#).is_err());
                serving.replace(Some(InvocationId::new().0.to_string()));
                assert!(send(yes).is_err());
                serving.replace(Some(invocation.0.to_string()));
                send(yes).unwrap();
                assert!(send(yes).is_err());
            },
        );
        assert!(send(yes).is_err());
        assert_eq!(asked.borrow().len(), 1);
    }

    #[test]
    fn a_remote_sign_in_uses_only_the_credentials_and_site_the_person_approved() {
        let invocation = InvocationId::new();
        let (page, asked) = serving_page(Rc::new(RefCell::new(Some(invocation.0.to_string()))));
        let agent = ActionInvoker::agent("reader", "ada");
        answering_for(
            invocation,
            &agent,
            false,
            ActionKind::Read,
            (Some(approve(&["ada", PASSWORD])), false),
            Some(("sign_in", r#"{"id":4,"asker":"a1"}"#)),
            || {
                let send = |command: &str| page.call_for(command, &agent.acting.by);
                assert!(send(&SIGN_IN.replace("a1", "b2")).is_err());
                assert!(send(r#"{"op":"answer_sign_in","ask_id":4,"asker":"a1","typed":true,"username":"other"}"#).is_err());
                send(r#"{"op":"fields","typed":true}"#).unwrap();
                send(SIGN_IN).unwrap();
            },
        );
        let asked = asked.borrow();
        let [fields, approved] = asked.as_slice() else {
            panic!("only two commands should reach the window")
        };
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(fields).unwrap(),
            serde_json::json!({"op":"fields"})
        );
        let approved: serde_json::Value = serde_json::from_slice(approved).unwrap();
        assert_eq!(approved["username"], "ada");
        assert_eq!(approved["password"], PASSWORD);
    }

    /// A call names what the person typed and what the host holds by where they are: each is
    /// filled in on its way out, a held one once, and a call that asks has its answer held.
    #[test]
    fn a_call_names_its_secrets_and_never_holds_them() {
        let token = hold("made-up-held-secret".to_owned()).unwrap();
        let mut asked = serde_json::json!({
            "$hold": true,
            "address": "tilo.vault/vault#add",
            "arguments": {
                "secret": {"$typed": 0},
                "notes": {"$held": token},
                "fields": [{"label": "PIN", "value": {"$typed": 1}}],
            },
        });
        let holds = answering((Some(approve(&[PASSWORD, "4711"])), false), || {
            fill_secrets(&mut asked)
        })
        .unwrap();
        assert_eq!(holds, Keep::Held);
        assert_eq!(
            asked,
            serde_json::json!({
                "address": "tilo.vault/vault#add",
                "arguments": {
                    "secret": PASSWORD,
                    "notes": "made-up-held-secret",
                    "fields": [{"label": "PIN", "value": "4711"}],
                },
            })
        );
        // A held secret is taken once, and nothing is typed outside an approved call.
        let mut again = serde_json::json!({"secret": {"$held": token}});
        assert!(fill_secrets(&mut again).is_err());
        let mut untyped = serde_json::json!({"secret": {"$typed": 0}});
        assert!(fill_secrets(&mut untyped).is_err());

        keeping("call-1", holds);
        let mut answer =
            serde_json::json!({"value": {"status": "ended", "output": {"value": PASSWORD}}});
        keep_answer("call-1", &mut answer, 0);
        let held = answer["value"]["output"]["value"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_ne!(held, PASSWORD);
        assert_eq!(
            answer["value"]["status"], "ended",
            "only what it answered is held"
        );
        assert_eq!(take_held(&held).as_deref(), Some(PASSWORD));
        let mut later = serde_json::json!({"value": {"output": {"value": PASSWORD}}});
        keep_answer("call-1", &mut later, 0);
        assert_eq!(
            later["value"]["output"]["value"], PASSWORD,
            "a call's answer is held once"
        );
    }

    /// A secret answered for the window shows only in a protected view's tree, in its token's
    /// place, and is hidden once its time is up.
    #[test]
    fn a_shown_secret_reaches_only_a_protected_tree_and_lapses() {
        // Called by its address through the action registry, which carries its arguments.
        let mut asked = serde_json::json!({
            "address": "tilo.vault/vault#reveal",
            "arguments": {"$show": true, "item": "vault.item:1"},
        });
        let keep = fill_secrets(&mut asked).unwrap();
        assert_eq!(keep, Keep::Shown);
        assert_eq!(
            asked,
            serde_json::json!({
                "address": "tilo.vault/vault#reveal",
                "arguments": {"item": "vault.item:1"},
            })
        );
        keeping("call-2", keep);
        let mut answer = serde_json::json!({"value": {"output": {"value": PASSWORD}}});
        keep_answer("call-2", &mut answer, 100);
        let token = answer["value"]["output"]["value"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(token.starts_with("shown:"), "{token}");
        assert_eq!(
            take_held(&token),
            None,
            "a shown secret is no host's to take"
        );

        let tree = |text: &str| {
            let mut row = tilo_render_protocol::patch::Node::empty("text", "secret");
            row.props.insert(
                "text".to_owned(),
                tilo_render_protocol::patch::Value::Text(text.to_owned()),
            );
            let mut root = tilo_render_protocol::patch::Node::empty("stack", "root");
            root.children.push(row);
            root
        };
        let text_of =
            |root: &tilo_render_protocol::patch::Node| root.children[0].props["text"].clone();
        let mut drawn = tree(&token);
        shown_in(&mut drawn);
        assert_eq!(
            text_of(&drawn),
            tilo_render_protocol::patch::Value::Text(PASSWORD.to_owned())
        );
        assert!(
            !lapse_shown(100 + SHOWN_SECS - 1),
            "it shows until its time is up"
        );
        assert!(lapse_shown(100 + SHOWN_SECS));
        let mut drawn = tree(&token);
        shown_in(&mut drawn);
        assert_eq!(
            text_of(&drawn),
            tilo_render_protocol::patch::Value::Text(HIDDEN.to_owned())
        );
    }

    /// The sign-in the person approved reaches the window with what they typed, though the call
    /// the action made names none of it; outside that approved call nothing is filled in.
    #[test]
    fn a_sign_in_carries_what_the_person_typed_only_to_the_window() {
        let invocation = InvocationId::new();
        let owner = ActionInvoker::person("ada");
        let window = Window::default();
        let asked = Rc::clone(&window.asked);
        let mut station = PageStation::new(Rc::new(RefCell::new(Box::new(window))), move || {
            Some(invocation.0.to_string())
        });
        station.owner = Some(owner.acting.by.clone());
        let page = SharedPage(Rc::new(station));
        let sign_in = || page.call_for(SIGN_IN, &owner.acting.by);
        sign_in().unwrap();
        answering_for(
            invocation,
            &owner,
            true,
            ActionKind::Read,
            (Some(approve(&["ada", PASSWORD])), false),
            Some(("sign_in", r#"{"id":4,"asker":"a1"}"#)),
            sign_in,
        )
        .unwrap();
        sign_in().unwrap();
        let asked: Vec<serde_json::Value> = asked
            .borrow()
            .iter()
            .map(|request| serde_json::from_slice(request).unwrap())
            .collect();
        let [before, approved, after] = asked.as_slice() else {
            panic!("three calls: {asked:?}");
        };
        assert_eq!(approved["username"], "ada");
        assert_eq!(approved["password"], PASSWORD);
        assert!(approved.get("typed").is_none(), "{approved}");
        for unapproved in [before, after] {
            assert!(
                unapproved.get("password").is_none() && unapproved.get("username").is_none(),
                "a sign-in nobody approved names no credentials, which turns it down: {unapproved}"
            );
        }
        assert!(
            !SIGN_IN.contains(PASSWORD),
            "the action's own call never names the password"
        );
    }

    /// A login request names the invocation its code serves as the call that asked for it,
    /// whatever the app's code wrote there: one outside any invocation names none, and a
    /// request that is no login is sent as the app wrote it.
    #[test]
    fn a_login_request_names_the_call_it_serves_and_the_app_cannot_name_another() {
        const FILL: &str = r#"{"op":"credential","credential":"fill_field","element":"e7","account":"vault.item:1","on_behalf_of":"made-up-by-the-app"}"#;
        const READ: &str = r#"{"op":"outline","on_behalf_of":"made-up-by-the-app"}"#;
        let serving = Rc::new(RefCell::new(Some("call-of-the-agent".to_owned())));
        let (page, asked) = serving_page(Rc::clone(&serving));
        page.call(FILL).unwrap();
        page.call(READ).unwrap();
        serving.borrow_mut().take();
        page.call(FILL).unwrap();
        let asked: Vec<serde_json::Value> = asked
            .borrow()
            .iter()
            .map(|request| serde_json::from_slice(request).unwrap())
            .collect();
        let [served, read, outside] = asked.as_slice() else {
            panic!("three calls: {asked:?}");
        };
        assert_eq!(served["on_behalf_of"], "call-of-the-agent");
        assert_eq!(served["account"], "vault.item:1");
        assert_eq!(
            *read,
            serde_json::from_str::<serde_json::Value>(READ).unwrap()
        );
        assert!(outside.get("on_behalf_of").is_none(), "{outside}");
    }
}
