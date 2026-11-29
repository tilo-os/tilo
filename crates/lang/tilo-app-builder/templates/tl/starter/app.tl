app so.tilo.template.starter "Starter" (icon: .file_text, category: .utility)

// Starter: one resource, one action and one bound field.
//
// The smallest correct app. Its state is a resource the system stores, syncs and versions; the
// only way to change it is the `clear` action or an edit at the field's typed path. The field
// below, the palette, agents, scripts and tests all make the same edit and invoke the same
// action, so each is validated, attributed and undoable for every caller alike.

/// A greeting: the name the greeting addresses.
type Greeting {
    /// The name the greeting addresses. It is collaborative text, so two people typing here
    /// merge character by character.
    name: Text
}

root Greeting

default view greeting for Greeting

/// Clears the name, so the window asks who to greet again. One undo step, and Undo brings the
/// name back.
action clear(g: Greeting) (icon: .trash, label: "Clear the name", did: "cleared the name") {
    g.name = ""
}

/// The greeting for the name, or a question while there is none.
fn words(name: Text) -> Text {
    let name = name.trim()
    if name == "" {
        "Who should we greet?"
    } else {
        "Hello, {name}!"
    }
}

/// The greeting's window: the name, the words it makes, and the button that clears it.
view greeting(g: Greeting) {
    std.page(g) {
        ui.Text("Greeting", role: .title) as title
        ui.ControlRow(label: "Your name") {
            ui.TextInput(bind: g.name, placeholder: "Type your name", autofocus: true) as name_input
        }
        ui.Text(words(g.name)) as greeting
        button(label: "Clear", on: clear(g)) as clear_button
    }
}

/// A greeting to screenshot.
scenario "greeted" {
    let g = root Greeting
    g.name = "Ada"
}
