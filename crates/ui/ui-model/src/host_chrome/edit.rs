//! Undo and Redo as host actions, so a menu, the keyboard and automation reach the one undo
//! implementation through the same API.

use fluent::FluentArgs;
use tilo_actions::{ActionKind, ActionSpec, Availability, OperationKind, ResourceSpec};

use tilo_ui_base::i18n::I18nManager;
use tilo_ui_base::{widget::undo_access::UndoRequest, widget::undo_access::UndoStatus};

pub const EDIT_RESOURCE: &str = "tilo.host:edit";
pub use tilo_ui_base::widget::undo_access::EDIT_OPERATION;

/// Undo and Redo for the local author, titled with the change each would revert and unavailable when
/// there is none.
#[expect(
    clippy::expect_used,
    reason = "fixed unit Edit payloads serialize infallibly"
)]
pub fn edit_resource(status: &UndoStatus) -> ResourceSpec {
    let action = |request: UndoRequest, key: &str| {
        let label = match status.summary(request) {
            Some(change) => {
                let mut args = FluentArgs::new();
                args.set("change", change.to_owned());
                I18nManager::lookup(&format!("{key}-named"), Some(&args))
            }
            None => I18nManager::lookup_plain(key),
        };
        let mut spec = ActionSpec::operation(
            request.verb(),
            label,
            OperationKind::Effect,
            EDIT_OPERATION,
            &request,
        )
        .expect("unit Edit operation serializes");
        // A step taken back or brought back is a change of the workspace's records, made where the
        // step was made, and itself undone by the other: no effect outside Tilo. Whoever may make
        // the step may take it back, unasked, an editor as much as the owner.
        spec.type_mut().contract.kind = ActionKind::Undoable;
        if !status.can(request) {
            spec.type_mut().contract.availability = Availability::Unavailable {
                code: "nothing_to_undo".into(),
                reason: status.description(request),
            };
        }
        spec
    };
    ResourceSpec::new(
        EDIT_RESOURCE,
        "tilo.host.edit",
        I18nManager::lookup_plain("host-menu-edit"),
    )
    .with_action(action(UndoRequest::Undo, "host-undo"))
    .with_action(action(UndoRequest::Redo, "host-redo"))
}
