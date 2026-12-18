/// The launcher and command palette: search and launching over everything the person can
/// reach, typed at once. It is the way in without a window: they type, the arrows walk the
/// rows, and Enter opens the one they reached.
///
/// The panel is the floating material, because it covers what the person is looking at and
/// they choose from it. Its field is a `ui.Autocomplete`, so the arrows walk the rows, Enter
/// takes the row they reached, Tab and Shift+Tab move between groups, and Escape leaves; the
/// rows scroll with the selection, so a search of ten thousand answers shows the one walked to.
///
/// What the rows are comes from two places, as a person expects. The installed applications and
/// the layout's windows are here, narrowing as they type, so the common case answers on the
/// keystroke. Everything beyond them — files, actions, people, Settings' pages, what apps hold —
/// is the platform's search (`device.search`), which "Search everywhere" runs: it answers with
/// its own rows, under the groups its kinds name, each carrying its glyph and what says what it
/// is. Choosing one runs it through the shell's own `choose-search-row`, so a press, a key and an
/// agent reach the same thing.
///
/// "Open as a tab" is the other way out of a search, beside Enter's: what the text finds joins
/// the strip in front as its tab (shell.md §2, §3), one arranging action of the person's, so
/// the shell fills with the person's work rather than a second strip for every result.
/// The launcher, with the person's last query in the field.
view launcher() {
    // What the field holds is the session's spotlight, read here and nowhere copied: the field's
    // edits record it through the device's action, a search asked for by name sets it, and the
    // person's last query is the one the session kept for the next open.
    let query = device.overlays.spotlight
    let search = device.search
    let typed = query.trim() != ""
    // The search's rows are for what is typed now, not for an earlier query: a query typed on
    // since narrows back to the apps and windows here until "Search everywhere" runs again.
    let current = typed and search.open and search.query.trim().lower() == query.trim().lower()
    // The kinds the search found and the ones it is narrowed to: the search keeps both, so a
    // chip pressed, a script and an agent narrow the same rows.
    let found: List<Text> = if current { search.kinds } else { [] }
    let narrowed: List<Text> = if current { search.chosen } else { [] }
    // The row an agent or a script moved the search's choice to, as this field names its rows.
    let armed: Option<Text> = if current and search.selected != "" {
        .some("row:{search.selected}")
    } else { .none }
    let results = if current {
        search.groups.flat_map(group -> group.rows)
    } else { [] }
    let preview = if search.selected != "" {
        results.find(r -> r.key == search.selected)
    } else { results.first() }
    ui.FloatingPanel {
        header: {
            ui.Autocomplete(
                value: query,
                placeholder: "Search apps, windows, actions and files",
                autofocus: true,
                open_list: true,
                tab_groups: true,
                filter: false,
                max_visible: if (preview?.resource ?? "") != "" { 7 } else { 10 },
                status: launcher_status(search, typed, current),
                kinds: found,
                chosen: narrowed,
                selected: armed,
            ) {
                on change(text): launcher_query(text)
                on accept(choice): choose_launcher_row(choice, current)
                on alternate(choice): choose_launcher_row_as(choice, current)
                on filter_kind(kind): filter_search(kind)
                on adjust(step): step_level(step)
                on cancel: close_launcher()
                if current and not search.groups.is_empty() {
                    for group in search.groups {
                        ui.Suggestion("group:{group.kind}", label: group.kind, header: true)
                        for row in group.rows {
                            ui.Suggestion(
                                "row:{row.key}",
                                label: row.title,
                                subtitle: if row.subtitle != "" {
                                    row.subtitle
                                } else { row.facts.at(0) ?? "" },
                                detail: if row.subtitle != "" {
                                    row.facts.at(0) ?? ""
                                } else { row.facts.at(1) ?? "" },
                                icon: if row.icon != "" { row.icon } else { group.icon },
                            )
                        }
                    }
                } else {
                    if not apps_matching(query).is_empty() {
                        ui.Suggestion(
                            "group:apps",
                            label: if typed { "Apps" } else { "All apps" },
                            header: true,
                        )
                        // The applications provider publishes this same key. A press
                        // that started before its answer must still reach this app.
                        for a in apps_matching(query).take(12) {
                            ui.Suggestion(
                                "row:applications:{a.key}",
                                label: a.name,
                                subtitle: if shown_style() == "so.tilo.shell:web" {
                                    ""
                                } else { a.key },
                                icon: a.icon,
                            )
                        }
                    }
                    if not launcher_windows(query, typed).is_empty() {
                        ui.Suggestion(
                            "group:windows",
                            label: if typed { "Windows" } else { "Recent windows" },
                            header: true,
                        )
                        for w in launcher_windows(query, typed) {
                            ui.Suggestion(
                                "win:{w.key}",
                                label: w.title,
                                subtitle: if shown_style() == "so.tilo.shell:web" {
                                    ""
                                } else { w.origin_app },
                                icon: if w.preview == "withheld" { .eye_off } else { .app_window },
                            )
                        }
                    }
                    if not typed {
                        if not device.launchpad.cards.is_empty() {
                            ui.Suggestion("group:welcome", label: "Welcome", header: true)
                            for card in device.launchpad.cards {
                                ui.Suggestion(
                                    "card:{card.slug}",
                                    label: card.label,
                                    icon: card.icon,
                                )
                            }
                        }
                        ui.Suggestion("group:shell", label: "The shell", header: true)
                        if shown_style() != "so.tilo.shell:web" {
                            ui.Suggestion("do:overview", label: "Overview", icon: .layout_grid)
                        }
                        ui.Suggestion("do:workspaces", label: "Workspaces", icon: .layers)
                        if shown_style() != "so.tilo.shell:web" {
                            ui.Suggestion("do:notifications", label: "Notifications", icon: .bell)
                        }
                        if let volume = device.sound.volume {
                            ui.Suggestion(
                                "level:volume",
                                label: "Volume",
                                detail: "{percent(volume)}%",
                                icon: .volume_2,
                                adjustable: true,
                            )
                        }
                        if let display = bright_display() {
                            if let level = display.brightness {
                                ui.Suggestion(
                                    "level:brightness",
                                    label: "Brightness",
                                    detail: "{percent(level)}%",
                                    icon: .sun,
                                    adjustable: true,
                                )
                            }
                        }
                    }
                }
            }
        }
        if current and not space.compact {
            if let result = preview {
                if result.resource != "" {
                    if let r = resource(result.resource) {
                        if meta(r).row {
                            ui.DragSource(result.resource, title: result.title) {
                                on activate: choose_launcher_row("row:{result.key}", current)
                                show(r, row: true)
                            }
                        }
                    }
                }
            }
        }
        footer: {
            row(gap: .related, align: .center, wrap: true) {
                if typed and front_strip() != "" {
                    ui.Button("Open as a tab", icon: .columns_2, role: .primary, size: .small) {
                        on press: open_as_a_tab(query)
                    }
                }
                // Enter is the field's own: it takes the row the person reached, or what they
                // typed, so the button names no key of its own and one Enter runs one choice.
                ui.Button(
                    "Open",
                    icon: .arrow_right,
                    icon_only: true,
                    role: .primary,
                    size: .small,
                ) {
                    on press: choose_launcher_row(query, current)
                }
                spacer
                key_hints_launcher()
            }
        }
        // A press off the card is the way out it always was: the person pressed what they meant
        // to, not the search.
        on dismiss: close_launcher()
    }
}

