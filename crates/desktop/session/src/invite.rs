//! "Invite people": the link into the workspace in front, the links that still work, and taking
//! one back, on every host.
//!
//! The person first picks the part a link brings someone in at and, for a person the workspace
//! knows, whose device alone may redeem it; under those choices stands the link made at them, as a
//! code to scan and as the site's short link with the button that puts it on the clipboard. Below
//! it stand the invitations that still work, each with the button that takes it back. The
//! workspace's host makes, lists and cancels the invitations ([`Workspace`]): on a desktop the
//! shell's own published actions, so a link handed over from here is the same invitation an app or
//! an agent makes. The session publishes the sheet as `desktop:invite-sheet` in the person's words,
//! the person's picks included, and the shell draws it (`apps/tl/shell/invite.tl`).

#![cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "the page opens the sheet itself")
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
pub use tilo_device_surfaces::overlays::InviteSheetEffect;
use tilo_device_surfaces::overlays::{
    InviteLink, InviteNote, InvitePending, InvitePerson, InviteRole, InviteWords,
};
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};

use crate::Shared;
use crate::directory::Store;
use crate::i18n::{t, t_args, words};
use crate::platform::clipboard::Clipboard;

/// The sheet's resource in the session's catalogue.
pub const INVITE_SHEET: &str = "desktop:invite-sheet";

/// How long a link the sheet copied stays on the clipboard: long enough to paste it into a message
/// to whoever it is for, and no longer, because the link is what admits them.
const ON_CLIPBOARD_FOR: Duration = Duration::from_secs(300);

/// The sheet as the session publishes it.
#[derive(tilo_resource::Row)]
#[row(kind = "desktop.invite-sheet", label = "Invite people", effects = InviteSheetEffect)]
pub struct InviteSheetReading;

/// One part an invitation may bring someone in at.
pub type Role = InviteRole;

/// A person the workspace knows, whose device alone may redeem a link made for them.
pub type Person = InvitePerson;

/// An invitation that still works.
pub type Pending = InvitePending;

/// What became of the last ask: what went wrong, or what was done.
pub type Note = InviteNote;

/// The link the sheet last made, as it stands shown: until the sheet closes, a link shown is one
/// the person means to hand over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Created {
    /// The invitation's id, as taking it back names it.
    pub invite: String,
    /// The link that names it where its workspace keeps it, which the code to scan carries too.
    pub link: String,
    /// The part it brings someone in at, and the key of the person whose device alone redeems it
    /// (empty: anyone holding it). The sheet shows the link while its choices stand at these, so
    /// the choices describe it.
    pub role: String,
    pub recipient: String,
    /// When it stops admitting anyone (nanoseconds since the epoch).
    pub expires_at_ns: u64,
    /// The words of its copy button: "Copied" once it is on the clipboard.
    pub copy: String,
}

/// What the session keeps of the sheet between passes: the link it last made, and what became of
/// the last ask.
#[derive(Clone, Debug, Default)]
pub struct Making {
    created: Option<Created>,
    note: Option<Note>,
}

impl Making {
    /// The link this opening shows, if any.
    #[must_use]
    pub fn made(&self) -> Option<Created> {
        self.created.clone()
    }

    /// What became of the last ask.
    #[must_use]
    pub fn note(&self) -> Option<Note> {
        self.note.clone()
    }

    /// Show the link that can be handed over now.
    pub fn handed_over(&mut self, created: Created) {
        self.created = Some(created);
        self.note = None;
    }

    /// An invitation was taken back: no link of this opening shows it.
    pub fn revoked(&mut self, invite: &str) {
        self.created = self
            .created
            .take()
            .filter(|created| created.invite != invite);
    }

    /// `link` is on the clipboard: its copy button says so while it shows.
    pub fn copied(&mut self, link: &str) {
        if let Some(created) = self.created.as_mut().filter(|created| created.link == link) {
            created.copy = t("invite-copied");
        }
    }

    /// Say in the sheet what became of the last ask.
    pub fn say(&mut self, text: String, bad: bool) {
        self.note = Some(Note { text, bad });
    }

    /// The person put the note away.
    pub fn clear(&mut self) {
        self.note = None;
    }

    /// The sheet opened afresh: no link of an earlier opening shows.
    pub fn opening(&mut self) {
        *self = Self::default();
    }
}

