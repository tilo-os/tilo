app so.tilo.lang.layoutscreen "Screen layouts" (icon: .monitor, category: .utility)

/// What one screen holds.
type Screen {
    title: Text
}

root Screen

default view surface for Screen

/// A whole screen, not a window: its bar across the display's top edge, and its page under it,
/// from edge to edge with no app-window frame.
view surface(s: Screen) screen "A layout screen" {
    layers(fill) {
        stack(at: .top, fill) {
            row(fill) {
                text("Top bar")
            }
            text(s.title)
        }
    }
}

/// A screen with something on it.
scenario "a screen" {
    let s = root Screen
    s.title = "A screen"
}
