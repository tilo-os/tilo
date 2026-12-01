//! The workspace's emoji as every framework window offers them to its views
//! ([`tilo_ui_base::workspace_emoji`]): the workspace's emoji record, opened
//! from the records every app of the workspace opens
//! ([`WorkspaceResources`]) and registered against the window's wake scope,
//! so `:name:` draws the same picture in any app.
//!
//! The record is Chat's: the workspace's grants on Chat's node decide every
//! change to it, here as on the server, whichever window makes it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use tilo_actions::{ActionContext, ActionInvoker, verdicts::LivePermissions};
use tilo_process_services::wake::WakeHandle;
use tilo_resource::{Invoke, Resource};
use tilo_ui_base::permissions::TreePath;
use tilo_ui_base::{
    workspace_emoji::Adding, workspace_emoji::CustomEmoji, workspace_emoji::EmojiSource,
    workspace_emoji::Small, workspace_emoji::WorkspaceEmoji, workspace_emoji::make_small,
};
use tilo_workspace_emoji::{OWNER, WorkspaceEmoji as Record, workspace_emoji as actions};
use ui_app::automerge::ChangeHash;
use ui_app::resource::StoredResource;
use ui_app::resource::workspace::WorkspaceResources;

type State = <Record as Resource>::State;

// The record checks what the toolkit makes small: one limit for both.
const _: () = assert!(
    tilo_workspace_emoji::MAX_IMAGE_BYTES == tilo_ui_base::workspace_emoji::MAX_IMAGE_BYTES
);
const _: () = assert!(tilo_workspace_emoji::MAX_EMOJI == tilo_ui_base::workspace_emoji::MAX_EMOJI);

/// The most a chosen file may be before it is made small.
const MAX_CHOSEN_BYTES: usize = 8 * 1024 * 1024;

/// What the window read of the record last: at which heads, as which state
/// and emoji, and how many reads that changed came before.
struct Read {
    heads: Vec<ChangeHash>,
    revision: u64,
    state: Rc<State>,
    emoji: Rc<WorkspaceEmoji>,
}

/// A change waiting for the record's store, which was in use when it was
/// asked for (a pass of the view reads the app's store, which the record
/// shares), with what to do once it was made or refused.
struct Waiting {
    action: Invoke<Record>,
    then: Box<dyn FnOnce(Result<(), String>)>,
}

/// A window's source of the workspace's emoji.
pub(crate) struct WindowEmoji {
    /// This source, for what settles after the call that asked for it.
    me: std::rc::Weak<Self>,
    records: WorkspaceResources,
    permissions: Option<LivePermissions>,
    wake: WakeHandle,
    /// The app whose window holds the record, as its changes name where
    /// they were made.
    app_id: &'static str,
    /// The record, once a view asked for it: a window that draws no emoji
    /// opens none.
    record: RefCell<Option<Rc<StoredResource>>>,
    read: RefCell<Option<Read>>,
    waiting: RefCell<Vec<Waiting>>,
    /// Pictures the person chose, waiting for the chooser's answer.
    choosing: RefCell<Vec<tilo_process_services::portal::OpenFileChannel>>,
    /// What became of the last picture chosen, and how many were settled.
    added: RefCell<(u64, Option<Adding>)>,
}

impl WindowEmoji {
    fn record(&self) -> Option<Rc<StoredResource>> {
        if let Some(record) = self.record.borrow().as_ref() {
            return Some(Rc::clone(record));
        }
        // The record is founded alike on every device from its declared type, so the store
        // learns the type before it is asked to found it.
        if let Ok(store) = self.records.store_of(OWNER) {
            store.declare_type(Record::KIND, Record::surface);
        }
        let opened = self.records.open_resource(OWNER, Record::KIND, &|doc| {
            Record::initialize(doc).map_err(|error| error.to_string())
        });
        let record = match opened {
            Ok(record) => record,
            // The store wakes the window once the record is here, or whatever holds it lets go.
            Err(
                ui_app::resource::ResourceOpenError::Arriving
                | ui_app::resource::ResourceOpenError::Busy,
            ) => return None,
            Err(error) => {
                tracing::warn!(%error, "the workspace's emoji are unavailable");
                return None;
            }
        };
        self.bring_up(&record);
        record.wake_on_arrival(self.wake.clone());
        let record = Rc::new(record);
        *self.record.borrow_mut() = Some(Rc::clone(&record));
        Some(record)
    }

