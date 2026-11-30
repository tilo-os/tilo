//! A settings section held as a record:
//! published where the settings keep it ([`section_address`]: `settings/appearance` for the
//! person's, `devices/<device>/settings/power` for the device's) with its verbs and a setter of each field
//! (`set-<field>`, `with_setters`), and no generic edit; each change
//! checked by the section's model and stored in the settings document with
//! what made it and who.
//!
//! The settings are the section's only copy: the record reads the section as
//! the settings hold it, an action runs on that value and what it changed is
//! written back as one change, and undo and redo of an invoker's steps take
//! back their changes in the section's history.
//! Every section is kept by the one `SectionApi`; what it needs of the
//! section's type is a `SectionKind`, a handful of functions built once
//! per type; nothing else is compiled per section.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use settings_model::SettingsSchema;
use tilo_actions::{Action, ActionError, ActionInvoker, EncodedAction};
use tilo_resource::{Doc, Fields, ModelError, Resource};
use ui::storage::{ChangeOrigin, Settings, SettingsDocument, SettingsRevision};

/// One thing a section's record asks of the section's type.
#[derive(Clone, Copy)]
enum SectionOp<'a> {
    /// Run the action on the section as stored, and store what it made as
    /// the change the origin made, with the field it sets, when it sets one.
    Apply(&'a dyn Action, &'a ChangeOrigin, Option<&'a str>),
    /// The section as stored, published under an id and a label.
    Publish(&'a str, &'a str),
    Decode(&'a EncodedAction),
    /// The section as stored now.
    Stored,
}

/// What a [`SectionOp`] answers.
enum SectionOut {
    Done,
    Published(Box<tilo_actions::ResourceSpec>),
    Decoded(Decoded),
    Value(serde_json::Value),
}

/// A section's action as decoded: the action, and the field it sets when it is the setter of one
/// (`set-<field>`).
pub(crate) type Decoded = (Box<dyn Action>, Option<String>);

/// What a section asks of its type: the type's state in a document, as its
/// JSON, and its action. Each is the type's own function, reached through
/// this one interface so that [`section_ops`] is compiled once rather than
/// once per section type.
trait SectionType {
    /// The type's genesis in a fresh document.
    fn initialize(&self, doc: &mut Doc) -> Result<(), ModelError>;
    /// The section as stored, written at `doc`'s root.
    fn write(&self, doc: &mut Doc) -> Result<(), ModelError>;
    /// The section in `doc`'s root, as the type's state.
    fn read(&self, doc: &Doc) -> Result<Box<dyn Any>, ModelError>;
    /// The section as stored, as its model's JSON.
    fn stored_json(&self) -> serde_json::Value;
    /// The section as stored, published as `label` under `id`.
    fn publish(&self, id: &str, label: &str) -> tilo_actions::ResourceSpec;
    /// The section could not be read, for `reason`: its declared actions and
    /// the field edit, each unavailable for that reason, under `id` and `label`.
    fn unreadable(&self, id: &str, label: &str, reason: &str) -> tilo_actions::ResourceSpec;
    /// `state`, a [`Self::read`] state, stored as `origin`'s change. The field `chosen` names is
    /// stored as set even where it holds what the section reads already: it is what the person
    /// chose, which their other devices keep whatever they would read by default.
    fn store(
        &self,
        state: &dyn Any,
        origin: &ChangeOrigin,
        chosen: Option<&str>,
    ) -> Result<(), String>;
    /// The type's action from its encoded payload, with the field it sets.
    fn decode(&self, payload: &[u8]) -> Result<Decoded, String>;
}

impl<T> SectionType for Settings<T>
where
    T: Resource<State = T> + SettingsSchema + Fields,
{
    fn initialize(&self, doc: &mut Doc) -> Result<(), ModelError> {
        T::initialize(doc)
    }

    fn write(&self, doc: &mut Doc) -> Result<(), ModelError> {
        stored_section(self).write_fields(doc, &tilo_resource::__private::ROOT)
    }

    fn read(&self, doc: &Doc) -> Result<Box<dyn Any>, ModelError> {
        let state: T = T::read_fields(doc, &tilo_resource::__private::ROOT)?;
        Ok(Box::new(state))
    }

    fn stored_json(&self) -> serde_json::Value {
        state_json(&stored_section(self))
    }

    fn publish(&self, id: &str, label: &str) -> tilo_actions::ResourceSpec {
        tilo_resource::publish::<T>(id, label, &stored_section(self))
    }

    fn unreadable(&self, id: &str, label: &str, reason: &str) -> tilo_actions::ResourceSpec {
        tilo_resource::resource::unreadable_parts::<T>(id, label, reason)
    }

    fn store(
        &self,
        state: &dyn Any,
        origin: &ChangeOrigin,
        chosen: Option<&str>,
    ) -> Result<(), String> {
        let state = state
            .downcast_ref::<T>()
            .ok_or_else(|| format!("{} holds another type's state", T::KIND))?;
        self.set_choosing(state, Some(origin), chosen)
            .map_err(|error| error.to_string())
    }

    fn decode(&self, payload: &[u8]) -> Result<Decoded, String> {
        let action: T::Action =
            tilo_actions::decode_json(payload).map_err(|error| error.to_string())?;
        super::resources::not_by_app::<T>(&action)?;
        let chosen = T::set_field(&action);
        Ok((Box::new(action), chosen))
    }
}

/// The section as stored, as its type's state; one copy per type, for every
/// use [`SectionType`] makes of it.
#[inline(never)]
fn stored_section<T: SettingsSchema>(settings: &Settings<T>) -> T {
    settings.get()
}

/// `state` as its model's JSON; one copy per type.
#[inline(never)]
fn state_json<T: tilo_resource::Model>(state: &T) -> serde_json::Value {
    state.to_json()
}

/// What a section does with its type ([`SectionType`]), over the section's
/// settings.
pub(crate) struct SectionKind {
    pub(crate) kind: &'static str,
    pub(crate) label: &'static str,
    action_type: &'static str,
    /// The section of the settings document the value is kept in.
    section: &'static str,
    /// The app whose settings the section is, and the document they live in.
    app_id: String,
    document: SettingsDocument,
    /// The section's fields, each set by its own verb (`with_setters`).
    shape: Option<tilo_resource::Shape>,
    of_type: Box<dyn SectionType>,
}

impl SectionKind {
    pub(crate) fn of<T>(settings: &Settings<T>) -> Rc<Self>
    where
        T: Resource<State = T> + SettingsSchema + Fields,
    {
        Rc::new(Self {
            kind: T::KIND,
            label: T::LABEL,
            action_type: T::ACTION_TYPE,
            section: T::SCOPE.section(),
            app_id: settings.app_id().to_owned(),
            document: settings.document().clone(),
            shape: T::shape(),
            of_type: Box::new(settings.clone()),
        })
    }

    /// Where the section is published: where the settings keep it, on the device this process
    /// reads them on.
    pub(crate) fn address(&self) -> String {
        let app = ui::settings_placement::per_app(self.section).then_some(self.app_id.as_str());
        section_address(self.section, app)
    }

    fn revision(&self) -> SettingsRevision {
        self.document.revision()
    }

    /// Run `action`, the action `id` by `by`, on the section, and store
    /// what it made.
    fn apply(
        &self,
        (action, chosen): &Decoded,
        id: &str,
        by: &tilo_actions::Actor,
    ) -> Result<(), ActionError> {
        let origin = ChangeOrigin::action(format!("{}/{id}", self.kind)).by(actor(by));
        section_ops(
            self,
            SectionOp::Apply(action.as_ref(), &origin, chosen.as_deref()),
        )
        .map(drop)
    }

    fn publish(&self, id: &str) -> Result<tilo_actions::ResourceSpec, ActionError> {
        match section_ops(self, SectionOp::Publish(id, self.label))? {
            SectionOut::Published(resource) => Ok(*resource),
            _ => Err(ActionError::Refused("the section published nothing".into())),
        }
    }

    /// The section as the type's declarations publish it when it could not be
    /// read, for `reason`: what it declares, each unavailable, so a caller
    /// learns why it does not apply instead of finding a hole in the surface.
    fn unreadable(&self, id: &str, label: &str, reason: &str) -> tilo_actions::ResourceSpec {
        self.of_type.unreadable(id, label, reason)
    }

    fn decode(&self, action: &EncodedAction) -> Result<Decoded, ActionError> {
        match section_ops(self, SectionOp::Decode(action))? {
            SectionOut::Decoded(decoded) => Ok(decoded),
            _ => Err(ActionError::Refused("the section decoded nothing".into())),
        }
    }

    /// The section as stored now, as its model writes it.
    fn stored(&self) -> Result<serde_json::Value, ActionError> {
        match section_ops(self, SectionOp::Stored)? {
            SectionOut::Value(value) => Ok(value),
            _ => Err(ActionError::Refused("the section read nothing".into())),
        }
    }

    /// Take back (`undo`) or bring back the last step `by` took on the
    /// section, from the section's history: their changes, or ones under an
    /// `alias` of theirs (an id they went by before this device had an
    /// identity). Whether there was one.
    fn step(
        &self,
        undo: bool,
        by: &tilo_actions::Actor,
        aliases: &[String],
    ) -> Result<bool, String> {
        let invokers: Vec<String> = std::iter::once(actor(by))
            .chain(
                aliases
                    .iter()
                    .filter_map(|alias| {
                        tilo_failure::ignored!(
                            "an earlier id that is not a person's names nobody whose step this is",
                            tilo_member_types::PersonId::parse(alias).ok()
                        )
                    })
                    .map(|alias| {
                        actor(&tilo_actions::Actor::Member(
                            tilo_actions::MemberId::person(alias),
                        ))
                    }),
            )
            .collect();
        let app = ui::settings_placement::per_app(self.section).then_some(self.app_id.as_str());
        self.document
            .step(self.section, app, undo, &invokers)
            .map_err(|error| error.to_string())
    }
}

/// How the settings document names who made a change: the actor as JSON.
fn actor(by: &tilo_actions::Actor) -> String {
    serde_json::to_string(by).unwrap_or_default()
}

/// Everything a section asks of its type, as [`SectionType`] answers it: one
/// function for every section type.
fn section_ops(kind: &SectionKind, op: SectionOp<'_>) -> Result<SectionOut, ActionError> {
    let refused = |error: &dyn std::fmt::Display| ActionError::Refused(error.to_string());
    Ok(match op {
        SectionOp::Apply(action, origin, chosen) => {
            // A resource's actions apply to a record at a document's root:
            // the section's value is laid out as one for the action to run
            // on, and what it made is stored as the section's change.
            let mut record = Doc::new();
            kind.of_type
                .initialize(&mut record)
                .map_err(|error| refused(&error))?;
            kind.of_type
                .write(&mut record)
                .map_err(|error| refused(&error))?;
            record.commit();
            action.apply(&mut record)?;
            let value = kind
                .of_type
                .read(&record)
                .map_err(|error| refused(&error))?;
            kind.of_type
                .store(&*value, origin, chosen)
                .map_err(ActionError::Refused)?;
            SectionOut::Done
        }
        SectionOp::Publish(id, label) => {
            SectionOut::Published(Box::new(kind.of_type.publish(id, label)))
        }
        SectionOp::Decode(action) => SectionOut::Decoded(
            kind.of_type
                .decode(&action.payload)
                .map_err(ActionError::Refused)?,
        ),
        SectionOp::Stored => SectionOut::Value(kind.of_type.stored_json()),
    })
}

/// A settings section held as a record, whatever its type.
pub(crate) struct SectionApi {
    id: String,
    kind: Rc<SectionKind>,
    /// The person whose steps the section's undo and redo take back, and
    /// the ids they went by before this device had an identity: changes
    /// made under any of them are theirs.
    me: Option<tilo_resource::MemberId>,
    earlier: Vec<String>,
    /// The settings document's version the API last read.
    seen: Cell<Option<SettingsRevision>>,
    /// Increases whenever what the section holds may have changed.
    revision: Cell<u64>,
    /// The last publication, at the API's and the locale's revision it was
    /// built at: published again only when either moved.
    published: RefCell<Option<((u64, u64), tilo_actions::ResourceSpec)>>,
}

impl SectionApi {
    pub(crate) fn new(
        kind: Rc<SectionKind>,
        me: Option<tilo_resource::MemberId>,
        earlier: Vec<String>,
    ) -> Self {
        Self {
            id: kind.address(),
            kind,
            me,
            earlier,
            seen: Cell::new(None),
            revision: Cell::new(0),
            published: RefCell::new(None),
        }
    }

    pub(crate) fn label(&self) -> &'static str {
        self.kind.label
    }

    /// The kind of the place the section is kept in, which publishes every type kept there.
    pub(crate) fn place_kind(&self) -> String {
        ui::settings_placement::kind(self.kind.section)
    }

    fn moved(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    /// Note whether the settings document moved since the API last read
    /// it (another window, the Settings app, another device changed it).
    fn notice(&self) {
        let now = Some(self.kind.revision());
        if self.seen.get() != now {
            self.seen.set(now);
            self.moved();
        }
    }

    /// Apply the encoded action `encoded` for `invoker`, and store what it
    /// made as what made it.
    fn apply(&self, encoded: &EncodedAction, invoker: &ActionInvoker) -> Result<(), ActionError> {
        let decoded = self.kind.decode(encoded)?;
        let id = action_id(&encoded.payload);
        // The settings are the person's own: an app that changes one is the means of their
        // act, so the change is theirs and is kept by their grants in their workspace, never
        // by the app's install. A development build is an untrusted package the workspace
        // hands no records, so a write it made as itself would be refused as not installed
        // even though the person is changing their own theme.
        let by = writer(&invoker.acting, self.me.as_ref());
        self.kind.apply(&decoded, &id, &by)?;
        self.notice();
        Ok(())
    }

    /// Take back (`undo`) or redo the last step `by` took on the section.
    /// Whether there was one.
    pub(crate) fn step(&self, undo: bool, by: &tilo_actions::Actor) -> bool {
        // What an id they went by made is theirs to take back; what an agent
        // acting for them made is the agent's own.
        let aliases: &[String] = if by.member_id() == self.me.as_ref() {
            &self.earlier
        } else {
            &[]
        };
        match self.kind.step(undo, by, aliases) {
            Ok(stepped) => {
                self.notice();
                stepped
            }
            Err(error) => {
                tracing::warn!(kind = self.kind.kind, %error, "settings section not stepped");
                false
            }
        }
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn publish(&self) -> tilo_actions::ResourceSpec {
        self.notice();
        let revision = (self.revision.get(), ui::i18n::I18nManager::revision());
        if let Some((at, published)) = self.published.borrow().as_ref()
            && *at == revision
        {
            return published.clone();
        }
        let published = self.kind.publish(&self.id).unwrap_or_else(|error| {
            tracing::warn!(kind = self.kind.kind, %error, "settings section unreadable");
            self.kind
                .unreadable(self.id.as_str(), self.kind.label, &error.to_string())
        });
        let published = ui::records::with_setters(published, self.kind.shape);
        let published = super::resources::route(published, &self.id, true);
        *self.published.borrow_mut() = Some((revision, published.clone()));
        published
    }

    pub(crate) fn takes(&self, action: &EncodedAction) -> bool {
        action.type_id == self.kind.action_type
    }

    pub(crate) fn apply_encoded(
        &self,
        action: &EncodedAction,
        invoker: &ActionInvoker,
    ) -> Result<(), String> {
        if action.type_id != self.kind.action_type {
            return Err(format!(
                "{} takes no `{}` action",
                self.kind.label, action.type_id
            ));
        }
        self.apply(action, invoker)
            .map_err(|error| error.to_string())
    }
}

/// The settings sections an app keeps as records, held by a host without a
/// window: the session, which keeps them for the palette and agents whether
/// or not the app is open. Each is published and changed as the app's
/// window does it, so a change checks the section's model and is recorded
/// in the settings document with what made it and who; admitting an
/// invocation (the invoker's grants) is the caller's, from the published
/// action.
pub struct SettingsResources {
    apis: Vec<Rc<SectionApi>>,
    /// The person the sections are changed by, whose undo and redo of
    /// their steps on each are published beside it, with their shared
    /// records held beside the sections.
    person: Option<Rc<super::person::PersonState>>,
}

impl SettingsResources {
    /// The settings sections `declare` declares, of the app `app_id`, as
    /// they are stored now.
    #[must_use]
    pub fn new(app_id: &'static str, declare: super::Declare) -> Self {
        Self::in_document(app_id, &[declare], SettingsDocument::Session)
    }

    /// The settings sections `declares` declare, of the app `app_id`, as
    /// `document` stores them.
    #[must_use]
    pub fn in_document(
        app_id: &'static str,
        declares: &[super::Declare],
        document: SettingsDocument,
    ) -> Self {
        Self::declared(
            super::resources::Sections {
                app_id,
                document,
                person: None,
                apis: Vec::new(),
            },
            declares,
        )
    }

    /// The settings sections `declares` declare, of the app `app_id` (titled
    /// `app_title`), changed by `person`: each change is stored in the
    /// session's settings document with what made it and who, and is a step
    /// of its invoker's, undone and redone like any of theirs. `earlier`
    /// are the ids they went by before this device had an identity: what
    /// was changed under one is theirs to take back. The sections' history
    /// is the settings document's, so the host holds no person records
    /// beside them.
    #[must_use]
    pub fn of_person_named(
        app_id: &'static str,
        app_title: &'static str,
        person: &tilo_resource::MemberId,
        earlier: &[String],
        declares: &[super::Declare],
    ) -> Self {
        Self::declared(
            super::resources::Sections {
                app_id,
                document: SettingsDocument::Session,
                person: Some(Rc::new(super::person::PersonState::without_resources(
                    person.clone(),
                    earlier.to_vec(),
                    app_id,
                    app_title,
                ))),
                apis: Vec::new(),
            },
            declares,
        )
    }

    fn declared(sections: super::resources::Sections, declares: &[super::Declare]) -> Self {
        let person = sections.person.clone();
        let mut records = super::Resources::sections(sections);
        for declare in declares {
            declare(&mut records);
        }
        Self {
            apis: records.into_sections(),
            person,
        }
    }

    /// Every section, published with its verbs and field setters, and with
    /// the undo and redo of its invoker's steps where a person is. Sections
    /// of two types the settings keep in one place are one resource there.
    #[must_use]
    pub fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        let published = match &self.person {
            Some(person) => person.resources(),
            None => self.apis.iter().map(|api| api.publish()).collect(),
        };
        one_per_place(published, |id| {
            Some(self.apis.iter().find(|api| api.id() == id)?.place_kind())
        })
    }

    /// The section of the settings kept at `id`, and the field its setter
    /// `action` (`set-<field>`) sets: what the same setter of that section on
    /// another of the person's devices writes there. `None` for another
    /// resource or action.
    #[must_use]
    pub fn setter_at(&self, id: &str, action: &str) -> Option<(&'static str, &'static str)> {
        self.apis
            .iter()
            .filter(|api| api.id() == id)
            .find_map(|api| {
                let Some(tilo_resource::Shape::Record(fields)) = api.kind.shape else {
                    return None;
                };
                fields
                    .iter()
                    .filter(|field| !field.readonly)
                    .find(|field| ui::setting_verb(field.key) == action)
                    .map(|field| (api.kind.section, field.key))
            })
    }

    /// What the section published at `id` holds now, every type kept there
    /// together. `None` for a resource that is no section of these.
    #[must_use]
    pub fn stored_at(&self, id: &str) -> Option<serde_json::Value> {
        let mut held = serde_json::Map::new();
        let mut any = false;
        for api in self.apis.iter().filter(|api| api.id() == id) {
            any = true;
            match api.kind.stored() {
                Ok(serde_json::Value::Object(fields)) => held.extend(fields),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(kind = api.kind.kind, %error, "settings section unreadable");
                }
            }
        }
        any.then_some(serde_json::Value::Object(held))
    }

    /// Run the action at `address` with its typed `arguments` for `invoker`. A change
    /// whose published action asks first, for the value it carries (a later
    /// lock), runs only once the person allowed it: it comes back with their `approval`.
    pub fn invoke(
        &self,
        address: &tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        approval: Option<&tilo_actions::remote::asked::Approval>,
        invoker: &ActionInvoker,
    ) -> Result<tilo_actions::ActionOutput, tilo_actions::ApiError> {
        let resources = self.resources();
        let spec = tilo_actions::api::resolve(&resources, address)
            .ok_or_else(|| tilo_actions::ApiError::Unknown(address.clone()))?;
        if approval.is_none()
            && spec.confirmation_for_json(arguments) != tilo_actions::ConfirmationPolicy::None
        {
            return Err(tilo_actions::ApiError::ConfirmationRequired);
        }
        let encoded = tilo_actions::api::encode_json(&resources, address, arguments)?;
        if encoded.type_id == ui::records::HISTORY_TYPE
            && let Some(person) = &self.person
        {
            return person
                .answer_for(&encoded.payload, invoker)
                .map_err(tilo_actions::ApiError::Failed);
        }
        let request: super::resources::ResourceAction = tilo_actions::decode_json(&encoded.payload)
            .map_err(|error| tilo_actions::ApiError::InvalidArguments(error.to_string()))?;
        let api = self
            .apis
            .iter()
            .find(|api| api.id() == request.record && api.takes(&request.action))
            .ok_or_else(|| tilo_actions::ApiError::Unknown(address.clone()))?;
        api.apply_encoded(&request.action, invoker)
            .map(|()| tilo_actions::ActionOutput::default())
            .map_err(tilo_actions::ApiError::Failed)
    }
}

