//! The workspace's emoji in a window that is sent them, and the chooser a window's emoji picker
//! asks for a picture to add as one.
//!
//! A window with no connection of its own (a tilolang app's, whose instance its host runs on the
//! app's connection) cannot read the workspace's emoji record: what reads it for the window sends
//! the emoji ([`SentEmoji::show`]), and what the person asks of them goes back to be made there
//! with the record's own actions ([`SentEmoji::take_asks`]).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use tilo_process_services::wake::WakeHandle;
use tilo_ui_base::workspace_emoji::{
    Adding, CustomEmoji, EmojiSource, Small, WorkspaceEmoji, make_small,
};

/// The most a chosen file may be before it is made small.
const MAX_CHOSEN_BYTES: usize = 8 * 1024 * 1024;

/// Pictures the person chose to add as emoji, waiting for the chooser's answer: what the
/// picker's Add tile asks of the process's chooser, whichever source the window has.
#[derive(Default)]
pub struct EmojiChooser(RefCell<Vec<tilo_process_services::portal::OpenFileChannel>>);

/// What the chooser answered for a picture to add as an emoji.
pub enum Chosen {
    /// A picture, by the name of its file and its bytes as chosen.
    Picture { file: String, bytes: Vec<u8> },
    /// Why none could be chosen, in the person's words.
    Failed(String),
}

impl EmojiChooser {
    /// Ask the process's chooser for a picture: its answer wakes the window `window` names, the
    /// one it was asked in, whichever window's code the press ran in.
    pub fn ask(&self, window: &WakeHandle) {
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
        let _window = window.enter_if_open().ok();
        self.0.borrow_mut().push(request.send_open_handle());
    }

    /// What the chooser answered since this was last asked: each picture chosen, or why none
    /// could be. A choice the person cancelled, and a file that does not read or is larger than
    /// any picture an emoji is made from, is none.
    #[must_use]
    pub fn take(&self) -> Vec<Chosen> {
        if self.0.borrow().is_empty() {
            return Vec::new();
        }
        let mut chosen = Vec::new();
        self.0
            .borrow_mut()
            .retain(|channel| match channel.try_recv() {
                Ok(tilo_process_services::portal::OpenFileOutcome::Opened(opened)) => {
                    let name = opened.display_name().to_owned();
                    let mut file = opened.into_file();
                    let mut bytes = Vec::new();
                    match std::io::Read::read_to_end(&mut file, &mut bytes) {
                        Ok(_) if bytes.len() <= MAX_CHOSEN_BYTES => {
                            chosen.push(Chosen::Picture { file: name, bytes });
                        }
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
                    chosen.push(Chosen::Failed(error));
                    false
                }
                Ok(tilo_process_services::portal::OpenFileOutcome::Cancelled)
                | Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
            });
        chosen
    }
}

/// The name of `file` without its extension: what an emoji made from it is named after.
#[must_use]
pub fn stem(file: &str) -> &str {
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// What a person asked of the workspace's emoji in a window that is sent them ([`SentEmoji`]),
/// for what reads them to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmojiAsk {
    /// Add `picture`, made the size of an emoji, named `name`; with `after_file`, under a free
    /// name made from `name`, the name of the file it came from.
    Add {
        name: String,
        after_file: bool,
        picture: Vec<u8>,
    },
    /// Remove the emoji `name`.
    Remove { name: String },
}

/// The workspace's emoji in a window that is sent them: a window with no connection of its own
/// (a tilolang app's, whose instance its host runs on the app's connection) shows the emoji its
/// host reads from the workspace, and what the person asks of them goes back to the host, which
/// calls the record's own actions for them. The window keeps it.
pub struct SentEmoji {
    wake: WakeHandle,
    /// The emoji as last sent, and how many times they were.
    shown: RefCell<(u64, Rc<WorkspaceEmoji>)>,
    /// Whether the person's device lets them add one, as last sent.
    may_add: std::cell::Cell<bool>,
    /// What the person asked, still to send.
    asks: RefCell<Vec<EmojiAsk>>,
    choosing: EmojiChooser,
    /// What became of the last emoji added, and how many adds were answered.
    added: RefCell<(u64, Option<Adding>)>,
}

impl SentEmoji {
    /// The emoji of the window whose wake scope `window` names, as what the window is sent says
    /// them: its views draw `:name:` from them.
    #[must_use]
    pub fn register(window: &WakeHandle) -> Rc<Self> {
        let source = Rc::new(Self {
            wake: window.clone(),
            shown: RefCell::default(),
            may_add: std::cell::Cell::new(false),
            asks: RefCell::default(),
            choosing: EmojiChooser::default(),
            added: RefCell::default(),
        });
        tilo_ui_base::workspace_emoji::register(window, Rc::clone(&source) as Rc<dyn EmojiSource>);
        source
    }

