/// The notifications: the banners that arrive, and the centre that keeps them. Both are views of
/// the centre the session publishes (`device.notifications`), grouped by what sent them: an app, or
/// the agent task that did. Each notice carries its sender's own actions, in the order its sender
/// put them (`device.act`), and a notice that offers a reply takes the person's words back to its
/// sender (`device.reply`).
///
/// Banners are a stack, newest first, as many as fit; what does not fit is one row that opens the
/// centre, where every one waits. The session takes a banner away a few seconds after it arrived,
/// so the stack empties by itself. A banner's × takes the card away and leaves its notice in the
/// centre, where the person reads it again.
///
/// The banner stack rises in the corner of the display in use (`shell.tl`, `banners_over`), each
/// card a panel's width; a narrow display takes the card across it instead.
///
/// A missing notice takes the centre back to its list, even while the
/// session still names the notice the person was reading.
fn reading_notice() -> Option<device.Notice> {
    if let id = device.notifications.reading {
        return device.notifications.notices.find(n -> n.number == id)
    }
    return .none
}

/// The notification centre is a floating panel at the screen's trailing edge, over what it covers,
/// on the theme's material as every notification centre is: its header says how many are waiting
/// and holds the way to clear them all, an Undo band brings them back after a Clear all, and each
/// sender's group opens as one on the toolkit's disclosure motion.
view notices() {
    // A notice the person asked to read whole takes the panel: the page says its sender, its
    // title and everything it says, and the way back names the list it returns to.
    if let n = reading_notice() {
        reading_page(n)
    } else {
        notice_list()
    }
}

/// The centre's list: how many are waiting, the way to clear them all, an Undo band after it, and
/// each sender's notices under its name.
view notice_list() {
    state query: Text = ""
    let all = device.notifications.notices
    let shown = all.matching(query)
    let compact = space.compact
    row(
        fill,
        align: if tray_at_foot() { .end } else { .start },
        distribute: .end,
        padding: .related,
    ) {
        ui.FloatingPanel(width: if not compact { 360.0 }, fill: compact, label: "Notifications") {
            header: {
                row(gap: .related, align: .center, wrap: true) {
                    ui.Text("Notifications", role: .heading)
                    // How many are waiting changes as notices arrive while the person is
                    // elsewhere: it is announced politely, so a reader hears it without having
                    // to come back to the centre.
                    ui.Text(unread_line(), role: .caption, secondary: true, live: .polite)
                    spacer
                    if not all.is_empty() {
                        ui.Button("Clear all", size: .small, role: .plain) {
                            on press: device.clear(device.notifications)
                        }
                    }
                    ui.Button("Close", icon: .x, icon_only: true, role: .plain) {
                        on press: device.close_surface(device.overlays, part: "centre")
                    }
                }
            }
            body: {
                // The centre's own page: one scroll from what the person was told down to the
                // last notice, so the panel keeps the room it is given rather than growing past
                // the band with what has arrived.
                scroll {
                    stack(gap: .related) {
                        if let why = device.notifications.quiet {
                            ui.Text(why, role: .caption, secondary: true)
                        }
                        if device.notifications.undo {
                            undo_band()
                        }
                        asking_list()
                        if all.is_empty() {
                            if asked_count() == 0 {
                                ui.EmptyState("Nothing to catch up on", icon: .bell)
                            }
                        } else {
                            ui.TextInput(bind: query, placeholder: "Search notifications")
                            if shown.is_empty() {
                                ui.EmptyState(
                                    "Nothing matches that",
                                    message: "Clear the search to see every notice",
                                    icon: .search,
                                    inline: true,
                                )
                            }
                            for g in groups_of(shown) {
                                ui.DisclosureBand {
                                    notice_group(g, shown.filter(n -> n.from == g))
                                }
                            }
                        }
                    }
                }
            }
            // A press off the centre puts it away; its notices wait where they were.
            on dismiss: device.close_surface(device.overlays, part: "centre")
        }
    }
}

/// One notice read whole: its title, who sent it and everything it says, scrolling under them in
/// the centre's own panel. The way back names the list it returns to, and Escape reads the same.
/// Nothing here changes the notice: reading it is not opening, dismissing or answering it.
view reading_page(n: device.Notice) {
    let compact = space.compact
    row(
        fill,
        align: if tray_at_foot() { .end } else { .start },
        distribute: .end,
        padding: .related,
    ) {
        ui.FloatingPanel(width: if not compact { 360.0 }, fill: compact, fill_height: compact) {
            header: {
                row(gap: .related, align: .center, wrap: true) {
                    ui.Button(
                        "Notifications",
                        icon: .chevron_left,
                        accessible_name: "Back to notifications",
                        role: .plain,
                        size: .small,
                        key: "Escape",
                    ) {
                        on press: device.close_reading(device.notifications)
                    }
                    spacer
                }
            }
            body: {
                // Another notice is another page: it opens at its own top, not where the last was
                // left.
                ui.Scroll(shows: "{n.number}", fill_height: true) {
                    stack(gap: .section) {
                        ui.Text(n.title, role: .heading)
                        if n.from != "" {
                            ui.Text(n.from, role: .caption, secondary: true)
                        }
                        ui.Text(notice_body(n), role: .body)
                    }
                }
            }
            // Keep Tab on this page. Dismissing it goes back to the list,
            // just like the button in the header and its Escape shortcut.
            on dismiss: device.close_reading(device.notifications)
        }
    }
}