/// The link just made at `role` for `recipient` (empty: anyone holding it).
#[must_use]
pub fn made(invite: &str, role: &str, recipient: &str, expires_at_ns: u64) -> Created {
    Created {
        invite: invite.to_owned(),
        link: String::new(),
        role: role.to_owned(),
        recipient: recipient.to_owned(),
        expires_at_ns,
        copy: t("invite-copy"),
    }
}

/// An invitation that still works, in the sheet's words. `invitee` is how the invitation names the
/// person it is for, and `bound` whether it names one at all: an invitation naming nobody is for
/// whoever holds it.
#[must_use]
pub fn pending(
    key: &str,
    role: &str,
    invitee: Option<&str>,
    bound: bool,
    expires_at_ns: u64,
) -> Pending {
    Pending {
        key: key.to_owned(),
        title: role.to_owned(),
        whose: match (invitee, bound) {
            (Some(name), _) => words("invite-for-person", &[("name", name)]),
            (None, true) => t("invite-for-someone"),
            (None, false) => t("invite-for-anyone"),
        },
        lasts: lasting(expires_at_ns),
        revoke: t("invite-revoke"),
        shown: false,
    }
}

/// How long a link still works, as a sentence: the minutes left within the hour, else the hours,
/// each counted up so a link never reads as spent early.
#[must_use]
pub fn lasting(expires_at_ns: u64) -> String {
    let secs =
        expires_at_ns.saturating_sub(tilo_process_services::time::unix_now_ns()) / 1_000_000_000;
    let minutes = secs.div_ceil(60).max(1);
    let (key, name, count) = if minutes < 60 {
        ("invite-lasting-minutes", "minutes", minutes)
    } else {
        ("invite-lasting-hours", "hours", minutes.div_ceil(60))
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "a count of minutes or hours is far inside an f64's integers"
    )]
    let count = tilo_ui_base::i18n::ArgValue::Number(count as f64);
    t_args(key, &[(name, count)])
}

/// An invitation the workspace made, with its id, signed text, native link if offered,
/// and when it stops admitting anyone (nanoseconds since the epoch).
pub struct Issued {
    pub invite: String,
    pub text: String,
    pub link: Option<String>,
    pub expires_at_ns: u64,
}

/// Why the workspace made or took back nothing: it did not answer, or it said no and why.
pub enum Refused {
    Unanswered,
    Because(String),
}

/// What the host hears of an ask, once the workspace answered.
pub type Answer<T> = Box<dyn FnOnce(Result<T, Refused>)>;

/// The workspace invitations are made into, as this host reaches it.
pub trait Workspace {
    /// Whether the person may invite anyone into it from here.
    fn may_invite(&self) -> bool;
    /// The sheet went up: what stands is asked again, and `listed` hears if that failed.
    fn opened(&self, listed: Answer<()>) {
        drop(listed);
    }
    /// What it is called, when the sheet names it.
    fn name(&self) -> Option<String> {
        None
    }
    /// The parts this person may hand out, least first.
    fn roles(&self) -> Vec<Role>;
    /// The people a link may be made for.
    fn people(&self) -> Vec<Person>;
    /// Whether [`Workspace::people`] answers yet, or is still being asked for.
    fn people_known(&self) -> bool {
        true
    }
    /// The links that still work.
    fn pending(&self) -> Vec<Pending>;
    /// Make a link at `role`, which only `recipient`'s device redeems when one is named.
    fn issue(&self, role: &str, recipient: &str, answer: Answer<Issued>);
    /// Take back the link `invite`: whoever holds it admits nobody from now on.
    fn cancel(&self, invite: &str, answer: Answer<()>);
}

/// What the person picked in the sheet: the part to bring someone in at, and whose device may
/// redeem the link. `None` is nobody's choice yet, and stands on what the link shown was made at,
/// else the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Picked {
    role: Option<String>,
    recipient: Option<String>,
    /// The people there when the sheet opened, by key, once they are known: whoever arrives while
    /// it is open is said to have joined, and the sheet keeps the rows it opened with.
    opened_with: Option<Vec<String>>,
}

/// The invite sheet's role: what it shows and what its presses do, over the workspace's host.
pub struct Invite {
    workspace: Rc<dyn Workspace>,
    clipboard: Rc<dyn Clipboard>,
    store: Rc<Store>,
    made: Rc<RefCell<Making>>,
    /// A link was asked for and the workspace has not answered yet.
    issuing: Rc<Cell<bool>>,
    picked: RefCell<Picked>,
}

