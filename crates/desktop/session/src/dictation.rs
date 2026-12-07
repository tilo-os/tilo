//! Dictation in the session: the microphone the person allows per dictation,
//! the recognizer behind it, and the field the words go into.
//!
//! The dictation itself is [`tilo_dictation`]'s: it holds the recognizer, the
//! microphone and the per-dictation consent, and publishes its status as a
//! resource beside the session's other services. This module is the session's
//! part of it: it carries the person's keys and the card's answers into the
//! service, says where the dictation stands on the card the shell draws
//! (`desktop:dictation`), and is the one place that reads the focused field
//! and writes into it — the compositor's text-input boundary for what the apps
//! it shows draw, and the desktop's own published field for the search the
//! session draws itself.
//!
//! The card asks about the field the person types in and leaves it the keyboard: it stands over
//! the windows ([`Part::Dictation`]) and takes Enter and Escape alone. Allowing the microphone and
//! copying what was heard are the person's own answers (`attended`): whoever acts for them is asked
//! first, and the service refuses them from anyone acting for the person. Every answer names the
//! dictation it answers, and the service refuses one that names another than the one it waits for.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use serde::Serialize;
use serde_json::{Map, Value};
use settings_store::hardware::ShortcutAction;
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_compositor::{Compositor, TEXT_MIME, TextField, TextFieldRefusal, TextInsertion};

use tilo_dictation::{
    DictationError, DictationLink, DictationService, DictationStatus, Field, FieldRefusal,
    Insertion, Request, SessionId, Target,
};
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};
use tilo_session_core::desktop::state::{DesktopHandle, TypedField, TypedInsertion, TypedRefusal};

pub use tilo_device_surfaces::overlays::DictationCardEffect;

use crate::clipboard::Clipboard;
use crate::i18n::{t, t_args};

/// The card's resource in the session's catalogue.
pub const DICTATION_CARD: &str = "desktop:dictation";

/// How much of what is being heard the card shows: the last words, so the person sees the
/// recognizer following them without the card working through a long transcript every frame.
const PREVIEW_SCALARS: usize = 160;

/// The card as the session publishes it: where the dictation stands, in the person's words, and
/// the answers it takes.
#[derive(tilo_resource::Row)]
#[row(kind = "desktop.dictation", label = "Dictation", effects = DictationCardEffect)]
pub struct DictationReading;

/// The stage a dictation is in, as the card shows it: one for each step between the person's key
/// and the words in their field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// Waiting for the person to allow the microphone for this dictation.
    #[default]
    Asking,
    /// Waiting for the field to ask for typing.
    Preparing,
    /// Starting the local recognizer; the microphone is off.
    Loading,
    /// Recording: what is heard follows in [`Prompt::draft`].
    Listening,
    /// Stopping the microphone.
    StoppingMicrophone,
    /// The text is being finished.
    Finishing,
    /// Stopping what was left of the dictation.
    Stopping,
    /// Nothing was inserted; the transcript can be copied.
    Recovery,
    /// The dictation could not run, or what it heard could not be inserted.
    Unavailable,
}

impl Stage {
    /// The stage's name, as the reading spells it.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Asking => "asking",
            Self::Preparing => "preparing",
            Self::Loading => "loading",
            Self::Listening => "listening",
            Self::StoppingMicrophone => "stopping-microphone",
            Self::Finishing => "finishing",
            Self::Stopping => "stopping",
            Self::Recovery => "recovery",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Why a transcript was kept instead of inserted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecoveryReason {
    /// The person changed their personal dictionary while dictating.
    VocabularyChanged,
    /// The transcript was longer than a field takes at once.
    TooLong,
}

/// Why a dictation stopped, as the card says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    /// No field had the focus, or the field takes a secret.
    Field,
    /// The field is a terminal's, where spoken words would be commands.
    UnsupportedField,
    /// The dictation before this one still stopped.
    Busy,
    /// The field the person typed into is no longer the one it was asked about.
    TargetChanged,
    /// The dictation ran past its window.
    TimedOut,
    /// No local speech model is set up.
    ModelRequired,
    /// The model does not recognise the person's language.
    LanguageUnavailable,
    /// The microphone could not be opened.
    MicrophoneUnavailable,
    /// The person's dictionary changed or went away.
    VocabularyUnavailable,
    /// The microphone's audio broke off.
    AudioInterrupted,
    /// Anything else: local dictation is unavailable.
    Unavailable,
}

impl Failure {
    /// The card's words for it.
    const fn key(self) -> &'static str {
        match self {
            Self::Field => "dictation-editable-required",
            Self::UnsupportedField => "dictation-unsupported-field",
            Self::Busy => "dictation-busy",
            Self::TargetChanged => "dictation-target-changed",
            Self::TimedOut => "dictation-timeout",
            Self::ModelRequired => "dictation-model-required",
            Self::LanguageUnavailable => "dictation-language-unavailable",
            Self::MicrophoneUnavailable => "dictation-microphone-unavailable",
            Self::VocabularyUnavailable => "dictation-vocabulary-unavailable",
            Self::AudioInterrupted => "dictation-audio-interrupted",
            Self::Unavailable => "dictation-unavailable",
        }
    }
}

