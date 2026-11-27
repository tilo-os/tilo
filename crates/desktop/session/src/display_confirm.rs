//! "Keep these display settings?" on every display, whatever opened the question.
//!
//! A display change can leave the person unable to see or reach their screen.
//! Two places stage one: a layout tool on the privileged display socket,
//! whose risky change waits inside the compositor ([`DisplayEvent::Confirm`]),
//! and Settings, whose change waits in its settings
//! ([`DisplayTransaction`](settings_store::hardware::DisplayTransaction)).
//! Both are one question here: one state, one question, one place that
//! answers it. The session publishes it as `desktop:display-confirm`, its words
//! in the person's language and its answers as actions, and the shell draws it
//! on every display that is on, so it is seen even when the change blanked
//! another one. The countdown is read again whenever the reading is: nothing
//! counts down on a timer of its own, and the service wakes the loop for the
//! next second.
//!
//! An answer goes back where the change waits: the compositor keeps or
//! reverts the tool's change, and the settings transaction is asked to
//! confirm or revert itself, the same path Settings' own Keep and Revert
//! take. Keeping is the person's answer (`attended`): whoever acts for them is
//! asked first. Reverting is safe for anyone.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Map, Value};
use settings_store::display_tools::{DisplayTool, TrustedDisplayTools};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_compositor::{Compositor, DisplayEvent};
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};

pub use tilo_device_surfaces::overlays::DisplayConfirmEffect;

use crate::display_settings::{self, Displays};
use crate::i18n::{t, t_args};
use crate::platform::notice::{Notice, Notices};
use tilo_ui_base::i18n::ArgValue;

/// The question's resource in the session's catalogue.
pub const DISPLAY_CONFIRM: &str = "desktop:display-confirm";

/// The question as the session publishes it: whether a display change waits for the person, what
/// it asks, and the answers it takes.
#[derive(tilo_resource::Row)]
#[row(
    kind = "desktop.display-confirm",
    label = "Display change",
    effects = DisplayConfirmEffect
)]
pub struct DisplayConfirmReading;

/// The change the question stands for.
enum Change {
    /// A tool's change, waiting inside the compositor.
    Tool {
        id: u64,
        /// The executable that made it, when the compositor read it.
        tool: Option<DisplayTool>,
        /// When the previous layout comes back without an answer.
        deadline: Instant,
    },
    /// A change Settings staged, waiting in its settings.
    Settings {
        id: u64,
        /// When the previous layout comes back without an answer, in milliseconds since the Unix
        /// epoch.
        deadline: Option<u64>,
    },
}

/// The question that stands now.
struct Asked {
    change: Change,
    /// An answer was taken and is being recorded: the buttons wait.
    answering: bool,
}

/// The one question about a display change, and the answers it takes.
#[derive(Default)]
pub(crate) struct Confirmation {
    asked: Option<Asked>,
    /// What the published question shows, and the answers given to it since the last pass.
    shown: Rc<RefCell<Shown>>,
    /// The surfaces over the desktop: the question stands in them while it is asked, over
    /// everything, and holds the keyboard.
    overlays: Overlays,
}

/// What the question shows now, shared with the service that publishes it.
#[derive(Default)]
struct Shown {
    question: Option<Question>,
    answers: Vec<DisplayConfirmEffect>,
}

/// The question as it stands: what made the change, when the previous layout comes back, and
/// whether an answer is being recorded.
#[derive(Clone, Debug, PartialEq)]
struct Question {
    tool: Option<String>,
    deadline: Deadline,
    answering: bool,
}

/// When the previous layout comes back without an answer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Deadline {
    /// On the compositor's clock.
    At(Instant),
    /// In milliseconds since the Unix epoch, as Settings' transaction keeps it.
    Wall(u64),
    /// Not counting down yet.
    Unknown,
}

impl Deadline {
    /// How long is left.
    fn left(self) -> Option<Duration> {
        match self {
            Self::At(at) => Some(at.saturating_duration_since(tilo_clock::now())),
            Self::Wall(at) => Some(Duration::from_millis(
                at.saturating_sub(tilo_clock::unix_now_ms()),
            )),
            Self::Unknown => None,
        }
    }
}