impl Invite {
    /// Invitations into `workspace`, handed over through `store` and copied to `clipboard`.
    #[must_use]
    pub fn new(
        workspace: Rc<dyn Workspace>,
        clipboard: Rc<dyn Clipboard>,
        store: Rc<Store>,
    ) -> Self {
        Self {
            workspace,
            clipboard,
            store,
            made: Rc::default(),
            issuing: Rc::default(),
            picked: RefCell::default(),
        }
    }

    /// Whether this person may make a link into the workspace in front.
    pub(crate) fn may_invite(&self) -> bool {
        self.workspace.may_invite()
    }

    /// The sheet goes up: nothing it made or was picked before shows.
    pub fn opening(&self) {
        self.issuing.set(false);
        self.made.borrow_mut().opening();
        *self.picked.borrow_mut() = Picked::default();
        let made = Rc::clone(&self.made);
        self.workspace.opened(Box::new(move |listed| {
            if let Err(refused) = listed {
                say_refused(&made, "invite-failed", refused);
            }
        }));
    }

    /// Carry out `effect`, which the person pressed or an agent asked. Closing is the session's.
    fn answer(&self, effect: &InviteSheetEffect) {
        match effect {
            InviteSheetEffect::PickRole { role } => {
                self.picked.borrow_mut().role = Some(role.clone());
            }
            InviteSheetEffect::PickFor { recipient } => {
                self.picked.borrow_mut().recipient = Some(recipient.clone());
            }
            InviteSheetEffect::Create { role, recipient } => self.create(role, recipient),
            InviteSheetEffect::Revoke { invite } => self.revoke(invite),
            InviteSheetEffect::Copy { link } => self.copy(link),
            InviteSheetEffect::ClearNote => self.made.borrow_mut().clear(),
            InviteSheetEffect::Done => {}
        }
    }

    fn create(&self, role: &str, recipient: &str) {
        // The link made is the one the choices then describe.
        {
            let mut picked = self.picked.borrow_mut();
            picked.role = Some(role.to_owned());
            picked.recipient = Some(recipient.to_owned());
        }
        let asked = (role.to_owned(), recipient.to_owned());
        let (store, made, issuing) = (
            Rc::clone(&self.store),
            Rc::clone(&self.made),
            Rc::clone(&self.issuing),
        );
        self.issuing.set(true);
        self.workspace.issue(
            role,
            recipient,
            Box::new(move |issued| {
                issuing.set(false);
                let issued = match issued {
                    Ok(issued) => issued,
                    Err(refused) => return say_refused(&made, "invite-failed", refused),
                };
                // The link names the invitation at the workspace's host, or carries it.
                let (role, recipient) = &asked;
                let mut created = made_link(&issued, role, recipient);
                if let Some(link) = issued.link {
                    created.link = link;
                }
                // The sheet's state is let go before a refusal is said in it, which borrows it
                // again.
                let handed = store.hand_over(&mut made.borrow_mut(), created, &issued.text);
                if let Err(reason) = handed {
                    tracing::warn!(%reason, "the invitation was not handed over");
                    say_refused(&made, "invite-failed", Refused::Because(reason));
                }
            }),
        );
    }

    fn revoke(&self, invite: &str) {
        let (made, cancelled) = (Rc::clone(&self.made), invite.to_owned());
        self.workspace.cancel(
            invite,
            Box::new(move |answer| match answer {
                Ok(()) => {
                    // The workspace no longer hands it to whoever holds its link, and the link
                    // this opening showed goes with it.
                    made.borrow_mut().revoked(&cancelled);
                    made.borrow_mut().say(t("invite-revoked"), false);
                }
                Err(refused) => say_refused(&made, "invite-revoke-failed", refused),
            }),
        );
    }

    fn copy(&self, link: &str) {
        self.clipboard.copy(link.to_owned(), ON_CLIPBOARD_FOR);
        self.made.borrow_mut().copied(link);
    }

    /// The sheet's words, naming the workspace when it has a name.
    fn words(&self) -> InviteWords {
        let title = match self.workspace.name() {
            Some(workspace) => words("invite-title-workspace", &[("workspace", &workspace)]),
            None => t("invite-title"),
        };
        InviteWords {
            title,
            description: t("invite-description"),
            close: t("invite-close"),
            refusal: t("invite-refusal"),
            role_label: t("invite-role-label"),
            for_label: t("invite-for-label"),
            anyone: t("invite-anyone"),
            create: t("invite-create"),
            create_another: t("invite-create-another"),
            pending_title: t("invite-pending-title"),
        }
    }

