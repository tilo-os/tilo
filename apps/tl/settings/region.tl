/// How this person reads numbers, money, dates and the time: their formats, the language the
/// workspace speaks, and the week's first day.
view region_pane(s: Settings) {
    let r = settings.locale
    let a = settings.appearance
    let spoken = settings.languages
    ui.Section("Language") {
        ui.ListRow(
            "Follow the device's language",
            secondary: "The language this computer is set up in",
            icon: .monitor,
        ) {
            trailing: {
                if (a.language ?? "") == "" {
                    ui.Chip("In use", tone: .success)
                } else {
                    ui.Button("Use it", size: .small) {
                        on press: settings.choose_language(a, language: .none)
                    }
                }
            }
        }
        for language in spoken.languages {
            ui.ListRow(language.name, icon: .globe) {
                trailing: {
                    if (a.language ?? "") == language.tag {
                        ui.Chip("In use", tone: .success)
                    } else {
                        ui.Button("Use it", size: .small) {
                            on press: settings.choose_language(a, language: .some(language.tag))
                        }
                    }
                }
            }
        }
        let offered = offered_languages(s)
        if not offered.is_empty() {
            ui.Text(
                "Your workspace's registries offer these languages. Installing one adds it here and to every app, on every device that follows this workspace.",
                role: .caption,
                secondary: true,
            )
            for offer in offered {
                let locale = language_pack_locale(offer.pack)
                let installed = spoken.languages.filter(l -> base_language(l.tag) == locale)
                let title = if let one = installed.first() { one.name } else { locale }
                ui.ListRow(
                    title,
                    secondary: "Language pack, version {offer.version}",
                    icon: .download,
                ) {
                    trailing: {
                        if s.language_install == locale {
                            ui.Chip("Installing…", tone: .neutral)
                        } else {
                            ui.Button("Install", size: .small, icon: .download) {
                                on press: install_language(
                                    pack: offer.pack,
                                    version: offer.version,
                                    bundle: offer.bundle,
                                    publisher: offer.publisher,
                                    surface: offer.surface,
                                )
                            }
                        }
                    }
                }
            }
        }
        if s.language_offers_problem != "" {
            ui.StatusLine(s.language_offers_problem, status: .error)
        }
    }
    ui.Section("Formats") {
        setting("Money", "The currency prices are read in") {
            ui.EnumField(bind: r.currency, label: "Currency")
        }
        setting("Dates", "The order of a date's parts; the language's own unless chosen") {
            ui.EnumField(bind: r.date_format, label: "Date format")
        }
        setting("Times", "A twenty-four hour clock, or one with morning and evening") {
            ui.EnumField(bind: r.time_format, label: "Time format")
        }
        setting("Numbers", "A point or a comma between a number's whole part and its fraction") {
            ui.EnumField(bind: r.number_style, label: "Number style")
        }
        setting("Measurements", "Metres and litres, or feet and gallons") {
            ui.EnumField(bind: r.measurement, label: "Measurements")
        }
    }
    ui.Section("The week") {
        setting("Its first day", "The day calendars and planners start a week on") {
            ui.EnumField(bind: r.first_day_of_week, label: "First day of the week")
        }
    }
}

/// One language pack a registry of the workspace offers: the app it installs, its version, the
/// signed package, and the surface the version publishes (empty for a language pack, which
/// publishes none).
type OfferedLanguage {
    pack: Text = ""
    version: Text = ""
    bundle: Text = ""
    publisher: Text = ""
    surface: Text = ""
}

/// Whether the action the workspace answered ended well.
fn concluded(answer: invocations.Invocation) -> Bool {
    answer.status == .ended
}

/// The language a language pack is for, from the app it installs (`so.tilo.language-pack.de`);
/// empty for an app that is no language pack.
fn language_pack_locale(id: Text) -> Text {
    let prefix = "so.tilo.language-pack."
    if id.starts_with(prefix) { id.slice(prefix.len(), id.len()).lower() } else { "" }
}

/// The language a tag names less its region: `de-DE` and `de` are one language.
fn base_language(tag: Text) -> Text {
    let lower = tag.lower()
    match lower.split("-").first() {
        .some(base) => base,
        .none => lower,
    }
}

/// What `key` holds of a JSON object, and nothing for anything else.
fn json_field(value: json.Value, key: Text) -> Option<json.Value> {
    match value {
        .object(fields) => fields.get(key),
        .array(items) => .none,
        .string(text) => .none,
        .number(number) => .none,
        .bool(flag) => .none,
        .null => .none,
    }
}

/// The items of a JSON list, and nothing for anything else.
fn json_items(value: Option<json.Value>) -> List<json.Value> {
    match value {
        .none => [],
        .some(held) => match held {
            .array(items) => items,
            .object(fields) => [],
            .string(text) => [],
            .number(number) => [],
            .bool(flag) => [],
            .null => [],
        },
    }
}