/// What a notice says in full. A sender that asked for no preview keeps its words unseen: the
/// page says only that the preview is hidden.
fn notice_body(n: device.Notice) -> Text {
    if n.preview { n.body } else { "Notification preview hidden" }
}

/// Bring back what a Clear all took, while the session still holds it.
view undo_band() {
    row(gap: .related, align: .center, wrap: true) {
        ui.Text("Notifications cleared", role: .caption, secondary: true)
        spacer
        ui.Button("Undo", icon: .undo_2, role: .secondary, size: .small) {
            on press: device.undo_clear(device.notifications)
        }
    }
}

/// How many of the notices the person was told they have not seen: the count the bar's bell and
/// the centre's header both read.
fn unread() -> Int {
    return device.notifications.notices.count(n -> not n.seen)
}

/// What the centre says of them: how many are waiting, or that none is.
fn unread_line() -> Text {
    let waiting = unread()
    if waiting == 0 { "All read" } else if waiting == 1 { "1 unread" } else { "{waiting} unread" }
}

/// One sender's notices, under its name: each with its title, what it says and its actions.
view notice_group(sender: Text, notices: List<device.Notice>) {
    ui.Section(sender) {
        for n in notices {
            notice_row(n)
        }
    }
}

/// Each section already names the sender. Use the title and a small
/// mark for unread notices, keeping the selection wash for selection.
/// Only actions supplied by the sender take space below the preview.
view notice_row(n: device.Notice) {
    let actions = n.actions.filter(a -> a.key != "inline-reply")
    ui.ListRow(
        n.title,
        wrap_title: true,
        emphasized: not n.seen,
        secondary: if n.body != "" { n.body },
        secondary_lines: 2,
        meta: std.ago(n.age_seconds),
        mark: if not n.seen { .circle },
        mark_label: if not n.seen { "Unread" },
        tone: if n.kind == "error" {
            .danger
        } else if n.kind == "warning" {
            .warning
        } else if n.kind == "success" { .success } else { .info },
    ) {
        trailing: {
            ui.MenuButton("Actions for {n.title}", icon: .ellipsis, icon_only: true, role: .plain) {
                ui.MenuItem("Hand to agent", icon: .sparkles) {
                    on choose: device.hand_to_agent(device.notifications, notification: n.number)
                }
                ui.MenuItem("Dismiss", icon: .x) {
                    on choose: device.dismiss(device.notifications, notification: n.number)
                }
            }
        }
        on activate: device.open_notice(device.notifications, notification: n.number)
    }
    if not actions.is_empty() {
        row(gap: .tight, align: .center, wrap: true) {
            for a in actions {
                ui.Button(a.label, size: .small) {
                    on press: device.act(
                        device.notifications,
                        notification: n.number,
                        action: a.key,
                    )
                }
            }
        }
    }
}