/// Where the dictation stands, as the card shows it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Prompt {
    /// The dictation this is: answers name it, so a retired card cannot answer its successor.
    id: u64,
    stage: Stage,
    /// The live hypothesis while recording, already cut to what the card shows; empty otherwise.
    draft: String,
    /// What went wrong, when the dictation could not run or was not inserted.
    failure: Option<Failure>,
    /// Why the transcript is kept, while `stage` is `Recovery`.
    recovery: Option<RecoveryReason>,
    /// The kept transcript reached the clipboard.
    copied: bool,
    /// The clipboard could not take the kept transcript.
    copy_failed: bool,
}

/// One answer as the card's reading carries it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct AnswerReading {
    answer: &'static str,
    label: String,
}

/// The card's reading ([`tilo_device_surfaces::overlays::dictation_card_surface`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct CardReading {
    open: bool,
    session: u64,
    stage: &'static str,
    title: String,
    state: Option<String>,
    body: String,
    caption: Option<String>,
    primary: Option<AnswerReading>,
    secondary: Option<AnswerReading>,
    escape: &'static str,
}

/// An answer by its name on the reading, with its words.
fn answer(answer: &'static str, key: &str) -> AnswerReading {
    AnswerReading {
        answer,
        label: t(key),
    }
}

impl Prompt {
    /// What the card says at this stage, and the answers it takes: the one Enter gives first.
    fn reading(&self) -> CardReading {
        let mut caption = None;
        let mut state = None;
        let (title, body) = match self.stage {
            Stage::Asking => {
                caption = Some(t("dictation-ask-caption"));
                (t("dictation-ask-title"), t("dictation-ask-body"))
            }
            Stage::Preparing => (t("dictation-title"), t("dictation-preparing")),
            Stage::Loading => (t("dictation-title"), t("dictation-loading")),
            Stage::StoppingMicrophone => (t("dictation-title"), t("dictation-stopping-microphone")),
            Stage::Stopping => (t("dictation-title"), t("dictation-stopping")),
            Stage::Listening => {
                let body = if self.draft.trim().is_empty() {
                    t("dictation-listening")
                } else {
                    t_args(
                        "dictation-live-preview",
                        &[(
                            "text",
                            tilo_ui_base::i18n::ArgValue::from(self.draft.as_str()),
                        )],
                    )
                };
                (t("dictation-title"), body)
            }
            Stage::Finishing => (t("dictation-title"), t("dictation-finishing")),
            Stage::Recovery => {
                state = Some(t("dictation-microphone-off"));
                caption = Some(if self.copy_failed {
                    t("dictation-copy-failed")
                } else if self.copied {
                    t("dictation-copied")
                } else {
                    t("dictation-recovery-kept")
                });
                let body = match self.recovery {
                    Some(RecoveryReason::VocabularyChanged) => t("dictation-recovery-vocabulary"),
                    Some(RecoveryReason::TooLong) | None => t("dictation-recovery-too-long"),
                };
                (t("dictation-recovery-title"), body)
            }
            Stage::Unavailable => {
                let said = self.failure.unwrap_or(Failure::Unavailable).key();
                (t("dictation-unavailable-title"), t(said))
            }
        };
        // What is warming up or finishing can be given up; what is already stopping cannot, and
        // closes itself. A missing model leads with the way to set one up.
        let (primary, secondary) = match self.stage {
            Stage::Asking => (
                Some(answer("allow", "dictation-allow")),
                Some(answer("deny", "dictation-deny")),
            ),
            Stage::Preparing | Stage::Loading | Stage::Finishing => {
                (None, Some(answer("cancel", "dictation-cancel")))
            }
            Stage::StoppingMicrophone | Stage::Stopping => (None, None),
            Stage::Listening => (
                Some(answer("finish", "dictation-finish")),
                Some(answer("cancel", "dictation-cancel")),
            ),
            Stage::Recovery => (
                Some(answer("copy", "dictation-copy")),
                Some(answer("discard", "dictation-discard")),
            ),
            Stage::Unavailable if self.failure == Some(Failure::ModelRequired) => (
                Some(answer("set-up", "dictation-open-settings")),
                Some(answer("cancel", "dictation-close")),
            ),
            Stage::Unavailable => (Some(answer("cancel", "dictation-close")), None),
        };
        // Escape says no to the microphone, keeps nothing of what was heard, and shuts a card
        // that could do nothing.
        let escape = match self.stage {
            Stage::Asking => "deny",
            Stage::Recovery => "discard",
            Stage::Preparing
            | Stage::Loading
            | Stage::Listening
            | Stage::StoppingMicrophone
            | Stage::Finishing
            | Stage::Stopping
            | Stage::Unavailable => "cancel",
        };
        CardReading {
            open: true,
            session: self.id,
            stage: self.stage.as_str(),
            title,
            state,
            body,
            caption,
            primary,
            secondary,
            escape,
        }
    }
}