    /// The workspace's emoji as they are now, each by its name and picture, and whether the
    /// person may add one.
    pub fn show(&self, emoji: Vec<(String, Vec<u8>)>, may_add: bool) {
        self.may_add.set(may_add);
        let emoji = WorkspaceEmoji::new(
            emoji
                .into_iter()
                .map(|(name, picture)| CustomEmoji {
                    name,
                    image: Arc::from(picture),
                })
                .collect(),
        );
        let mut shown = self.shown.borrow_mut();
        *shown = (shown.0.wrapping_add(1), Rc::new(emoji));
    }

    /// How the person's last add went: added under its name, or why not.
    pub fn added(&self, added: Result<String, String>) {
        let mut settled = self.added.borrow_mut();
        let adding = match added {
            Ok(name) => Adding::Added(name),
            Err(error) => Adding::Failed(error),
        };
        *settled = (settled.0.wrapping_add(1), Some(adding));
    }

    /// What the person asked of the emoji since this was last asked, oldest first: a picture the
    /// chooser answered with since is an add of its own, made small first.
    pub fn take_asks(&self) -> Vec<EmojiAsk> {
        for chosen in self.choosing.take() {
            match chosen {
                Chosen::Picture { file, bytes } => match make_small(&bytes) {
                    Small::Ready(picture) => self.asks.borrow_mut().push(EmojiAsk::Add {
                        name: stem(&file).to_owned(),
                        after_file: true,
                        picture,
                    }),
                    small => self.added(Err(small.refusal().unwrap_or_default())),
                },
                Chosen::Failed(error) => self.added(Err(error)),
            }
        }
        std::mem::take(&mut *self.asks.borrow_mut())
    }

    fn ask(&self, ask: EmojiAsk) {
        self.asks.borrow_mut().push(ask);
        self.wake.wake();
    }
}

impl EmojiSource for SentEmoji {
    fn emoji(&self) -> Rc<WorkspaceEmoji> {
        Rc::clone(&self.shown.borrow().1)
    }

    fn revision(&self) -> u64 {
        self.shown.borrow().0
    }

    /// What the person's device says of adding one, as the host was told it: the gate decides
    /// each call, and a refused one says why.
    fn can_manage(&self) -> bool {
        self.may_add.get()
    }

    fn add(&self, name: &str, image: &[u8]) -> Result<(), String> {
        let small = make_small(image);
        let Small::Ready(picture) = small else {
            return Err(small
                .refusal()
                .unwrap_or_else(|| "the picture was not made small".into()));
        };
        self.ask(EmojiAsk::Add {
            name: name.to_owned(),
            after_file: false,
            picture,
        });
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        if self.emoji().get(name).is_none() {
            return Err(format!("there is no emoji :{name}:"));
        }
        self.ask(EmojiAsk::Remove {
            name: name.to_owned(),
        });
        Ok(())
    }

    fn choose_and_add(&self) {
        if self.can_manage() {
            self.choosing.ask(&self.wake);
        }
    }

    fn last_added(&self) -> (u64, Option<Adding>) {
        self.added.borrow().clone()
    }
}