    /// The record, once a view opened it, as the window's runtime syncs it
    /// on its own route: a change made anywhere else arrives in it.
    pub(crate) fn kept_beside(&self) -> Option<ui_app::history_mode::HistoryOwner> {
        self.record
            .borrow()
            .as_ref()
            .map(|record| record.history_owner())
    }

    /// Bring `record` to the version this build reads, as every holder of
    /// it does before reading it: a record kept by an older build is
    /// rewritten once, the same change on every device.
    fn bring_up(&self, record: &StoredResource) {
        if record.read(tilo_resource::evolution::needs_migrate::<Record>) != Some(true) {
            return;
        }
        let id = record.checkout().id.route().to_owned();
        let migrated = self
            .records
            .store_of(OWNER)
            .map(|store| store.workspace())
            .map_err(|error| error.to_string())
            .and_then(|workspace| {
                record.edit(false, |doc| {
                    tilo_resource::founding::bring_up_resource::<Record>(&workspace, &id, doc)
                        .map_err(|error| error.to_string())
                })
            });
        if let Err(error) = migrated {
            tracing::warn!(%error, "the workspace's emoji did not migrate");
        }
    }

    /// The record as last read, read again when it moved. `None` while it
    /// is not open or its store is in use and it was never read.
    fn current(&self) -> Option<std::cell::Ref<'_, Read>> {
        let record = self.record()?;
        let heads = record.heads();
        let moved = self
            .read
            .borrow()
            .as_ref()
            .is_none_or(|read| read.heads != heads);
        if moved && let Some(Ok(reader)) = record.read(tilo_resource::Reader::<Record>::read) {
            let state = Rc::clone(reader.state());
            let emoji = Rc::new(WorkspaceEmoji::new(
                state
                    .emoji
                    .iter()
                    .map(|(name, emoji)| CustomEmoji {
                        name: name.clone(),
                        image: Arc::from(emoji.image.bytes()),
                    })
                    .collect(),
            ));
            let mut read = self.read.borrow_mut();
            let revision = read
                .as_ref()
                .map_or(1, |read| read.revision.wrapping_add(1));
            *read = Some(Read {
                heads,
                revision,
                state,
                emoji,
            });
        }
        std::cell::Ref::filter_map(self.read.borrow(), Option::as_ref).ok()
    }

    /// Whether the workspace's grants let the window's person invoke `verb`
    /// on the record.
    fn may(&self, verb: &str) -> bool {
        let Some(record) = self.record() else {
            return false;
        };
        let declarations = Record::declarations();
        let Some(declared) = declarations.iter().find(|decl| decl.id == verb) else {
            return false;
        };
        let node = tilo_actions::action_node(
            &TreePath::root(),
            OWNER,
            Record::KIND,
            record.checkout().id.route(),
            declared.field,
            verb,
        );
        self.permissions.as_ref().is_none_or(|permissions| {
            permissions.permits(&ui_app::shown_actions::ShownAction::at(node, declared.kind))
        })
    }

    /// Make `invoke` one change of the record, attributed to the person,
    /// once the grants admit it: at once, or once the record's store is
    /// free, with `then` told how it went.
    fn invoke_then(&self, invoke: Invoke<Record>, then: impl FnOnce(Result<(), String>) + 'static) {
        let verb = invoke.id;
        if !self.may(verb) {
            then(Err(self.refused()));
            return;
        }
        if let Some(result) = self.apply(&invoke) {
            then(result);
        } else {
            self.waiting.borrow_mut().push(Waiting {
                action: invoke,
                then: Box::new(then),
            });
            self.wake.wake();
        }
    }

    /// Apply `invoke` to the record: `None` while its store is in use.
    fn apply(&self, invoke: &Invoke<Record>) -> Option<Result<(), String>> {
        let Some(record) = self.record() else {
            return Some(Err(unavailable()));
        };
        let action = match invoke.build(tilo_resource::origin_now_ms()) {
            Ok(action) => action,
            Err(error) => return Some(Err(error)),
        };
        let encoded = match tilo_resource::encode::<Record>(&action) {
            Ok(encoded) => encoded,
            Err(error) => return Some(Err(error.to_string())),
        };
        let invoker = ui_app::invocation_scope::current_invoker()
            .unwrap_or_else(|| ActionInvoker::member(self.records.author().clone()));
        let actor = invoker.acting.by.actor_bytes();
        let change = tilo_actions::Action::change_kind(&action);
        let context = ActionContext::for_resource(Record::KIND, Record::KIND, Record::LABEL)
            .with_app(OWNER, self.app_id)
            .with_invoker(invoker)
            .with_change(change);
        let edited = record.try_edit(change == tilo_actions::ChangeKind::Content, |doc| {
            let writer = ui_app::history_source::authors::device_actor(&actor, doc.get_actor());
            tilo_actions::apply_local_with_context(
                doc,
                &action,
                encoded.clone(),
                Some(&writer),
                context.clone(),
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
        });
        match edited {
            Ok(result) => Some(result),
            Err(unavailable) if unavailable.is_momentary() => None,
            Err(unavailable) => Some(Err(unavailable.to_string())),
        }
    }

    fn refused(&self) -> String {
        let why = tilo_ui_base::i18n::widget_text("workspace-emoji-not-allowed");
        match &self.permissions {
            Some(permissions) => permissions.refused(why),
            None => why,
        }
    }

    /// Make the changes that waited for the record's store, and take up
    /// what the chooser answered and add each picture chosen: once a frame,
    /// from the window's refresh.
    pub(crate) fn settle(&self) {
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        let mut left = Vec::new();
        for entry in waiting {
            if !left.is_empty() {
                left.push(entry);
                continue;
            }
            match self.apply(&entry.action) {
                Some(result) => (entry.then)(result),
                None => left.push(entry),
            }
        }
        if !left.is_empty() {
            left.append(&mut self.waiting.borrow_mut());
            *self.waiting.borrow_mut() = left;
            self.wake.wake();
        }
        if self.choosing.borrow().is_empty() {
            return;
        }
        let mut chosen = Vec::new();
        self.choosing
            .borrow_mut()
            .retain(|channel| match channel.try_recv() {
                Ok(tilo_process_services::portal::OpenFileOutcome::Opened(opened)) => {
                    let name = opened.display_name().to_owned();
                    let mut file = opened.into_file();
                    let mut bytes = Vec::new();
                    match std::io::Read::read_to_end(&mut file, &mut bytes) {
                        Ok(_) if bytes.len() <= MAX_CHOSEN_BYTES => chosen.push((name, bytes)),
                        Ok(_) => {
                            tracing::warn!(%name, "the picture is larger than an emoji may be");
                        }
                        Err(error) => {
                            tracing::warn!(%name, %error, "the chosen picture could not be read");
                        }
                    }
                    false
                }
                Ok(tilo_process_services::portal::OpenFileOutcome::Failed(error)) => {
                    tracing::warn!(%error, "no picture was chosen for an emoji");
                    self.settled(Adding::Failed(error));
                    false
                }
                Ok(tilo_process_services::portal::OpenFileOutcome::Cancelled)
                | Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
            });
        for (chosen_name, bytes) in chosen {
            let stem = chosen_name
                .rsplit_once('.')
                .map_or(chosen_name.as_str(), |(stem, _)| stem);
            let Some(name) = self.current().and_then(|read| read.state.free_name(stem)) else {
                self.failed(&chosen_name, unavailable());
                continue;
            };
            let small = make_small(&bytes);
            let Small::Ready(png) = small else {
                let refusal = small.refusal();
                self.failed(&chosen_name, refusal.unwrap_or_default());
                continue;
            };
            let me = self.me.clone();
            let shown_name = name.clone();
            self.invoke_then(add_emoji(&name, png), move |added| {
                let Some(me) = me.upgrade() else {
                    return;
                };
                match added {
                    Ok(()) => me.settled(Adding::Added(name)),
                    Err(error) => me.failed(&shown_name, error),
                }
            });
        }
    }

    fn failed(&self, file: &str, error: String) {
        tracing::warn!(%error, %file, "the chosen picture was not added as an emoji");
        self.settled(Adding::Failed(error));
    }

    fn settled(&self, adding: Adding) {
        let mut added = self.added.borrow_mut();
        *added = (added.0.wrapping_add(1), Some(adding));
    }

    /// Make `invoke` now, or say why not: what a person's own press asks.
    fn invoke_now(&self, invoke: Invoke<Record>) -> Result<(), String> {
        let answer = Rc::new(RefCell::new(None));
        let answered = Rc::clone(&answer);
        self.invoke_then(invoke, move |result| *answered.borrow_mut() = Some(result));
        let result = answer.borrow_mut().take();
        // A change waiting for the store is made with the next frame.
        result.unwrap_or(Ok(()))
    }
}

