#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::arithmetic_side_effects,
    reason = "test assertions"
)]

//! What importing a contact card costs the book it lands in: the same at twenty thousand cards
//! as at one thousand.
//!
//! `t test contact-import-cost` runs it, built optimised as the app runs it. It is `#[ignore]`d
//! in a suite because a debug build measures the compiler's leftovers, not the app's, and it is
//! measured in CPU time because a busy build node's wall time neither hides nor fakes a cost
//! that grows with the book.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tilo_resource_store::LocalPort;
use tilolang_runtime::blob::{BlobHost, FileRequest, FileValue, SaveRequest, Saved};
use tilolang_runtime::host_work::{EngineHost, JobHandlers};
use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, Value};

use crate::host::Host;
use crate::resources::ResourceStore;

const APP: &str = "so.tilo.contacts";

const SOURCE: &str = concat!(
    include_str!("../../../../apps/tl/contacts/app.tl"),
    "\n",
    include_str!("../../../../apps/tl/contacts/identities.tl")
);

const IDS: &str = include_str!("../../../../apps/tl/contacts/app.ids");

/// The device the test runs on: the files it was handed, as a content store keeps them, and the
/// jobs the book starts of its own action.
#[derive(Clone, Default)]
struct Device {
    content: Rc<RefCell<HashMap<String, Vec<u8>>>>,
    /// What each started job named to run as it moves and once it ends.
    jobs: Rc<RefCell<Vec<JobHandlers>>>,
    /// Every move of every job, as the app's process told it.
    moves: Rc<RefCell<Vec<(String, serde_json::Value)>>>,
}

impl EngineHost for Device {
    fn call(&self, app: &str, op: &str, _input: &str) -> Result<String, String> {
        Err(format!("{app}'s `{op}` is no device work here"))
    }

    fn start(
        &self,
        _app: &str,
        _op: &str,
        _input: &str,
        handlers: &JobHandlers,
    ) -> Result<String, String> {
        let mut jobs = self.jobs.borrow_mut();
        jobs.push(handlers.clone());
        Ok(format!("devices/ab/jobs/job-{}", jobs.len()))
    }

    fn job(&self, _path: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    fn cancel(&self, _job: &str) -> bool {
        false
    }

    fn moved(&self, path: &str, record: &serde_json::Value) {
        self.moves
            .borrow_mut()
            .push((path.to_owned(), record.clone()));
    }
}

impl BlobHost for Device {
    fn read(&self, hash: &str) -> Option<Vec<u8>> {
        self.content.borrow().get(hash).cloned()
    }

    fn choose(&self, _request: &FileRequest) -> Result<Vec<FileValue>, String> {
        Ok(Vec::new())
    }

    fn save(&self, _request: &SaveRequest, _content: &[u8]) -> Result<Saved, String> {
        Err("this test writes no files out".to_owned())
    }