/// The text `value` holds of a JSON object's `key`, and empty where it holds none.
fn json_text(value: json.Value, key: Text) -> Text {
    match json_field(value, key) {
        .none => "",
        .some(one) => match one {
            .string(text) => text,
            .object(fields) => "",
            .array(items) => "",
            .number(number) => "",
            .bool(flag) => "",
            .null => "",
        },
    }
}

/// The language packs the workspace's registries offer that this desktop does not speak yet, one
/// for each language: the newest offer a registry made for it. Installed packs are the languages
/// the list above already names, so they are left out here.
fn offered_languages(s: Settings) -> List<OfferedLanguage> {
    let spoken = settings.languages
    let shown: List<OfferedLanguage> = []
    if s.language_offers != "" {
        match json.parse(s.language_offers) {
            .ok(answer) => {
                for offer in json_items(json_field(answer, "offers")) {
                    let pack = json_text(offer, "app")
                    let locale = language_pack_locale(pack)
                    if locale != ""
                        and not spoken.languages.any(l -> base_language(l.tag) == locale)
                        and not shown.any(seen -> language_pack_locale(seen.pack) == locale) {
                        shown = [
                            shown,
                            [
                                OfferedLanguage(
                                    pack: pack,
                                    version: json_text(offer, "version"),
                                    bundle: json_text(offer, "package"),
                                    publisher: json_text(offer, "publisher"),
                                    surface: json_text(offer, "surface"),
                                ),
                            ],
                        ]
                            .flat_map(one -> one)
                    }
                }
            }
            .err(why) => {}
        }
    }
    shown
}

/// The workspace in front's apps, where its governance publishes them: the resource `offers` and
/// `install` are called on. Empty when no workspace is in front, so nothing is asked or installed
/// outside one.
fn workspace_apps() -> Text {
    if let gov = workspace.access.governance {
        "tilo.workspace/workspace.permissions:{gov.workspace}/apps"
    } else { "" }
}

/// Asks the workspace's registries what language packs they offer, and keeps the answer for the
/// page. Nothing is asked while another page is in front.
action read_language_offers() (icon: .refresh, label: "Read the languages your workspace offers") {
    let s = root Settings
    if s.pane == "region" and workspace_apps() != "" {
        if let empty = empty_ask() {
            let answer = actions.call(address: workspace_apps() + "#offers", arguments: empty)
            if concluded(answer) {
                let listed = if let out = answer.output { json.encode(out) } else { "" }
                if s.language_offers != listed {
                    s.language_offers = listed
                }
                if s.language_offers_problem != "" {
                    s.language_offers_problem = ""
                }
                // The pack that was being installed is installed: its row is gone and the
                // language stands among the ones above.
                if s.language_install != ""
                    and not offered_languages(s)
                        .any(
                            offer -> language_pack_locale(offer.pack) == s.language_install,
                        ) {
                    s.language_install = ""
                }
            } else if let why = answer.failure {
                if s.language_offers_problem != why {
                    s.language_offers_problem = why
                }
            }
        }
    }
}

/// Installs the language pack the workspace's registries offer: the workspace records the version,
/// and this device's daemon installs it, which adds the language to every app here.
action install_language(pack: Text, version: Text, bundle: Text, publisher: Text, surface: Text) (
    icon: .download,
    label: "Install a language",
) {
    let s = root Settings
    if workspace_apps() != "" {
        if let arguments = install_ask(pack, version, bundle, publisher, surface) {
            s.language_install = language_pack_locale(pack)
            s.language_offers_problem = ""
            let answer = actions.call(address: workspace_apps() + "#install", arguments: arguments)
            if concluded(answer) {
                read_language_offers()
            } else if let why = answer.failure {
                s.language_install = ""
                s.language_offers_problem = why
            }
        }
    }
}

/// What the workspace's `install` is called with for the language pack a registry offered.
fn install_ask(
    pack: Text,
    version: Text,
    bundle: Text,
    publisher: Text,
    surface: Text,
) -> Option<json.Value> {
    let published = if surface == "" { "" } else { ",\"surface\":" + json.encode(surface) }
    let text = "\{\"app\":"
        + json.encode(pack)
        + ",\"version\":"
        + json.encode(version)
        + ",\"package\":"
        + json.encode(bundle)
        + ",\"publisher\":"
        + json.encode(publisher)
        + published
        + "\}"
    match json.parse(text) {
        .ok(value) => .some(value),
        .err(why) => .none,
    }
}

/// The page reads the offers while it is open, so a pack another device's registry offered shows
/// without reopening Settings.
trigger listing_language_offers(s: Settings) every 30s: read_language_offers()
