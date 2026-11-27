/// The Super+P display sheet: where the desktop appears. The layouts switch the whole desktop
/// between the familiar arrangements the attached displays allow (extend, mirror, only this
/// screen, only external), and only those: with one display it says so and offers what is
/// reachable instead. Wireless receivers are the lower section, with the chosen one's stream
/// options and, for one that may ask, its PIN. Super+P and the arrows move a highlight the session
/// keeps and Enter applies it; 1 to 4 choose a layout at once, R looks for receivers again, A, Q,
/// F and Space set the stream (while no PIN field is up: what is typed then is the PIN's), and
/// Escape closes. The session keeps the displays
/// and the receivers and carries out every choice (`desktop:display-sheet`).
view display_sheet() {
    let d = device.display_sheet
    state pin: Text = ""
    if d.open {
        ui.ModalDialog(
            title: d.words.title,
            icon: .monitor,
            description: d.words.description,
            open: true,
            width: 560.0,
        ) {
            on dismiss: device.close(d)
            stack(gap: .section) {
                display_layouts(d)
                if let status = d.status {
                    ui.Text(status, role: .caption)
                }
                display_wireless(d, pin)
                ui.Text(d.words.protocols, role: .caption, secondary: true)
            }
        }
    }
}

/// The layouts the displays allow, the one the desktop is in marked, or why there are none.
view display_layouts(d: device.DisplaySheet) {
    if let alone = d.alone {
        stack(gap: .tight) {
            ui.Text(alone.title, role: .label)
            ui.Text(alone.detail, role: .caption, secondary: true)
        }
    } else {
        ui.Section {
            for l in d.layouts {
                ui.ListRow(
                    l.title,
                    secondary: l.detail,
                    icon: if l.key == "extend" {
                        .columns_2
                    } else if l.key == "mirror" {
                        .copy
                    } else if l.key == "builtin-only" { .panel_left } else { .panel_right },
                    mark: if l.current { .check },
                    selected: l.highlighted,
                ) {
                    on activate: display_choose_layout(l.key)
                    trailing: {
                        ui.Button(
                            l.number,
                            accessible_name: l.title,
                            role: .key,
                            size: .small,
                            keys: display_keys(d, l.number),
                        ) {
                            on press: display_choose_layout(l.key)
                        }
                    }
                }
            }
        }
    }
}

/// The sheet's own key `key`, while no PIN field is up: what is typed then is the PIN's.
fn display_keys(d: device.DisplaySheet, key: Text) -> List<Text> {
    if d.asks_pin {
        return []
    }
    return [key]
}

/// Choose the layout `key` names.
action display_choose_layout(key: Text) {
    require device.display_sheet.layouts.any(l -> l.key == key and l.enabled) "The displays are answering a change"
    let d = device.display_sheet
    if key == "extend" {
        device.extend(d)
    } else if key == "mirror" {
        device.mirror(d)
    } else if key == "builtin-only" {
        device.builtin_only(d)
    } else if key == "external-only" { device.external_only(d) }
}

/// Wireless receivers: the heading with its search, the chosen one's stream options and PIN, and
/// the list or what stands in its place.
view display_wireless(d: device.DisplaySheet, pin: State<Text>) {
    stack(gap: .related) {
        row(gap: .tight, align: .center) {
            ui.Text(d.words.heading, role: .label)
            ui.Button(
                d.words.search_again,
                icon: .refresh,
                icon_only: true,
                keys: display_keys(d, "r"),
            ) {
                on press: device.search(d)
            }
        }
        if let s = d.stream {
            ui.Button(
                d.words.share_audio,
                icon: if s.audio { .volume_2 } else { .volume_x },
                toggled: s.audio,
                keys: display_keys(d, "Space"),
            ) {
                on press: device.share_audio(d, on: not s.audio)
            }
            row(gap: .tight, align: .center) {
                ui.Text(d.words.stream, role: .caption, secondary: true)
                ui.Button(
                    s.quality,
                    role: if s.adaptive { .primary } else { .secondary },
                    size: .small,
                    keys: display_keys(d, "a"),
                ) {
                    on press: device.adaptive_quality(d, on: not s.adaptive)
                }
                ui.Button(s.resolution, size: .small, keys: display_keys(d, "q")) {
                    on press: device.next_resolution(d)
                }
                ui.Button(s.rate, size: .small, keys: display_keys(d, "f")) {
                    on press: device.frame_rate(d, fps: if s.fps == 60 { 30 } else { 60 })
                }
            }
        }
        if d.asks_pin {
            stack(gap: .tight) {
                ui.Text(d.words.pin_label, role: .label)
                ui.TextInput(
                    bind: pin,
                    placeholder: d.words.pin_placeholder,
                    secret: true,
                    autofocus: true,
                ) {
                    on submit: display_connect_chosen(pin).then(set(pin, ""))
                }
                ui.Text(d.words.pin_hint, role: .caption, secondary: true)
            }
        }
        if d.receivers.is_empty() {
            ui.EmptyState(
                d.discovery.title,
                message: d.discovery.detail,
                error: d.discovery.failed,
                inline: true,
                action: d.discovery.retry,
            ) {
                on act: device.search(d)
            }
        } else {
            ui.Section {
                for r in d.receivers {
                    ui.ListRow(
                        r.name,
                        secondary: r.line,
                        description: r.line,
                        icon: .monitor,
                        selected: r.chosen,
                        tone: if r.link == "failed" {
                            .danger
                        } else if r.link == "connected" { .success } else { .neutral },
                    ) {
                        on activate: display_receiver(
                            r.id,
                            r.link,
                            r.asks_pin and not r.chosen,
                            pin,
                        )
                        trailing: {
                            ui.Button(
                                r.button,
                                role: if r.link == "connected" {
                                    .destructive
                                } else { .secondary },
                                size: .small,
                            ) {
                                on press: display_receiver(
                                    r.id,
                                    r.link,
                                    r.asks_pin and not r.chosen,
                                    pin,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A receiver's row or button: stop the one streaming; choose one that may ask for a PIN first,
/// so the PIN is typed before it connects; connect any other.
action display_receiver(receiver: Text, link: Text, choose_first: Bool, pin: Text) {
    require link != "connecting" "It is connecting"
    let d = device.display_sheet
    if link == "connected" {
        device.stop(d)
    } else if choose_first {
        device.choose(d, receiver: receiver)
    } else {
        device.connect(d, receiver: receiver, pin: if pin == "" { .none } else { .some(pin) })
    }
}

/// Enter in the PIN field: connect the chosen receiver with what was typed.
action display_connect_chosen(pin: Text) {
    let d = device.display_sheet
    if d.chosen != "" {
        device.connect(d, receiver: d.chosen, pin: if pin == "" { .none } else { .some(pin) })
    }
}
