//! The clipboard history as the person's records: a history near its bounds crosses to their
//! next device as frames far under the frame limit, one copy writes only its own record, and a
//! write the workspace refuses is said in words.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use collab_types::store::wire::{Command, Reply};
use settings_sections::in_memory::Workspaces;
use settings_sections::workspace::Stores as _;
use settings_store::clipboard_history::{KIND, MAX_COPIES, record_id};
use settings_store::placement::Holder;
use tilo_compositor::clipboard_history::Copy;
use tilo_lock::MutexRecover as _;

use super::{Records, Store};

/// One frame a store command crossed in: its bytes each way, and the records a write named.
pub(in crate::clipboard) struct Frame {
    pub(in crate::clipboard) asked: usize,
    pub(in crate::clipboard) answered: usize,
    pub(in crate::clipboard) wrote: Vec<String>,
}

/// The person's workspace in memory, shared by every device a test starts, with the content
/// shelf beside it: what each device's records read and write, and every frame they crossed in.
#[derive(Clone)]
pub(in crate::clipboard) struct Workspace {
    store: Arc<Workspaces>,
    content: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    pub(in crate::clipboard) frames: Arc<Mutex<Vec<Frame>>>,
    /// Why the shelf refuses bytes, when it does.
    pub(in crate::clipboard) refusing: Arc<Mutex<Option<String>>>,
}

impl Workspace {
    pub(in crate::clipboard) fn new() -> Self {
        Self {
            store: Workspaces::new(),
            content: Arc::default(),
            frames: Arc::default(),
            refusing: Arc::default(),
        }
    }

    /// The copies' records the workspace holds, by id.
    pub(in crate::clipboard) fn records(&self) -> Vec<String> {
        match self.store.command(
            Holder::Person,
            Command::Newest {
                within: settings_store::clipboard_history::WITHIN.to_owned(),
                limit: 4096,
            },
        ) {
            Ok(Reply::Newest { versions, .. }) => versions
                .into_iter()
                .filter(|(kind, id, _)| {
                    kind == KIND && self.store.content(Holder::Person, id, KIND).is_some()
                })
                .map(|(_, id, _)| id)
                .collect(),
            other => panic!("the records do not read: {other:?}"),
        }
    }

    /// Every content kept on the shelf.
    pub(in crate::clipboard) fn kept(&self) -> Vec<Vec<u8>> {
        self.content.lock_recover().values().cloned().collect()
    }
}

/// The records a write names.
fn written(command: &Command) -> Vec<String> {
    match command {
        Command::Put { id, .. } | Command::Edit { id, .. } | Command::Remove { id, .. } => {
            vec![id.clone()]
        }
        Command::Batch(steps) => steps.iter().flat_map(written).collect(),
        _ => Vec::new(),
    }
}

impl Store for Workspace {
    fn command(&self, command: Command) -> Result<Reply, String> {
        let asked = serde_json::to_vec(&command)
            .expect("a command encodes")
            .len();
        let wrote = written(&command);
        let reply = self.store.command(Holder::Person, command)?;
        let answered = serde_json::to_vec(&reply).expect("a reply encodes").len();
        self.frames.lock_recover().push(Frame {
            asked,
            answered,
            wrote,
        });
        Ok(reply)
    }

    fn keep(&self, bytes: &[u8]) -> Result<String, String> {
        let refusing = self.refusing.lock_recover().clone();
        if let Some(why) = refusing {
            return Err(why);
        }
        let hash = tilo_content::hash_bytes(bytes);
        self.content
            .lock_recover()
            .insert(hash.clone(), bytes.to_vec());
        Ok(hash)
    }

    fn read(&self, hash: &str) -> Option<Vec<u8>> {
        self.content.lock_recover().get(hash).cloned()
    }
}

/// A device of the person's: its key, and its records over `workspace`.
pub(in crate::clipboard) fn device(workspace: &Workspace, key: u8) -> Records {
    Records::start(
        Arc::new(workspace.clone()),
        hex::encode([key; 32]),
        hex::encode([0x50; 32]),
        Arc::new(|| {}),
    )
}

