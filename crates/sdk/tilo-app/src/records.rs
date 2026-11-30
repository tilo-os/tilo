//! Record trees built at runtime from what a type cannot spell in its
//! declaration: a settings section's field setters, read from its shape; an
//! app's preferences, whose keys are whatever it holds; and a person's undo
//! and redo of such a record.
//!
//! The framework builds these trees. An app publishes the record its type
//! declares ([`tilo_resource::publish`]), and the settings service publishes
//! these for the sections people change through the palette and agents.

use serde_json::Value;

/// The generic actions a record publishes that would set any of a section's
/// fields: a section takes each change by the verb of the field it sets.
pub const GENERIC: [&str; 3] = [
    tilo_resource::FIELD_EDIT,
    tilo_resource::APPLY,
    tilo_resource::GROUP,
];

/// The parameter of a field's setter carrying the field's whole new value.
pub const SETTER_VALUE: &str = "value";

/// The preferences an app keeps, `held`, as the resource `id` of kind `kind`
/// publishes them: each set by its own verb, `set-<preference>`, taking its
/// new `value` of the type it holds now (any, while it holds nothing).
#[must_use]
pub fn app_preferences(
    id: &str,
    kind: &str,
    app: &str,
    held: &serde_json::Map<String, serde_json::Value>,
) -> tilo_actions::ResourceSpec {
    let mut resource = tilo_actions::ResourceSpec::new(id, kind, app);
    resource.actions = held
        .iter()
        .map(|(preference, now)| preference_setter(kind, preference, now))
        .collect();
    resource
}

/// The verb that sets the app preference `preference`, holding `now`.
fn preference_setter(
    kind: &str,
    preference: &str,
    now: &serde_json::Value,
) -> tilo_actions::ActionSpec {
    use tilo_actions::{ActionParam, ParamType};
    let ty = match now {
        Value::Bool(_) => ParamType::Boolean,
        Value::Number(_) => ParamType::Number,
        Value::String(_) => ParamType::Text,
        Value::Array(_) => ParamType::Array,
        Value::Object(_) | Value::Null => ParamType::Object,
    };
    let mut value = ActionParam::required_owned(SETTER_VALUE, ty, preference.to_owned());
    if now.is_null() {
        value = value.nullable();
    }
    let verb = crate::setting_verb(preference);
    let type_id = format!("{kind}#{verb}");
    tilo_actions::ActionSpec::typed(
        verb,
        format!("Set {}", preference.replace('_', " ")),
        preference,
        tilo_actions::ExecutionLocus::ClientLocal,
        vec![value],
        move |args| tilo_actions::EncodedAction {
            type_id: type_id.clone(),
            payload: Value::Object(args.to_json()).to_string().into_bytes(),
        },
    )
}

/// `published`, a section as its type publishes it, its fields shaped
/// `shape`: each field that is not read only is set by a verb of its own,
/// `set-<field>`, and nothing it publishes, nor any of its items, sets any
/// field at all. A grant names the setting it allows; a declared verb of the
/// same id is the field's setter.
#[must_use]
pub fn with_setters(
    mut published: tilo_actions::ResourceSpec,
    shape: Option<tilo_resource::Shape>,
) -> tilo_actions::ResourceSpec {
    let edit = published
        .actions
        .iter()
        .find(|spec| spec.id == tilo_resource::FIELD_EDIT)
        .cloned();
    without_generic(&mut published);
    if let (Some(edit), Some(tilo_resource::Shape::Record(fields))) = (edit, shape) {
        for field in fields.iter().filter(|field| !field.readonly) {
            let id = crate::setting_verb(field.key);
            if !published.actions.iter().any(|spec| spec.id == id) {
                published.actions.push(setter(&edit, field, id));
            }
        }
    }
    published
}

fn without_generic(resource: &mut tilo_actions::ResourceSpec) {
    resource
        .actions
        .retain(|spec| !GENERIC.contains(&spec.id.as_str()));
    resource.children.iter_mut().for_each(without_generic);
}

/// The setter `id` of `field`, built of the section's own field edit `edit`:
/// it takes the field's whole new `value`, or an `edit` inside it whose path
/// starts at the field, and asks first exactly where that edit would.
fn setter(
    edit: &tilo_actions::ActionSpec,
    field: &tilo_resource::FieldShape,
    id: String,
) -> tilo_actions::ActionSpec {
    use tilo_actions::{ActionArgs, ActionParam, ParamType};
    let key = field.key;
    let mut params = Vec::new();
    // A collection is changed item by item.
    if !matches!(
        field.shape,
        tilo_resource::Shape::Collection(_) | tilo_resource::Shape::Keyed(_)
    ) {
        let schema = (field.schema)();
        let mut value = ActionParam::optional_owned(
            SETTER_VALUE,
            tilo_actions::params::param_type_of(&schema),
            field.title,
        );
        if admits_null(&schema) {
            value = value.nullable();
        }
        params.push(value.with_schema(schema));
    }
    // A field whose every change may weaken the person's security is set
    // whole, so whoever reads the inert contract reads the value it gets.
    if field.trust == tilo_resource::Trust::Ordinary {
        params.push(ActionParam::optional_owned(
            tilo_resource::EDIT_PARAM,
            ParamType::Object,
            "An edit inside the field: {path, op, ...} as `field-edit` takes it, its path starting at the field",
        ));
    }
    // What the section's own field edit is for these arguments.
    let edit_params = edit.params().to_vec();
    let rooted = std::sync::Arc::new(move |args: &ActionArgs| -> Result<ActionArgs, String> {
        let arguments = rooted_edit(key, args.to_json())?;
        ActionArgs::bind_json(&edit_params, &arguments).map_err(|error| error.to_string())
    });
    let (build, risk, undo, need) = (
        std::sync::Arc::clone(&rooted),
        std::sync::Arc::clone(&rooted),
        std::sync::Arc::clone(&rooted),
        rooted,
    );
    let (build_edit, risk_edit, undo_edit, need_edit) =
        (edit.clone(), edit.clone(), edit.clone(), edit.clone());
    let declared = edit.contract.need();
    let fallback = declared.clone();
    let mut spec = tilo_actions::ActionSpec::typed(
        id,
        format!("Set {}", key.replace('_', " ")),
        field.title,
        tilo_actions::ExecutionLocus::ClientLocal,
        params,
        move |args| match build(args).and_then(|args| {
            build_edit
                .build_json(&args.to_json())
                .map_err(|error| error.to_string())
        }) {
            Ok(encoded) => encoded,
            Err(reason) => tilo_actions::EncodedAction {
                type_id: tilo_actions::resource::INVALID_ARGUMENTS_TYPE.to_owned(),
                payload: reason.into_bytes(),
            },
        },
    )
    .with_description(field.title)
    .with_need(declared)
    .with_need_of(move |args| {
        need(args).map_or_else(|_| fallback.clone(), |args| need_edit.need_for_args(&args))
    })
    .with_risk(move |args| {
        risk(args).map_or(tilo_actions::RiskLevel::Low, |args| {
            risk_edit.risk_for(&args)
        })
    })
    .with_undo_of(move |args| undo(args).is_ok_and(|args| undo_edit.undoable_for(&args)));
    let availability = edit.contract.availability.clone();
    let tags = field_tags(&edit.contract.tags, key);
    let contract = &mut spec.type_mut().contract;
    contract.availability = availability;
    contract.tags.extend(tags);
    spec
}