impl EmojiSource for WindowEmoji {
    /// Read as the record stands now, read again only when it moved: every
    /// line a frame lays out asks.
    fn emoji(&self) -> Rc<WorkspaceEmoji> {
        self.current()
            .map(|read| Rc::clone(&read.emoji))
            .unwrap_or_default()
    }

    fn revision(&self) -> u64 {
        self.current().map_or(0, |read| read.revision)
    }

    fn can_manage(&self) -> bool {
        self.may("add-emoji")
    }

    fn add(&self, name: &str, image: &[u8]) -> Result<(), String> {
        if !self.can_manage() {
            return Err(self.refused());
        }
        let small = make_small(image);
        let Small::Ready(png) = small else {
            return Err(small
                .refusal()
                .unwrap_or_else(|| "the picture was not made small".into()));
        };
        self.invoke_now(add_emoji(name, png))
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        let added_by = self
            .current()
            .ok_or_else(unavailable)?
            .state
            .get(name)
            .ok_or_else(|| format!("there is no emoji :{name}:"))?
            .added_by
            .clone();
        // One's own is removed as such; anyone else's is moderation, which
        // the workspace's roles decide.
        let removal = if added_by == *self.records.author() {
            Record::REMOVE_EMOJI.with(actions::RemoveEmoji { name: name.into() })
        } else {
            Record::REMOVE_ANY_EMOJI.with(actions::RemoveAnyEmoji { name: name.into() })
        };
        self.invoke_now(removal)
    }