/// What `records` hold once `done` says they are there.
fn until(what: &str, records: &Records, done: impl Fn(&[Copy]) -> bool) -> Vec<Copy> {
    let deadline = tilo_test_env::hang_deadline();
    let mut latest = Vec::new();
    loop {
        if let Some(copies) = records.take() {
            latest = copies;
        }
        if done(&latest) {
            return latest;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{what} never happened: {} copies",
            latest.len()
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// A picture of `size` bytes, different for each `seed`.
fn picture(seed: u32, size: usize) -> Copy {
    let mut bytes: Vec<u8> = (0..size)
        .map(|at| u8::try_from(at % 251).unwrap_or(0))
        .collect();
    bytes.splice(0..4, seed.to_be_bytes());
    Copy::new("image/png", bytes, 1_761_900_000_000 + u64::from(seed))
}

#[test]
fn a_history_near_its_bounds_crosses_in_small_frames_and_one_copy_writes_only_itself() {
    let workspace = Workspace::new();
    let laptop = device(&workspace, 0x11);
    // A history one short of its bounds, every copy a picture past 64 KiB: 3.9 MiB of pictures.
    let near = MAX_COPIES - 1;
    for seed in 0..near {
        laptop.keep(picture(u32::try_from(seed).expect("a seed"), 80 * 1024));
    }
    until("the laptop's copies kept", &laptop, |copies| {
        copies.len() == near
    });

    // The person's desk reads them: every copy, its bytes whole, from the laptop.
    let desk = device(&workspace, 0x22);
    let crossed = until("the copies on the desk", &desk, |copies| {
        copies.len() == near
    });
    assert!(
        crossed.iter().all(|copy| copy.bytes.len() == 80 * 1024
            && copy.from.as_deref() == Some(hex::encode([0x11; 32]).as_str())),
        "each copy arrives whole, saying the device it was copied on"
    );
    let limit = tilo_actions::remote::MAX_REMOTE_ACTION_FRAME_BYTES;
    let largest = workspace
        .frames
        .lock_recover()
        .iter()
        .map(|frame| frame.asked.max(frame.answered))
        .max()
        .expect("frames crossed");
    assert!(
        largest * 16 < limit,
        "the largest frame, {largest} bytes, is far under the {limit}-byte limit: no copy's \
         bytes ride a record"
    );

    // One copy more writes its own record and nothing else.
    workspace.frames.lock_recover().clear();
    let last = picture(9_999, 80 * 1024);
    let id = record_id(&last.key());
    laptop.keep(last);
    until("the last copy kept", &laptop, |copies| {
        copies.len() == MAX_COPIES
    });
    let wrote: Vec<String> = workspace
        .frames
        .lock_recover()
        .iter()
        .flat_map(|frame| frame.wrote.clone())
        .collect();
    assert!(
        !wrote.is_empty() && wrote.iter().all(|written| *written == id),
        "one copy writes only its own record: {wrote:?}"
    );
    assert_eq!(workspace.records().len(), MAX_COPIES);
}

#[test]
fn pinned_copies_survive_the_bounds_and_the_oldest_unpinned_go() {
    let workspace = Workspace::new();
    let laptop = device(&workspace, 0x11);
    let mut pinned = picture(0, 1024);
    pinned.pinned = true;
    let pinned_key = pinned.key();
    laptop.keep(pinned);
    for seed in 1..=u32::try_from(MAX_COPIES).expect("the bounds") + 2 {
        laptop.keep(picture(seed, 1024));
    }
    let copies = until("the history at its bounds", &laptop, |copies| {
        copies.len() == MAX_COPIES + 1
    });
    assert!(
        copies
            .iter()
            .any(|copy| copy.key() == pinned_key && copy.pinned),
        "the pinned copy, the oldest, stays"
    );
    assert!(
        !copies
            .iter()
            .any(|copy| copy.key() == picture(1, 1024).key()),
        "the oldest unpinned copies went for room"
    );
}

#[test]
fn a_copy_the_workspace_refuses_is_said_in_words() {
    let workspace = Workspace::new();
    *workspace.refusing.lock_recover() = Some("the device's disk is full".to_owned());
    let laptop = device(&workspace, 0x11);
    laptop.keep(picture(1, 100 * 1024));
    let deadline = tilo_test_env::hang_deadline();
    let refused = loop {
        let refused = laptop.take_refused();
        if !refused.is_empty() {
            break refused;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the refusal never came"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(
        refused,
        ["The copy's bytes were not kept: the device's disk is full"],
        "the person hears why the copy was not kept"
    );
    assert!(
        workspace.records().is_empty(),
        "no record names bytes that were not kept"
    );
    let here = until("the copy still here", &laptop, |copies| copies.len() == 1);
    assert_eq!(
        here[0].key(),
        picture(1, 100 * 1024).key(),
        "the copy the workspace refused is still this device's to paste"
    );
}