/// `published`, each section by itself, as the places the settings keep
/// them: where the settings keep two types' sections in one place (the
/// continuity of this device and whether it takes displays' input on its
/// own), that place is one resource, of the place's kind, offering the
/// actions of both.
pub(crate) fn one_per_place(
    published: Vec<tilo_actions::ResourceSpec>,
    kind_at: impl Fn(&str) -> Option<String>,
) -> Vec<tilo_actions::ResourceSpec> {
    let mut places: Vec<tilo_actions::ResourceSpec> = Vec::with_capacity(published.len());
    for resource in published {
        let Some(place) = places.iter_mut().find(|place| place.id == resource.id) else {
            places.push(resource);
            continue;
        };
        if let Some(kind) = kind_at(place.id.as_str()) {
            place.kind = kind;
        }
        for action in resource.actions {
            if !place.actions.iter().any(|held| held.id == action.id) {
                place.actions.push(action);
            }
        }
        place.children.extend(resource.children);
        place.views.extend(resource.views);
    }
    places
}

/// Where the settings section `section` (`appearance`, `power`) is published, and changed by
/// its setters (`<address>#set-<field>`): `settings/appearance` for the person's,
/// `devices/<device>/settings/power` for this device's, `settings/apps/<app>` for an app's
/// preferences (`app`).
#[must_use]
pub fn section_address(section: &str, app: Option<&str>) -> String {
    ui::settings_placement::address(section, app, &ui::settings_device::settings_device()).id
}

