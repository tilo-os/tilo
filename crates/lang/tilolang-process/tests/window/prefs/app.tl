app so.tilo.lang.prefs "Steps"

/// What the person keeps for the app on every device.
prefs Preferences {
    /// The steps count in tens.
    in_tens: Bool = false
    /// How many steps the page shows at once.
    shown: Int = 13
}

/// What the window shows.
type Card {
    title: Text
}

root Card

default view card for Card

/// The card, as the person's preferences have it.
view card(c: Card) {
    let p = root Preferences
    std.page(c) {
        ui.Text("{p.shown} steps")
        if p.in_tens {
            ui.Text("Counting in tens")
        } else {
            ui.Text("Counting in ones")
        }
        ui.Checkbox(bind: p.in_tens, label: "Count in tens")
    }
}