/// The question as it reads.
#[derive(Debug, Default, PartialEq, Serialize)]
struct QuestionReading {
    open: bool,
    title: String,
    status: String,
    description: String,
    keep: String,
    revert: String,
    trust: Option<String>,
    answering: bool,
}

impl Question {
    fn reading(&self) -> QuestionReading {
        let title = self.tool.as_ref().map_or_else(
            || t("display-confirm-title"),
            |tool| {
                t_args(
                    "display-confirm-tool-title",
                    &[("tool", ArgValue::Text(tool.clone()))],
                )
            },
        );
        QuestionReading {
            open: true,
            title,
            status: status(self.deadline.left().map(seconds_left), self.answering),
            description: t("display-confirm-a11y-description"),
            keep: t("display-confirm-keep"),
            revert: t("display-confirm-revert"),
            trust: self.tool.as_ref().map(|tool| {
                t_args(
                    "display-confirm-always",
                    &[("tool", ArgValue::Text(tool.clone()))],
                )
            }),
            answering: self.answering,
        }
    }
}

/// The status line under the title: the countdown while the change waits for the person, that its
/// answer is being recorded, or that nothing is counting down yet.
fn status(seconds_left: Option<u64>, answering: bool) -> String {
    if answering {
        return t("display-confirm-answer-pending");
    }
    seconds_left.map_or_else(
        || t("display-confirm-applying"),
        |seconds| {
            let seconds = f64::from(u32::try_from(seconds).unwrap_or(u32::MAX));
            t_args(
                "display-confirm-countdown",
                &[("seconds", ArgValue::Number(seconds))],
            )
        },
    )
}

