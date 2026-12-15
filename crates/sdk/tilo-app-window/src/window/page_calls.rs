//! Match the page's answers to this window's callers. Chromium sees opaque actor
//! handles. A device belongs to a particular action, so two runs of one actor
//! on different machines must be joined by sequence as well as by handle.

use std::collections::BTreeMap;

use serde_json::Value;
use tilo_page_engine::codec;
use tilo_render_protocol::patch::{PageInvoker, ToApp};
use tilo_webview::{PageActor, PageRequest, PageResourceNote};

use crate::page_runner::Page;

/// Chromium keeps the last thousand entries per tab. Forget the invokers as
/// those entries leave the log, and all of them when the engine changes.
const KEPT: usize = 1_000;

#[derive(Clone)]
pub(super) struct Author {
    handle: PageActor,
    id: String,
    device: Option<(String, String)>,
}

impl Author {
    pub(super) fn of(invoker: PageInvoker) -> Option<Self> {
        Some(Self {
            handle: PageActor::handle(&invoker.actor)?,
            id: String::from_utf8(invoker.actor.actor_bytes()).ok()?,
            device: invoker.device,
        })
    }

    pub(super) fn handle(&self) -> PageActor {
        self.handle.clone()
    }

    fn name(&self, value: &mut Value, key: &str) {
        value[key] = self.id.clone().into();
        if let Some((device, name)) = &self.device {
            value["device"] = device.clone().into();
            value["device_name"] = name.clone().into();
        }
    }
}

struct Call {
    id: u32,
    author: Option<Author>,
    /// An operation already answered. Its unnamed log read only supplies the
    /// entry that the engine recorded, never another execution of the operation.
    recorded: Option<(u64, Value)>,
}

#[derive(Default)]
pub(super) struct Calls {
    waiting: BTreeMap<u32, Call>,
    authors: BTreeMap<u64, Author>,
}

impl Calls {
    /// Completed entries still name their own verified actor on this same live
    /// page. Calls, partial answers and their request ids stay with the old wire.
    pub(super) fn keep_authors(&mut self, previous: &mut Self) {
        self.authors = std::mem::take(&mut previous.authors);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub(super) fn unfinished(self) -> impl Iterator<Item = u32> {
        self.waiting.into_values().map(|call| call.id)
    }

    pub(super) fn wait(&mut self, action: u32, id: u32, author: Option<Author>) {
        self.waiting.insert(
            action,
            Call {
                id,
                author,
                recorded: None,
            },
        );
    }

    pub(super) fn answer(&mut self, page: &Page, out: &mut Vec<ToApp>) {
        let mut page = page.borrow_mut();
        let Some(session) = page.as_mut() else { return };
        session.poll();
        for (action, result) in session.answers() {
            let Some(mut call) = self.waiting.remove(&action) else {
                continue;
            };
            let answer = if let Some((seq, mut answer)) = call.recorded.take() {
                // Log reads normally answer at once. If the log is no longer
                // available the operation still has its original outcome.
                if let Some(mut entry) =
                    result
                        .ok()
                        .and_then(|reply| reply.data)
                        .and_then(|mut data| {
                            data.get_mut("entries")?
                                .as_array_mut()?
                                .iter_mut()
                                .find(|entry| PageResourceNote::sequence(entry) == Some(seq))
                                .map(Value::take)
                        })
                    && entry.get("actor").and_then(Value::as_str)
                        == Some(call.author.as_ref().map_or("", |by| by.handle.as_str()))
                    && let Some(fields) = answer.as_object_mut()
                {
                    self.entry(&mut entry);
                    fields.insert("entry".into(), entry);
                }
                answer
            } else {
                let mut answer = codec::response(&result);
                if let Some(by) = &call.author {
                    by.name(&mut answer, "actor");
                }
                self.review(&mut answer);
                if !session.withholds_captures()
                    && let Some(seq) = answer.pointer("/record/seq").and_then(Value::as_u64)
                    && let Some(since) = seq.checked_sub(1)
                {
                    if let Some(by) = &call.author {
                        self.authors.insert(seq, by.clone());
                        while self.authors.len() > KEPT {
                            self.authors.pop_first();
                        }
                    }
                    // An actor's own log read advances its view of others' work.
                    // This read is the window's and must leave that view alone.
                    let read = session.ask(None, PageRequest::Log { since });
                    call.recorded = Some((seq, answer));
                    self.waiting.insert(read, call);
                    continue;
                }
                answer
            };
            out.push(ToApp::PageAnswer {
                request_id: call.id,
                answer: answer.to_string().into_bytes(),
            });
        }
    }

    fn review(&self, answer: &mut Value) {
        if let Some(others) = answer
            .pointer_mut("/record/others")
            .and_then(Value::as_array_mut)
        {
            for entry in others {
                self.entry(entry);
            }
        }
        let Some(data) = answer.get_mut("data") else {
            return;
        };
        // Only the action log has a waiting count. Console and network
        // entries have a different schema and are left alone.
        if data.get("waiting").is_some() {
            if let Some(entries) = data.get_mut("entries").and_then(Value::as_array_mut) {
                for entry in entries {
                    self.entry(entry);
                }
            }
            if let Some(running) = data.get_mut("running") {
                self.entry(running);
            }
        }
        if let Some(fields) = data.get_mut("fields").and_then(Value::as_array_mut) {
            for field in fields {
                if let Some(set) = field.get_mut("set") {
                    self.identify(set, "by");
                }
            }
            if let Some(counts) = data.get_mut("counts")
                && let Some(actions) = counts.get("action")
            {
                counts["actions"] = actions.clone();
            }
        }
    }

    fn entry(&self, entry: &mut Value) {
        let Some(fields) = entry.as_object_mut() else {
            return;
        };
        if fields.get("secret").and_then(Value::as_bool) == Some(true)
            || fields.get("ok").and_then(Value::as_bool) != Some(true)
        {
            for key in ["text", "values", "answers"] {
                fields.remove(key);
            }
        }
        // 'action' is a keyword in tilolang. Keep the engine's spelling too.
        if let Some(action) = fields.get("action").cloned() {
            fields.insert("operation".into(), action);
        }
        self.identify(entry, "actor");
    }

    fn identify(&self, value: &mut Value, key: &str) {
        let at = PageResourceNote::sequence(value);
        let Some(fields) = value.as_object_mut() else {
            return;
        };
        // The page and the engine cannot vouch for anyone's device. A
        // missing or mismatched sequence must never pick a newer run.
        for untrusted in ["device", "device_name", "device_unknown"] {
            fields.remove(untrusted);
        }
        let Some(handle) = fields
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        if let Some(author) = at.and_then(|seq| self.authors.get(&seq))
            && author.handle.as_str() == handle
        {
            author.name(value, key);
        } else {
            fields.remove(key);
            fields.insert("device_unknown".into(), true.into());
        }
    }
}
