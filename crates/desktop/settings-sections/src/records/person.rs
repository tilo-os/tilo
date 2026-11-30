//! The person whose settings sections a host keeps: the undo and redo of
//! their steps on each section, published beside the section, and the ids
//! they went by before this device had an identity, whose changes are theirs
//! to take back.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tilo_actions::{ActionInvoker, ActionOutput};
use tilo_resource::MemberId;

use super::resources::theirs;
use super::section::{SectionApi, SectionKind};

/// The operation type of a person record's undo and redo.
pub(crate) const HISTORY_TYPE: &str = "tilo.app.person-history";

/// The most steps one undo or redo of a person record takes.
const MAX_STEPS: i64 = 50;

/// What a person record's undo or redo was asked.
#[derive(serde::Serialize, serde::Deserialize)]
struct HistoryRequest {
    record: String,
    undo: bool,
    steps: Option<i64>,
}

/// One open section as the person publishes it.
struct Published {
    id: String,
    label: String,
    api: Rc<SectionApi>,
    /// Take back (`true`) or redo (`false`) one of the person's steps, for
    /// the invoker named. Whether there was one.
    step: Step,
}

/// Take back (`true`) or redo (`false`) one step for the invoker named.
type Step = Box<dyn Fn(bool, &tilo_actions::Actor) -> bool>;

/// The person the sections are changed by, whose undo and redo of their
/// steps on each section are published beside it. The sections' history is
/// the settings document's, so the host holds no person records beside them.
pub(crate) struct PersonState {
    app_id: &'static str,
    me: MemberId,
    /// The ids they went by before this device had an identity: changes
    /// made under any of them are theirs.
    earlier: Vec<String>,
    opened: RefCell<HashMap<(&'static str, String), Rc<SectionApi>>>,
    published: RefCell<Vec<Published>>,
}

impl PersonState {
    /// The person `me`, whose records this host does not hold: their undo
    /// and redo of the settings sections are published all the same, and
    /// read the sections' history in the settings document. `earlier` are
    /// the ids they went by before this device had an identity, whose
    /// changes are theirs too.
    pub(crate) fn without_resources(
        me: MemberId,
        earlier: Vec<String>,
        app_id: &'static str,
        _app_title: &'static str,
    ) -> Self {
        Self {
            app_id,
            me,
            earlier,
            opened: RefCell::default(),
            published: RefCell::default(),
        }
    }

    /// The settings section `kind` held as a record, opened on first use and
    /// published with the undo and redo of each invoker's steps on it.
    pub(crate) fn open_section(&self, kind: Rc<SectionKind>) -> Rc<SectionApi> {
        let key = (self.app_id, kind.kind.to_owned());
        if let Some(api) = self.opened.borrow().get(&key) {
            return Rc::clone(api);
        }
        let api = Rc::new(SectionApi::new(
            kind,
            Some(self.me.clone()),
            self.earlier.clone(),
        ));
        let stepping = Rc::downgrade(&api);
        self.published.borrow_mut().push(Published {
            id: api.id().to_owned(),
            label: api.label().to_owned(),
            api: Rc::clone(&api),
            step: Box::new(move |undo, by| {
                stepping.upgrade().is_some_and(|api| api.step(undo, by))
            }),
        });
        self.opened.borrow_mut().insert(key, Rc::clone(&api));
        api
    }

    /// The open sections as resources of their own: the person's undo and
    /// redo of each, which the palette and agents reach like the app's own
    /// history.
    pub(crate) fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        self.published
            .borrow()
            .iter()
            .map(|published| {
                published
                    .api
                    .publish()
                    .with_action(history_spec(&published.id, &published.label, true))
                    .with_action(history_spec(&published.id, &published.label, false))
            })
            .collect()
    }

    /// Answer an undo or redo of an open section: how many steps it took.
    pub(crate) fn answer_for(
        &self,
        payload: &[u8],
        invoker: &ActionInvoker,
    ) -> Result<ActionOutput, String> {
        let request: HistoryRequest =
            tilo_actions::decode_json(payload).map_err(|error| error.to_string())?;
        let steps = request.steps.unwrap_or(1);
        if !(1..=MAX_STEPS).contains(&steps) {
            return Err(format!("steps is 1 to {MAX_STEPS}"));
        }
        if !theirs(invoker, &self.me) {
            return Err(format!(
                "`{}` is {}'s own; only they change it",
                request.record, self.me
            ));
        }
        let published = self.published.borrow();
        let record = published
            .iter()
            .find(|published| published.id == request.record)
            .ok_or_else(|| format!("no record of yours is open as {}", request.record))?;
        let mut taken = 0;
        while taken < steps && (record.step)(request.undo, &invoker.acting.by) {
            taken = taken.saturating_add(1);
        }
        if taken == 0 {
            return Err(if request.undo {
                "nothing of yours to undo".to_owned()
            } else {
                "nothing of yours to redo".to_owned()
            });
        }
        Ok(ActionOutput {
            value: Some(serde_json::json!({ "steps": taken })),
            resources: vec![record.id.clone()],
        })
    }
}

fn history_spec(record: &str, label: &str, undo: bool) -> tilo_actions::ActionSpec {
    let mut spec = history_operation(record.to_owned(), label, undo);
    spec.type_mut().contract.result = tilo_actions::ResultSpec::Json {
        schema: serde_json::json!({
            "type": "object",
            "properties": { "steps": { "type": "integer" } },
        }),
    };
    spec
}

fn history_operation(record: String, label: &str, undo: bool) -> tilo_actions::ActionSpec {
    let (id, verb) = if undo {
        ("undo", "Undo")
    } else {
        ("redo", "Redo")
    };
    tilo_actions::ActionSpec::typed_operation(
        id,
        verb,
        verb,
        tilo_actions::OperationKind::Effect,
        HISTORY_TYPE,
        vec![
            tilo_actions::ActionParam::optional(
                "steps",
                tilo_actions::ParamType::Number,
                "How many of your steps (default 1, at most 50)",
            )
            .nullable(),
        ],
        move |args| {
            tilo_actions::EncodedAction::encode_operation(
                HISTORY_TYPE,
                &HistoryRequest {
                    record: record.clone(),
                    undo,
                    steps: args.integer("steps"),
                },
            )
            .unwrap_or_else(|_| tilo_actions::EncodedAction {
                type_id: tilo_actions::resource::INVALID_ARGUMENTS_TYPE.to_owned(),
                payload: Vec::new(),
            })
        },
    )
    .of_kind(tilo_actions::ActionKind::Read)
    .with_description(if undo {
        crate::service::i18n::t_args(
            "settings-section-undo-description",
            &[("label", label.into())],
        )
    } else {
        crate::service::i18n::t_args(
            "settings-section-redo-description",
            &[("label", label.into())],
        )
    })
}