    fn choose_and_add(&self) {
        if !self.can_manage() {
            return;
        }
        let lookup = tilo_ui_base::i18n::widget_text;
        let request = tilo_process_services::portal::PickRequest::open(
            &lookup("workspace-emoji-choose-title"),
            &lookup("workspace-emoji-choose-accept"),
        )
        .filter(
            tilo_process_services::portal::FileFilter::new(&lookup("workspace-emoji-image-files"))
                .glob("*.png")
                .glob("*.jpg")
                .glob("*.jpeg")
                .glob("*.webp")
                .mimetype("image/png")
                .mimetype("image/jpeg")
                .mimetype("image/webp"),
        )
        .max_contents_bytes(MAX_CHOSEN_BYTES)
        .thread_name("workspace-emoji-choose");
        // The chooser wakes the window it was asked in when it answers:
        // this one, whichever window's code the press ran in.
        let _window = self.wake.enter_if_open().ok();
        self.choosing.borrow_mut().push(request.send_open_handle());
    }

    fn last_added(&self) -> (u64, Option<Adding>) {
        self.added.borrow().clone()
    }
}

/// The action adding `png` as the emoji `name`.
fn add_emoji(name: &str, png: Vec<u8>) -> Invoke<Record> {
    Record::ADD_EMOJI.with(actions::AddEmoji {
        name: name.to_owned(),
        image: tilo_workspace_emoji::EmojiImage(png).to_base64(),
    })
}

/// Why nothing of the workspace's emoji can change: its record is not open.
fn unavailable() -> String {
    tilo_ui_base::i18n::widget_text("workspace-emoji-unavailable")
}

/// Register the workspace's emoji, from the records every app of the
/// workspace opens (`records`), for the window whose wake scope `window`
/// names. The registry holds it weakly: the window keeps the source, and
/// what the window held goes with it.
pub(crate) fn register(
    window: &WakeHandle,
    records: WorkspaceResources,
    permissions: Option<LivePermissions>,
    app_id: &'static str,
) -> Rc<WindowEmoji> {
    let source = Rc::new_cyclic(|me| WindowEmoji {
        me: me.clone(),
        records,
        permissions,
        wake: window.clone(),
        app_id,
        record: RefCell::default(),
        read: RefCell::default(),
        waiting: RefCell::default(),
        choosing: RefCell::default(),
        added: RefCell::default(),
    });
    tilo_ui_base::workspace_emoji::register(
        window,
        Rc::new(Held(Rc::downgrade(&source))) as Rc<dyn EmojiSource>,
    );
    source
}