    /// The sheet as it reads now, for the person asking.
    fn shown(&self, open: bool) -> InviteReading {
        let may_invite = self.workspace.may_invite();
        let words = self.words();
        if !open || !may_invite {
            return InviteReading {
                open,
                may_invite,
                words,
                ..InviteReading::default()
            };
        }
        let roles = self.workspace.roles();
        let people = self.workspace.people();
        let people_known = self.workspace.people_known();
        let made = self.made.borrow().made();
        let mut picked = self.picked.borrow_mut();
        if picked.opened_with.is_none() && people_known {
            picked.opened_with = Some(people.iter().map(|person| person.key.clone()).collect());
        }
        let role_at = picked
            .role
            .as_ref()
            .and_then(|role| roles.iter().position(|offered| &offered.key == role))
            .or_else(|| {
                made.as_ref()
                    .and_then(|made| roles.iter().position(|role| role.key == made.role))
            })
            .unwrap_or_else(|| default_role(&roles));
        let whose_at = picked
            .recipient
            .as_ref()
            .and_then(|recipient| whose(&people, recipient))
            .or_else(|| {
                made.as_ref()
                    .and_then(|made| whose(&people, &made.recipient))
            })
            .unwrap_or(0);
        let role = roles
            .get(role_at)
            .map(|role| role.key.clone())
            .unwrap_or_default();
        let recipient = whose_at
            .checked_sub(1)
            .and_then(|at| people.get(at))
            .map(|person| person.key.clone())
            .unwrap_or_default();
        let asks_whose = !people.is_empty()
            && picked
                .opened_with
                .as_ref()
                .is_some_and(|keys| !keys.is_empty());
        let joined = joined(picked.opened_with.as_deref(), &people);
        let created = made.filter(|made| made.role == role && made.recipient == recipient);
        let shown = created
            .as_ref()
            .map(|created| link_shown(created, joined.as_deref()));
        // The link shown above with its own buttons is marked, so the shell lists it only there.
        let pending = self
            .workspace
            .pending()
            .into_iter()
            .map(|pending| Pending {
                shown: Some(&pending.key) == created.as_ref().map(|made| &made.invite),
                ..pending
            })
            .collect();
        InviteReading {
            open,
            may_invite,
            brings: roles.get(role_at).map(|role| role.brings.clone()),
            role_at: i64::try_from(role_at).unwrap_or_default(),
            whose_at: i64::try_from(whose_at).unwrap_or_default(),
            roles,
            role,
            asks_whose,
            people,
            recipient,
            joined: joined.filter(|_| shown.is_none()),
            shown,
            pending,
            note: self.made.borrow().note().or_else(|| {
                self.issuing.get().then(|| Note {
                    text: t("invite-making"),
                    bad: false,
                })
            }),
            words,
        }
    }
}

/// The part the chooser stands on when the person has picked none: the highest a new person here
/// usually joins at while it is on offer, and else the least this person may hand out.
fn default_role(roles: &[Role]) -> usize {
    roles
        .iter()
        .rposition(|role| role.key == "editor")
        .unwrap_or_else(|| roles.len().saturating_sub(1))
}

/// Where `recipient` stands in the chooser of whose a link is: 0 for anyone holding it, then the
/// people; `None` for someone no longer here.
fn whose(people: &[Person], recipient: &str) -> Option<usize> {
    if recipient.is_empty() {
        return Some(0);
    }
    people
        .iter()
        .position(|person| person.key == recipient)
        .map(|at| at.saturating_add(1))
}

/// The link `created` shown on the sheet with its buttons. With a link shown, who `joined` is said
/// beside how long it works, in the line already there.
fn link_shown(created: &Created, joined: Option<&str>) -> InviteLink {
    InviteLink {
        invite: created.invite.clone(),
        link: created.link.clone(),
        link_label: t("invite-link-label"),
        lasts: match joined {
            Some(joined) => format!("{joined} {}", lasting(created.expires_at_ns)),
            None => lasting(created.expires_at_ns),
        },
        copy: created.copy.clone(),
        revoke: t("invite-revoke"),
        alt: t("invite-code-alt"),
    }
}

