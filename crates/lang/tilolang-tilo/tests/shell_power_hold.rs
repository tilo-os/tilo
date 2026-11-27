//! The question logging out or shutting down asks while an app holds unsaved work, as the shell
//! draws it (`power_hold_sheet`): it names the apps in their own words, and each answer is the
//! question's own action.

use tilolang_runtime::Value;
use tilolang_runtime::delegate::Invocation;

use crate::shell_staged::{SHELL, ada, staged};

#[test]
fn the_unsaved_work_question_names_the_apps_and_answers_on_its_own_actions() {
    let (host, called) = staged("logging out, apps holding unsaved work");
    let view = host
        .package(SHELL)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "power_hold_sheet")
        .expect("the shell draws the unsaved-work question")
        .id
        .clone();
    let mut sheet = host.runtime().open_view(&ada(), &view, vec![]).unwrap();
    let dialog = sheet
        .tree()
        .of_kind("ui.ModalDialog")
        .into_iter()
        .find(|dialog| dialog.props.get("title") == Some(&Value::text("Log out?")))
        .unwrap_or_else(|| panic!("the question asks to log out: {:#?}", sheet.tree()));
    assert_eq!(
        dialog.props.get("primary"),
        Some(&Value::text("Log out anyway"))
    );
    assert_eq!(dialog.props.get("secondary"), Some(&Value::text("Stay")));
    assert_eq!(
        dialog.props.get("destructive"),
        Some(&Value::Bool(true)),
        "losing unsaved work is not what Enter presses"
    );
    let key = dialog.key.clone();
    let said = Value::text(
        "Notes: 2 notes are not saved, Writer: an article is not saved. Logging out closes them.",
    );
    assert_eq!(
        dialog.props.get("description"),
        Some(&said),
        "a screen reader meets the question naming the apps"
    );
    assert!(
        sheet
            .tree()
            .of_kind("ui.Text")
            .into_iter()
            .any(|text| text.props.values().any(|value| value == &said)),
        "the question names the apps in their own words"
    );

    let answers = |called: &crate::shell_staged::Called| -> Vec<String> {
        called
            .0
            .borrow()
            .iter()
            .filter_map(|call| match call {
                Invocation::Action { name, .. } => Some(name.clone()),
                Invocation::Edit { .. } => None,
            })
            .collect()
    };
    sheet.fire(&key, "dismiss").unwrap();
    sheet.poll_patches().unwrap();
    assert_eq!(answers(&called), ["cancel"], "Escape stays");
    sheet.fire(&key, "act_primary").unwrap();
    sheet.poll_patches().unwrap();
    assert_eq!(
        answers(&called),
        ["cancel", "carry"],
        "going ahead is its own answer"
    );
}