/// A window's source as the registry holds it: none once the window closed.
struct Held(std::rc::Weak<WindowEmoji>);

impl Held {
    /// `read` of the window's source, `closed` once the window closed.
    fn of<T>(&self, closed: T, read: impl FnOnce(&WindowEmoji) -> T) -> T {
        self.0.upgrade().map_or(closed, |source| read(&source))
    }
}

impl EmojiSource for Held {
    fn emoji(&self) -> Rc<WorkspaceEmoji> {
        self.of(Rc::default(), WindowEmoji::emoji)
    }

    fn revision(&self) -> u64 {
        self.of(0, WindowEmoji::revision)
    }

    fn can_manage(&self) -> bool {
        self.of(false, WindowEmoji::can_manage)
    }

    fn add(&self, name: &str, image: &[u8]) -> Result<(), String> {
        self.of(Err("the window closed".into()), |source| {
            source.add(name, image)
        })
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        self.of(Err("the window closed".into()), |source| {
            source.remove(name)
        })
    }

    fn choose_and_add(&self) {
        self.of((), WindowEmoji::choose_and_add);
    }

    fn last_added(&self) -> (u64, Option<Adding>) {
        self.of((0, None), WindowEmoji::last_added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture's bytes as the record takes them: a PNG's signature, then filler.
    fn png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(64, 7);
        bytes
    }

    /// An emoji one window adds is founded in the workspace's record, which no window had opened
    /// before, and another app's window reads it from there: `:dot:` draws alike in both.
    #[test]
    fn an_emoji_added_in_one_window_is_read_in_another_apps_window() {
        let owners = ui_app::resource::ResourceOwners::in_memory();
        let window = |app_id: &'static str| {
            let records = WorkspaceResources::in_workspace(
                owners.clone(),
                "00000000-0000-4000-8000-0000000000aa".into(),
                tilo_ui_base::permissions::MemberId::person("alice"),
            );
            register(&WakeHandle::new(), records, None, app_id)
        };
        let notes = window("so.tilo.notes");
        let chat = window("so.tilo.chat");

        assert!(
            notes.can_manage(),
            "a window founds the record it offers to add to"
        );
        notes
            .invoke_now(add_emoji("dot", png()))
            .expect("the emoji is added");

        let read = chat.emoji();
        let dot = read.get("dot").expect("the other window reads the emoji");
        assert_eq!(&*dot.image, png().as_slice());
    }

    /// A 4x4 red square: a picture a person would choose for an emoji.
    const RED_SQUARE: [u8; 75] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x06, 0x00, 0x00, 0x00, 0xa9,
        0xf1, 0x9e, 0x7e, 0x00, 0x00, 0x00, 0x12, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xb8,
        0xa3, 0xa1, 0xf1, 0x1f, 0x19, 0x33, 0x90, 0x2e, 0x00, 0x00, 0x98, 0x98, 0x22, 0xb1, 0x7e,
        0xf0, 0x7c, 0x15, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    /// The picker's Add tile, pressed in a window, asks the process's chooser for a picture; the
    /// picture the person chooses becomes the workspace's emoji, named after its file, with the
    /// window's next frame.
    #[test]
    fn the_add_tile_asks_the_chooser_and_adds_the_picture_chosen() {
        let (services, chooser) = tilo_process_services::process::ProcessServices::recording();
        let _process = tilo_process_services::process::enter(&services);
        chooser.respond_to_open_file(tilo_process_services::portal::OpenFileOutcome::Opened(
            tilo_process_services::portal::OpenedFile::from_bytes(
                RED_SQUARE.to_vec(),
                "dot.png",
                std::path::PathBuf::from("dot.png"),
            ),
        ));
        let window = tilo_process_services::wake::WakeScope::new();
        let _in_window = window.enter();
        let records = WorkspaceResources::in_workspace(
            ui_app::resource::ResourceOwners::in_memory(),
            "00000000-0000-4000-8000-0000000000aa".into(),
            tilo_ui_base::permissions::MemberId::person("alice"),
        );
        let source = register(&window.handle(), records, None, "so.tilo.notes");

        // What the Add tile's press calls: the window's registered source.
        tilo_ui_base::workspace_emoji::current()
            .expect("the window offers the workspace's emoji")
            .choose_and_add();
        assert_eq!(
            chooser.pick_requests().len(),
            1,
            "the chooser is asked once"
        );
        source.settle();

        assert!(
            source.emoji().get("dot").is_some(),
            "the picture is the emoji :dot:"
        );
        assert_eq!(source.last_added().1, Some(Adding::Added("dot".into())));
    }
}

