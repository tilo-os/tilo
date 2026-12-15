//! An approved page response stays with the engine that received it. Only a
//! completed descriptor goes to the system picker. The app sees progress and
//! a reference after a successful commit, never a scratch path or cookies.

use crate::{PageSession, PrivateProfile};
use std::collections::HashMap;
use std::fs::File;
use std::sync::mpsc::{Receiver, TryRecvError};
use tilo_webview::{SharedEngine, WebViewCommand, WebViewEvent};

/// The name and reference chosen by the person, no choice, or the failure to save it.
pub type SaveResult = Result<Option<(String, String)>, String>;

/// The window keeps the pending choice. Closing the page withdraws just that
/// choice, even if the same host picker also serves other windows.
pub struct PendingSave {
    reply: Receiver<SaveResult>,
    withdraw: Option<Box<dyn FnOnce()>>,
}

impl PendingSave {
    #[must_use]
    pub fn new(reply: Receiver<SaveResult>, withdraw: impl FnOnce() + 'static) -> Self {
        Self {
            reply,
            withdraw: Some(Box::new(withdraw)),
        }
    }
}

impl Drop for PendingSave {
    fn drop(&mut self) {
        if let Some(withdraw) = self.withdraw.take() {
            withdraw();
        }
    }
}

type Save = Box<dyn FnOnce(&str, File) -> PendingSave>;

struct Progress {
    receipt: String,
    id: u32,
    url: String,
    name: String,
    received: u64,
    total: u64,
}

impl Progress {
    fn note(&self, state: &str, path: &str, error: &str) -> String {
        serde_json::json!({
            "note": "extension_download", "transfer": self.receipt, "id": self.id,
            "url": self.url, "name": self.name,
            "state": state, "received": self.received, "total": self.total, "path": path, "error": error,
        }).to_string()
    }
}

struct Transfer {
    // Chromium ids can repeat in a different window, or after a restart.
    receipt: String,
    save: Save,
    step: Option<u64>,
}

#[derive(Default)]
pub(super) struct Transfers {
    uses_picker: bool,
    running: HashMap<u32, Transfer>,
    choosing: Vec<(PendingSave, Progress)>,
}

impl PageSession {
    /// Continue the transfer the person approved in this window. The chooser's
    /// reply will wake the same window, even if the page has stopped painting.
    ///
    /// # Errors
    /// No such offer is waiting for a person in this window.
    pub fn save_download(
        &mut self,
        id: u32,
        save: impl FnOnce(&str, File) -> PendingSave + 'static,
    ) -> Result<(), String> {
        if !self.prompts.offers_download(id)
            || self.downloads.running.contains_key(&id)
            || matches!(self.private_profile, Some(PrivateProfile::Visitor(_)))
        {
            return Err("This download is no longer available".to_owned());
        }
        self.downloads.uses_picker = true;
        self.downloads.running.insert(
            id,
            Transfer {
                receipt: uuid::Uuid::new_v4().to_string(),
                save: Box::new(save),
                step: None,
            },
        );
        self.engine.send(WebViewCommand::SaveDownload { id });
        Ok(())
    }

    /// Stop a transfer the engine of this window is still receiving.
    ///
    /// # Errors
    /// The transfer ended or belongs to a different window.
    pub fn cancel_download(&self, receipt: &str) -> Result<(), String> {
        let (&id, _) = self
            .downloads
            .running
            .iter()
            .find(|(_, transfer)| transfer.receipt == receipt)
            .ok_or_else(|| "This download is no longer running in this window".to_owned())?;
        self.engine
            .send(WebViewCommand::CancelDownload { id: id.to_string() });
        Ok(())
    }
}

impl Transfers {
    pub(super) fn pending(&self) -> bool {
        !self.running.is_empty() || !self.choosing.is_empty()
    }

    pub(super) const fn uses_picker(&self) -> bool {
        self.uses_picker
    }

    pub(super) fn update(
        &mut self,
        event: &WebViewEvent,
        engine: &SharedEngine,
        notes: &mut Vec<String>,
    ) {
        let WebViewEvent::DownloadUpdated {
            id,
            state,
            name,
            url,
            retryable,
            received,
            total,
            error,
            approved,
            ..
        } = event
        else {
            return;
        };
        let Some(mut transfer) = self.running.remove(id) else {
            return;
        };
        if !approved {
            return;
        }
        let progress = Progress {
            id: *id,
            receipt: transfer.receipt.clone(),
            name: name.clone(),
            url: if *retryable {
                url.clone()
            } else {
                String::new()
            },
            received: *received,
            total: *total,
        };
        match state.as_str() {
            "progress" => {
                let step = received.saturating_mul(10).checked_div(*total).unwrap_or(0);
                let changed = transfer.step.replace(step) != Some(step);
                self.running.insert(*id, transfer);
                if changed {
                    notes.push(progress.note(state, "", ""));
                }
            }
            "complete" => {
                if let Ok(source) = engine.take_completed_download(*id) {
                    notes.push(progress.note("choosing", "", ""));
                    self.choosing
                        .push(((transfer.save)(name, source), progress));
                } else {
                    notes.push(progress.note(
                        "failed",
                        "",
                        "The downloaded file could not be read",
                    ));
                }
            }
            _ => notes.push(progress.note(state, "", error)),
        }
    }

