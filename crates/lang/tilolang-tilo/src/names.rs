//! How a view names the workspace's members.
//!
//! The document holds ids, the same on every replica; the workspace's members' resource knows the names:
//! what it calls each member, the instance's own person among them. A tilolang host names
//! people by its last read of that resource ([`HostNames`]).
//!
//! Naming is by what a member is ([`named`]): a person by their name, an app by its own
//! name, an agent by the name it goes by. A history row, a presence mark and a catch-up line say
//! who acted, never an internal id and never part of one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use collab_types::history::authors::{MemberNames, UNKNOWN_AUTHOR_NAME, name_words};

use crate::runtime::ids::MemberId;
use crate::runtime::{Actor, NameHost};

/// What `who` is called to a reader who names people, apps and agents as `names` does: a sample
/// person or agent a scenario named by that name, an app acting by itself (one of its triggers,
/// or an update to a later build) as the app, and anyone else as `names` calls them. `None` when
/// neither knows them — a person key no member list names is unnamed, never a stand-in name — and
/// the view that would show it words the unnamed case itself.
#[must_use]
pub fn called(who: &Actor, names: &dyn MemberNames) -> Option<String> {
    match who {
        Actor::Member(MemberId::Person(id)) => names.person(id).or_else(|| {
            // A sample person a scenario named is its name; a key is nobody until someone names
            // them, in this reader's words or in the members' own.
            (!id.is_empty() && id.root().is_none()).then(|| id.as_str().to_owned())
        }),
        Actor::Member(MemberId::Agent { id, .. }) => id.strip_prefix(SCENARIO).map_or_else(
            || (!id.trim().is_empty()).then(|| names.agent(id)),
            |named| Some(named.to_owned()),
        ),
        Actor::Member(MemberId::Bot(id)) => names
            .person(id)
            .or_else(|| (!id.trim().is_empty()).then(|| name_words(id))),
        Actor::Automation(id) => Some(name_words(id.as_str())),
        Actor::App(app) => Some(names.app(app.as_str())),
        // Someone with no identity in the workspace has no name in it.
        Actor::Visitor(_) => Some("Visitor".to_owned()),
    }
}

/// [`called`], worded where a sentence or a label must carry a name: the display stand-in where
/// the reader knows none, as a history row and a presence mark say it.
#[must_use]
pub fn named(who: &Actor, names: &dyn MemberNames) -> String {
    called(who, names).unwrap_or_else(|| UNKNOWN_AUTHOR_NAME.to_owned())
}

/// What the id of a sample agent a scenario named starts with.
const SCENARIO: &str = "scenario:";

/// What `who` is named as the session's catalogue says it, by what they are: an app by its
/// installed name, an agent by its name, a sample person a scenario named (`person("Mia")`, whose
/// id is that name rather than a root key) by that name, and a person nobody named as nothing at
/// all — never their key, and never a display stand-in as if it were a name.
#[must_use]
pub fn installed(who: &Actor) -> Option<String> {
    called(who, &Installed)
}

/// The names the session's catalogue gives, and no roster of its own: what a member reads as
/// before the workspace's member list named them, or when it never does.
pub struct Installed;

impl MemberNames for Installed {}

impl NameHost for Installed {
    fn name(&self, who: &Actor) -> Option<String> {
        installed(who)
    }

    /// The catalogue names nobody from a roster: a view that must name an owner says "a
    /// workspace owner" until the members' resource is read.
    fn readable(&self) -> bool {
        false
    }
}

/// The names a view shows people by: what the host read of the workspace's members' resource
/// names each ([`Host::member_rows`](crate::host::Host::member_rows)), and what its embedder
/// knows otherwise. The sheet a view draws is the one place a name is resolved, so a rename, a
/// new member or one removed moves every view with the host's next read.
pub struct HostNames {
    /// The host whose last members read names people, not held: the host's runtime holds these
    /// names, and a strong hold here would keep the host, and the instance's connection, after
    /// the instance ended.
    host: Held,
    /// What presence named the apps' personas it heard by ([`Persona::shown`]): someone an app
    /// carries in from another service is no member, so the members' resource never names them.
    ///
    /// [`Persona::shown`]: collab_types::presence::Persona::shown
    personas: Rc<RefCell<HashMap<MemberId, String>>>,
    otherwise: Rc<dyn NameHost>,
}

/// The host a [`HostNames`] reads its rows from: one made after the names, as an instance's is,
/// or one whose runtime holds the names itself.
enum Held {
    /// An instance's host: made after its names, and remade when its store is replaced.
    Instance(std::rc::Weak<RefCell<Option<crate::host::Host>>>),
    /// A host itself, whose runtime holds these names from the moment it opens.
    Own(std::rc::Weak<crate::host::HostInner>),
}

impl Held {
    fn rows(&self) -> Option<Rc<std::collections::HashMap<MemberId, collab_types::Member>>> {
        match self {
            Self::Instance(host) => {
                let host = host.upgrade()?;
                let host = host.borrow();
                Some(host.as_ref()?.member_rows())
            }
            Self::Own(host) => Some(Rc::clone(&host.upgrade()?.member_rows.borrow())),
        }
    }
}

impl HostNames {
    /// The names read from `host`'s last members read, and what its embedder knows otherwise.
    #[must_use]
    pub fn new(otherwise: Rc<dyn NameHost>, host: &Rc<RefCell<Option<crate::host::Host>>>) -> Self {
        Self {
            host: Held::Instance(Rc::downgrade(host)),
            personas: Rc::default(),
            otherwise,
        }
    }

