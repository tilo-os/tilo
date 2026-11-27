//! The desktop's keyboard shortcuts on the action API, to read.
//!
//! The action broker publishes the shortcut catalogue
//! ([`settings_store::keyboard_shortcuts`]) next to each workspace's own
//! actions as one resource, [`RESOURCE`], carrying `list`: every shortcut
//! with its label, current and default chords, whether it can be rebound
//! and its category, as JSON. Chords come twice: canonically (`chords`,
//! `defaults`: what the `shortcuts` settings section's `rebind` takes) and as
//! the active keyboard layout's keycaps spell them (`chord_labels`,
//! `default_labels`: what a person reads, `Strg+Umschalt+T` on a German
//! layout).
//!
//! The rows are the same catalogue [`crate::shell::guide`] draws, so the
//! guide, Settings and the action API never disagree about a shortcut's
//! name or its live chords. They are this device's settings, so the broker
//! offers them only to callers on this machine, under the Settings
//! application. A shortcut is changed through the person's `shortcuts`
//! settings section, kept by the session like every other section, so
//! Settings, the shortcut guide, the palette, an agent and a script change it
//! the same way.

use serde_json::{Map, Value, json};
use settings_store::hardware::{KeyChord, ShortcutConfig};
use settings_store::keyboard_shortcuts::{ShortcutEntry, catalogue};
use tilo_actions::api::{ActionAddress, ActionDescriptor, InputSpec};
use tilo_actions::contract::{ActionContract, ActionKind, ResultSpec, RetryPolicy};
use tilo_actions::outcome::{ActionFailure, ActionOutput};
use tilo_actions::params::{ARGUMENTS_JSON_PREFIX, ActionArgs};
use tilo_actions::remote::CatalogueRow;
use tilo_actions::{ExecutionLocus, OperationKind};

use crate::i18n::t;

/// The application the catalogue's actions are checked against: they are
/// this device's settings, which Settings administers.
pub(crate) use ui::apps::SETTINGS as APP_ID;

/// The resource carrying the catalogue-wide actions.
pub(crate) const RESOURCE: &str = "keyboard-shortcuts";
pub(crate) const RESOURCE_KIND: &str = "settings.keyboard-shortcuts";
/// Every shortcut, as JSON.
pub(crate) const LIST_ACTION: &str = "list";

/// Whether `resource` is the one published here.
#[must_use]
pub(crate) fn is_resource(resource: &str) -> bool {
    resource == RESOURCE
}

/// What `entry` is called in the user's language.
#[must_use]
pub(crate) fn label(entry: &ShortcutEntry) -> String {
    t(&entry.label_key)
}

/// `chord` as people read it (`Super+K`, `Super+Page Up`): the keys the
/// active keyboard layout presses for it, in its legends, the way the
/// shortcut guide draws them. A German layout reads `Strg+Umschalt+T`, and
/// `Super+/` as `Super+Umschalt+7`. The chord itself stays canonical; only its
/// label follows the layout.
#[must_use]
pub(crate) fn chord_text(chord: &KeyChord) -> String {
    let (modifiers, key) =
        tilo_ui_base::keycaps::as_typed(chord.modifiers.iter().map(String::as_str), &chord.key);
    tilo_ui_base::keycaps::active().chord(modifiers.iter().map(String::as_str), &key)
}

/// `chord` in the desktop's canonical US spelling, whatever layout is
/// active: the form callers read back and pass to `rebind`.
#[must_use]
pub(crate) fn canonical_chord_text(chord: &KeyChord) -> String {
    tilo_ui_base::Keycaps::US.chord(chord.modifiers.iter().map(String::as_str), &chord.key)
}

/// One catalogue row as the action API returns it.
#[must_use]
pub(crate) fn entry_json(entry: &ShortcutEntry) -> Value {
    let texts = |chords: &[KeyChord], text: fn(&KeyChord) -> String| {
        chords.iter().map(text).collect::<Vec<_>>()
    };
    json!({
        "id": entry.id,
        "label": label(entry),
        "chords": texts(&entry.chords, canonical_chord_text),
        "chord_labels": texts(&entry.chords, chord_text),
        "defaults": texts(&entry.defaults, canonical_chord_text),
        "default_labels": texts(&entry.defaults, chord_text),
        "rebindable": entry.rebindable,
        "category": entry.category.id(),
        "category_label": t(&entry.category.label_key()),
    })
}