/// The question as one of the session's services: its reading and its answers.
pub(crate) struct Served {
    shown: Rc<RefCell<Shown>>,
    published: QuestionReading,
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<DisplayConfirmEffect>(
            tilo_resource::LiveRow::typed::<DisplayConfirmReading>(
                DISPLAY_CONFIRM,
                t("session-resource-display-confirm"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == DISPLAY_CONFIRM).then(|| reading(&self.now()))
    }

    fn poll(&mut self) -> bool {
        let now = self.now();
        if now == self.published {
            return false;
        }
        self.published = now;
        true
    }

    /// The next second of the countdown.
    fn wakes_in(&self) -> Option<Duration> {
        let shown = self.shown.borrow();
        let question = shown.question.as_ref()?;
        let left = question.deadline.left()?;
        let into = left.subsec_millis();
        (!left.is_zero())
            .then(|| Duration::from_millis(u64::from(if into == 0 { 1000 } else { into })))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        if resource != DISPLAY_CONFIRM {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect =
            decode::<DisplayConfirmEffect>(&self.resources(), resource, action, arguments)?;
        let mut shown = self.shown.borrow_mut();
        let Some(question) = shown.question.as_ref() else {
            return Err(ApiError::Unavailable {
                code: "no-question".into(),
                reason: "No display change is waiting for an answer".into(),
            });
        };
        if effect == DisplayConfirmEffect::KeepAndTrust && question.tool.is_none() {
            return Err(ApiError::Unavailable {
                code: "no-tool".into(),
                reason: "No known tool made this display change".into(),
            });
        }
        shown.answers.push(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}

impl Served {
    fn now(&self) -> QuestionReading {
        self.shown
            .borrow()
            .question
            .as_ref()
            .map(Question::reading)
            .unwrap_or_default()
    }
}

impl Confirmation {
    /// Follow every display change waiting for the person, in this pass of
    /// the loop: hear what the compositor reports, record what was answered
    /// on the sheet, and keep the question current. One question stands,
    /// whichever of the two places asked.
    pub(crate) fn follow(
        &mut self,
        compositor: &mut Compositor,
        displays: &Displays,
        notices: &dyn Notices,
    ) {
        for event in compositor.take_display_events() {
            self.hear(event, notices);
        }
        let answers = std::mem::take(&mut self.shown.borrow_mut().answers);
        for effect in answers {
            self.answer(effect, compositor, displays);
        }
        self.follow_settings(displays);
        self.tell();
    }

    /// The question, standing in `overlays` while it is asked.
    pub(crate) fn over(overlays: Overlays) -> Self {
        Self {
            overlays,
            ..Self::default()
        }
    }

    /// The question as one of the session's services, publishing what [`Self::follow`] keeps.
    pub(crate) fn served(&self) -> Served {
        Served {
            shown: Rc::clone(&self.shown),
            published: QuestionReading::default(),
        }
    }

    /// What the compositor reported about display tools' changes.
    fn hear(&mut self, event: DisplayEvent, notices: &dyn Notices) {
        match event {
            DisplayEvent::Confirm { id, tool, within } => {
                // The same clock the compositor asked on, so the countdown reads back the time it
                // waited there.
                let now = tilo_clock::now();
                self.asked = Some(Asked {
                    change: Change::Tool {
                        id,
                        tool: tool.map(|path| DisplayTool::new(path.to_string_lossy())),
                        deadline: now.checked_add(within).unwrap_or(now),
                    },
                    answering: false,
                });
            }
            DisplayEvent::Reverted { id } => {
                if self.asks_about_tool(id) {
                    self.asked = None;
                }
            }
            DisplayEvent::Kept { .. } => {
                // A safe change is kept without asking, and a tool may make one while another
                // change's question stands: only a change kept in answer to this question takes it
                // down.
                if self.asked.as_ref().is_some_and(|asked| {
                    asked.answering && matches!(asked.change, Change::Tool { .. })
                }) {
                    self.asked = None;
                }
            }
            DisplayEvent::RefusedReapply { tool } => {
                let tool = tool.map(|path| DisplayTool::new(path.to_string_lossy()));
                report_refused(tool.as_ref(), notices);
            }
        }
    }

    /// Whether the question lasting asks about the tool's change `id` .
    fn asks_about_tool(&self, id: u64) -> bool {
        self.asked.as_ref().is_some_and(
            |asked| matches!(asked.change, Change::Tool { id: open, .. } if open == id),
        )
    }

    /// Ask about the change Settings staged while nothing else is asked, and take the question down
    /// once that change stopped waiting: answered elsewhere, or its time ran out and the previous
    /// layout came back.
    fn follow_settings(&mut self, displays: &Displays) {
        let waiting = displays.awaiting_confirmation();
        let mut stopped = false;
        if let Some(asked) = self.asked.as_mut()
            && let Change::Settings { id, deadline } = &mut asked.change
        {
            match waiting {
                Some((open, at)) if open == *id => {
                    *deadline = at;
                    return;
                }
                _ => stopped = true,
            }
        }
        if stopped {
            self.asked = None;
            return;
        }
        if self.asked.is_some() {
            return;
        }
        if let Some((id, deadline)) = waiting {
            self.asked = Some(Asked {
                change: Change::Settings { id, deadline },
                answering: false,
            });
        }
    }

    /// Record the person's answer on the change they were asked about.
    fn answer(
        &mut self,
        effect: DisplayConfirmEffect,
        compositor: &mut Compositor,
        displays: &Displays,
    ) {
        let keep = effect != DisplayConfirmEffect::Revert;
        let recorded = {
            let Some(asked) = self.asked.as_mut() else {
                return;
            };
            if asked.answering {
                return;
            }
            asked.answering = true;
            match &asked.change {
                Change::Tool { id, tool, .. } => {
                    if effect == DisplayConfirmEffect::KeepAndTrust {
                        trust(tool.as_ref(), compositor);
                    }
                    if keep {
                        if !compositor.keep_display_change(*id) {
                            tracing::info!(id = *id, "the display question was answered elsewhere");
                        }
                    } else if let Err(error) = compositor.revert_display_change(*id) {
                        tracing::warn!(%error, "the display change was not reverted");
                    }
                    true
                }
                Change::Settings { id, .. } => match displays.answer(*id, keep) {
                    Ok(recorded) => recorded,
                    Err(error) => {
                        // The answer did not stick: the question stays until the change's own time
                        // puts the previous layout back.
                        tracing::warn!(%error, "the display answer was not kept");
                        false
                    }
                },
            }
        };
        if recorded {
            self.asked = None;
        } else if let Some(asked) = self.asked.as_mut() {
            asked.answering = false;
        }
    }

    /// Say the question, or take it down. The countdown is read from the change's deadline
    /// whenever the question is read: the service wakes the loop for its next second, and no
    /// clock of the question's own runs.
    fn tell(&self) {
        let question = self.asked.as_ref().map(|asked| {
            let (tool, deadline) = match &asked.change {
                Change::Tool { tool, deadline, .. } => (
                    tool.as_ref().map(|tool| tool.name().to_owned()),
                    Deadline::At(*deadline),
                ),
                Change::Settings { deadline, .. } => {
                    (None, deadline.map_or(Deadline::Unknown, Deadline::Wall))
                }
            };
            Question {
                tool,
                deadline,
                answering: asked.answering,
            }
        });
        let asked = question.is_some();
        self.shown.borrow_mut().question = question;
        if asked != self.overlays.is_open(Part::DisplayConfirm) {
            if asked {
                self.overlays.open(Part::DisplayConfirm, None);
            } else {
                self.overlays.close(Part::DisplayConfirm);
            }
        }
    }
}

/// Whole seconds in `left` , rounded up so the last second is shown as one rather than as none.
fn seconds_left(left: Duration) -> u64 {
    left.as_millis()
        .div_ceil(1000)
        .try_into()
        .unwrap_or(u64::MAX)
}

/// The person keeps this tool's changes from now on: remembered in their settings and given to the
/// compositor before the change is kept, so the next one is not asked about.
fn trust(tool: Option<&DisplayTool>, compositor: &mut Compositor) {
    let Some(tool) = tool else {
        return;
    };
    if let Err(error) = TrustedDisplayTools::trust(tool.clone()) {
        tracing::warn!(%error, tool = tool.executable, "the display tool is not trusted");
    }
    compositor.set_trusted_display_tools(display_settings::trusted_tools());
}

/// Tell the person `tool` put back a layout they had just reverted, and was refused instead of
/// being asked again.
fn report_refused(tool: Option<&DisplayTool>, notices: &dyn Notices) {
    let title = tool.map_or_else(
        || t("display-tool-reapply-refused-unknown"),
        |tool| {
            t_args(
                "display-tool-reapply-refused",
                &[("tool", ArgValue::Text(tool.name().to_owned()))],
            )
        },
    );
    notices.show(&Notice::new(String::new(), 1, title, String::new()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked_about_a_tool(id: u64) -> Confirmation {
        let mut confirmation = Confirmation::default();
        confirmation.hear(
            DisplayEvent::Confirm {
                id,
                tool: None,
                within: Duration::from_secs(15),
            },
            &crate::notifications::told::Told::default(),
        );
        confirmation
    }

    /// The question as the shell reads it, and what pressing `action` on it does.
    fn press(served: &mut Served, action: &str) -> Result<Started, ApiError> {
        served.invoke(DISPLAY_CONFIRM, action, &Map::new())
    }

    tilo_test_env::scenario! {
        fn the_question_is_published_in_the_persons_words_and_takes_its_answers;

        phase nothing_waits_and_nothing_is_answered;
        {
            let confirmation = Confirmation::default();
            let mut served = confirmation.served();
            assert_eq!(served.read(DISPLAY_CONFIRM).unwrap()["open"], false);
            assert!(press(&mut served, "revert").is_err(), "no question to answer");
            assert_eq!(served.wakes_in(), None, "nothing counts down");
        }

        phase a_tools_change_names_the_tool_counts_down_and_offers_trusting_it;
        {
            let mut confirmation = Confirmation::default();
            confirmation.hear(
                DisplayEvent::Confirm {
                    id: 7,
                    tool: Some("/usr/bin/kanshi".into()),
                    within: Duration::from_secs(15),
                },
                &crate::notifications::told::Told::default(),
            );
            confirmation.tell();
            let mut served = confirmation.served();
            assert!(served.poll(), "the question is news");
            let question = served.read(DISPLAY_CONFIRM).unwrap();
            assert_eq!(question["open"], true);
            assert!(question["title"].as_str().unwrap().contains("kanshi"));
            assert!(question["trust"].as_str().unwrap().contains("kanshi"));
            assert_eq!(question["status"], status(Some(15), false));
            assert_eq!(question["keep"], t("display-confirm-keep"));
            assert!(
                served.wakes_in().is_some_and(|next| next <= Duration::from_secs(1)),
                "the service wakes for the countdown's next second"
            );
            assert!(confirmation.overlays.is_open(Part::DisplayConfirm), "it stands over everything");

            press(&mut served, "keep-and-trust").unwrap();
            assert_eq!(
                confirmation.shown.borrow().answers,
                [DisplayConfirmEffect::KeepAndTrust],
                "the answer waits for the loop to carry it where the change waits"
            );
        }

        phase a_settings_change_offers_no_tool_to_trust;
        {
            let confirmation = Confirmation::default();
            confirmation.shown.borrow_mut().question = Some(Question {
                tool: None,
                deadline: Deadline::Unknown,
                answering: false,
            });
            let mut served = confirmation.served();
            let question = served.read(DISPLAY_CONFIRM).unwrap();
            assert_eq!(question["trust"], Value::Null);
            assert_eq!(question["status"], t("display-confirm-applying"));
            assert!(press(&mut served, "keep-and-trust").is_err());
            press(&mut served, "revert").unwrap();
        }

        phase an_agent_reverts_at_once_but_keeping_is_the_persons_answer;
        {
            use tilo_resource::Effect as _;
            for declaration in DisplayConfirmEffect::declarations() {
                assert_eq!(
                    declaration.attended,
                    declaration.id != "revert",
                    "only Revert needs nobody attending: {}",
                    declaration.id
                );
            }
        }

        phase the_question_goes_down_with_its_change;
        {
            let mut confirmation = asked_about_a_tool(7);
            confirmation.tell();
            confirmation.hear(
                DisplayEvent::Reverted { id: 7 },
                &crate::notifications::told::Told::default(),
            );
            confirmation.tell();
            assert!(!confirmation.overlays.is_open(Part::DisplayConfirm));
            assert_eq!(confirmation.served().read(DISPLAY_CONFIRM).unwrap()["open"], false);
        }
    }

    tilo_test_env::scenario! {
        fn a_tools_display_change_is_asked_about_until_it_is_kept_or_goes_back;

        phase a_tools_change_is_asked_about;
        {
            let confirmation = asked_about_a_tool(7);
            assert!(confirmation.asks_about_tool(7));
        }

        phase the_question_closes_when_its_change_goes_back_but_not_another;
        {
            let mut confirmation = asked_about_a_tool(7);
            confirmation.hear(
                DisplayEvent::Reverted { id: 8 },
                &crate::notifications::told::Told::default(),
            );
            assert!(confirmation.asks_about_tool(7), "another change went back");
            confirmation.hear(
                DisplayEvent::Reverted { id: 7 },
                &crate::notifications::told::Told::default(),
            );
            assert!(confirmation.asked.is_none());
        }

        phase a_safe_change_kept_while_the_question_stands_leaves_it_alone;
        {
            let mut confirmation = asked_about_a_tool(7);
            confirmation.hear(
                DisplayEvent::Kept {
                    changes: Vec::new(),
                },
                &crate::notifications::told::Told::default(),
            );
            assert!(confirmation.asks_about_tool(7));
        }

        phase a_change_kept_in_answer_to_the_question_takes_it_down;
        {
            let mut confirmation = asked_about_a_tool(7);
            if let Some(asked) = confirmation.asked.as_mut() {
                asked.answering = true;
            }
            confirmation.hear(
                DisplayEvent::Kept {
                    changes: Vec::new(),
                },
                &crate::notifications::told::Told::default(),
            );
            assert!(confirmation.asked.is_none());
        }
    }
}