/// Who joined since the sheet opened with `opened_with`, said plainly: by name when they have one,
/// else without one. Nothing while nobody did.
fn joined(opened_with: Option<&[String]>, people: &[Person]) -> Option<String> {
    let opened_with = opened_with?;
    let new: Vec<&Person> = people
        .iter()
        .filter(|person| !opened_with.contains(&person.key))
        .collect();
    if new.is_empty() {
        return None;
    }
    let named: Vec<&str> = new
        .iter()
        .map(|person| person.name.as_str())
        .filter(|name| !tilo_ui_base::presence::is_unnamed_person(name))
        .collect();
    Some(if named.is_empty() {
        t("invite-joined-someone")
    } else {
        words("invite-joined", &[("names", &named.join(", "))])
    })
}

fn made_link(issued: &Issued, role: &str, recipient: &str) -> Created {
    made(&issued.invite, role, recipient, issued.expires_at_ns)
}

/// Say in the sheet what went wrong with the ask `key` names.
fn say_refused(made: &RefCell<Making>, key: &str, refused: Refused) {
    let text = match refused {
        Refused::Unanswered => t("invite-no-answer"),
        Refused::Because(reason) => words(key, &[("reason", &reason)]),
    };
    made.borrow_mut().say(text, true);
}

/// The sheet as it reads.
#[derive(Default, serde::Serialize)]
struct InviteReading {
    open: bool,
    may_invite: bool,
    roles: Vec<Role>,
    role: String,
    role_at: i64,
    brings: Option<String>,
    asks_whose: bool,
    people: Vec<Person>,
    recipient: String,
    whose_at: i64,
    shown: Option<InviteLink>,
    joined: Option<String>,
    pending: Vec<Pending>,
    note: Option<Note>,
    words: InviteWords,
}

/// The invite sheet over the desktop: whether it is up, and what the person or an agent asked of
/// it since the session last looked.
pub struct Sheet {
    overlays: Overlays,
    asked: RefCell<Vec<InviteSheetEffect>>,
}

impl Sheet {
    pub(crate) fn new(overlays: Overlays) -> Self {
        Self {
            overlays,
            asked: RefCell::default(),
        }
    }

    /// Whether the sheet stands over the desktop.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.overlays.is_open(Part::Invite)
    }

    fn take_asked(&self) -> Vec<InviteSheetEffect> {
        std::mem::take(&mut *self.asked.borrow_mut())
    }
}

/// The sheet as one of the session's services: its reading, and its actions, which the session
/// carries out on its next pass.
pub(crate) struct Served {
    sheet: Rc<Sheet>,
    inviting: Rc<Invite>,
    published: Value,
}

impl Served {
    pub(crate) fn new(sheet: Rc<Sheet>, inviting: Rc<Invite>) -> Self {
        Self {
            sheet,
            inviting,
            published: Value::Null,
        }
    }