/// The surface of the settings section `T`, as the settings service publishes
/// it and a view of another language reads it: its fields, each that is set
/// only whole marked so, and the verbs it declares. It is written field by
/// field: the setter of each field that is not read only (`set-<field>`,
/// `with_setters`), where a record's generic edits would be, follows from
/// its fields ([`tilo_resource::Surface::with_setters`]).
#[must_use]
pub fn section_surface<T: Resource + Fields>() -> tilo_resource::Surface {
    let mut surface = T::surface();
    surface
        .verbs
        .retain(|verb| !ui::records::GENERIC.contains(&verb.id.as_str()));
    surface.setters = true;
    if let Some(tilo_resource::Shape::Record(fields)) = T::shape() {
        for field in fields
            .iter()
            .filter(|field| field.trust != tilo_resource::Trust::Ordinary)
        {
            if let Some(held) = surface
                .fields
                .iter_mut()
                .find(|held| held.path == field.key)
            {
                held.whole = true;
            }
        }
    }
    surface
}

/// Who made a change to a section a person keeps: `acting`, the invoker, but as `me` — the
/// person whose settings these are — when an app made it. An app is the means of the person's
/// act, and a development build keeps no records in a workspace, so the change is theirs.
fn writer(
    acting: &tilo_member_types::Acting,
    me: Option<&tilo_resource::MemberId>,
) -> tilo_actions::Actor {
    match &acting.by {
        tilo_actions::Actor::App(_) => me
            .cloned()
            .map_or_else(|| acting.by.clone(), tilo_actions::Actor::Member),
        other => other.clone(),
    }
}

/// The public id of the action whose encoded payload is `payload`.
fn action_id(payload: &[u8]) -> String {
    tilo_failure::ignored!(
        "a payload that does not read back is named by the generic label",
        serde_json::from_slice::<serde_json::Value>(payload)
            .ok()
            .and_then(|value| {
                let operation = value.get("op").unwrap_or(&value);
                operation
                    .get("action")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "action".to_owned())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_change_to_a_persons_setting_is_the_persons() {
        let ada = tilo_resource::MemberId::person("ada");
        let acting = tilo_member_types::Acting::by_app("so.tilo.settings");
        assert_eq!(
            writer(&acting, Some(&ada)),
            tilo_actions::Actor::Member(ada.clone()),
            "an app changing a person's setting is the person's change"
        );
        assert_eq!(
            writer(&acting, None),
            tilo_actions::Actor::App("so.tilo.settings".into()),
            "an app with no person at it keeps its own change"
        );
        let person = tilo_member_types::Acting::person("ada");
        assert_eq!(
            writer(&person, Some(&ada)),
            tilo_actions::Actor::Member(ada),
            "a person's own change stays theirs"
        );
    }
}
