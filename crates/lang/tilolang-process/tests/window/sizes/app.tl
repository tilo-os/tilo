app so.tilo.lang.sizes "Sizes" (icon: .hard_drive, category: .system)

/// The backup a device keeps off it: the bytes it has sent, and the bytes it has to send.
type Backup {
    sent: Int = 38400000
    total: Int = 92200000
}

root backup: Backup

default view backup_view for Backup

/// A page whose lines carry sizes and a rate, and no words of their own, so the only thing they
/// read of the person is the number style: the mark, the words and the language are the
/// formatter's, not the page's.
view backup_view(b: Backup) {
    stack {
        ui.Text("{std.size(b.sent, .si)} / {std.size(b.total, .si)}", role: .body)
        ui.Text("{std.size_of(b.sent, b.total, .si)}", role: .body)
        ui.Text("{std.size(b.sent, .bin)}", role: .body)
        ui.Text("{std.size_of(b.sent, b.total, .bin)}", role: .body)
        ui.Text("{std.rate(6710886.0, .si)}", role: .body)
    }
}
