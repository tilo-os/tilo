//! "Log out?" while an app holds work that is not saved.
//!
//! Logging out and shutting down end every app in the session. An app that keeps work the person
//! has not saved holds the system's logout inhibitor ([`tilo_power_mgmt::inhibit::INHIBIT_LOGOUT`]),
//! naming what it holds in its own words. When one does, the effect waits for the person on a
//! question the session publishes as `desktop:power-hold` and the shell draws over everything:
//! what is about to happen, the apps that would lose work, and the two answers. Carrying on is
//! their answer, never a silent loss; staying leaves everything as it is.
//!
//! The holds are the machine's own, read on the pass that asks: nothing here keeps a copy of what
//! an app says it holds.

use std::cell::RefCell;
use std::rc::Rc;

use serde::Serialize;
use serde_json::{Map, Value};
use tilo_actions::{ActionAddress, ActionOutput, ApiError, ResourceSpec};
use tilo_power_mgmt::inhibit::INHIBIT_LOGOUT;
use tilo_service::{Service, Started, decode, offer, reading};
use tilo_session_core::desktop::overlays::{Overlays, Part};
use tilo_ui_base::i18n::ArgValue;

pub use tilo_device_surfaces::overlays::PowerHoldEffect;

use crate::i18n::{t, t_args};
use crate::power_menu::Effect;

/// The question's resource in the session's catalogue.
pub const POWER_HOLD: &str = "desktop:power-hold";

/// The question as the session publishes it: whether logging out or shutting down waits for the
/// person, what it says, and the answers it takes.
#[derive(tilo_resource::Row)]
#[row(kind = "desktop.power-hold", label = "Unsaved work", effects = PowerHoldEffect)]
pub struct PowerHoldReading;

/// What the question asks about: the effect, and the apps whose unsaved work would go with it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Question {
    effect: Effect,
    /// What each app says it is holding, in its own words.
    apps: Vec<String>,
}

/// The question as it reads.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
struct QuestionReading {
    open: bool,
    title: String,
    body: String,
    carry: String,
    cancel: String,
}

impl Question {
    fn reading(&self) -> QuestionReading {
        let shutting_down = self.effect == Effect::ShutDown;
        let apps = ArgValue::Text(self.apps.join(", "));
        QuestionReading {
            open: true,
            title: t(if shutting_down {
                "power-hold-shut-down-title"
            } else {
                "power-hold-log-out-title"
            }),
            body: t_args(
                if shutting_down {
                    "power-hold-shut-down-body"
                } else {
                    "power-hold-log-out-body"
                },
                &[("apps", apps)],
            ),
            carry: t(if shutting_down {
                "power-hold-shut-down-anyway"
            } else {
                "power-hold-log-out-anyway"
            }),
            cancel: t("power-hold-cancel"),
        }
    }
}

/// What the question shows now and the answers given since the last pass, shared with the service
/// that publishes it.
#[derive(Default)]
struct Shown {
    question: Option<Question>,
    answers: Vec<PowerHoldEffect>,
}

/// The question about unsaved work, and the power effect waiting for its answer.
#[derive(Default)]
pub(crate) struct Hold {
    shown: Rc<RefCell<Shown>>,
    /// The surfaces over the desktop: the question stands in them while it is asked, over
    /// everything, and holds the keyboard.
    overlays: Overlays,
}

impl Hold {
    /// The question, standing in `overlays` while it is asked.
    pub(crate) fn over(overlays: Overlays) -> Self {
        Self {
            overlays,
            ..Self::default()
        }
    }

    /// The question as one of the session's services.
    pub(crate) fn served(&self) -> Served {
        Served {
            shown: Rc::clone(&self.shown),
            published: QuestionReading::default(),
        }
    }

    /// Ask about `effect` when an app holds work the person has not saved, naming them by what
    /// they say they hold: whether the effect now waits for the person.
    pub(crate) fn ask(&self, effect: Effect, apps: Vec<String>) -> bool {
        if apps.is_empty() {
            return false;
        }
        self.shown.borrow_mut().question = Some(Question { effect, apps });
        if !self.overlays.is_open(Part::PowerHold) {
            self.overlays.open(Part::PowerHold, None);
        }
        true
    }

    /// What the person answered since the last pass, as the effect to carry out now: `Some` when
    /// they chose to go ahead, and nothing when they stayed. Either answer takes the question
    /// down.
    pub(crate) fn follow(&self) -> Option<Effect> {
        let mut shown = self.shown.borrow_mut();
        let mut carrying = None;
        for answer in std::mem::take(&mut shown.answers) {
            let asked = shown.question.take();
            if answer == PowerHoldEffect::Carry {
                carrying = asked.map(|question| question.effect);
            }
        }
        if shown.question.is_none() && self.overlays.is_open(Part::PowerHold) {
            self.overlays.close(Part::PowerHold);
        }
        carrying
    }
}