    fn now(&self) -> Value {
        reading(&self.inviting.shown(self.sheet.is_open()))
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<InviteSheetEffect>(
            tilo_resource::LiveRow::typed::<InviteSheetReading>(
                INVITE_SHEET,
                t("session-resource-invite-sheet"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == INVITE_SHEET).then(|| self.now())
    }

    fn poll(&mut self) -> bool {
        let now = self.now();
        if now == self.published {
            return false;
        }
        self.published = now;
        true
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != INVITE_SHEET {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<InviteSheetEffect>(&self.resources(), resource, action, arguments)?;
        if effect == InviteSheetEffect::Done {
            // Its own close: the card leaves the screen at once.
            self.sheet.overlays.close(Part::Invite);
        }
        self.sheet.asked.borrow_mut().push(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}

impl Shared {
    /// Open the invite sheet on the workspace in front.
    pub(crate) fn open_invite(&self) {
        let Some(sheet) = self.invite.as_ref() else {
            return;
        };
        self.inviting.opening();
        sheet.overlays.open(Part::Invite, None);
    }

    /// Open the invitation sheet for a resource a Nearby Send action asked to share: sharing a
    /// resource is inviting people into the workspace that holds it.
    #[cfg(target_os = "linux")]
    pub(crate) fn follow_nearby_shares(&self) {
        if self.nearby_shares.borrow().is_empty() {
            return;
        }
        self.nearby_shares.borrow_mut().clear();
        crate::quick_settings::close(self);
        self.open_invite();
    }

    /// Answer for the surfaces that offer inviting whether the person may, every pass: the bar
    /// keeps its invite button, and the roster its footer.
    pub(crate) fn follow_invitable(&self) {
        self.invitable.set(self.inviting.may_invite());
    }

    /// Carry out what the person asked for in the sheet.
    pub(crate) fn follow_invite(&self) {
        let Some(sheet) = self.invite.as_ref() else {
            return;
        };
        for effect in sheet.take_asked() {
            self.inviting.answer(&effect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVITE: &str = "49a289c86314e68b618e01abca086915354cdb16fd11fdd45746a95161ee71f8";
    const SHORT: &str = "https://tilo.sh/#/@eu1.tilo.sh/w/6f1d3a52-1c7e-4b8e-9d2a-0f4a8c3e5b71?invite=AAABBBCCCDDDEEEFFFGGGHHHIIIJJJKKKLLLMMMNNNO";

    fn made_link() -> Created {
        Created {
            link: SHORT.to_owned(),
            ..made(INVITE, "editor", "", 0)
        }
    }

    fn person(key: &str, name: &str) -> Person {
        Person {
            key: key.to_owned(),
            name: name.to_owned(),
        }
    }

    tilo_test_env::scenario! {
        /// `Making`: the link one opening of the sheet made, from handing it over to taking it back.
        fn a_link_made_shows_until_it_is_taken_back;

        phase a_link_taken_back_leaves_nothing_of_this_opening_behind;
        {
            let mut making = Making::default();
            making.handed_over(made_link());
            assert_eq!(making.made().map(|made| made.link), Some(SHORT.to_owned()));
            making.revoked("another invitation");
            assert!(making.made().is_some(), "another link is not this one");
            making.revoked(INVITE);
            assert!(making.made().is_none());
        }

        phase opening_the_sheet_again_forgets_the_link_of_the_earlier_opening;
        {
            let mut making = Making::default();
            making.handed_over(made_link());
            making.copied(SHORT);
            assert_eq!(making.made().map(|made| made.copy), Some(t("invite-copied")));
            making.say("Taken back".to_owned(), false);
            making.opening();
            assert!(making.made().is_none());
            assert!(making.note().is_none());
        }
    }

    #[test]
    fn how_long_a_link_works_reads_as_a_sentence() {
        let now = tilo_process_services::time::unix_now_ns();
        // A few seconds pass between making a link and reading it: the count goes up, never down.
        let at = |secs: u64| now.saturating_add(secs.saturating_mul(1_000_000_000));
        assert_eq!(lasting(at(60 * 60 - 5)), "Works for the next hour.");
        assert_eq!(lasting(at(59 * 60 - 5)), "Works for the next 59 minutes.");
        assert_eq!(lasting(at(30)), "Works for the next minute.");
        assert_eq!(lasting(at(3 * 3600 - 5)), "Works for the next 3 hours.");
        tilo_ui_base::i18n::I18nManager::set_locale("de-DE");
        assert_eq!(lasting(at(60 * 60 - 5)), "Gilt für die nächste Stunde.");
        assert_eq!(
            lasting(at(12 * 60 - 5)),
            "Gilt für die nächsten 12 Minuten."
        );
        tilo_ui_base::i18n::I18nManager::set_locale("en-US");
    }

    tilo_test_env::scenario! {
        /// Someone joining while the sheet is open: said in words, and the sheet keeps its rows.
        fn someone_joining_while_the_sheet_is_open_is_said_and_moves_nothing;

        phase a_sheet_opened_alone_says_who_joined;
        {
            let opened_with: &[String] = &[];
            assert_eq!(
                joined(Some(opened_with), &[person("ab", "Grace")]),
                Some(words("invite-joined", &[("names", "Grace")]))
            );
            assert_eq!(
                joined(
                    Some(opened_with),
                    &[person("ab", &tilo_ui_base::presence::unnamed_person_label())]
                ),
                Some(t("invite-joined-someone")),
                "someone without a name yet is said to have joined without the placeholder"
            );
        }

        phase a_sheet_opened_with_people_says_nothing_until_someone_comes;
        {
            let people = [person("cd", "Bo")];
            assert_eq!(joined(Some(&["cd".to_owned()]), &people), None);
            assert_eq!(joined(None, &people), None, "before the people are known");
        }

        phase the_chooser_stands_on_the_person_a_link_is_for;
        {
            let people = [person("cd", "Bo"), person("ef", "Ada")];
            assert_eq!(whose(&people, ""), Some(0), "anyone holding it comes first");
            assert_eq!(whose(&people, "ef"), Some(2));
            assert_eq!(whose(&people, "gone"), None, "someone no longer here is no choice");
        }
    }
}
