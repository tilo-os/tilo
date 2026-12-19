//! What the workspace service answered is on disk before it answered: a part
//! that ends as a killed process ends loses nothing it said was done.

#[cfg(feature = "device-keys")]
use automerge::ReadDoc as _;

use super::fixtures::{hosting_device, test_host};
#[cfg(feature = "device-keys")]
use super::fixtures::{test_host_keyed, write_record};

/// The record `(app, record)` of `workspace` as this service holds it now, opened.
#[cfg(feature = "device-keys")]
async fn read_record(
    workspaces: &super::Workspaces,
    workspace: &str,
    (app, record): (&str, &str),
) -> automerge::AutoCommit {
    let bytes = workspaces
        .resource_document(workspace, app, record)
        .await
        .expect("the record reads")
        .expect("the workspace holds the record");
    automerge::AutoCommit::load(&bytes).expect("the record opens")
}

#[tokio::test]
async fn a_created_workspace_is_held_after_a_part_ends_that_saved_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let made = server
        .workspaces()
        .create("Studio")
        .await
        .expect("the workspace is made");
    // The part ends as the process being killed does: no stop, and nothing saved on the way out.
    let workspaces = server.workspaces().clone();
    drop(server);

    // The next part opens the same store: the workspace was held before the create answered.
    let reopened = test_host(dir.path(), &key, &cert).await;
    let held = reopened
        .workspaces()
        .workspace(&made.workspace)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "the workspace {} the create answered is held after a part that saved nothing: \
                 {error}; the files on disk: {:?}",
                made.workspace,
                std::fs::read_dir(dir.path().join("workspaces"))
                    .map(|entries| entries
                        .flatten()
                        .map(|entry| entry.file_name())
                        .collect::<Vec<_>>())
                    .unwrap_or_default()
            )
        });
    assert_eq!(
        held.lock().await.summary().name,
        "Studio",
        "the workspace the create answered is the one held"
    );
    drop(workspaces);
    reopened.shutdown().await;
}

#[tokio::test]
async fn the_persons_workspace_is_held_after_a_part_ends_that_saved_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let own = super::person_workspace::workspace_id(server.workspaces());
    super::person_workspace::found_named_by_the_fixture(server.workspaces())
        .await
        .expect("the person's workspace is founded here");
    // The part ends as the process being killed does: no stop, and nothing saved on the way out.
    let workspaces = server.workspaces().clone();
    drop(server);

    let reopened = test_host(dir.path(), &key, &cert).await;
    reopened
        .workspaces()
        .workspace(&own)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "the person's own workspace {own} the founding answered is held after a part \
                 that saved nothing: {error}; the files on disk: {:?}",
                std::fs::read_dir(dir.path().join("workspaces"))
                    .map(|entries| entries
                        .flatten()
                        .map(|entry| entry.file_name())
                        .collect::<Vec<_>>())
                    .unwrap_or_default()
            )
        });
    assert!(
        super::person_workspace::holds_person_workspace(reopened.workspaces()).await,
        "the reopened service names this device as one holding the person's workspace"
    );
    drop(workspaces);
    reopened.shutdown().await;
}