/// The layout's windows whose name holds what the person typed (or the recent ones, with nothing
/// typed): the instant half of the launcher, filtered as text: `app:` is no filter of a window.
fn launcher_windows(query: Text, typed: Bool) -> List<device.Window> {
    // The web host also publishes the foreground app for rail selection.
    // Only the real tab readings have a focus target on this host.
    let windows = if shown_style() == "so.tilo.shell:web" {
        device.windows.all.filter(w -> w.opens_tabs)
    } else { device.windows.all }
    if typed {
        let needle = query.trim().lower()
        return windows
            .filter(
                w -> w.title.lower().contains(needle) or w.origin_app.lower().contains(needle),
            )
            .sort_by(w -> w.recency)
            .take(8)
    }
    return windows.sort_by(w -> w.recency).take(6)
}

/// What the field says under itself while it has nothing to show: that the search still fills
/// in, or that nothing matched.
fn launcher_status(search: device.Search, typed: Bool, current: Bool) -> Text {
    if not typed {
        return ""
    }
    if current and search.searching {
        return "Searching…"
    }
    if current and search.groups.is_empty() {
        return "Nothing matches {search.query}"
    }
    return ""
}

/// The installed apps whose name or package id holds what the person typed, in name order: the
/// one list the field filters, so typing narrows the apps as it narrows the windows. A typed
/// query that matches nothing leaves the list empty.
fn apps_matching(query: Text) -> List<device.App> {
    let needle = query.trim().lower()
    if needle == "" {
        return device.apps.installed.sort_by(a -> a.name)
    }
    device.apps.installed
        .filter(a -> a.name.lower().contains(needle) or a.key.lower().contains(needle))
        .sort_by(a -> a.name)
}

