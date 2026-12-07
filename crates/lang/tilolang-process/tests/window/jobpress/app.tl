app so.tilo.lang.jobpress "Job press" (icon: .hash, category: .utility)

op "page.paint"

/// What the device's work painted, and what a person types in it.
type Made {
    text: Text = ""
}

/// The desk the work is asked from: what it made, and what it said.
type Desk {
    made: Collection<Made>
    said: Text = ""
}

root Desk

default view desk for Desk

default view made for Made

view desk(d: Desk) {
    stack {
        ui.TextInput(bind: d.said, placeholder: "Said")
        ui.Button("Make", icon: .plus) {
            on press: make(d)
        }
        ui.Button("Note", icon: .check) {
            on press: note(d)
        }
        ui.Text("{d.made.len()} made")
    }
}

view made(m: Made) {
    stack {
        ui.TextInput(bind: m.text, placeholder: "Text")
        ui.Text(m.text)
    }
}

/// Runs the device's work, and once it ended puts what it painted on the desk.
primary action make(d: Desk) -> Made {
    match engine.start("page.paint", "") {
        .ok(job) => painted(d, engine.wait(job)),
        .err(why) => not_painted(d, why),
    }
}

/// Puts what the ended work left on the desk.
action painted(d: Desk, j: host.Job) -> Made {
    require j.state == .done "{j.error}"
    d.made.insert(Made(text: "painted"))
}

/// Says why the work did not start, where the desk reads it.
action not_painted(d: Desk, why: Text) -> Made {
    d.said = why
    d.made.insert(Made(text: ""))
}

/// Paints a text file the desk is opened with, by the same work a press of Make runs.
action paint_file(d: Desk, file: File) -> Made (opens: ["text/plain", .txt]) {
    match engine.start("page.paint", "") {
        .ok(job) => painted(d, engine.wait(job)),
        .err(why) => not_painted(d, why),
    }
}

/// Says the desk was looked at: a press that opens nothing.
action note(d: Desk) {
    d.said = "noted"
}
