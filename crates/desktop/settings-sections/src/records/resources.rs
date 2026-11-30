//! The settings sections a host holds as records, declared by the app whose
//! settings they are, and published with their verbs and a setter of each
//! field.
//!
//! A section is a resource like an app's own. It is published beside the
//! app's resource so the palette, agents and scripts change it through the
//! same API; every change is recorded in the settings document with what
//! made it and who.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use settings_model::SettingsSchema;
use tilo_actions::{ActionInvoker, EncodedAction, OperationKind};
use tilo_resource::{Fields, Resource};
use ui::storage::{Settings, SettingsDocument};

use super::section::{SectionApi, SectionKind};

/// The operation type a record's published actions are carried out under:
/// the host applies the action to the record it names.
pub(crate) const RESOURCE_ACTION_TYPE: &str = "tilo.app.record-action";

/// One action of a record, as its published operation carries it.
#[derive(Serialize, Deserialize)]
pub(crate) struct ResourceAction {
    pub(crate) record: String,
    pub(crate) action: EncodedAction,
    /// Whether the action invoked declares no answer: what it carries out
    /// (a generic edit carrying a verb that does answer) answers its caller
    /// nothing then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) quiet: bool,
    /// The published action that declares an answer, when what it carries
    /// out names no verb of its own (a note body's `replace-range`, carried
    /// as an edit of the body): it answers as that action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) answers: Option<String>,
}

/// `resource`'s document actions, and those of its children, carried out on
/// the record `record`; nothing else it publishes is answered here.
pub(crate) fn route(
    mut resource: tilo_actions::ResourceSpec,
    record: &str,
    editable: bool,
) -> tilo_actions::ResourceSpec {
    resource.actions = std::mem::take(&mut resource.actions)
        .into_iter()
        .filter(|spec| editable && spec.kind == OperationKind::Document)
        .map(|spec| route_spec(spec, record))
        .collect();
    resource.children = std::mem::take(&mut resource.children)
        .into_iter()
        .map(|child| route(child, record, editable))
        .collect();
    resource
}

/// The document action `spec` carried out on the record `record`.
fn route_spec(spec: tilo_actions::ActionSpec, record: &str) -> tilo_actions::ActionSpec {
    let _phase = tilo_resource::profiling::Phase::start("app.route_spec");
    route_operation(spec, RESOURCE_ACTION_TYPE, record)
}

/// The document action `spec` carried out as the operation `operation` on
/// the record `record`, needing what it declares.
fn route_operation(
    spec: tilo_actions::ActionSpec,
    operation: &'static str,
    record: &str,
) -> tilo_actions::ActionSpec {
    let record = record.to_owned();
    let quiet = matches!(
        spec.action_type().contract.result,
        tilo_actions::ResultSpec::None
    );
    let answers = (!quiet).then(|| spec.id.clone());
    spec.routed(operation, move |action| {
        let routed = ResourceAction {
            record: record.clone(),
            action,
            quiet,
            answers: answers.clone(),
        };
        EncodedAction::encode_operation(operation, &routed).unwrap_or_else(|error| EncodedAction {
            type_id: tilo_actions::resource::INVALID_ARGUMENTS_TYPE.to_owned(),
            payload: error.to_string().into_bytes(),
        })
    })
}

/// Refuse `action` when only the app's own code applies it
/// ([`Resource::by_app`]): an API takes what a caller may send, and this is
/// no caller's, however it came to be encoded.
pub(crate) fn not_by_app<P: Resource>(action: &P::Action) -> Result<(), String> {
    if P::by_app(action) {
        return Err(tilo_resource::by_app_refusal(P::LABEL));
    }
    Ok(())
}

/// Whether `invoker` may ask for a change of what is `me`'s own: `me`
/// themselves, or software acting for their person. How far that software
/// reaches is decided where the record is kept, by its own grants there.
pub(crate) fn theirs(invoker: &ActionInvoker, me: &tilo_resource::MemberId) -> bool {
    invoker.acting.by.member_id() == Some(me)
        || me
            .person_id()
            .is_some_and(|person| invoker.acting.acted_for_person() == Some(person))
}

/// Where a host without a window holds the settings sections it declares.
pub(crate) struct Sections {
    /// The app whose settings they are.
    pub(crate) app_id: &'static str,
    /// The settings document they are stored in.
    pub(crate) document: SettingsDocument,
    /// The person they are changed by: each invoker's steps on them are
    /// published to undo and redo beside them.
    pub(crate) person: Option<Rc<super::person::PersonState>>,
    pub(crate) apis: Vec<Rc<SectionApi>>,
}

/// A declaration of the settings sections a host keeps.
pub type Declare = fn(&mut Resources);

/// The settings sections a host without a window declares: the session,
/// which keeps them for the palette and agents whether or not Settings is
/// open. Nothing else an app declares is opened here.
pub struct Resources {
    sections: Option<Sections>,
}

impl Resources {
    pub(crate) const fn sections(sections: Sections) -> Self {
        Self {
            sections: Some(sections),
        }
    }

    /// The settings sections held.
    pub(crate) fn into_sections(self) -> Vec<Rc<SectionApi>> {
        self.sections
            .map(|sections| sections.apis)
            .unwrap_or_default()
    }

    /// The settings section `T`, a resource model.
    pub fn settings<T>(&mut self) -> &mut Self
    where
        T: Resource<State = T> + Fields + SettingsSchema,
    {
        // A setting that means nothing on this device is not published.
        if !T::available_on(settings_model::DeviceClass::current()) {
            return self;
        }
        if let Some(sections) = &mut self.sections {
            let settings =
                Settings::<T>::for_app(sections.app_id).in_document(sections.document.clone());
            let kind = SectionKind::of(&settings);
            sections.apis.push(match &sections.person {
                Some(person) => person.open_section(kind),
                None => Rc::new(SectionApi::new(kind, None, Vec::new())),
            });
        }
        self
    }
}
