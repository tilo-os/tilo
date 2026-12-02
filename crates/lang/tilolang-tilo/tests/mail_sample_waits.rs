//! Mail and YouTube taken into a workspace whose store has not answered yet wait for it: what a
//! sample could not be written for is the store's answer on its way, never a refusal, so the seed
//! that takes it in is asked again once the store answers, and takes it in whole then.

use std::cell::Cell;
use std::rc::Rc;

use collab_types::store::wire::{Command, Reply};
use tilolang_tilo::fixtures::{CONTACTS, MAIL};
use tilolang_tilo::host::Host;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::Actor;
use tilolang_tilo::runtime::ids::MemberId;

const MAIL_APP: &str = "so.tilo.mail";
const NOW: &str = "2026-06-30T10:41:00Z";

/// A workspace's store over a device that has not answered: while it holds, every command is
/// answered as on its way.
struct Unanswered {
    inner: Rc<tilo_resource_store::LocalPort>,
    holding: Cell<bool>,
}

impl tilo_resource_store::Port for Unanswered {
    fn command(&self, command: Command) -> Result<Reply, String> {
        if self.holding.get() {
            return Ok(Reply::Pending);
        }
        self.inner.command(command)
    }

    fn declare(&self, schema: tilo_resource_store::Schema) {
        self.inner.declare(schema);
    }

    fn set_record_reader(&self, reader: std::sync::Arc<dyn tilo_resource_store::RecordReader>) {
        self.inner.set_record_reader(reader);
    }

    fn held(&self, document: &str) -> Option<Vec<(String, String)>> {
        self.inner.held(document)
    }

    fn moved(&self) {
        self.inner.moved();
    }
}

#[test]
fn mail_taken_in_before_the_store_answers_waits_for_it_and_lands_once_it_does() {
    let port = Rc::new(Unanswered {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        holding: Cell::new(false),
    });
    let store = ResourceStore::new(Rc::clone(&port) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("sam")), None, || None)
        .expect("a host over the workspace's store");
    for (source, ids) in [CONTACTS, MAIL] {
        host.load_builtin(source, ids).expect("the package loads");
    }
    host.root_of(MAIL_APP).expect("Mail's root");

    port.holding.set(true);
    let why = tilolang_mail::sample::take_in(&host, MAIL_APP, NOW)
        .expect_err("nothing is taken in before the store answers");
    assert!(
        tilolang_tilo::runtime::store::not_answered(&why),
        "the mail waits for the store's answer, and is not refused: {why}"
    );

    port.holding.set(false);
    host.runtime().store_answered();
    tilolang_mail::sample::take_in(&host, MAIL_APP, NOW)
        .expect("the mail is taken in once the store answers");
}

const TUBE_APP: &str = "so.tilo.tube";

/// What YouTube holds is taken in as Mail is: a seed asked before the store answers waits for it,
/// and is not refused. Refused, the apps' records would stay outside the workspace for good.
#[test]
fn youtube_taken_in_before_the_store_answers_waits_for_it_and_lands_once_it_does() {
    const TUBE: &str = include_str!("../../../../apps/tl/tube/app.tl");
    let port = Rc::new(Unanswered {
        inner: Rc::new(tilo_resource_store::LocalPort::in_memory()),
        holding: Cell::new(false),
    });
    let store = ResourceStore::new(Rc::clone(&port) as Rc<dyn tilo_resource_store::Port>);
    let host = Host::open(store, Actor::from(MemberId::person("sam")), None, || None)
        .expect("a host over the workspace's store");
    // The shared player comes first: the client compiles against the packages loaded before it.
    host.load_builtin(
        include_str!("../../../../apps/tl/playback/app.tl"),
        include_str!("../../../../apps/tl/playback/app.ids"),
    )
    .expect("the player loads");
    for meta in tilolang_tilo::platform::named_platform_packages(TUBE)
        .expect("the platform's packages read")
    {
        host.runtime()
            .load_foreign(meta)
            .expect("the platform package loads");
    }
    host.load_builtin(TUBE, include_str!("../../../../apps/tl/tube/app.ids"))
        .expect("the client loads");
    host.root_of(TUBE_APP).expect("the client's root");

    port.holding.set(true);
    let why = tilolang_youtube::sample::take_in(&host, TUBE_APP, NOW)
        .expect_err("nothing is taken in before the store answers");
    assert!(
        tilolang_tilo::runtime::store::not_answered(&why),
        "what YouTube holds waits for the store's answer, and is not refused: {why}"
    );

    port.holding.set(false);
    host.runtime().store_answered();
    tilolang_youtube::sample::take_in(&host, TUBE_APP, NOW)
        .expect("what YouTube holds is taken in once the store answers");
}