/// Every shortcut under `config`, as `list` answers it.
#[must_use]
pub(crate) fn list_json(config: &ShortcutConfig) -> Value {
    json!({
        "shortcuts": catalogue(config).iter().map(entry_json).collect::<Vec<_>>(),
    })
}

fn contract(result: Value) -> ActionContract {
    ActionContract {
        kind: ActionKind::Read,
        retry: RetryPolicy::Idempotent,
        result: ResultSpec::Json { schema: result },
        tags: vec![
            "configuration".into(),
            "system-setting".into(),
            "keyboard-shortcuts".into(),
        ],
        ..ActionContract::view()
    }
}

fn entry_schema() -> Value {
    json!({
        "type": "object",
        "required": ["id", "label", "chords", "chord_labels", "defaults", "default_labels", "rebindable", "category"],
    })
}

fn list_schema() -> Value {
    json!({
        "type": "object",
        "required": ["shortcuts"],
        "properties": {"shortcuts": {"type": "array", "items": entry_schema()}},
    })
}

/// The one descriptor published here: `list` on [`RESOURCE`].
#[must_use]
pub(crate) fn descriptor() -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: ActionAddress::new(RESOURCE, LIST_ACTION),
        resource_kind: RESOURCE_KIND.into(),
        resource_label: t("keyboard-shortcuts-resource"),
        action_label: t("keyboard-shortcuts-list"),
        keywords: Vec::new(),
        icon: None,
        description: Some(t("keyboard-shortcuts-list-description")),
        locus: ExecutionLocus::default(),
        kind: OperationKind::View,
        contract: contract(list_schema()),
        input: InputSpec::None,
        params: Vec::new(),
        view: None,
    }
}

/// The descriptor at `address`, when it is the one published here.
#[must_use]
pub(crate) fn descriptor_at(address: &ActionAddress) -> Option<ActionDescriptor> {
    let descriptor = descriptor();
    (descriptor.address == *address).then_some(descriptor)
}

/// The published descriptor as a catalogue row of `provider`.
#[must_use]
pub(crate) fn catalogue_rows(provider: &str) -> Vec<CatalogueRow> {
    vec![CatalogueRow::for_action(provider, APP_ID, descriptor())]
}

fn failure(code: &str, message: String) -> ActionFailure {
    ActionFailure {
        code: code.into(),
        message,
        details: None,
        retryable: false,
    }
}

/// Answer an invocation of `address` with `argument` from `config`.
///
/// # Errors
///
/// Why the invocation names nothing published here, or why its arguments
/// do not satisfy the action's parameters.
pub(crate) fn apply(
    config: &ShortcutConfig,
    address: &ActionAddress,
    argument: Option<&str>,
) -> Result<ActionOutput, Box<ActionFailure>> {
    let descriptor = descriptor_at(address).ok_or_else(|| {
        Box::new(failure(
            "unknown_action",
            format!(
                "no keyboard shortcut action `{}` on `{}`",
                address.action, address.resource
            ),
        ))
    })?;
    if let Some(slot) = argument.filter(|slot| !slot.is_empty()) {
        let json = slot.strip_prefix(ARGUMENTS_JSON_PREFIX).ok_or_else(|| {
            Box::new(failure(
                "invalid_arguments",
                "keyboard shortcut actions take JSON arguments".into(),
            ))
        })?;
        let supplied: Map<String, Value> = serde_json::from_str(json)
            .map_err(|error| Box::new(failure("invalid_arguments", error.to_string())))?;
        ActionArgs::bind_json(&descriptor.params, &supplied)
            .map_err(|error| Box::new(failure("invalid_arguments", error.to_string())))?;
    }
    Ok(ActionOutput {
        value: Some(list_json(config)),
        resources: Vec::new(),
    })
}