    /// The names read from `host`'s own last members read, and what its catalogue knows
    /// otherwise: a host no instance was made over names people by its own reading, as a window
    /// does by the reading its instance hands it.
    #[must_use]
    pub(crate) fn of_host(host: &Rc<crate::host::HostInner>, otherwise: Rc<dyn NameHost>) -> Self {
        Self {
            host: Held::Own(Rc::downgrade(host)),
            personas: Rc::default(),
            otherwise,
        }
    }

    /// What presence names the apps' personas by, which its host sets as presence hears them.
    #[must_use]
    pub fn personas(&self) -> Rc<RefCell<HashMap<MemberId, String>>> {
        Rc::clone(&self.personas)
    }

    /// The row the workspace keeps for `member`, as the host last read it.
    fn row(&self, member: &MemberId) -> Option<collab_types::Member> {
        self.host.rows()?.get(member).cloned()
    }
}

impl NameHost for HostNames {
    fn readable(&self) -> bool {
        self.host.rows().is_some_and(|rows| !rows.is_empty())
    }

    fn name(&self, who: &Actor) -> Option<String> {
        let Some(member) = who.member_id() else {
            return self.otherwise.name(who);
        };
        if let Some(persona) = self.personas.borrow().get(member) {
            return Some(persona.clone());
        }
        if let Some(row) = self.row(member)
            && !row.name.trim().is_empty()
        {
            return Some(row.name);
        }
        self.otherwise.name(who)
    }

    /// The picture the workspace keeps for `who`, as the address a face reads it from: shown
    /// wherever a view shows them as an author. `None` shows their initials.
    fn picture(&self, who: &Actor) -> Option<String> {
        let member = who.member_id()?;
        let avatar = self.row(member)?.avatar?;
        collab_types::photo_url(&avatar.0).or_else(|| self.otherwise.picture(who))
    }

    /// The colour the workspace paints `who` in, so a byline or a chip in a view wears the
    /// colour of their face on the bar and their caret in every other app.
    fn hue(&self, who: &Actor) -> Option<u8> {
        let member = who.member_id()?;
        let slot = self.row(member)?.colour.slot();
        Some(u8::try_from(slot).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::ids::AppId;

    fn person(id: &str) -> Actor {
        MemberId::person(id).into()
    }

    fn agent(id: &str) -> Actor {
        MemberId::agent(id, "ada").into()
    }

    fn app(id: &str) -> Actor {
        Actor::App(AppId::from(id))
    }

    /// What a window with nobody named yet calls each actor: by what they are, never by part
    /// of a key.
    #[test]
    fn a_member_nobody_named_is_named_by_what_they_are_never_by_part_of_their_id() {
        let names = Installed;
        let rows: &[(Actor, Option<&str>, &str)] = &[
            (agent("planner"), Some("Planner"), "an agent by its name"),
            (
                person("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"),
                None,
                "a key nobody named is unnamed, never shown in full or cut short, and never a \
                 stand-in read as a name",
            ),
            (person(""), None, "nobody"),
            (
                person("Mia"),
                Some("Mia"),
                "a scenario's sample person, by the name it gave",
            ),
            (
                agent("scenario:Scout"),
                Some("Scout"),
                "a scenario's sample agent",
            ),
            (
                app("so.tilo.lang.today"),
                Some("Today"),
                "an app by its own name",
            ),
            (
                app("so.tilo.notes"),
                Some("Notes"),
                "an app by its own name",
            ),
            (
                app("org.example.Editor"),
                Some("Editor"),
                "an app installed nowhere here reads as the words its id makes",
            ),
            (
                agent(""),
                None,
                "an agent that gave no name is unnamed, as a person is",
            ),
            (
                app("org.gnome.TextEditor"),
                Some("Text Editor"),
                "a camel-case hump is a space",
            ),
            (
                app("so.tilo.lang.read-later"),
                Some("Read Later"),
                "a dash is a space, and each word is capitalised",
            ),
            (
                MemberId::bot("helper").into(),
                Some("Helper"),
                "a bot nobody named, by its own name",
            ),
            (
                Actor::automation("morning"),
                Some("Morning"),
                "an automation by its name",
            ),
        ];
        for (who, expected, why) in rows {
            assert_eq!(names.name(who).as_deref(), *expected, "{who:?}: {why}");
        }
        assert_eq!(
            named(
                &person("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"),
                &Installed
            ),
            UNKNOWN_AUTHOR_NAME,
            "a sentence that must carry a name words the unnamed case with the stand-in"
        );
    }
}

#[cfg(test)]
mod host_names_tests {
    use super::*;
    use crate::runtime::ids::AppId;

    fn person(id: &str) -> Actor {
        MemberId::person(id).into()
    }

    fn agent(id: &str) -> Actor {
        MemberId::agent(id, "ada").into()
    }

    /// A view names people as the host last read the workspace's members' resource, and falls
    /// back to what its embedder knows where the resource names nobody or the host read
    /// nothing yet.
    #[test]
    fn a_member_is_named_by_what_they_are_until_the_members_resource_names_them() {
        let host: Rc<RefCell<Option<crate::host::Host>>> = Rc::default();
        let names = HostNames::new(Rc::new(Installed), &host);
        assert_eq!(
            names.name(&person(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            )),
            None,
            "before the members are read, nobody is named by their key"
        );
        assert_eq!(names.name(&agent("planner")).as_deref(), Some("Planner"));
        assert_eq!(
            names
                .name(&Actor::App(AppId::from("so.tilo.lang.today")))
                .as_deref(),
            Some("Today"),
            "an app is its own name"
        );
        // Nothing a host read is what a test stages: the rows are the replacement for the
        // roster's `tell`, tested where the host is opened over a store
        // (`tests/workspace_members.rs`), and their parse in `collab_types::Member::members_of`.
    }
}
