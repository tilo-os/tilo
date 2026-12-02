app so.tilo.lang.sizes "Sizes" (icon: .hard_drive, category: .system)

/// The backup a device keeps off it: the bytes it has sent, and the bytes it has to send.
type Backup {
    sent: Int = 38400000
    total: Int = 92200000
}

root backup: Backup

default view backup_view for Backup

/// A page whose lines carry sizes and no words of their own, so the only thing they read of the
/// person is the sizes: the mark, the words and the language are the sizes', not the page's.
view backup_view(b: Backup) {
    stack {
        ui.Text("{std.size(b.sent, false)} / {std.size(b.total, false)}", role: .body)
        ui.Text("{std.size_of(b.sent, b.total, false)}", role: .body)
        ui.Text("{std.size(b.sent, true)}", role: .body)
        ui.Text("{std.size_of(b.sent, b.total, true)}", role: .body)
    }
}