#[cfg(feature = "device-keys")]
#[tokio::test]
async fn a_record_a_part_wrote_is_there_after_it_ends_without_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    // A device whose channel service keeps its keys, as a device's does: they open what it sealed
    // when it starts again.
    let (server, keys) = test_host_keyed(dir.path(), &key, &cert).await;
    let workspace = server
        .workspaces()
        .create("Studio")
        .await
        .expect("the workspace is made")
        .workspace;
    for (record, field, text) in [
        ("note", "title", "List"),
        ("note", "body", "Apples"),
        ("other", "title", "Weekend"),
        ("note", "title", "Groceries"),
    ] {
        write_record(
            server.workspaces(),
            &workspace,
            ("so.tilo.notes", record),
            |doc| {
                use automerge::transaction::Transactable as _;
                doc.put(automerge::ROOT, field, text)
                    .map_err(|error| error.to_string())
            },
        )
        .await
        .expect("the record is written");
    }
    // The part ends as the process being killed does: no stop, and nothing saved on the way out.
    let workspaces = server.workspaces().clone();
    drop(server);
    drop(keys);

    let (reopened, keys) = test_host_keyed(dir.path(), &key, &cert).await;
    // The app that keeps the record declares its kind where it runs again, as every embedder
    // does: what names the record is the store's, not a surface's.
    super::fixtures::declare_record_kind(reopened.workspaces(), "so.tilo.notes");
    let record = read_record(reopened.workspaces(), &workspace, ("so.tilo.notes", "note")).await;
    assert_eq!(
        record
            .get(automerge::ROOT, "title")
            .expect("the title reads")
            .map(|(value, _)| value.to_string()),
        Some("\"Groceries\"".to_owned()),
        "the record a part wrote is there after it ends without a save"
    );
    assert_eq!(
        record
            .get(automerge::ROOT, "body")
            .unwrap()
            .unwrap()
            .0
            .as_str(),
        Some("Apples"),
        "renaming the note keeps its body"
    );
    let other = read_record(
        reopened.workspaces(),
        &workspace,
        ("so.tilo.notes", "other"),
    )
    .await;
    assert_eq!(
        other
            .get(automerge::ROOT, "title")
            .unwrap()
            .unwrap()
            .0
            .as_str(),
        Some("Weekend"),
        "the other note is unchanged"
    );
    drop(workspaces);
    drop(keys);
    reopened.shutdown().await;
}

/// A workspace on a host, filled with records, for measuring what a write in it costs.
#[cfg(feature = "device-keys")]
struct Measured {
    _dir: tempfile::TempDir,
    key: ed25519_dalek::SigningKey,
    cert: tilo_user_identity::DeviceCert,
    server: super::fixtures::TestHost,
    workspace: String,
    records: usize,
}

/// What a run of writes cost: the median and the 99th percentile of the time each took to be
/// answered, and the median of the CPU time the process spent on each, every thread of it.
#[cfg(feature = "device-keys")]
struct Spread {
    answered: (std::time::Duration, std::time::Duration),
    cpu: std::time::Duration,
}

/// The median and the 99th percentile of `costs`.
#[cfg(feature = "device-keys")]
fn spread(mut costs: Vec<std::time::Duration>) -> (std::time::Duration, std::time::Duration) {
    costs.sort();
    let at = |share: usize| {
        let at = costs.len().saturating_mul(share) / 100;
        costs
            .get(at.min(costs.len().saturating_sub(1)))
            .copied()
            .unwrap_or_default()
    };
    (at(50), at(99))
}