/// The arguments of a section's field edit for its setter of the field
/// `key` given `arguments`: the field set to the `value`, or the `edit`
/// inside it, its path from the record's root.
fn rooted_edit(
    key: &str,
    mut arguments: serde_json::Map<String, serde_json::Value>,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let field = serde_json::json!({ "field": key });
    let edit = match (
        arguments.remove(SETTER_VALUE),
        arguments.remove(tilo_resource::EDIT_PARAM),
    ) {
        (Some(value), None) => serde_json::json!({ "path": [field], "op": "set", "value": value }),
        (None, Some(serde_json::Value::Object(mut edit))) => {
            let mut path = vec![field];
            match edit.remove("path") {
                Some(serde_json::Value::Array(rest)) => path.extend(rest),
                None => {}
                Some(_) => return Err("an edit's path is a list of steps".to_owned()),
            }
            edit.insert("path".to_owned(), serde_json::Value::Array(path));
            serde_json::Value::Object(edit)
        }
        (Some(_), Some(_)) => {
            return Err("give the value or an edit inside it, not both".to_owned());
        }
        (None, _) => return Err("give the field's value or an edit inside it".to_owned()),
    };
    Ok(serde_json::Map::from_iter([(
        tilo_resource::EDIT_PARAM.to_owned(),
        edit,
    )]))
}

/// Whether a value of `schema` may be null: an optional field.
fn admits_null(schema: &serde_json::Value) -> bool {
    let null = serde_json::json!("null");
    match schema.get("type") {
        Some(serde_json::Value::Array(kinds)) => kinds.contains(&null),
        Some(kind) => *kind == null,
        None => ["anyOf", "oneOf"].iter().any(|key| {
            schema
                .get(key)
                .and_then(serde_json::Value::as_array)
                .is_some_and(|alternatives| alternatives.iter().any(admits_null))
        }),
    }
}

/// The confirmation tags of a section's field edit, `tags`, that are about
/// the field `key`, their paths from the field: whoever reads a setter's
/// inert contract asks where an edit of the field would (a field set whole
/// asks for any value where a value of it may weaken the lock).
fn field_tags(tags: &[String], key: &str) -> Vec<String> {
    use tilo_actions::policy::edits::{
        FIELD_EDIT_TAG, GUARDED_FIELD_TAG, QUIET_REMOVAL_TAG, WEAKENING_FIELD_TAG,
    };
    let mut about: Vec<String> = tags
        .iter()
        .filter_map(|tag| {
            let (prefix, rest) = [GUARDED_FIELD_TAG, QUIET_REMOVAL_TAG, WEAKENING_FIELD_TAG]
                .into_iter()
                .find_map(|prefix| Some((prefix, tag.strip_prefix(prefix)?)))?;
            let (path, tail) = rest.find('\t').map_or((rest, ""), |at| rest.split_at(at));
            let below = if path == key {
                ""
            } else {
                path.strip_prefix(key)?.strip_prefix('.')?
            };
            Some(format!("{prefix}{below}{tail}"))
        })
        .collect();
    if !about.is_empty() {
        about.push(FIELD_EDIT_TAG.to_owned());
    }
    about
}

/// The operation type of a person record's undo and redo.
pub const HISTORY_TYPE: &str = "tilo.app.person-history";

/// What a person record's undo or redo was asked.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct HistoryRequest {
    pub record: String,
    pub undo: bool,
    pub steps: Option<i64>,
}

/// The undo (`undo`) or redo of one of the person's steps on `record`, named
/// `description` as people read it: how many steps it took, when it answered.
#[must_use]
pub fn history_spec(record: &str, undo: bool, description: String) -> tilo_actions::ActionSpec {
    let mut spec = history_operation(record.to_owned(), undo, description);
    spec.type_mut().contract.result = tilo_actions::ResultSpec::Json {
        schema: serde_json::json!({
            "type": "object",
            "properties": { "steps": { "type": "integer" } },
        }),
    };
    spec
}

fn history_operation(record: String, undo: bool, description: String) -> tilo_actions::ActionSpec {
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
    .with_description(description)
}