    pub(super) fn poll(&mut self, notes: &mut Vec<String>) {
        self.choosing.retain_mut(|(pending, progress)| {
            let outcome = match pending.reply.try_recv() {
                Ok(outcome) => {
                    pending.withdraw = None;
                    outcome
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => Err("The save dialog closed".to_owned()),
            };
            let note = match outcome {
                Ok(Some((name, reference))) => {
                    progress.name = name;
                    progress.note("complete", &reference, "")
                }
                Ok(None) => progress.note("cancelled", "", ""),
                Err(why) => progress.note("failed", "", &why),
            };
            notes.push(note);
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};
    use tilo_webview::{FrameSlot, WebViewEngine, test_engine::TestEngine};

    struct WithFile(Arc<TestEngine>);

    impl WebViewEngine for WithFile {
        fn send(&self, cmd: WebViewCommand) {
            self.0.send(cmd);
        }
        fn frames(&self) -> FrameSlot {
            self.0.frames()
        }
        fn drain_events(&self) -> Vec<WebViewEvent> {
            self.0.drain_events()
        }
        fn take_completed_download(&self, id: u32) -> std::io::Result<File> {
            if id != 7 {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            File::open(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        }
    }

    #[test]
    fn closing_a_page_withdraws_its_pending_file_choice() {
        let engine = TestEngine::new();
        let mut session = PageSession::new(Arc::new(WithFile(engine.clone())));
        engine.push_event(WebViewEvent::NativeDownloadRequested {
            id: 7,
            url: "https://example.org/document".into(),
            name: "report.pdf".into(),
        });
        session.poll();
        let (answer, reply) = mpsc::channel();
        let (owner, withdrawn) = mpsc::channel();
        session
            .save_download(7, move |_, _| {
                PendingSave::new(reply, move || owner.send(()).unwrap())
            })
            .unwrap();
        engine.push_event(WebViewEvent::DownloadUpdated {
            id: 7,
            state: "complete".into(),
            name: "report.pdf".into(),
            url: "https://example.org/document".into(),
            path: String::new(),
            approved: true,
            extension: false,
            retryable: true,
            received: 8,
            total: 8,
            error: String::new(),
        });
        session.poll();
        assert!(matches!(withdrawn.try_recv(), Err(TryRecvError::Empty)));
        drop(session);
        assert_eq!(withdrawn.try_recv(), Ok(()));
        assert!(
            answer
                .send(Ok(Some(("late".into(), "chosen/42".into()))))
                .is_err()
        );
    }

    #[test]
    fn a_window_reports_a_save_only_after_the_chooser_commits_this_transfer() {
        let engine = TestEngine::new();
        let mut session = PageSession::new(Arc::new(WithFile(engine.clone())));
        let report = |state: &str, approved| WebViewEvent::DownloadUpdated {
            id: 7,
            state: state.into(),
            path: "/temporary/file".into(),
            name: "Cedar.txt".into(),
            url: "https://example.org/non-repeatable".into(),
            retryable: false,
            received: 10,
            total: 10,
            error: String::new(),
            extension: false,
            approved,
        };
        engine.push_event(report("cancelled", false));
        session.poll();
        assert!(session.notes().is_empty());
        assert!(session.save_download(7, |_, _| panic!()).is_err());
        engine.push_event(WebViewEvent::NativeDownloadRequested {
            id: 7,
            url: "https://example.org/non-repeatable".into(),
            name: "Cedar.txt".into(),
        });
        session.poll();
        let (send, receive) = mpsc::channel();
        session
            .save_download(7, move |suggested, file| {
                assert_eq!(suggested, "Cedar.txt");
                assert!(file.metadata().unwrap().is_file());
                PendingSave::new(receive, || panic!("a settled choice was withdrawn"))
            })
            .unwrap();
        assert!(matches!(
            engine.commands().last(),
            Some(WebViewCommand::SaveDownload { id: 7 })
        ));
        assert!(session.save_download(7, |_, _| panic!()).is_err());
        engine.push_event(report("progress", true));
        session.poll();
        let notes = session.notes();
        let progress: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
        assert_eq!(progress["state"], "progress");
        assert_eq!(progress["url"], "", "a one-use request cannot be retried");
        let receipt = progress["transfer"].as_str().unwrap();
        let other = PageSession::new(TestEngine::new());
        assert!(other.cancel_download(receipt).is_err());
        engine.push_event(report("complete", true));
        session.poll();
        let notes = session.notes();
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("choosing"));
        assert!(!notes[0].contains("temporary"));
        assert!(session.cancel_download(receipt).is_err());
        session.poll();
        assert!(
            session.notes().is_empty(),
            "still waiting for the person's choice"
        );
        send.send(Ok(Some(("Maple.txt".into(), "chosen/42".into()))))
            .unwrap();
        session.poll();
        let notes = session.notes();
        let saved: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
        assert_eq!(saved["name"], "Maple.txt");
        assert_eq!(saved["state"], "complete");
        assert_eq!(saved["path"], "chosen/42");
        assert_eq!(saved["transfer"], receipt);
        engine.push_event(report("complete", true));
        session.poll();
        assert!(session.notes().is_empty());
    }
}