/// `chosen` with the kind `kind` added or taken out.
fn toggled_kind(chosen: List<Text>, kind: Text) -> List<Text> {
    if chosen.contains(kind) {
        chosen.filter(k -> k != kind)
    } else { [chosen, [kind]].flat_map(s -> s) }
}

/// Narrow the open search to the kind of the chip the person pressed, or widen it again: the
/// search keeps the kinds, so its rows, this field's chips and what an agent reads are the same
/// narrowing.
action filter_search(kind: Text) {
    let chosen = toggled_kind(device.search.chosen, kind)
    session.filter_search(kinds: chosen)
}

/// A level as a person reads it, in percent.
fn percent(level: Float) -> Text {
    (level * 100.0).round().to_text()
}

/// The display a brightness key is about: the one in front when it can be dimmed, else the
/// first that can.
fn bright_display() -> Option<device.Display> {
    let displays = device.displays
    if let front = displays.focused {
        if let display = displays.displays.find(d -> d.connector == front and d.brightness != .none) {
            return .some(display)
        }
    }
    displays.displays.find(d -> d.brightness != .none)
}

/// Steps the value of the row `step` names (`1` up, `-1` down), as Left and Right do on an
/// adjustable row: the volume or the brightness in front, by a twentieth.
action step_level(step: Text) {
    let delta = (step.split("\t").at(0) ?? "0").to_int() ?? 0
    let row = step.split("\t").at(1) ?? ""
    if row == "level:volume" {
        if let volume = device.sound.volume {
            device.set_volume(device.sound, (volume + delta.to_float() * 0.05).clamp(0.0, 1.0))
        }
    } else if row == "level:brightness" {
        if let display = bright_display() {
            if let level = display.brightness {
                device.set_display_brightness(
                    device.displays,
                    display.connector,
                    (level + delta.to_float() * 0.05).clamp(0.0, 1.0),
                )
            }
        }
    }
}

/// What choosing a row with a modifier held does: a row the search found opens the way `here`
/// (a tab in front), `beside` (a window beside it) or `more` (the row's own way) names, and
/// every other row opens as it does plainly.
action choose_launcher_row_as(packed: Text, current: Bool) {
    let way = packed.split("\t").at(0) ?? ""
    let choice = packed.split("\t").at(1) ?? ""
    let kind = choice.split(":").at(0) ?? ""
    if way != "" and kind == "row" and current {
        let key = choice.slice(4, choice.len())
        let at = search_row_at(key)
        if at >= 0 {
            session.choose_search_row(row: at, key: key, way: way)
            close_launcher()
            return
        }
    }
    choose_launcher_row(choice, current)
}

/// What the launcher's "Open as a tab" does with the text the person typed: it opens as a tab of
/// the strip in front, and the launcher leaves with the launch it made, as choosing a row does,
/// so what they see is the tab arriving rather than the search it came from.
action open_as_a_tab(text: Text) {
    session.place_found(text: text, view: .none, strip: front_strip(), x: .none, y: .none)
    close_launcher()
}

