//! The display sheet as the shell draws it (`display_sheet`): what became of the layout chosen on
//! it shows beside the layouts.

use tilolang_runtime::Value;

use crate::shell_staged::{SHELL, ada, staged};

#[test]
fn a_refused_layout_says_why_on_the_sheet() {
    let (host, _called) = staged("the display sheet, a layout refused");
    let view = host
        .package(SHELL)
        .unwrap()
        .meta
        .views
        .iter()
        .find(|view| view.name == "display_sheet")
        .expect("the shell draws the display sheet")
        .id
        .clone();
    let sheet = host.runtime().open_view(&ada(), &view, vec![]).unwrap();
    let said = Value::text("Couldn't apply this layout: the second display is gone");
    assert!(
        sheet
            .tree()
            .of_kind("ui.Text")
            .into_iter()
            .any(|text| text.props.values().any(|value| value == &said)),
        "the sheet says why the layout was refused: {:#?}",
        sheet.tree()
    );
}