/// The question as one of the session's services: its reading and its answers.
pub(crate) struct Served {
    shown: Rc<RefCell<Shown>>,
    published: QuestionReading,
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

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<PowerHoldEffect>(
            tilo_resource::LiveRow::typed::<PowerHoldReading>(
                POWER_HOLD,
                t("session-resource-power-hold"),
            )
            .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == POWER_HOLD).then(|| reading(&self.now()))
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
        if resource != POWER_HOLD {
            return Err(ApiError::Unknown(ActionAddress::new(resource, action)));
        }
        let effect = decode::<PowerHoldEffect>(&self.resources(), resource, action, arguments)?;
        let mut shown = self.shown.borrow_mut();
        if shown.question.is_none() {
            return Err(ApiError::Unavailable {
                code: "no-question".into(),
                reason: "Nothing waits to log out or shut down".into(),
            });
        }
        shown.answers.push(effect);
        Ok(Started::Done(ActionOutput::default()))
    }
}

/// What the apps say they are holding back from logging out, in their own words: empty when none
/// does, and the effect may go ahead.
#[must_use]
pub(crate) fn held_by_apps(power: Option<&tilo_session_power::PowerLink>) -> Vec<String> {
    let Some(link) = power else {
        return Vec::new();
    };
    let mut held = link.registry().active_reasons_for(INHIBIT_LOGOUT);
    held.sort_unstable();
    held.dedup();
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The holds an app takes, as the effect's question lists them: each app's own words, and
    /// nothing when an app holds none. A hold on something else — a download keeping the machine
    /// awake — is not a reason to ask about logging out.
    #[test]
    fn what_the_apps_hold_is_what_the_question_lists() {
        let link = tilo_session_power::PowerLink::new(tilo_power_mgmt::PowerPolicy::default());
        assert!(
            held_by_apps(Some(&link)).is_empty(),
            "a machine whose apps hold nothing may log out at once"
        );
        assert!(
            held_by_apps(None).is_empty(),
            "a session with no power holds nothing"
        );
        let notes = link
            .registry()
            .acquire_for("Notes: 2 notes are not saved", INHIBIT_LOGOUT);
        let _writer = link
            .registry()
            .acquire_for("Writer: an article is not saved", INHIBIT_LOGOUT);
        let _download = link.registry().acquire_for(
            "Files: a download is running",
            tilo_power_mgmt::inhibit::INHIBIT_SUSPEND,
        );
        assert_eq!(
            held_by_apps(Some(&link)),
            vec![
                "Notes: 2 notes are not saved".to_owned(),
                "Writer: an article is not saved".to_owned(),
            ]
        );
        // An app that saved its work lets go, and is no longer asked about.
        drop(notes);
        assert_eq!(
            held_by_apps(Some(&link)),
            vec!["Writer: an article is not saved".to_owned()]
        );
    }

    fn press(served: &mut Served, action: &str) -> Result<Started, ApiError> {
        served.invoke(POWER_HOLD, action, &Map::new())
    }

    /// An effect waits for the person only when an app holds something, and the question it then
    /// publishes names what is about to happen and the apps in their words. Staying takes it down
    /// and carries nothing out; going ahead carries out the effect that was asked about.
    #[test]
    fn the_question_names_the_apps_and_only_going_ahead_carries_the_effect_out() {
        let hold = Hold::default();
        let mut served = hold.served();
        assert!(
            !hold.ask(Effect::LogOut, Vec::new()),
            "nothing held: no question"
        );
        assert_eq!(served.read(POWER_HOLD).unwrap()["open"], false);
        assert!(
            press(&mut served, "carry").is_err(),
            "no question, no answer"
        );

        assert!(hold.ask(
            Effect::ShutDown,
            vec!["Notes: 2 notes are not saved".to_owned()]
        ));
        assert!(
            hold.overlays.is_open(Part::PowerHold),
            "it stands over everything"
        );
        let question = served.read(POWER_HOLD).unwrap();
        assert_eq!(question["open"], true);
        assert_eq!(question["title"], t("power-hold-shut-down-title"));
        assert!(
            question["body"]
                .as_str()
                .unwrap()
                .contains("Notes: 2 notes are not saved"),
            "the body names the app in its own words: {question}"
        );
        assert_eq!(question["carry"], t("power-hold-shut-down-anyway"));
        assert_eq!(question["cancel"], t("power-hold-cancel"));

        press(&mut served, "cancel").expect("staying is an answer");
        assert_eq!(hold.follow(), None, "staying carries nothing out");
        assert!(
            !hold.overlays.is_open(Part::PowerHold),
            "and the question goes"
        );
        assert_eq!(served.read(POWER_HOLD).unwrap()["open"], false);

        assert!(hold.ask(
            Effect::LogOut,
            vec!["Writer: an article is not saved".to_owned()]
        ));
        press(&mut served, "carry").expect("going ahead is an answer");
        assert_eq!(hold.follow(), Some(Effect::LogOut));
        assert!(!hold.overlays.is_open(Part::PowerHold));
    }
}
