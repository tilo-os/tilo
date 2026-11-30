//! What this server keeps of an agent's ask while its person is asked about
//! it in a conversation.
//!
//! An answer is carried out at most once. Whoever reads it claims the ask
//! first ([`PersonServices::claim_ask`]), which is written down before anything
//! is done: a second reader is refused, and a server that stopped in the middle
//! finds the ask started and does not start it again.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::remote::asking::{Asked, Words};
use tilo_lock::MutexRecover as _;

use crate::PersonServices;
use crate::person_doc_store::{read_json_bounded, write_json_bounded};

/// The most asks that wait for one person at a time.
pub const MAX_OPEN_ASKS: usize = 32;
/// Maximum persisted size of one kept ask JSON file (1 MiB).
const MAX_ASK_BYTES: u64 = 1024 * 1024;

/// What [`PersonServices::claim_ask`] refuses a second reader of one answer with.
pub const CARRIED_OUT: &str = "That answer was carried out already";
/// What it refuses an ask this server keeps nothing under with.
pub const NOTHING_WAITS: &str = "Nothing waits for an answer under that question";
/// What [`PersonServices::keep_ask`] refuses one more than [`MAX_OPEN_ASKS`] with.
pub const TOO_MANY_WAIT: &str = "Too many questions already wait for this person's answer";

/// An ask this server keeps while its person is asked about it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptAsk {
    pub ask: String,
    pub workspace: String,
    pub person: String,
    pub agent: String,
    pub name: String,
    pub carrier: String,
    pub kept: Value,
    #[serde(default)]
    pub always: Option<Asked>,
    #[serde(default)]
    pub words: Words,
    pub asked_in: Value,
    #[serde(default)]
    pub started: bool,
    #[serde(skip)]
    pub interrupted: bool,
    pub asked_at_ms: u64,
}

/// An ask to keep.
#[derive(Clone, Debug)]
pub struct NewAsk {
    pub workspace: String,
    pub agent: String,
    pub name: String,
    pub carrier: String,
    pub kept: Value,
    pub always: Option<Asked>,
    pub words: Words,
    pub asked_in: Value,
}

/// The asks this server keeps, read from its disk once.
#[derive(Default)]
pub(super) struct KeptAsks(Mutex<Option<Vec<KeptAsk>>>);

fn is_ask_id(ask: &str) -> bool {
    ask.len() == 32
        && ask
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn asks_dir(root: &Path) -> PathBuf {
    root.join("asking").join("asks")
}

fn ask_path(root: &Path, ask: &str) -> PathBuf {
    asks_dir(root).join(format!("{ask}.json"))
}

fn write(root: &Path, ask: &KeptAsk) -> Result<(), String> {
    write_json_bounded(
        &ask_path(root, &ask.ask),
        ask,
        MAX_ASK_BYTES,
        "kept ask exceeds size limit",
    )
}

fn read(path: &Path) -> Option<KeptAsk> {
    match read_json_bounded(path, MAX_ASK_BYTES, "kept ask exceeds size limit") {
        Ok(ask) => ask,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "a kept ask does not read");
            None
        }
    }
}

fn kept_under(people: &Path) -> Vec<KeptAsk> {
    let mut asks: Vec<KeptAsk> = std::fs::read_dir(people)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|person| {
            std::fs::read_dir(asks_dir(&person.path()))
                .into_iter()
                .flatten()
        })
        .flatten()
        .filter_map(|file| read(&file.path()))
        .filter(|ask: &KeptAsk| is_ask_id(&ask.ask))
        .map(|mut ask| {
            ask.interrupted = ask.started;
            ask
        })
        .collect();
    asks.sort_by(|a, b| {
        a.asked_at_ms
            .cmp(&b.asked_at_ms)
            .then_with(|| a.ask.cmp(&b.ask))
    });
    asks
}

impl PersonServices {
    fn with_asks<T>(&self, work: impl FnOnce(&mut Vec<KeptAsk>) -> T) -> T {
        let kept = self.asking();
        let mut asks = kept.asks.0.lock_recover();
        let open = asks.get_or_insert_with(|| kept_under(&self.dir().join("people")));
        let done = work(open);
        drop(asks);
        done
    }

    fn asked_root(&self, person: &str) -> Option<PathBuf> {
        let mut root = [0; 32];
        hex::decode_to_slice(person, &mut root).ok()?;
        Some(self.person_settings_root(&root))
    }

    pub fn keep_ask(&self, person: &[u8; 32], new: NewAsk) -> Result<Option<KeptAsk>, String> {
        let root = self.person_settings_root(person);
        let person = hex::encode(person);
        self.with_asks(|open| {
            let waits = open.iter().any(|kept| {
                kept.person == person
                    && kept.workspace == new.workspace
                    && kept.agent == new.agent
                    && kept.carrier == new.carrier
                    && kept.kept == new.kept
            });
            if waits {
                return Ok(None);
            }
            if open.iter().filter(|kept| kept.person == person).count() >= MAX_OPEN_ASKS {
                return Err(TOO_MANY_WAIT.to_owned());
            }
            let kept = KeptAsk {
                ask: hex::encode(rand::random::<[u8; 16]>()),
                workspace: new.workspace,
                person,
                agent: new.agent,
                name: new.name,
                carrier: new.carrier,
                kept: new.kept,
                always: new.always,
                words: new.words,
                asked_in: new.asked_in,
                started: false,
                interrupted: false,
                asked_at_ms: tilo_clock::unix_now_ms(),
            };
            write(&root, &kept)?;
            open.push(kept.clone());
            Ok(Some(kept))
        })
    }

    #[must_use]
    pub fn open_asks(&self, workspace: &str) -> Vec<KeptAsk> {
        self.with_asks(|open| {
            open.iter()
                .filter(|ask| ask.workspace == workspace)
                .cloned()
                .collect()
        })
    }

    pub fn claim_ask(&self, ask: &str) -> Result<KeptAsk, String> {
        let claimed = self.with_asks(|open| {
            let kept = open
                .iter_mut()
                .find(|kept| kept.ask == ask)
                .ok_or_else(|| NOTHING_WAITS.to_owned())?;
            if std::mem::replace(&mut kept.started, true) {
                return Err(CARRIED_OUT.to_owned());
            }
            Ok(kept.clone())
        })?;
        let said = self
            .asked_root(&claimed.person)
            .ok_or_else(|| NOTHING_WAITS.to_owned())
            .and_then(|root| write(&root, &claimed));
        if let Err(error) = said {
            self.forget_ask(&claimed);
            return Err(error);
        }
        Ok(claimed)
    }

    pub fn forget_ask(&self, ask: &KeptAsk) {
        self.with_asks(|open| open.retain(|kept| kept.ask != ask.ask));
        if !is_ask_id(&ask.ask) {
            return;
        }
        let Some(root) = self.asked_root(&ask.person) else {
            return;
        };
        match std::fs::remove_file(ask_path(&root, &ask.ask)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(%error, "a kept ask was not removed: it does nothing any more");
            }
        }
    }
}