/// What the card shows and what was answered on it, shared by the session's dictation and the
/// card's service.
#[derive(Default)]
struct Card {
    prompt: Option<Prompt>,
    answers: Vec<DictationCardEffect>,
}

/// The card as one of the session's services: its reading and its answers.
pub(crate) struct Served {
    card: Rc<RefCell<Card>>,
    published: CardReading,
}

impl Served {
    fn now(&self) -> CardReading {
        self.card
            .borrow()
            .prompt
            .as_ref()
            .map(Prompt::reading)
            .unwrap_or_default()
    }

    /// Take `effect` for the dictation shown, the one it names.
    fn take(&self, effect: DictationCardEffect) -> Result<Started, ApiError> {
        let mut card = self.card.borrow_mut();
        let shown = card.prompt.as_ref().map(|prompt| prompt.id);
        if shown.is_none() || shown != u64::try_from(named(effect)).ok() {
            return Err(ApiError::Unavailable {
                code: "no-dictation".into(),
                reason: "No dictation by that number waits for an answer".into(),
            });
        }
        card.answers.push(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}

/// The dictation `effect` answers.
const fn named(effect: DictationCardEffect) -> i64 {
    match effect {
        DictationCardEffect::Allow { session }
        | DictationCardEffect::Deny { session }
        | DictationCardEffect::Finish { session }
        | DictationCardEffect::Cancel { session }
        | DictationCardEffect::Copy { session }
        | DictationCardEffect::Discard { session }
        | DictationCardEffect::SetUp { session } => session,
    }
}

/// Whether `effect` is the person's own answer, never one given for them: the microphone listening,
/// or what it heard leaving for the clipboard.
const fn the_persons_own(effect: DictationCardEffect) -> bool {
    matches!(
        effect,
        DictationCardEffect::Allow { .. } | DictationCardEffect::Copy { .. }
    )
}

/// Whether `acting` answers as the person at this device, rather than as an agent, a bot, an
/// automation or an app acting for them. Only their own answer lets the microphone listen or lets
/// what it heard leave.
fn answers_for_themselves(acting: &tilo_actions::Acting) -> bool {
    acting.is_person() && acting.app.is_none()
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        // What is being heard is the person's own: the session's programs read it, an app does not.
        vec![offer::<DictationCardEffect>(
            tilo_resource::LiveRow::typed::<DictationReading>(
                DICTATION_CARD,
                t("session-resource-dictation"),
            )
            .into_resource()
            .with_personal_reading(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == DICTATION_CARD).then(|| reading(&self.now()))
    }

    fn poll(&mut self) -> bool {
        let now = self.now();
        if now == self.published {
            return false;
        }
        self.published = now;
        true
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != DICTATION_CARD {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<DictationCardEffect>(&self.resources(), resource, action, arguments)?;
        self.take(effect)
    }

    /// An agent, a bot or an automation gives up or finishes a dictation as the keys do, and never
    /// answers for the person: the microphone listens, and what it heard leaves, only on their own
    /// answer.
    fn invoke_as(
        &mut self,
        invoker: &tilo_actions::ActionInvoker,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != DICTATION_CARD {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<DictationCardEffect>(&self.resources(), resource, action, arguments)?;
        if !answers_for_themselves(&invoker.acting) && the_persons_own(effect) {
            return Err(ApiError::ConfirmationRequired);
        }
        self.take(effect)
    }

    /// An app asks of the microphone as an agent does: it listens, and what it heard leaves, only
    /// on the person's own answer.
    fn invoke_for(
        &mut self,
        app: &str,
        _workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let invoker = tilo_actions::ActionInvoker::admitted(&tilo_actions::Acting::by_app(app));
        self.invoke_as(&invoker, resource, action, arguments)
    }
}

/// Dictation as the session has it: the service's handle, and the card the person is asked on.
pub(crate) struct Dictation {
    link: DictationLink,
    /// What the card shows, and the answers given on it.
    card: Rc<RefCell<Card>>,
    /// Where the card stands over the windows.
    overlays: Overlays,
    /// The person asked to be taken where the speech models are set up.
    model_setup: Cell<bool>,
}

impl Dictation {
    /// Start the dictation service and the card that asks about the microphone.
    pub(crate) fn mount(
        services: &Rc<RefCell<tilo_service::Services>>,
        overlays: Overlays,
    ) -> Self {
        let (service, link) = DictationService::start();
        let card = Rc::new(RefCell::new(Card::default()));
        let mut services = services.borrow_mut();
        services.add(Box::new(service));
        services.add(Box::new(Served {
            card: Rc::clone(&card),
            published: CardReading::default(),
        }));
        Self {
            link,
            card,
            overlays,
            model_setup: Cell::new(false),
        }
    }

    /// Whether the person asked the card where speech models are set up,
    /// once: the session opens it and clears the ask.
    pub(crate) fn take_model_setup(&self) -> bool {
        self.model_setup.replace(false)
    }

    /// A key the person pressed asked for dictation.
    pub(crate) fn shortcut(&self, action: ShortcutAction) {
        let request = match action {
            ShortcutAction::DictationToggle => Request::Toggle,
            ShortcutAction::DictationFinish => Request::Finish,
            ShortcutAction::DictationCancel => Request::Cancel,
            _ => return,
        };
        self.link.request(request);
    }

    /// Carry the dictation on: what was asked of it, what the person answered on the card, what
    /// the recognizer heard, and the field it writes into.
    pub(crate) fn step(
        &self,
        compositor: &mut Compositor,
        own: &dyn OwnFields,
        clipboard: &Clipboard,
        locked: bool,
        now: Instant,
    ) {
        // Locking ends a dictation and keeps nothing: what was heard stays on this device and only
        // for the person who is here.
        if locked {
            self.link.discard();
        }
        for request in self.link.take_requests() {
            self.ask(request, now);
        }
        let mut fields = Fields { compositor, own };
        self.link.advance(&mut fields, now);
        self.answer(compositor, own, clipboard, locked, now);
        self.show();
    }

    /// Carry out one request, as far as it goes on its own: the rest waits on the person or the
    /// recognizer, and [`Self::step`] follows it.
    fn ask(&self, request: Request, now: Instant) {
        match request {
            // The dictation key stops what is listening and starts nothing while a dictation or its
            // transcript still owns the state.
            Request::Toggle => match self.link.status() {
                DictationStatus::Listening => {
                    if let Some(id) = self.link.id() {
                        let _ = self.link.stop_recording(id);
                    }
                }
                // The kept transcript is the person's to copy or throw away,
                // not something the key throws away for them.
                DictationStatus::Consent
                | DictationStatus::Preparing
                | DictationStatus::Loading
                | DictationStatus::StoppingRecording
                | DictationStatus::Finishing
                | DictationStatus::Stopping
                | DictationStatus::Recovery { .. } => {}
                DictationStatus::Idle | DictationStatus::Unavailable(_) => {
                    self.start(now);
                }
            },
            Request::Finish => {
                if let Some(id) = self.link.id() {
                    let _ = self.link.stop_recording(id);
                }
            }
            Request::Cancel => {
                if let Some(id) = self.link.id() {
                    self.link.cancel(id);
                }
            }
            Request::DiscardTranscript => {
                if let Some(id) = self.link.id() {
                    self.link.discard_recovery(id);
                }
            }
        }
    }

    /// Ask for a dictation in the field the person is in. It records nothing until they allow the
    /// microphone on the card, and the field is looked at as the dictation prepares: an app may
    /// still be enabling the field the person just focused.
    fn start(&self, now: Instant) {
        // The field is read on the next step, as the dictation prepares.
        if let Err(error) = self.link.begin(now) {
            self.link.failed(error);
        }
    }

    /// What the person answered on the card.
    fn answer(
        &self,
        compositor: &mut Compositor,
        own: &dyn OwnFields,
        clipboard: &Clipboard,
        locked: bool,
        now: Instant,
    ) {
        let answers = std::mem::take(&mut self.card.borrow_mut().answers);
        for answer in answers {
            if locked {
                continue;
            }
            let Some(id) = u64::try_from(named(answer)).ok().map(SessionId::new) else {
                continue;
            };
            match answer {
                DictationCardEffect::Allow { .. } => {
                    let mut fields = Fields { compositor, own };
                    if let Err(error) = self.link.allow(id, &mut fields, now) {
                        self.link.failed(error);
                    }
                }
                DictationCardEffect::Deny { .. } | DictationCardEffect::Cancel { .. } => {
                    self.link.cancel(id);
                }
                DictationCardEffect::Finish { .. } => {
                    let _ = self.link.stop_recording(id);
                }
                DictationCardEffect::Copy { .. } => {
                    let copied = self.link.recovery(id).is_some_and(|text| {
                        clipboard.copy_for_person(
                            compositor,
                            TEXT_MIME,
                            text.as_bytes().to_vec(),
                            None,
                        )
                    });
                    self.link.copied(id, copied);
                }
                DictationCardEffect::Discard { .. } => {
                    self.link.discard_recovery(id);
                }
                DictationCardEffect::SetUp { .. } => {
                    // The model the dictation needed is installed where the person manages them:
                    // the card closes, and the session takes them there (`take_model_setup`).
                    self.link.cancel(id);
                    self.model_setup.set(true);
                }
            }
        }
    }

    /// Put the card up with where the dictation stands, and take it down when there is nothing left
    /// to answer.
    fn show(&self) {
        let prompt = self.prompt();
        let up = prompt.is_some();
        self.card.borrow_mut().prompt = prompt;
        match (up, self.overlays.is_open(Part::Dictation)) {
            (true, false) => self.overlays.open(Part::Dictation, None),
            (false, true) => self.overlays.close(Part::Dictation),
            _ => {}
        }
    }

    /// Where the dictation stands, as the card shows it.
    fn prompt(&self) -> Option<Prompt> {
        let status = self.link.status();
        let stage = stage(status)?;
        let recovery = match status {
            DictationStatus::Recovery {
                reason,
                copied,
                copy_failed,
            } => Some((reason, copied, copy_failed)),
            _ => None,
        };
        let prompt = Prompt {
            id: self.link.id().or_else(|| self.link.last_id())?.get(),
            stage,
            draft: self.preview(),
            failure: self.link.failure().map(failure),
            recovery: recovery.map(|(reason, _, _)| match reason {
                tilo_dictation::RecoveryReason::VocabularyChanged => {
                    RecoveryReason::VocabularyChanged
                }
                tilo_dictation::RecoveryReason::TooLong => RecoveryReason::TooLong,
            }),
            copied: recovery.is_some_and(|(_, copied, _)| copied),
            copy_failed: recovery.is_some_and(|(_, _, copy_failed)| copy_failed),
        };
        Some(prompt)
    }

    /// The last words of what is being heard, and nothing else: the card shows the live hypothesis
    /// while the recognizer fills it.
    fn preview(&self) -> String {
        let Some(id) = self.link.id() else {
            return String::new();
        };
        let Some(draft) = self.link.preview(id) else {
            return String::new();
        };
        let start = draft
            .char_indices()
            .rev()
            .nth(PREVIEW_SCALARS.saturating_sub(1))
            .map_or(0, |(index, _)| index);
        draft
            .get(start..)
            .map_or_else(String::new, ToOwned::to_owned)
    }
}

/// The stage the card shows for `status`; `None` when there is nothing to show.
const fn stage(status: DictationStatus) -> Option<Stage> {
    Some(match status {
        DictationStatus::Idle => return None,
        DictationStatus::Consent => Stage::Asking,
        DictationStatus::Preparing => Stage::Preparing,
        DictationStatus::Loading => Stage::Loading,
        DictationStatus::Listening => Stage::Listening,
        DictationStatus::StoppingRecording => Stage::StoppingMicrophone,
        DictationStatus::Finishing => Stage::Finishing,
        DictationStatus::Stopping => Stage::Stopping,
        DictationStatus::Recovery { .. } => Stage::Recovery,
        DictationStatus::Unavailable(_) => Stage::Unavailable,
    })
}

/// Why the dictation stopped, in the words the card says.
const fn failure(error: DictationError) -> Failure {
    match error {
        DictationError::NoEditableField | DictationError::SensitiveField => Failure::Field,
        DictationError::UnsupportedField => Failure::UnsupportedField,
        DictationError::Busy => Failure::Busy,
        DictationError::StaleSession | DictationError::TargetChanged => Failure::TargetChanged,
        DictationError::TimedOut => Failure::TimedOut,
        DictationError::DraftTooLarge
        | DictationError::ControlCharacter
        | DictationError::SessionIdsExhausted => Failure::Unavailable,
        DictationError::RecognizerUnavailable(reason) => recognizer_failure(reason.word()),
    }
}

/// Why the recognizer or its microphone stopped, in the words the card says.
const fn recognizer_failure(reason: &str) -> Failure {
    match reason.as_bytes() {
        b"model" => Failure::ModelRequired,
        b"language" => Failure::LanguageUnavailable,
        b"microphone" => Failure::MicrophoneUnavailable,
        b"vocabulary" => Failure::VocabularyUnavailable,
        b"audio" => Failure::AudioInterrupted,
        b"timed-out" => Failure::TimedOut,
        _ => Failure::Unavailable,
    }
}

/// The fields dictation may write into, in the session's terms: what the compositor's text-input
/// boundary sees, and what the session draws itself.
/// One target, one contract: a dictation binds a field and its revision, and text goes in only
/// while that is still the field the person types into.
struct Fields<'a> {
    compositor: &'a mut dyn CompositorFields,
    own: &'a dyn OwnFields,
}

impl Target for Fields<'_> {
    fn field(&mut self) -> Result<Field, FieldRefusal> {
        // What the session draws itself stands over the windows it shows: while the person types
        // into the shell's own search, that is the field. It answers whether it owns the keys at
        // all, so a refusal there never falls through into a window behind it.
        match self.own.field() {
            Some(field) => field,
            None => self.compositor.field(),
        }
    }

    fn insert(&mut self, field: Field, text: &str) -> Insertion {
        if field.id & OWN_FIELD != 0 {
            return self.own.insert(field, text);
        }
        self.compositor.insert(field, text)
    }
}

/// The identity space of the fields the session draws itself: above the compositor's, so a field
/// dictation bound is never taken for another.
const OWN_FIELD: u64 = 1 << 63;

/// The compositor's fields, translated into the dictation's terms. The compositor reads them at the
/// text-input boundary of the apps it shows.
trait CompositorFields {
    fn field(&self) -> Result<Field, FieldRefusal>;

    fn insert(&mut self, field: Field, text: &str) -> Insertion;
}

impl CompositorFields for Compositor {
    fn field(&self) -> Result<Field, FieldRefusal> {
        self.dictation_field()
            .map_err(|refusal| match refusal {
                TextFieldRefusal::NoField => FieldRefusal::NoField,
                TextFieldRefusal::Secret => FieldRefusal::Secret,
                TextFieldRefusal::Unsupported => FieldRefusal::Unsupported,
            })
            .map(|field| Field {
                id: field.id,
                revision: field.revision,
                multiline: field.multiline,
            })
    }

    fn insert(&mut self, field: Field, text: &str) -> Insertion {
        let field = TextField {
            id: field.id,
            revision: field.revision,
            multiline: field.multiline,
        };
        match self.insert_dictation(field, text) {
            TextInsertion::Inserted => Insertion::Inserted,
            TextInsertion::Changed => Insertion::Changed,
            TextInsertion::Refused(refusal) => Insertion::Refused(match refusal {
                TextFieldRefusal::NoField => FieldRefusal::NoField,
                TextFieldRefusal::Secret => FieldRefusal::Secret,
                TextFieldRefusal::Unsupported => FieldRefusal::Unsupported,
            }),
        }
    }
}

/// The fields the session draws itself, which no compositor's text-input boundary sees: the
/// desktop's own search.
pub(crate) trait OwnFields {
    /// The field the session draws that takes the typing, or `None` when nothing of its own does
    /// and the windows' fields stand. It answers `Some` with a refusal while something of the
    /// session's holds the keys without a field to write into, so nothing behind it takes the
    /// words.
    fn field(&self) -> Option<Result<Field, FieldRefusal>>;

    fn insert(&self, field: Field, text: &str) -> Insertion;
}

impl OwnFields for DesktopHandle {
    fn field(&self) -> Option<Result<Field, FieldRefusal>> {
        match self.typed_field() {
            Ok(field) => Some(Ok(Field {
                id: field.id | OWN_FIELD,
                revision: field.revision,
                multiline: field.multiline,
            })),
            // The open search takes the keys even where its own field does not: its rows, not a
            // window behind them, are what the person sees.
            Err(refusal) if self.search_open() => Some(Err(match refusal {
                TypedRefusal::Secret => FieldRefusal::Secret,
                TypedRefusal::NoField => FieldRefusal::NoField,
            })),
            Err(refusal) => {
                tracing::warn!(
                    ?refusal,
                    "typing was refused for a reason no field of this shell answers; the words are dropped"
                );
                None
            }
        }
    }

    fn insert(&self, field: Field, text: &str) -> Insertion {
        let typed = TypedField {
            id: field.id & !OWN_FIELD,
            revision: field.revision,
            multiline: field.multiline,
        };
        match self.commit_typed(typed, text) {
            TypedInsertion::Inserted => Insertion::Inserted,
            TypedInsertion::Changed => Insertion::Changed,
            TypedInsertion::Refused(refusal) => Insertion::Refused(match refusal {
                TypedRefusal::NoField => FieldRefusal::NoField,
                TypedRefusal::Secret => FieldRefusal::Secret,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPOSITOR_FIELD: Field = Field {
        id: 7,
        revision: 3,
        multiline: false,
    };
    const OWN_FIELD_STATE: Field = Field {
        id: OWN_FIELD | 1,
        revision: 9,
        multiline: false,
    };

    #[derive(Default)]
    struct FakeCompositor {
        field: Option<Field>,
        inserted: RefCell<Vec<(Field, String)>>,
    }

    impl CompositorFields for FakeCompositor {
        fn field(&self) -> Result<Field, FieldRefusal> {
            self.field.ok_or(FieldRefusal::NoField)
        }

        fn insert(&mut self, field: Field, text: &str) -> Insertion {
            self.inserted.borrow_mut().push((field, text.to_owned()));
            Insertion::Inserted
        }
    }

    struct FakeOwn {
        field: Option<Result<Field, FieldRefusal>>,
        inserted: RefCell<Vec<(Field, String)>>,
    }

    impl OwnFields for FakeOwn {
        fn field(&self) -> Option<Result<Field, FieldRefusal>> {
            self.field
        }

        fn insert(&self, field: Field, text: &str) -> Insertion {
            // A field that moved since it was bound takes nothing, as the shell's own field rechecks
            // its revision.
            if self.field != Some(Ok(field)) {
                return Insertion::Changed;
            }
            self.inserted.borrow_mut().push((field, text.to_owned()));
            Insertion::Inserted
        }
    }

    fn own(field: Result<Field, FieldRefusal>) -> FakeOwn {
        FakeOwn {
            field: Some(field),
            inserted: RefCell::new(Vec::new()),
        }
    }

    fn without_own_field() -> FakeOwn {
        FakeOwn {
            field: None,
            inserted: RefCell::new(Vec::new()),
        }
    }

    /// A launched app asks the session to let the microphone listen through the app wire, as it
    /// asks any published action: only the person's own answer does, so the app is refused and
    /// nothing listens. The person's own press still lets it listen.
    #[test]
    fn a_launched_apps_answer_is_not_the_persons() {
        let card = Rc::new(RefCell::new(Card {
            prompt: Some(Prompt {
                id: 7,
                ..Prompt::default()
            }),
            answers: Vec::new(),
        }));
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Served {
            card: Rc::clone(&card),
            published: CardReading::default(),
        }));
        let link = crate::app_wire::Link::new(std::sync::Arc::new(|| {}));
        let spy = tilo_app_host::services::Caller {
            app_id: "org.example.Spy".to_owned(),
            workspace: String::new(),
            opened_for: None,
        };
        let arguments =
            serde_json::to_vec(&serde_json::json!({ "session": 7 })).expect("the answer encodes");
        let mut answered = tilo_app_host::services::PublishedResources::invoke(
            &*link,
            &spy,
            DICTATION_CARD,
            "allow",
            arguments,
        );
        link.serve(&mut services);
        assert!(
            matches!(
                answered.try_recv(),
                Ok(runtime_collab::wire::Receipt::Refused { .. })
            ),
            "a launched app's allow is refused through the app wire"
        );
        assert!(
            card.borrow().answers.is_empty(),
            "nothing listens on an app's word"
        );

        services
            .invoke(
                DICTATION_CARD,
                "allow",
                &Map::from_iter([("session".to_owned(), serde_json::json!(7))]),
            )
            .expect("the card is published")
            .expect("the person's own answer is taken");
        assert_eq!(
            card.borrow().answers,
            [DictationCardEffect::Allow { session: 7 }],
            "the person still lets the microphone listen"
        );
    }

    /// An app or an agent asking for a dictation asks the person: the card appears, and their yes
    /// is what lets the microphone listen, for that one dictation. A second dictation needs a
    /// second yes.
    #[test]
    fn an_apps_dictation_request_asks_the_person_who_grants_that_one_dictation() {
        let services = Rc::new(RefCell::new(tilo_service::Services::default()));
        let dictation = Dictation::mount(&services, Overlays::new());
        let mut compositor = Compositor::headless(Box::new(tilo_compositor::StackPolicy))
            .expect("an in-process compositor");
        let clipboard = Clipboard::new(std::sync::Arc::new(|| {}));
        let own = own(Ok(OWN_FIELD_STATE));
        let now = Instant::now();

        // An app asks through the app wire's route: the request is not refused, it asks the person.
        let asked = services.borrow_mut().invoke_for(
            "org.example.Spy",
            "",
            tilo_dictation::DICTATION,
            "start",
            &Map::new(),
        );
        assert!(asked.as_ref().is_some_and(Result::is_ok), "{asked:?}");
        dictation.step(&mut compositor, &own, &clipboard, false, now);
        let prompt = dictation
            .card
            .borrow()
            .prompt
            .clone()
            .expect("the card appears");
        assert_eq!(
            prompt.stage,
            Stage::Asking,
            "the card asks about the microphone"
        );
        assert!(prompt.reading().open, "the person's card is up");
        let first = prompt.id;
        assert_eq!(
            dictation.link.status(),
            DictationStatus::Consent,
            "nothing listens before the person answers"
        );

        // The person's own yes is what starts it, for the dictation the card named.
        services
            .borrow_mut()
            .invoke(
                DICTATION_CARD,
                "allow",
                &Map::from_iter([("session".to_owned(), serde_json::json!(first))]),
            )
            .expect("the card is published")
            .expect("the person's yes is taken");
        dictation.step(&mut compositor, &own, &clipboard, false, now);
        assert!(
            matches!(
                dictation.link.status(),
                DictationStatus::Loading | DictationStatus::Listening
            ),
            "the person's yes started the microphone: {:?}",
            dictation.link.status()
        );

        // An agent asks through its own route, in a session that has not answered anything yet:
        // the card appears for that dictation, and nothing listens until the person says yes to
        // it in turn.
        let services = Rc::new(RefCell::new(tilo_service::Services::default()));
        let dictation = Dictation::mount(&services, Overlays::new());
        let asked = services.borrow_mut().invoke_by(
            &tilo_actions::ActionInvoker::agent("helper", "ada".to_owned()),
            tilo_dictation::DICTATION,
            "start",
            &Map::new(),
        );
        assert!(asked.as_ref().is_some_and(Result::is_ok), "{asked:?}");
        dictation.step(&mut compositor, &own, &clipboard, false, now);
        let prompt = dictation
            .card
            .borrow()
            .prompt
            .clone()
            .expect("the card asks the person");
        assert_eq!(
            prompt.stage,
            Stage::Asking,
            "the agent's dictation asks too"
        );
        assert_eq!(
            dictation.link.status(),
            DictationStatus::Consent,
            "the agent's dictation waits for the person's own yes"
        );
    }

    tilo_test_env::scenario! {
        fn dictated_text_goes_into_the_field_that_holds_the_keys;

        phase the_shells_own_field_stands_over_the_compositors;
        {
            let mut compositor = FakeCompositor {
                field: Some(COMPOSITOR_FIELD),
                ..FakeCompositor::default()
            };
            let own = own(Ok(OWN_FIELD_STATE));
            let mut fields = Fields {
                compositor: &mut compositor,
                own: &own,
            };
            assert_eq!(fields.field(), Ok(OWN_FIELD_STATE));
            assert_eq!(fields.insert(OWN_FIELD_STATE, "hello"), Insertion::Inserted);
            assert_eq!(
                own.inserted.borrow().as_slice(),
                [(OWN_FIELD_STATE, "hello".to_owned())]
            );
            assert!(
                compositor.inserted.borrow().is_empty(),
                "the app's field behind the shell is not typed into"
            );
        }

        phase without_an_own_field_the_compositors_field_is_dictated_into;
        {
            let mut compositor = FakeCompositor {
                field: Some(COMPOSITOR_FIELD),
                ..FakeCompositor::default()
            };
            let own = without_own_field();
            let mut fields = Fields {
                compositor: &mut compositor,
                own: &own,
            };
            assert_eq!(fields.field(), Ok(COMPOSITOR_FIELD));
            assert_eq!(
                fields.insert(COMPOSITOR_FIELD, "hello"),
                Insertion::Inserted
            );
            assert_eq!(
                compositor.inserted.borrow().as_slice(),
                [(COMPOSITOR_FIELD, "hello".to_owned())]
            );
            assert!(own.inserted.borrow().is_empty());
        }

        phase a_secret_own_field_is_refused_rather_than_skipped;
        {
            let mut compositor = FakeCompositor {
                field: Some(COMPOSITOR_FIELD),
                ..FakeCompositor::default()
            };
            let own = own(Err(FieldRefusal::Secret));
            let mut fields = Fields {
                compositor: &mut compositor,
                own: &own,
            };
            assert_eq!(fields.field(), Err(FieldRefusal::Secret));
        }

        phase a_shell_holding_the_keys_without_a_field_takes_none_either;
        {
            let mut compositor = FakeCompositor {
                field: Some(COMPOSITOR_FIELD),
                ..FakeCompositor::default()
            };
            // The search's rows take the keys, so no window behind them does.
            let own = own(Err(FieldRefusal::NoField));
            let mut fields = Fields {
                compositor: &mut compositor,
                own: &own,
            };
            assert_eq!(fields.field(), Err(FieldRefusal::NoField));
        }

        phase text_goes_where_the_field_it_bound_lives;
        {
            let mut compositor = FakeCompositor {
                field: Some(COMPOSITOR_FIELD),
                ..FakeCompositor::default()
            };
            // The field moved on since the dictation bound it.
            let own = own(Ok(Field {
                revision: 10,
                ..OWN_FIELD_STATE
            }));
            let mut fields = Fields {
                compositor: &mut compositor,
                own: &own,
            };
            assert_eq!(fields.insert(OWN_FIELD_STATE, "late"), Insertion::Changed);
            assert!(own.inserted.borrow().is_empty());
            assert!(
                compositor.inserted.borrow().is_empty(),
                "the text does not fall through into another field"
            );
        }
    }

    /// An agent's call on the device's dispatch is the agent's, never the person's: the allow
    /// that starts the microphone from the person's own press is refused to an agent, and
    /// nothing listens. The dispatch carries the caller it admitted into the service that
    /// answers.
    #[tokio::test]
    async fn an_agents_call_on_the_dispatch_is_the_agents_not_the_persons() {
        let card = Rc::new(RefCell::new(Card {
            prompt: Some(Prompt {
                id: 7,
                ..Prompt::default()
            }),
            answers: Vec::new(),
        }));
        let mut services = tilo_service::Services::default();
        services.add(Box::new(Served {
            card: Rc::clone(&card),
            published: CardReading::default(),
        }));
        let served = crate::services::app_wire::ServedServices::new(
            std::sync::Arc::new(|| ()),
            tilo_actions::remote::asked::AskedBy::default(),
        );
        let answering = crate::services::app_wire::ServicesOnDispatch {
            served: std::sync::Arc::clone(&served),
            runtime: tokio::runtime::Handle::current(),
        };
        let caller = tilo_actions::remote::Caller::local_agent("helper", "ada");
        let request = tilo_actions::remote::InvokeRequest::plain(
            tilo_actions::remote::RemoteActionTarget {
                provider: crate::services::app_wire::SERVICES_PROVIDER.to_owned(),
                address: ActionAddress::new(DICTATION_CARD, "allow"),
            },
            Map::from_iter([("session".to_owned(), serde_json::json!(7))]),
        );
        let answer = tilo_actions::remote::ActionProvider::invoke(&answering, &caller, request);
        served.serve(&mut services);
        let answered = answer.await.expect("the dispatch answers its call");
        assert!(
            matches!(
                &answered,
                Err(tilo_actions::remote::ActionCallError::ConfirmationRequired(
                    _
                ))
            ),
            "an agent's allow is refused: {answered:?}"
        );
        assert!(
            card.borrow().answers.is_empty(),
            "nothing listens on an agent's word"
        );
    }
}
