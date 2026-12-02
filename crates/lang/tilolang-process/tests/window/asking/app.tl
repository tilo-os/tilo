app so.tilo.lang.asking "Asking" (icon: .trash, category: .office)

/// A desk with one page on it, and what last happened to the page.
type Desk {
    said: Text
}

root desk: Desk

/// Puts the page through the shredder, copying its words out first: the copy reaches the
/// device, so nothing takes the shredding back, and a press of it asks before it runs.
destructive action shred(d: Desk) uses clipboard {
    clipboard.copy("the page")
    d.said = "Shredded"
}

/// Copies the page's words out to the device: the copy reaches outside, though it takes nothing
/// away, so a press of it is the person's yes and runs.
action copy_out(d: Desk) uses clipboard {
    clipboard.copy("the page")
    d.said = "Copied"
}

default view desk_view for Desk

view desk_view(d: Desk) {
    stack {
        ui.Text("Page {d.said}", role: .caption)
        ui.Button("Shred", icon: .trash) {
            on press: shred(d)
        }
        ui.Button("Copy out", icon: .copy) {
            on press: copy_out(d)
        }
    }
}