    fn keep(&self, name: &str, media: &str, bytes: &[u8]) -> Result<FileValue, String> {
        let mut digest = 0xcbf2_9ce4_8422_2325_u64;
        for byte in bytes {
            digest = (digest ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        let hash = format!("k{digest:x}");
        self.content
            .borrow_mut()
            .insert(hash.clone(), bytes.to_vec());
        Ok(FileValue::new(
            name,
            media,
            i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            hash,
        ))
    }
}

/// A host over an empty book of the contacts app, on `device` for its files, as a session opens
/// one: the app compiled with the platform packages in hand for the directory it reads.
fn book(device: &Device) -> (Host, ResourceRef) {
    let port = Rc::new(LocalPort::in_memory());
    let store = ResourceStore::new(Rc::clone(&port) as Rc<dyn tilo_resource_store::Port>);
    let who = Actor::from(crate::runtime::ids::MemberId::person("ada"));
    let host = Host::open(store, who, None, || None).expect("a host opens");
    let metas = crate::platform::platform_packages().expect("the platform packages");
    let directory = metas
        .iter()
        .find(|meta| meta.app == "so.tilo.contacts.directory")
        .expect("the contact directory's package")
        .clone();
    host.runtime()
        .load_foreign(directory)
        .expect("the directory is a package of the workspace");
    let lock = tilolang::IdsLock::parse(IDS).expect("the app's ids lock");
    let compiled = tilolang::compile_package(SOURCE, &lock, &metas)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    host.load_compiled(&compiled).expect("the app loads");
    host.runtime().set_blobs(device.clone());
    host.runtime().set_engine(device.clone());
    let root = host.root_of(APP).expect("the app's root");
    (host, root)
}

/// Calls the action `name` as `who` and answers what it answered.
fn call(host: &Host, who: &Actor, name: &str, args: Vec<Value>) -> Value {
    let id = host
        .package(APP)
        .expect("the contacts package")
        .meta
        .actions
        .iter()
        .find(|action| action.name == name)
        .unwrap_or_else(|| panic!("the action `{name}`"))
        .id
        .clone();
    match host.runtime().invoke_action(who, (id.as_str(), args)) {
        Ok(InvokeOutcome::Done(value)) => value,
        other => panic!("`{name}` answered {other:?}"),
    }
}

/// Imports `file` as an agent calls it: the book's own job takes it batch by batch with no
/// window open, and the device runs the report once it ends. Answers the report it left.
fn import(host: &Host, device: &Device, root: &ResourceRef, file: Value) -> ResourceRef {
    let who = Actor::from(crate::runtime::ids::MemberId::person("ada"));
    let started = call(
        host,
        &who,
        "import_vcard",
        vec![Value::resource(root), file],
    );
    let path = match started {
        Value::Opt(Some(job)) => match *job {
            Value::Text(path) => path,
            other => panic!("the import answers a path, not {other:?}"),
        },
        other => panic!("the import started no job: {other:?}"),
    };
    finish(host, device, &who, root, &path)
}

/// Runs the job at `path` batch by batch to its end and then its report, as the device does with
/// no window open: answers the report the book holds.
fn finish(
    host: &Host,
    device: &Device,
    who: &Actor,
    root: &ResourceRef,
    path: &str,
) -> ResourceRef {
    let runtime = host.runtime();
    let mut batches = 0_usize;
    while runtime.pump_step_job() {
        batches = batches.saturating_add(1);
        assert!(batches < 1_000, "the import's batches end");
    }
    let record = device
        .moves
        .borrow()
        .iter()
        .rev()
        .find(|(moved, _)| moved == path)
        .map(|(_, record)| record.clone())
        .expect("the job moved");
    assert_eq!(
        record["state"], "done",
        "the import ran to its end: {record}"
    );
    let done = device.jobs.borrow().last().and_then(|job| job.done.clone());
    let handler = runtime
        .job_call(&done.expect("the start named done:"), &record)
        .expect("the handler names an action");
    runtime
        .invoke_action(who, handler)
        .expect("the import's report runs");
    match host
        .runtime()
        .read(root, "last_import")
        .expect("the book reads")
    {
        Value::Ref(found) => (*found.target).clone(),
        other => panic!("the book's last import: {other:?}"),
    }
}

/// A whole number a field of a record holds.
fn count(host: &Host, at: &ResourceRef, field: &str) -> i64 {
    match host.runtime().read(at, field).expect("the record reads") {
        Value::Int(number) => number,
        other => panic!("`{field}` of a record: {other:?}"),
    }
}

/// Imports `many` cards whose ids start with `label`, as one import, and answers the CPU time
/// the import took on this thread; what the report says is asserted here too.
fn import_counting_cpu(
    host: &Host,
    device: &Device,
    root: &ResourceRef,
    label: &str,
    many: usize,
) -> std::time::Duration {
    let mut cards = String::new();
    for n in 1..=many {
        use std::fmt::Write as _;
        write!(
            cards,
            "BEGIN:VCARD\r\nUID:{label}-{n}\r\nFN:Person {n}\r\n\
             EMAIL;TYPE=work:person{n}@example.org\r\nEND:VCARD\r\n"
        )
        .expect("a card writes");
    }
    let file = Value::file(
        device
            .keep("Many.vcf", "text/vcard", cards.as_bytes())
            .expect("the bytes are kept"),
    );
    let began = tilo_test_env::thread_cpu_time();
    let report = import(host, device, root, file);
    let took = tilo_test_env::thread_cpu_time().saturating_sub(began);
    let imported = i64::try_from(many).expect("a count fits");
    assert_eq!(
        count(host, &report, "imported"),
        imported,
        "every card of the import is in the report"
    );
    took
}

/// How many rounds a book is measured in, and how many cards each side of a round imports: a
/// round of each in turn, so both meet the machine as it was.
const ROUNDS: usize = 3;
const SMALL: usize = 250;
const BIG: usize = 250;

/// The middle of `costs`, sorted: one measure of a node that another job is loading neither
/// hides nor fakes a cost that grows, as the rounds it is the middle of each meet the machine as
/// it was.
fn median(costs: &mut [std::time::Duration]) -> std::time::Duration {
    costs.sort_unstable();
    costs.get(costs.len() / 2).copied().unwrap_or_default()
}

/// What one card of `cards` costs, as the time `costs` took for that many.
fn per_card(costs: std::time::Duration, cards: u32) -> std::time::Duration {
    costs / cards
}

/// Importing a card costs the book the same at twenty thousand cards as at one thousand: a book
/// of twenty thousand takes what a book of one thousand does, card for card. Measured in CPU
/// time, and a round at a time in turn on each book, so a busy build node neither hides nor
/// fakes a cost that grows with the book: both books of a round meet the machine as it was.
///
/// A hundred cards come in first, which no measure counts, so neither pays the work a first
/// import does once.
#[test]
#[ignore = "measured in an optimised build, by the contact-import-cost check"]
fn a_card_costs_the_same_at_twenty_thousand_as_at_one_thousand() {
    // A smaller book measures the same shape under a profiler or on a slow node.
    let total: usize = std::env::var("IMPORT_COST_CARDS")
        .ok()
        .and_then(|cards| cards.parse().ok())
        .unwrap_or(20_000);
    let device = Device::default();
    let (small, small_root) = book(&device);
    let (big, big_root) = book(&device);
    let _ = import_counting_cpu(&small, &device, &small_root, "warm", 100);
    let _ = import_counting_cpu(&small, &device, &small_root, "seed", SMALL);
    let seed = total.saturating_sub(ROUNDS * BIG).max(2 * SMALL);
    let _ = import_counting_cpu(&big, &device, &big_root, "seed", seed);
    let mut firsts = Vec::new();
    let mut lasts = Vec::new();
    for round in 0..ROUNDS {
        let first = |round: usize| {
            import_counting_cpu(
                &small,
                &device,
                &small_root,
                &format!("first-{round}"),
                SMALL,
            )
        };
        let last = |round: usize| {
            import_counting_cpu(&big, &device, &big_root, &format!("last-{round}"), BIG)
        };
        if round % 2 == 0 {
            firsts.push(first(round));
            lasts.push(last(round));
        } else {
            lasts.push(last(round));
            firsts.push(first(round));
        }
    }
    let start = per_card(
        median(&mut firsts),
        u32::try_from(SMALL).expect("a count fits"),
    );
    let end = per_card(
        median(&mut lasts),
        u32::try_from(BIG).expect("a count fits"),
    );
    assert!(
        small.store().take_refusal().is_none() && big.store().take_refusal().is_none(),
        "the store refused no write of the import"
    );
    eprintln!(
        "a card imported: {start:?} in a book of {}-{} cards, {end:?} in one of {total}",
        100 + SMALL,
        100 + (ROUNDS + 1) * SMALL
    );
    // A ratio, never a bound in seconds: a third more allows this machine's noise, not a cost
    // that grows with the book.
    let bound = start.saturating_mul(13) / 10;
    assert!(
        end <= bound,
        "a card at twenty thousand costs what one at a thousand does: {end:?} against \
         {start:?}, bound {bound:?}"
    );
}