#[cfg(feature = "device-keys")]
impl Measured {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_host(dir.path(), &key, &cert).await;
        let workspace = server
            .workspaces()
            .create("Studio")
            .await
            .expect("the workspace is made")
            .workspace;
        Self {
            _dir: dir,
            key,
            cert,
            server,
            workspace,
            records: 0,
        }
    }

    /// Add records of `size` bytes until the workspace holds `records` of them, kept as one
    /// change.
    async fn fill(&mut self, records: usize, size: usize) {
        let held = self
            .server
            .workspaces()
            .workspace(&self.workspace)
            .await
            .unwrap();
        let mut held = held.lock().await;
        let state = held.collaboration().clone();
        let mut candidate = held.peer().clone();
        for n in self.records..records {
            use automerge::transaction::Transactable as _;
            // Text no compression makes small, so the record keeps its size in the file.
            let mut text = vec![0u8; size / 2];
            blake3::Hasher::new()
                .update(&n.to_le_bytes())
                .finalize_xof()
                .fill(&mut text);
            let mut doc = automerge::AutoCommit::new();
            doc.put(automerge::ROOT, "text", hex::encode(text)).unwrap();
            candidate
                .publication_mut()
                .publish_document(
                    "so.tilo.bulk",
                    &format!("r{n}"),
                    doc.save(),
                    &self.key,
                    tilo_clock::wall(),
                )
                .unwrap();
        }
        held.keep(candidate, &self.key, tilo_clock::wall(), |_, _| {
            Ok(state.clone())
        })
        .unwrap();
        drop(held);
        self.records = records;
    }

    /// What one write costs over `writes` writes: of one record written again and again, and of
    /// new records. The app and its kind are set up once, before any write is measured: what a
    /// write costs is the write, never running the app and declaring its surface again.
    async fn cost(&self, writes: usize) -> [Spread; 2] {
        let kind = super::fixtures::declare_record_kind(self.server.workspaces(), "so.tilo.notes");
        super::fixtures::runs_app(self.server.workspaces(), &self.workspace, "so.tilo.notes")
            .await
            .expect("the app runs");
        let mut costs = [Vec::with_capacity(writes), Vec::with_capacity(writes)];
        let mut cpu = [Vec::with_capacity(writes), Vec::with_capacity(writes)];
        for n in 0..writes {
            for (new, (costs, cpu)) in costs.iter_mut().zip(&mut cpu).enumerate() {
                let record = if new == 1 {
                    format!("note {} {n}", self.records)
                } else {
                    "note".to_owned()
                };
                let started = std::time::Instant::now();
                let worked = tilo_test_env::process_cpu_time();
                self.server
                    .workspaces()
                    .author_record(&self.workspace, ("so.tilo.notes", &kind, &record), |doc| {
                        use automerge::transaction::Transactable as _;
                        doc.put(automerge::ROOT, "title", format!("Draft {n}"))
                            .map_err(|error| error.to_string())
                    })
                    .await
                    .expect("the record is written");
                costs.push(started.elapsed());
                cpu.push(tilo_test_env::process_cpu_time().saturating_sub(worked));
            }
        }
        let [edits, new] = costs;
        let [edits_cpu, new_cpu] = cpu;
        [(edits, edits_cpu), (new, new_cpu)].map(|(costs, cpu)| Spread {
            answered: spread(costs),
            cpu: spread(cpu).0,
        })
    }
}

/// A write is answered once it is on disk, and what keeping it costs is its own size, not the
/// workspace's: a workspace whose file holds megabytes of records answers a write about as fast
/// as an empty one.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread")]
async fn a_write_costs_the_same_in_a_large_workspace() {
    let mut measured = Measured::new().await;
    let [small, _] = measured.cost(100).await;
    let (small_median, small_p99) = small.answered;
    // Records small enough to be kept in the workspace file itself, which then holds 3 MB.
    measured.fill(300, 10 * 1024).await;
    let [large, _] = measured.cost(100).await;
    let (large_median, large_p99) = large.answered;
    measured.server.shutdown().await;
    eprintln!(
        "a write: median {small_median:?}, p99 {small_p99:?} in an empty workspace; median \
         {large_median:?}, p99 {large_p99:?} in one of 3 MB"
    );
    let bound = |small: std::time::Duration| {
        small
            .saturating_mul(3)
            .saturating_add(std::time::Duration::from_millis(10))
    };
    assert!(
        large_median <= bound(small_median) && large_p99 <= bound(small_p99),
        "a write in a large workspace costs what one in an empty workspace does: median \
         {small_median:?} against {large_median:?}, p99 {small_p99:?} against {large_p99:?}"
    );
}