/// The launcher's field was edited: the edit is the spotlight the field shows, so what an agent
/// or a script reads and the rows the field offers say what the person typed now. A query runs
/// the search as it is typed; an empty field asks nothing of the search, and clears the
/// spotlight, so the field is empty again and nothing an earlier query found is offered.
agents action launcher_query(text: Text) {
    if text == "" {
        device.set_spotlight(device.overlays, query: "")
    } else { session.search(query: text) }
}

/// What choosing the row the person reached does, read off the row's value: opening an
/// application or a window here, running a row the search found, or one of the shell's own
/// surfaces. A row is only ever one of those, so a raw choice — what is typed with no row
/// under it — opens the first row the text finds, or searches everywhere for it.
action choose_launcher_row(choice: Text, current: Bool) {
    let kind = choice.split(":").at(0) ?? ""
    let argument = if choice.contains(":") {
        choice.slice(kind.len() + 1, choice.len())
    } else { "" }
    if kind == "row" {
        // Results can change between pressing and releasing a row. Resolve
        // its key again. An installed app can still open while the search
        // has returned other groups but not that app.
        let at = if current { search_row_at(argument) } else { -1 }
        if at >= 0 {
            session.choose_search_row(row: at, key: argument)
            close_launcher()
        } else if let a = device.apps.installed.find(a -> "applications:{a.key}" == argument) {
            session.open_app(app: a.key)
            close_launcher()
        }
    } else if kind == "win" {
        if let w = device.windows.all.find(w -> w.key == argument) {
            session.focus(window(w))
            close_launcher()
        }
    } else if kind == "card" {
        // A welcome card the empty launcher offers: the shell's own launchpad verb, so a new
        // workspace's first step is one published action.
        session.launchpad(card: argument)
        close_launcher()
    } else if kind == "do" {
        if argument == "overview" {
            open_surface("overview")
        } else if argument == "workspaces" {
            open_surface("workspaces")
        } else if argument == "notifications" { open_surface("centre") }
    } else if kind == "level" {
        open_surface("quick")
    } else if kind != "group" {
        // What was typed, with no row under it: the search's own first row when its rows are for
        // this text — what the person typed, never a query the search answered before it — else
        // the first application or window it names, else the platform's search for everything
        // the shell does not hold.
        let asked = choice.trim().lower()
        let asking_now = device.search.open and device.search.query.trim().lower() == asked
        if asking_now and not device.search.groups.is_empty() {
            // Enter opens what a person most likely typed: the app named, when the search found
            // one, else the row the search put first.
            let group = device.search.groups.find(g -> g.kind == "Apps")
                ?? device.search.groups.first()
            if let found = group {
                if let row = found.rows.first() {
                    session.choose_search_row(row: row.index, key: row.key)
                    close_launcher()
                }
            }
        } else if let a = apps_matching(choice).first() {
            session.open_app(app: a.key)
            close_launcher()
        } else if let w = launcher_windows(choice, true).first() {
            session.focus(window(w))
            close_launcher()
        } else { session.search(query: choice) }
    }
}

/// Where the search's row `key` stands now among the rows it shows, or `-1` while it shows it
/// nowhere: rows re-rank as their sources answer, so a row is chosen by what it is, never by
/// where it stood when the person chose it.
fn search_row_at(key: Text) -> Int {
    let found = device.search.groups.map(g -> g.rows).flat_map(rows -> rows).find(r -> r.key == key)
    match found {
        .none => -1,
        .some(r) => r.index,
    }
}

/// Open the shell's surface `surface` (`overview`, `workspaces`, `centre`), as the bar's own
/// controls do.
action open_surface(surface: Text) {
    device.show_surface(device.overlays, surface: surface)
}

/// Leave the launcher: the surface stack goes back to the shell at rest.
action close_launcher() {
    device.show_surface(device.overlays, surface: "none")
}

/// The key of the strip in front: the one whose window has the keyboard, or else the layout's
/// last, so a found resource joins the window they are working in. Empty while the layout has
/// no strip.
fn front_strip() -> Text {
    let a = layout
    if a.front != "" {
        return a.front
    }
    if let last = a.strips.last() {
        return last.key
    }
    return ""
}