/// The banners standing now, newest first, as many as fit, and a row that opens the centre when
/// more wait behind them than show. What the person was told is held back while notifications are
/// silenced.
///
/// Each stands as the floating card a notice rises as: a banner's width in the corner, or across a
/// display too narrow to keep it there: `roomy` says the display keeps the corner
/// (`banners_over`), never the banner's own width.
view banner(roomy: Bool, questions: Bool) {
    let centre = device.notifications
    if questions {
        asked_banners(roomy: roomy)
    }
    if (centre.quiet ?? "") == "" {
        let ids = standing_banners(centre)
        if not ids.is_empty() {
            // A corner keeps three banners; a display too narrow for a corner (a phone, or a
            // tablet at large text) takes one across it, where a stack of them would run past
            // the band. The rest wait behind it, counted in the row that opens the centre.
            let shown = ids.take(if roomy { 3 } else { 1 })
            let more = ids.len() - shown.len()
            stack(gap: .related) {
                for id in shown {
                    if let n = centre.notices.find(n -> n.number == id) {
                        if roomy {
                            banner_full(n)
                        } else {
                            banner_row(n)
                        }
                    }
                }
                if more > 0 {
                    ui.FloatingPanel(width: if roomy { 360.0 }, fill: not roomy, slide: true) {
                        row(align: .center, distribute: .center) {
                            ui.Button(
                                if more == 1 {
                                    "1 more notification"
                                } else { "{more} more notifications" },
                                icon: .bell,
                                size: .small,
                                role: .plain,
                                fill,
                            ) {
                                on press: device.show_surface(device.overlays, surface: "centre")
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The ids of the banners standing now: the stack the session publishes, else the one banner an
/// older session names.
fn standing_banners(centre: device.Notifications) -> List<Int> {
    if not centre.banners.is_empty() {
        return centre.banners
    }
    if let one = centre.banner {
        return [one]
    }
    return []
}

/// A banner on a wide screen: the notice as the floating card a notice rises as, at a banner's
/// width in the corner, with its kind's tone, what sent it, its actions and its reply. Each part
/// it has is the part it shows: a notice that says nothing puts no line under the title, and one
/// with no sender names none above it.
view banner_full(n: device.Notice) {
    let actions = n.actions.filter(a -> a.key != "inline-reply")
    let can_reply = n.actions.any(a -> a.key == "inline-reply")
    ui.FloatingPanel(width: 360.0, slide: true) {
        ui.Banner(
            n.title,
            message: if n.body != "" and n.preview { n.body },
            source: if n.from != "" { n.from },
            kind: if n.kind == "error" {
                .error
            } else if n.kind == "warning" {
                .warning
            } else if n.kind == "success" { .success } else { .info },
            action: if not actions.is_empty() { actions.first()?.label ?? "Open" },
            bare: true,
        ) {
            on act: device.banners.act(banner: "{n.number}", choice: actions.first()?.key ?? "")
            // The card goes; the notice stays in the centre, where the person reads it again.
            on dismiss: device.dismiss(device.banners, banner: "{n.number}")
        }
        if can_reply {
            reply_row(n)
        }
    }
}

/// A banner on a narrow screen: the notice as a row with what sent it, its actions under it.
view banner_row(n: device.Notice) {
    let can_reply = n.actions.any(a -> a.key == "inline-reply")
    ui.FloatingPanel(fill: true, slide: true) {
        stack(gap: .related) {
            ui.ListRow(
                n.title,
                wrap_title: true,
                secondary: if n.preview and n.body != "" { n.body },
                secondary_lines: 2,
                meta: if n.from != "" { n.from },
                selected: n.number == (device.banners.focused ?? 0),
            ) {
                trailing: {
                    ui.Badge(
                        dot: true,
                        tone: if n.kind == "error" {
                            .danger
                        } else if n.kind == "warning" { .warning } else { .info },
                    )
                }
                on activate: device.open_banner(device.banners, banner: "{n.number}")
            }
            row(gap: .related, wrap: true) {
                // A call's answer and decline are their own actions, as a snooze is: each press is
                // the banner resource's own, and the rest of the sender's choices run as a choice.
                for a in n.actions {
                    if a.key == "answer" or a.key == "accept" {
                        ui.Button("Answer", icon: .phone, role: .primary, size: .small) {
                            on press: device.answer_call(device.banners, banner: "{n.number}")
                        }
                    } else if a.key == "decline" or a.key == "reject" or a.key == "hangup" {
                        ui.Button("Decline", icon: .phone_off, size: .small, role: .destructive) {
                            on press: device.decline_call(device.banners, banner: "{n.number}")
                        }
                    } else if a.key == "snooze" {
                        ui.Button("Snooze", icon: .clock, size: .small, role: .plain) {
                            on press: device.snooze(device.banners, banner: "{n.number}")
                        }
                    } else if a.key != "inline-reply" {
                        ui.Button(a.label, size: .small) {
                            on press: device.banners.act(banner: "{n.number}", choice: a.key)
                        }
                    }
                }
                ui.Button("Read", size: .small, role: .plain) {
                    on press: device.read(device.banners, banner: "{n.number}")
                }
                // The card goes; the notice stays in the centre, where the person reads it again.
                ui.Button("Dismiss", icon: .x, icon_only: true, size: .small, role: .plain) {
                    on press: device.dismiss(device.banners, banner: "{n.number}")
                }
            }
            if can_reply {
                reply_row(n)
            }
        }
    }
}

/// The way to answer a banner that offers a reply: what the person types goes back to its sender,
/// and the banner takes it there and goes.
view reply_row(n: device.Notice) {
    state draft: Text = ""
    row(gap: .related, align: .center, wrap: true) {
        ui.TextInput(bind: draft, placeholder: "Reply", fill)
        ui.Button(
            "Send",
            role: .primary,
            size: .small,
            enabled: draft != "",
            description: "Write a reply first",
        ) {
            on press: device.reply(device.notifications, notification: n.number, text: draft)
        }
    }
}

/// What a list of notices was sent by, each once, in the order the notices came.
fn groups_of(notices: List<device.Notice>) -> List<Text> {
    return notices.map(n -> n.from).group(g -> g).map(p -> p.key)
}