/// A write to a record, and the write that makes a new one, are answered within 10 ms however
/// many records the workspace holds: at 300, 3,000 and 10,000 records of 1 KB. Built optimised,
/// as a host runs: `t test workspace-write-cost`.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measured in an optimised build, by the workspace-write-cost check"]
async fn a_write_is_answered_in_10_ms_at_ten_thousand_records() {
    let bound = std::time::Duration::from_millis(10);
    let mut over = Vec::new();
    // Each size is a workspace of its own: what a write costs must not depend on the writes
    // the size before it left in the record the test writes.
    for records in [300, 3_000, 10_000] {
        let mut measured = Measured::new().await;
        measured.fill(records, 1024).await;
        let [edit, new] = measured.cost(200).await;
        let ((median, p99), (new_median, new_p99)) = (edit.answered, new.answered);
        eprintln!(
            "{records} records: a write median {median:?}, p99 {p99:?}; a new record median \
             {new_median:?}, p99 {new_p99:?}"
        );
        if p99 > bound || new_p99 > bound {
            over.push(format!(
                "{records} records: a write's p99 {p99:?}, a new record's {new_p99:?}"
            ));
        }
        measured.server.shutdown().await;
    }
    assert!(
        over.is_empty(),
        "a write is answered within {bound:?}: {over:?}"
    );
}

/// The CPU a write takes, every thread of the host's process together, stays within its budget
/// at 3,000 and 10,000 records of 1 KB: the median of 200 writes to one record, and of 200 that
/// each make a new one. CPU time is the work the write does, which a busy node stretches far
/// less than the time it is answered in, so a rise past the budget is a change that made writes
/// cost more. Built optimised, as a host runs: `t test workspace-write-cost`.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measured in an optimised build, by the workspace-write-cost check"]
async fn a_write_takes_its_cpu_budget_at_ten_thousand_records() {
    // A write to a record and a write that makes one, in microseconds: half again what an
    // optimised build took on a shared build node.
    const EDIT_BUDGET: u64 = 5_000;
    const NEW_BUDGET: u64 = 10_500;
    let budget =
        |new: bool| std::time::Duration::from_micros(if new { NEW_BUDGET } else { EDIT_BUDGET });
    let mut over = Vec::new();
    // Each size is a workspace of its own: what a write costs must not depend on the writes
    // the size before it left in the record the test writes.
    for records in [3_000, 10_000] {
        let mut measured = Measured::new().await;
        measured.fill(records, 1024).await;
        let [edit, new] = measured.cost(200).await;
        eprintln!(
            "{records} records: a write takes {:?} of CPU, a new record {:?}",
            edit.cpu, new.cpu
        );
        for (cost, new) in [(edit.cpu, false), (new.cpu, true)] {
            if cost > budget(new) {
                over.push(format!(
                    "{records} records: a {} takes {cost:?}, past {:?}",
                    if new { "new record" } else { "write" },
                    budget(new)
                ));
            }
        }
        measured.server.shutdown().await;
    }
    assert!(over.is_empty(), "a write takes its CPU budget: {over:?}");
}

/// What a start of a host holding `workspaces` workspaces of `records` records of 1 KB each
/// costs, after a clean stop or after the part was killed: the CPU time the process spent until
/// every workspace is served, and the time the first read of one record took after it.
#[cfg(feature = "device-keys")]
async fn start_cost(
    workspaces: usize,
    records: usize,
    killed: bool,
) -> (std::time::Duration, std::time::Duration) {
    let mut measured = Measured::new().await;
    let mut held = vec![measured.workspace.clone()];
    for n in 1..workspaces {
        held.push(
            measured
                .server
                .workspaces()
                .create(&format!("Studio {n}"))
                .await
                .expect("the workspace is made")
                .workspace,
        );
    }
    for workspace in &held {
        measured.workspace.clone_from(workspace);
        measured.records = 0;
        measured.fill(records, 1024).await;
        let _ = measured.cost(5).await;
    }
    let Measured {
        _dir: dir,
        key,
        cert,
        server,
        ..
    } = measured;
    if killed {
        drop(server);
    } else {
        server.shutdown().await;
    }
    let worked = tilo_test_env::process_cpu_time();
    let reopened = test_host(dir.path(), &key, &cert).await;
    for workspace in &held {
        reopened
            .workspaces()
            .workspace(workspace)
            .await
            .expect("the workspace is served");
    }
    let start = tilo_test_env::process_cpu_time().saturating_sub(worked);
    let read = std::time::Instant::now();
    reopened
        .workspaces()
        .resource_document(&held[0], "so.tilo.bulk", &format!("r{}", records / 2))
        .await
        .expect("the record reads")
        .expect("the workspace holds the record");
    let first_read = read.elapsed();
    reopened.shutdown().await;
    (start, first_read)
}

