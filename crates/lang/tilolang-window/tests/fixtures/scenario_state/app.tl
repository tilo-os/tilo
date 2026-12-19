app test.scenario_state "Scenario state" (icon: .check, category: .office)

/// What one window stands on: the place it shows and what is chosen there. A window's own, so
/// each person has theirs, as Files' session is.
type Panel (readers: author) {
    place: Text = ""
    chosen: List<Text>
}

/// What the app keeps: a panel for each window its person has opened.
type Holder {
    panels: Collection<Panel>
}

root holder: Holder

default view main for Holder

view main(h: Holder) {
    if let p = h.panels.first() {
        ui.Text("Place: {p.place}")
        ui.Text("Chosen: {p.chosen.len()}")
    } else {
        ui.Text("No panel")
    }
}

/// Opening the window starts its panel where no other does: the place a person lands in on a
/// first launch.
opened action opened(h: Holder) {
    if h.panels.first() == .none { h.panels.insert(Panel(place: "Home")) }
}

/// A window standing in a folder of the workspace, with one file chosen there: the starting
/// state a layout check stages.
scenario "at a place" {
    let h = root Holder
    h.panels.insert(Panel(place: "Documents", chosen: ["Budget 2026.ods"]))
}

type Desktop {
    label: Text = ""
}

root desktop: Desktop

default view display for Desktop

view display(d: Desktop) screen "Desktop" {
    ui.Text(d.label)
}

scenario "a desktop" -> Desktop {
    let d = root Desktop
    d.label = "On the desktop"
    d
}