/// The workspace's emoji in a framework window as it runs, with the runtime
/// that carries each record's changes on its route.
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod window_tests {
    use std::cell::RefCell;

    use crate::prelude::*;

    use super::{OWNER, Rc, Record, WakeHandle, WorkspaceResources, add_emoji, register};

    thread_local! {
        /// The emoji the window's view read them from.
        static SOURCE: RefCell<Option<Rc<dyn tilo_ui_base::workspace_emoji::EmojiSource>>> =
            const { RefCell::new(None) };
    }

    #[derive(Model, Default)]
    pub struct Note {
        pub text: String,
    }

    #[resource(kind = "test.emoji-note", catalogue = "tests/locales")]
    impl Note {
        /// Set the text.
        #[action]
        pub fn write(&mut self, text: String) {
            self.text = text;
        }
    }

    struct NoteApp;

    impl ResourceApp for NoteApp {
        type Resource = Note;
        const ID: &'static str = "so.tilo.test-emoji-note";
        const TITLE: &'static str = "Note";

        fn view(_cx: &mut ViewCx<Note>) -> Element {
            // What a line that writes `:dot:` reads to draw it.
            let source = tilo_ui_base::workspace_emoji::current();
            if let Some(source) = &source {
                let _ = source.emoji();
            }
            SOURCE.with_borrow_mut(|held| *held = source);
            Box::new(Text::new("A dot :dot: here"))
        }
    }

    /// A picture's bytes as the record takes them.
    fn png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(64, 7);
        bytes
    }

    /// The person adds `:dot:` on another device while a note is open here: the window keeps the
    /// workspace's emoji record beside its note, so the runtime carries the record's changes to it
    /// on its route, and the note's `:dot:` draws the picture without the window opening again.
    #[test]
    fn an_emoji_added_elsewhere_after_the_window_opened_draws_in_it() {
        tilo_ui_base::i18n::I18nManager::init("en-US");
        crate::framework::testing::drive_live_frames::<NoteApp, _>((800, 600), |app| {
            app.settle();
            let source = SOURCE
                .with_borrow(Clone::clone)
                .expect("the window offers the workspace's emoji");
            assert!(source.emoji().get("dot").is_none(), "no emoji yet");

            // The records the runtime carries on their own routes beside the note.
            let kept = app
                .with_widget_mut(|root: &mut crate::framework::root::ResourceRoot| {
                    crate::framework::root::RootModel::resource_owners(root)
                })
                .expect("the window's root");
            let emoji = kept
                .into_iter()
                .find(|owner| owner.store_checkout().1.kind.as_str() == Record::KIND)
                .expect("the window keeps the workspace's emoji record on its route");

            // Another device of the person adds `:dot:` to the workspace's record.
            let laptop = register(
                &WakeHandle::new(),
                WorkspaceResources::in_workspace(
                    ui_app::resource::ResourceOwners::in_memory(),
                    crate::framework::testing::TEST_WORKSPACE.into(),
                    tilo_ui_base::permissions::MemberId::person("test-author"),
                ),
                None,
                OWNER,
            );
            laptop
                .invoke_now(add_emoji("dot", png()))
                .expect("the laptop adds the emoji");
            let sent = laptop
                .record()
                .and_then(|record| record.document())
                .expect("the laptop's record");

            // Its change arrives on the record's route, as the device's store sends it.
            let mut arrived = ui_app::automerge::AutoCommit::load(&sent).expect("the record");
            emoji
                .merge_remote(
                    ::collaboration::Incoming::Whole(&mut arrived),
                    &mut ui_app::automerge::AutoCommit::new(),
                )
                .expect("the change merges");
            app.settle();

            let dot = source.emoji();
            let dot = dot.get("dot").expect("`:dot:` draws in the open window");
            assert_eq!(&*dot.image, png().as_slice());
        })
        .expect("the window opens");
    }
}