/// A host starts with a workspace of 10,000 records within its CPU budget, after a clean stop
/// and after the part was killed, and reads one of its records the first time within 5 ms: a
/// start reads what the workspace keeps beside its records and opens none of them. The budget is
/// what a start takes now with room to spare (about half a second), lowered as a start costs
/// less. Built optimised, as a host runs: `t test workspace-write-cost`.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measured in an optimised build, by the workspace-write-cost check"]
async fn a_start_takes_its_cpu_budget_at_ten_thousand_records() {
    let start_budget = std::time::Duration::from_millis(TEN_THOUSAND_RECORDS_BUDGET_MS);
    let read_budget = std::time::Duration::from_millis(5);
    let mut over = Vec::new();
    for killed in [false, true] {
        let (start, first_read) = start_cost(1, 10_000, killed).await;
        let stop = if killed {
            "the part was killed"
        } else {
            "a clean stop"
        };
        eprintln!(
            "10,000 records, after {stop}: a start takes {start:?} of CPU, the first read \
             {first_read:?}"
        );
        if start > start_budget || first_read > read_budget {
            over.push(format!(
                "after {stop}: a start takes {start:?} of CPU, the first read {first_read:?}"
            ));
        }
    }
    assert!(
        over.is_empty(),
        "a start takes at most {start_budget:?} of CPU and a first read {read_budget:?}: {over:?}"
    );
}

/// A host keeping seven workspaces of 300 records each starts within its CPU budget: what a start
/// costs a workspace it opens, apart from the records the workspace holds. The budget is what a
/// start takes now with room to spare (about two seconds, most of it reading each workspace's
/// apps and their releases), lowered as a start costs less. Built optimised, as a host runs:
/// `t test workspace-write-cost`.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measured in an optimised build, by the workspace-write-cost check"]
async fn a_start_of_seven_workspaces_takes_its_cpu_budget() {
    let budget = std::time::Duration::from_millis(SEVEN_WORKSPACES_BUDGET_MS);
    let (start, _) = start_cost(7, 300, false).await;
    eprintln!("seven workspaces of 300 records: a start takes {start:?} of CPU");
    assert!(
        start <= budget,
        "a start with seven workspaces takes at most {budget:?} of CPU, not {start:?}"
    );
}

/// What a start with one workspace of 10,000 records may take, in milliseconds of CPU.
#[cfg(feature = "device-keys")]
const TEN_THOUSAND_RECORDS_BUDGET_MS: u64 = 1_000;
/// What a start with seven workspaces may take, in milliseconds of CPU.
#[cfg(feature = "device-keys")]
const SEVEN_WORKSPACES_BUDGET_MS: u64 = 3_000;

/// A record the workspace holds nothing of answers at once: a read waits for a record on its
/// way, never for one that is not.
#[tokio::test]
async fn a_record_the_workspace_holds_none_of_answers_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let made = server
        .workspaces()
        .create("Silent")
        .await
        .expect("the workspace is made");
    let read = server
        .workspaces()
        .resource_document(&made.workspace, "test.app", "never-written");
    tokio::pin!(read);
    let waker = std::task::Waker::noop();
    let mut context = std::task::Context::from_waker(waker);
    let answered = std::future::Future::poll(read.as_mut(), &mut context);
    let std::task::Poll::Ready(answered) = answered else {
        panic!("a record the workspace holds none of is answered by the first read");
    };
    assert!(
        answered.expect("the record reads").is_none(),
        "the workspace holds none of the record"
    );
}
