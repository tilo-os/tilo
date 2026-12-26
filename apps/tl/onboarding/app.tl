app so.tilo.onboarding "Setup" (
    icon: .user,
    category: .system,
    tagline: "Sets up who you are on this computer",
    keywords: ["setup", "onboarding", "identity", "recovery key", "backup"],
)

use so.tilo.session as session

// Setup is a view of the session's `setup` resource: the step the person is at and what that step
// shows. It holds nothing of its own but what is typed into its fields; every press asks the
// ceremony through setup's actions, which an agent or a script here calls the same way. A secret
// typed here goes to the ceremony as it is typed (`enter_secret`) and never comes back in the
// reading: when the ceremony forgets it, the session opens this view again with its fields empty.
// ---------------------------------------------------------------- sizes
// The card's measure and its preferred heights, in logical pixels. A short display, and large
// text, take what is left of the screen inside its gutter; the body scrolls inside the card when
// its words are taller.
fn panel_width() -> Float {
    760.0
}

fn gutter() -> Float {
    24.0
}

/// Bound the scrolling body on each step so its actions stay on screen.
fn panel_height(s: session.Setup, large: Bool) -> Float {
    if s.step == "tour" {
        if large { 672.0 } else { 512.0 }
    } else if large {
        672.0
    } else if s.step == "ready" or s.step == "backup" or s.step == "nearby" {
        // Leave room for recovery instructions without moving the code field.
        480.0
    } else if s.step == "intro" {
        400.0
    } else {
        // Restore, protection, the recovery key, and the formats offer hold
        // dense decisions and controls.
        560.0
    }
}

/// Where the step stands among setup's pages, for the slide from one to the next: a deeper page
/// arrives from the trailing side, going back brings the earlier one from the leading side.
fn page_level(s: session.Setup) -> Int {
    if s.step == "tour" {
        3 + s.tour
    } else if s.step == "intro" {
        0
    } else if s.step == "existing" or s.step == "protect" {
        1
    } else if s.step == "nearby" or s.step == "restore" or s.step == "recovery-key" { 2 } else { 3 }
}

// ---------------------------------------------------------------- what the words say
/// The first groups of a fingerprint: enough to tell identities apart by eye.
fn short_fingerprint(fingerprint: Text) -> Text {
    let groups = [0, 1, 2, 3]
        .filter(i -> i * 4 < fingerprint.len())
        .map(i -> fingerprint.slice(i * 4, (i * 4 + 4).min(fingerprint.len())))
    "{groups.join(" ")} …"
}

/// The step's number in the header, and its stage's name.
fn step_number(s: session.Setup) -> Int {
    if s.recovery_only and s.step == "existing" {
        1
    } else if s.recovery_only {
        2
    } else if s.step == "intro" {
        1
    } else if s.step == "codecs" {
        4
    } else if s.step == "ready" {
        s.total_steps
    } else if s.step == "backup" or s.step == "recovery-key-copy" { 3 } else { 2 }
}

fn stage_name(s: session.Setup) -> Text {
    if s.recovery_only and s.step == "existing" {
        "Choose"
    } else if s.recovery_only {
        "Restore"
    } else if s.step == "intro" {
        "Choose"
    } else if s.step == "existing" or s.step == "nearby" {
        "Connect"
    } else if s.step == "restore" or s.step == "recovery-key" {
        "Restore"
    } else if s.step == "protect" {
        "Protect"
    } else if s.step == "codecs" { "Media" } else if s.step == "ready" { "Ready" } else { "Backup" }
}

fn eyebrow(s: session.Setup) -> Text {
    if s.recovery_only {
        "Identity recovery"
    } else if s.step == "nearby" or s.joined { "Device setup" } else { "Tilo identity setup" }
}

fn tour_stage(s: session.Setup) -> Text {
    if s.tour == 1 {
        "Move"
    } else if s.tour == 2 { "Arrange" } else if s.tour == 3 { "Share" } else { "Begin" }
}

/// The position (from 1) of the `i`th word the person types back.
fn check_at(s: session.Setup, i: Int) -> Int {
    if let position = s.key_checks.at(i) { position } else { 0 }
}

// ---------------------------------------------------------------- the formats offer
fn codecs_failed(s: session.Setup) -> Bool {
    s.codecs_error != "" or s.codecs_state == "failed"
}

/// An install was asked for from this page, or the pack is past not being installed.
fn codecs_requested(s: session.Setup) -> Bool {
    s.codecs_running or s.codecs_error != "" or s.codecs_state != "not-installed"
}

/// The page offers its own choice while nothing runs: Install (or Try again) and the quiet way
/// past it. Once a request is under way or done, the footer offers Continue instead.
fn codecs_choice(s: session.Setup) -> Bool {
    codecs_failed(s) and not s.codecs_running or not codecs_requested(s)
}

/// What happened to the request, if anything: the banner's title.
fn codecs_outcome_title(s: session.Setup) -> Text {
    if s.codecs_error != "" {
        "Could not install more formats"
    } else if s.codecs_state == "not-installed" and s.codecs_running {
        "Starting…"
    } else if s.codecs_state == "installing" {
        "Installing more formats"
    } else if s.codecs_state == "waiting-for-network" {
        "Installs once you are online"
    } else if s.codecs_state == "installed" {
        "More video and audio formats are on"
    } else if s.codecs_state == "failed" { "Could not install more formats" } else { "" }
}

fn codecs_outcome_message(s: session.Setup) -> Text {
    if s.codecs_state == "failed" {
        "You can skip this step and install more formats later under Updates in Settings."
    } else if s.codecs_error != "" {
        s.codecs_error
    } else if s.codecs_state == "not-installed" and s.codecs_running {
        "Setup can continue while the download runs. You will get a notification when it is ready."
    } else if s.codecs_state == "installing" {
        "{s.codecs_summary} Setup can continue while the download runs. You will get a notification when it is ready."
    } else if s.codecs_state == "waiting-for-network" {
        "This device is not connected to the internet. Your choice is saved: the download starts by itself once it is online, and you will get a notification."
    } else if s.codecs_state == "installed" { s.codecs_when } else { "" }
}

/// How far an install got, while it installs: 0 until the helper says.
fn codecs_progress(s: session.Setup) -> Float {
    if let fraction = s.codecs_fraction { fraction } else { 0.0 }
}

fn codecs_progress_shows(s: session.Setup) -> Bool {
    s.codecs_state == "installing" or s.codecs_state == "not-installed" and s.codecs_running
}

// ---------------------------------------------------------------- the view
/// Setup holds the form values while its page adapts to the available space.
view setup(s: session.Setup) screen "Setup" {
    // What is typed into setup's fields, each sent to the ceremony as it changes.
    state backup_passphrase: Text = ""
    // The backup file's path as typed, and how many picks in the system's picker it has taken in.
    state path: Text = ""
    state picked: Int = 0
    state code: Text = ""
    state new_passphrase: Text = ""
    state confirmation: Text = ""
    state words: Text = ""
    state first: Text = ""
    state second: Text = ""
    state third: Text = ""
    let stage = if s.step == "tour" { "Desktop tour" } else { eyebrow(s) }
    let short = space.height < 30.0
    // Keep choices next to the question, including when the text grows.
    let scroll_choices = s.step == "intro"
        or s.step == "existing" and (short or not s.recovery_only)
    let full_screen = space.compact or short
    let can_join = s.step == "nearby" and not s.nearby_active and code.trim() != ""
    setup_card(s, full_screen, stage) {
        // The identity is ready. These choices are optional and have no remaining steps.
        if s.step == "ready" {
            ui.GuidedPage(
                stage: stage_name(s),
                scroll_label: stage_name(s),
                shows_bar: true,
                reveals_focus: true,
                fills_height: true,
            ) {
                body: {
                    done_page(s, short, full_screen)
                }
                actions: {
                    footer(s, full_screen, can_join)
                }
            }
        } else {
            // The guided page draws where the person is, the page under it that scrolls, and the
            // ways forward that stay in view.
            ui.GuidedPage(
                stage: stage,
                position: if s.step == "tour" {
                    "Step {s.tour} of 4"
                } else {
                    "Step {step_number(s)} of {s.total_steps}"
                },
                progress: if s.step == "tour" {
                    s.tour.to_float() / 4.0
                } else {
                    step_number(s).to_float() / s.total_steps.max(1).to_float()
                },
                progress_name: stage_described(s),
                scroll_label: if s.step == "tour" { tour_stage(s) } else { stage_name(s) },
                shows_bar: s.step != "backup",
                reveals_focus: scroll_choices
                    or s.step == "nearby"
                    or s.step == "backup"
                    or s.step == "tour" and s.tour == 4,
                fills_height: true,
            ) {
                // A form keeps the field Tab reaches in view; a page of explanation keeps its bar
                // showing while there is more below.
                body: {
                    ui.PageSlide(level: page_level(s)) {
                        stack(gap: .section) {
                            progress_notice(s)
                            if s.step == "tour" {
                                tour_page(s)
                            } else if s.step == "intro" {
                                intro_page(s)
                            } else if s.step == "existing" {
                                existing_page(s)
                            } else if s.step == "nearby" {
                                nearby_page(s, code)
                            } else if s.step == "restore" {
                                restore_page(s, backup_passphrase, path, picked)
                            } else if s.step == "recovery-key" {
                                recovery_key_page(s, words)
                            } else if s.step == "protect" {
                                protect_page(s)
                            } else if s.step == "recovery-key-copy" {
                                key_copy_page(s, first, second, third)
                            } else if s.step == "backup" {
                                backup_page(s, short, new_passphrase, confirmation)
                            } else if s.step == "codecs" {
                                codecs_page(s)
                            }
                            if scroll_choices {
                                footer(s, full_screen, can_join)
                            }
                        }
                    }
                }
                actions: {
                    if not scroll_choices {
                        footer(s, full_screen, can_join)
                    }
                }
            }
        }
    }
}

/// Where the person is in setup or its tour, in words: the stage the track over the page marks.
fn stage_described(s: session.Setup) -> Text {
    if s.step == "tour" {
        "Desktop tour, step {s.tour} of 4: {tour_stage(s)}"
    } else {
        "Identity setup, step {step_number(s)} of {s.total_steps}: {stage_name(s)}"
    }
}

/// Keep one guided page and its input state across rotation and text size changes.
/// Compact setup owns the whole screen, including the tour's backdrop.
view setup_card(s: session.Setup, fullscreen: Bool, stage: Text, content: View) {
    layers(fill) {
        // Desktop prompts behind setup cannot be answered until setup finishes.
        ui.Backdrop(ground: .trusted)
        if fullscreen {
            stack(fill, padding: .group) {
                content
            }
        } else {
            let on_backdrop = s.step == "ready"
                or s.step == "intro"
                or s.step == "existing"
                or s.step == "nearby"
            let measure = if on_backdrop {
                448.0
            } else if s.step == "backup" {
                528.0
            } else if s.step == "tour" { 592.0 } else { panel_width() }
            let width = (space.width * space.rem - 2.0 * gutter()).min(measure).max(0.0)
            let height = (space.height * space.rem - 2.0 * gutter())
                .min(panel_height(s, space.rem > 16.0))
                .max(0.0)
            row(fill, align: .center, distribute: .center) {
                if on_backdrop {
                    stack(min: width * 1dp, max: width * 1dp, height: height * 1dp) {
                        content
                    }
                } else {
                    stack(height: height * 1dp, align: .center) {
                        ui.FloatingPanel(
                            width: width,
                            fill_height: true,
                            label: stage,
                            description: stage_described(s),
                        ) {
                            body: {
                                content
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The title at the top of a page.
view page_title(text: Text) {
    ui.Text(text, role: if space.width < 18.0 { .title } else { .large_title })
}

/// A page's explanation, in secondary ink.
view paragraph(text: Text) {
    ui.Text(text, secondary: true)
}

/// A right-aligned row of the page's ways forward, so the primary one lands where the eye
/// finishes reading.
view actions(content: View) {
    row(gap: .related, align: .center) {
        spacer
        content
    }
}

/// Back, which Escape presses too while the step can still go back.
view back_button(s: session.Setup) {
    ui.Button("Back", icon: .arrow_left, role: .plain, key: "Escape") {
        on press: session.back(s)
    }
}

// ---------------------------------------------------------------- the pages
/// What an identity is and what it enables.
view intro_page(s: session.Setup) {
    stack(gap: .section) {
        if space.height >= 30.0 {
            ui.Icon(.tilo, size: .large, accent: true)
        }
        page_title("Set up your Tilo identity")
        paragraph(
            if s.host_desktop {
                "You are already signed in to this computer. Setting up Tilo does not replace your Linux login or create an online account. App edits are not all cryptographically signed yet."
            } else {
                "One identity opens your workspaces on every device and signs you in at tilo.sh."
            },
        )
    }
}

/// How to bring an identity that already exists to this computer, or, on a computer that already
/// belongs to someone, what happened to its identity and that nothing was replaced.
view existing_page(s: session.Setup) {
    stack(gap: .section) {
        if s.recovery_only {
            page_title("Bring your identity back to this computer")
            paragraph(
                if s.recovery_problem == "keyring" {
                    "Tilo couldn't reach the keyring that holds your identity's key and changed nothing. Unlock the keyring, then choose Try again."
                } else if s.recovery_problem == "missing" {
                    "This computer's copy of your identity is missing. Tilo changed nothing, and your workspaces and other devices are fine."
                } else if s.recovery_problem == "invalid" {
                    "Tilo couldn't verify this computer's copy of your identity and changed nothing. If the date or time is wrong, fix it, then choose Try again."
                } else {
                    "Tilo couldn't open this computer's copy of your identity and changed nothing. Your workspaces and other devices are fine. If your keyring is locked, unlock it, then choose Try again."
                },
            )
            if s.expected_identity != "" {
                // Matches the start of the fingerprint the person's other devices show.
                ui.Text(
                    "This computer's identity: {short_fingerprint(s.expected_identity)}",
                    role: .label,
                    secondary: true,
                    numeric: true,
                )
            }
        } else {
            page_title("Use your existing identity")
        }
        if s.error != "" {
            ui.Banner("That identity could not be connected", message: s.error, kind: .error)
        }
    }
}

/// Add this computer with the code another of the person's devices shows, and the wait while
/// that device adds it.
template view nearby_page(s: session.Setup, code: State<Text>) {
    stack(gap: .section) {
        stack(gap: .related) {
            ui.Icon(.monitor_smartphone, size: .large, accent: true)
            page_title("Link this device")
            if s.nearby_active {
                paragraph("Keep both devices online until they connect.")
            } else {
                paragraph(
                    "On your other device, open Settings. Under Devices and access, choose “Add a device”.",
                )
            }
        }
        if s.nearby_active {
            row(gap: .related, align: .center) {
                ui.Spinner(beside: .body)
                ui.Text("Connecting to your other device…", live: .polite)
            }
        } else {
            stack(gap: .related) {
                ui.Labelled("Code from your other device") {
                    ui.TextInput(
                        bind: code,
                        placeholder: "Paste code",
                        secret: true,
                        verbatim: true,
                    ) {
                        on changed(typed): session.enter_secret(
                            s,
                            field: "nearby-code",
                            value: typed,
                        )
                        on submit: if code.trim() != "" { session.retry(s) } else { set(code, "") }
                    }
                }
                ui.Text(
                    "Codes last 10 minutes. Keep yours private.",
                    role: .caption,
                    secondary: true,
                )
            }
            if s.nearby_failure_title != "" {
                ui.Banner(s.nearby_failure_title, message: s.nearby_failure_message, kind: .error)
            } else if s.error != "" {
                ui.Text(s.error, live: .polite)
            }
        }
    }
}

/// Restore the identity from an encrypted backup file and its passphrase.
template view restore_page(
    s: session.Setup,
    backup_passphrase: State<Text>,
    path: State<Text>,
    picked: State<Int>,
) {
    stack(gap: .section) {
        page_title("Restore a backup")
        paragraph("Choose your Tilo backup or enter its path.")
        if s.error != "" {
            ui.Banner("That identity could not be connected", message: s.error, kind: .error)
        }
        stack(gap: .tight) {
            ui.Text("Backup file", role: .label)
            row(gap: .related, align: .center) {
                // Typed by hand or chosen in the system's picker. A pick replaces what is typed
                // once; the ceremony's path never overwrites the field while the person types.
                stack(fill) {
                    ui.Labelled("Backup file") {
                        ui.TextInput(bind: path, placeholder: "File path", verbatim: true) {
                            on changed(typed): session.enter(s, field: "backup-file", value: typed)
                        }
                    }
                }
                if s.connect_picked != picked {
                    ui.Timer(after: 0.01, restart: "{s.connect_picked}") {
                        on tick: set(path, s.connect_path).then(set(picked, s.connect_picked))
                    }
                }
                ui.Button("Browse", icon: .folder_open) {
                    on press: session.browse(s)
                }
            }
        }
        stack(gap: .tight) {
            ui.Text("Backup passphrase", role: .label)
            ui.Labelled("Backup passphrase") {
                ui.TextInput(bind: backup_passphrase, secret: true) {
                    on changed(typed): session.enter_secret(
                        s,
                        field: "backup-passphrase",
                        value: typed,
                    )
                }
            }
            paragraph("For older JSON backups, leave this blank.")
        }
    }
}

/// Restore the identity from the 24 words of its recovery key, checked as they are typed so a
/// mistake shows where it is.
template view recovery_key_page(s: session.Setup, words: State<Text>) {
    stack(gap: .section) {
        page_title("Enter your recovery key")
        paragraph(
            "Type or paste the 24 words in order. Capital letters, line breaks and numbering don't matter.",
        )
        if s.error != "" {
            ui.Banner("Couldn't restore from this recovery key", message: s.error, kind: .error)
        }
        stack(gap: .tight) {
            ui.Text("Recovery key", role: .label)
            ui.TextInput(
                bind: words,
                placeholder: "word1 word2 word3 …",
                verbatim: true,
                lines: 4,
                mistakes: s.words_mistakes,
                read_only: s.busy,
            ) {
                // The words stay put while they are being restored.
                on changed(typed): session.enter_secret(s, field: "recovery-key", value: typed)
            }
        }
        if s.words_check == "typing" {
            ui.Text("{s.words_typed} of {s.words_total} words", secondary: true, numeric: true)
        } else if s.words_check == "problem" {
            ui.Banner(s.words_problem, kind: .warning, icon: .pencil)
        } else if s.words_check == "ready" {
            ui.Banner(
                "Recovery key for identity {short_fingerprint(s.words_fingerprint)}",
                message: if s.expected_identity != "" {
                    "It matches this computer's identity. Choose Restore identity to bring it back."
                } else {
                    "Choose Restore identity to use it on this computer."
                },
                kind: .success,
            )
        } else if s.words_check == "different" {
            ui.Banner(
                "These words belong to a different identity",
                message: "They restore {short_fingerprint(s.words_fingerprint)}, but this computer belongs to {short_fingerprint(s.expected_identity)}, so check that you're using this computer's recovery key.",
                kind: .error,
            )
        }
        if s.busy {
            row(gap: .related, align: .center) {
                ui.Spinner(beside: .body)
                ui.Text("Restoring your identity…", secondary: true, live: .polite)
            }
        }
    }
}

/// The consequence of losing the device, stated as a fact before the identity is made.
view protect_page(s: session.Setup) {
    stack(gap: .section) {
        stack(gap: .sibling) {
            page_title("Protect your Tilo identity")
            ui.Banner(
                "If you lose this device without a backup, this identity is gone",
                message: "There is no reset button. Write down a recovery key or save an encrypted backup after this step.",
                kind: .warning,
                icon: .shield,
            )
        }
        if s.error != "" {
            ui.Banner("Your identity was not created", message: s.error, kind: .error)
        }
        stack(gap: .sibling) {
            row(gap: .sibling, align: .start) {
                ui.Icon(.ban, secondary: true)
                ui.Text(
                    "There is no recovery service. Nobody, including Tilo, can reset or recreate this identity for you.",
                )
            }
            row(gap: .sibling, align: .start) {
                ui.Icon(.archive, secondary: true)
                ui.Text(
                    "Next, write down a recovery key or save an encrypted backup. Either one brings this identity back. Without one, a lost or wiped device needs a new identity; workspace data remains, but the old identity is no longer yours.",
                )
            }
        }
    }
}

/// The identity exists: keep a way to bring it back, a recovery key on paper or an encrypted file.
template view backup_page(
    s: session.Setup,
    short: Bool,
    new_passphrase: State<Text>,
    confirmation: State<Text>,
) {
    if s.error != "" {
        stack(gap: .group) {
            ui.Banner("Your identity could not be created", message: s.error, kind: .error)
            paragraph(
                "Nothing was written and the desktop is still protected. Go back and try again after checking storage and permissions.",
            )
            actions {
                back_button(s)
            }
        }
    } else if not s.backup_available {
        done_page(s, short, false)
    } else {
        stack(gap: .section) {
            page_title(
                if s.restored and not s.backup_form_open and not s.backup_verified {
                    "Identity restored"
                } else { "Back up your Tilo identity" },
            )
            if s.backup_error != "" {
                ui.Banner("The backup was not saved", message: s.backup_error, kind: .error)
            } else if s.backup_saved != "" or s.backup_verified {
                if s.key_written and s.backup_saved == "" {
                    ui.Banner(
                        "Recovery key written down",
                        message: "With those 24 words you can bring this identity back on any computer.",
                        kind: .success,
                        icon: .check,
                    )
                } else if s.backup_saved != "" {
                    ui.Banner(
                        "Encrypted backup verified",
                        message: s.backup_saved,
                        kind: .success,
                        icon: .check,
                    )
                } else {
                    ui.Banner(
                        "Encrypted backup verified",
                        message: "The verified backup was saved before setup restarted.",
                        kind: .success,
                        icon: .check,
                    )
                }
            }
            if not s.backup_verified or s.backup_form_open {
                if not s.backup_form_open {
                    paragraph(
                        if s.restored {
                            "Keep your recovery method safe. You can make another backup now or later in Devices."
                        } else {
                            "If you lose this computer, a backup gets you back into your workspaces."
                        },
                    )
                }
                ui.Section {
                    if not s.key_written and (not s.backup_form_open or s.backup_verified) {
                        ui.ListRow(
                            "Write down a recovery key",
                            icon: .list_ordered,
                            secondary: "Keep 24 words on paper",
                            description: "Keep 24 words on paper",
                            disclosure: true,
                        ) {
                            on activate: session.choose(s, option: "write-down-recovery-key")
                        }
                    }
                    if not s.backup_form_open {
                        ui.ListRow(
                            "Save an encrypted file",
                            icon: .save,
                            secondary: "Protect it with a passphrase",
                            description: "Protect it with a passphrase",
                            disclosure: true,
                        ) {
                            on activate: session.choose(s, option: "backup-file")
                        }
                    }
                }
                if s.backup_form_open {
                    backup_file_form(s, new_passphrase, confirmation)
                } else if not s.restored and not s.recovery_only and not s.portable_backup_only {
                    ui.Section {
                        ui.ListRow(
                            "Already use Tilo?",
                            icon: .monitor,
                            secondary: "Sign in from another device",
                            description: "Sign in from another device",
                            disclosure: true,
                        ) {
                            on activate: session.choose(s, option: "nearby")
                        }
                    }
                }
            }
        }
    }
}

template view backup_file_form(
    s: session.Setup,
    new_passphrase: State<Text>,
    confirmation: State<Text>,
) {
    stack(gap: .sibling) {
        paragraph(
            "Keep the file and its passphrase in separate places. You need both to recover your identity.",
        )
        stack(gap: .tight) {
            ui.Text("New backup passphrase", role: .label)
            // Named by the words above it, not the requirement its placeholder
            // states: a screen reader reaches the field by what it is for.
            ui.Labelled("New backup passphrase") {
                ui.TextInput(
                    bind: new_passphrase,
                    placeholder: "At least 12 characters",
                    secret: true,
                ) {
                    on changed(typed): session.enter_secret(
                        s,
                        field: "new-passphrase",
                        value: typed,
                    )
                }
            }
        }
        stack(gap: .tight) {
            ui.Text("Confirm new backup passphrase", role: .label)
            ui.Labelled("Confirm new backup passphrase") {
                ui.TextInput(bind: confirmation, placeholder: "Confirm passphrase", secret: true) {
                    on changed(typed): session.enter_secret(
                        s,
                        field: "new-passphrase-confirmation",
                        value: typed,
                    )
                }
            }
        }
        if s.backup_verified {
            actions {
                ui.Button("Save another copy", icon: .save, role: .secondary) {
                    on press: session.browse(s)
                }
            }
        }
    }
}

/// The 24 words, numbered down each column as people write a list on paper, and three of them to
/// type back once they are written down.
template view key_copy_page(
    s: session.Setup,
    first: State<Text>,
    second: State<Text>,
    third: State<Text>,
) {
    protect capture
    let rows = (s.key_words.len() + 3) / 4
    stack(gap: .section) {
        page_title("Write down your recovery key")
        paragraph(
            "Write them on paper, in order. Anyone with these words can become you, so don't photograph them.",
        )
        ui.Section {
            stack(gap: .related) {
                for r in s.key_words.map((w, i) -> i).filter(i -> i < rows) {
                    row(gap: .sibling) {
                        for c in [0, 1, 2, 3] {
                            key_word(s, c * rows + r)
                        }
                    }
                }
            }
        }
        stack(gap: .related) {
            paragraph(
                "To check your copy, type words {check_at(s, 0)}, {check_at(s, 1)} and {check_at(s, 2)}.",
            )
            row(gap: .sibling) {
                key_answer(s, 0, first)
                key_answer(s, 1, second)
                key_answer(s, 2, third)
            }
        }
    }
}

/// One word of the key under its number; a fixed column keeps the words aligned past the
/// single-digit numbers.
view key_word(s: session.Setup, at: Int) {
    row(gap: .related, align: .center, fill: 1.0) {
        if at < s.key_words.len() {
            stack(min: 2rem, max: 2rem) {
                ui.Text("{at + 1}", role: .label, secondary: true, numeric: true)
            }
            if let word = s.key_words.at(at) {
                ui.Text(word)
            }
        }
    }
}

/// A word typed back, under its number: marked whole once it can no longer be the word asked for.
template view key_answer(s: session.Setup, i: Int, typed: State<Text>) {
    stack(gap: .tight, fill: 1.0) {
        ui.Text("Word {check_at(s, i)}", role: .label)
        ui.Labelled("Word {check_at(s, i)}") {
            ui.TextInput(
                bind: typed,
                placeholder: "Enter word",
                verbatim: true,
                mistakes: if s.key_wrong.at(i) == .some(true) { [0, typed.len()] } else { [] },
            ) {
                on changed(answer): session.enter_secret(
                    s,
                    field: "recovery-key-word-{i + 1}",
                    value: answer,
                )
            }
        }
    }
}

/// Keep the result in view on small screens. The footer owns both choices.
view codecs_page(s: session.Setup) {
    stack(gap: .section) {
        if not codecs_failed(s) {
            row(distribute: .center) {
                ui.Icon(.film, size: .large, accent: true)
            }
        }
        ui.Text("Play more video and audio formats", role: .large_title, align: .center)
        if not codecs_failed(s) {
            ui.Text(
                "Downloaded to this device from the formats' publishers. You can turn it off in Settings.",
                secondary: true,
                align: .center,
            )
        }
        if codecs_outcome_title(s) != "" {
            ui.Banner(
                codecs_outcome_title(s),
                message: codecs_outcome_message(s),
                kind: if codecs_failed(s) {
                    .error
                } else if s.codecs_state == "installed" {
                    .success
                } else if s.codecs_state == "waiting-for-network" { .warning } else { .info },
                icon: if s.codecs_state == "installed" and not codecs_failed(s) { .check },
            )
        }
        if codecs_progress_shows(s) {
            ui.ProgressBar(codecs_progress(s), accessible_name: "Installing more formats")
        }
    }
}

view progress_notice(s: session.Setup) {
    if s.progress_error != "" {
        ui.Banner("Setup progress needs attention", message: s.progress_error, kind: .error)
    }
}

/// A backup restores an identity. Only a device link has a new device certificate to name.
fn returning(s: session.Setup) -> Bool {
    s.joined or s.restored
}

view done_page(s: session.Setup, short: Bool, full_screen: Bool) {
    let title = if returning(s) { "Welcome back" } else { "Make Tilo yours" }
    stack(gap: if full_screen and space.height < 38.0 { .related } else { .section }) {
        progress_notice(s)
        stack(gap: .related) {
            if not short {
                // The same workspace on two screens. Keep the artwork out of the
                // way when text or a landscape keyboard needs the available height.
                if space.width >= 14.0 {
                    let artwork = (space.height * space.rem - 544.0).max(0.0).min(240.0)
                    row(height: (80.0 + artwork * 0.5) * 1dp, align: .center, distribute: .center) {
                        ui.Drawing(
                            [
                                ui.Shape.rect(
                                    x: 0.1,
                                    y: 0.06,
                                    w: 0.7,
                                    h: 0.78,
                                    round: 0.08,
                                    fill: .some(.muted),
                                ),
                                ui.Shape.rect(
                                    x: 0.12,
                                    y: 0.1,
                                    w: 0.66,
                                    h: 0.71,
                                    round: 0.05,
                                    fill: .some(.base),
                                ),
                                ui.Shape.rect(
                                    x: 0.05,
                                    y: 0.86,
                                    w: 0.8,
                                    h: 0.06,
                                    round: 0.03,
                                    fill: .some(.muted),
                                ),
                                ui.Shape.rect(
                                    x: 0.18,
                                    y: 0.21,
                                    w: 0.22,
                                    h: 0.47,
                                    round: 0.05,
                                    fill: .some(.accent),
                                ),
                                ui.Shape.rect(
                                    x: 0.43,
                                    y: 0.21,
                                    w: 0.28,
                                    h: 0.2,
                                    round: 0.04,
                                    fill: .some(.success),
                                ),
                                ui.Shape.rect(
                                    x: 0.43,
                                    y: 0.46,
                                    w: 0.28,
                                    h: 0.22,
                                    round: 0.04,
                                    fill: .some(.track),
                                ),
                                ui.Shape.rect(
                                    x: 0.69,
                                    y: 0.3,
                                    w: 0.26,
                                    h: 0.7,
                                    round: 0.08,
                                    fill: .some(.base),
                                ),
                                ui.Shape.rect(
                                    x: 0.71,
                                    y: 0.33,
                                    w: 0.22,
                                    h: 0.63,
                                    round: 0.07,
                                    fill: .some(.muted),
                                ),
                                ui.Shape.rect(
                                    x: 0.725,
                                    y: 0.36,
                                    w: 0.19,
                                    h: 0.56,
                                    round: 0.05,
                                    fill: .some(.base),
                                ),
                                ui.Shape.rect(
                                    x: 0.75,
                                    y: 0.43,
                                    w: 0.14,
                                    h: 0.2,
                                    round: 0.03,
                                    fill: .some(.accent),
                                ),
                                ui.Shape.rect(
                                    x: 0.75,
                                    y: 0.67,
                                    w: 0.14,
                                    h: 0.12,
                                    round: 0.03,
                                    fill: .some(.success),
                                ),
                            ],
                            meaning: .decoration,
                            width: .some(152.0 + artwork * 0.25),
                            height: .some(80.0 + artwork * 0.13),
                        )
                    }
                }
                ui.Text(title, role: .large_title, align: .center)
            } else {
                page_title(title)
            }
            let subtitle = if s.joined {
                if s.joined_label != "" and s.joined_person != "" {
                    "{s.joined_label} is now one of {s.joined_person}’s devices."
                } else { "Device added" }
            } else if s.restored {
                "Identity restored. Check recent changes before copying files again."
            } else {
                "Use one identity to open your workspaces on every Tilo device."
            }
            if not short {
                ui.Text(subtitle, secondary: true, align: .center)
            } else if returning(s) {
                paragraph(subtitle)
            }
        }
        setup_choices(s)
        if full_screen {
            ui.Button("Take a tour", role: .plain, fill) {
                on press: session.choose(s, option: "tour")
            }
        }
    }
}

/// The same destinations remain available after learning how the desktop works.
view setup_choices(s: session.Setup) {
    // The migration engine can offer browsers and accounts even when no old disk was found.
    stack(gap: if space.compact and space.height > 38.0 { .group } else { .none }) {
        if returning(s) {
            ui.ListRow(
                "Pick up where you left off",
                icon: .history,
                secondary: "Open Activity",
                description: "See recent changes in this workspace and resume work from Activity",
                wrap_title: true,
                secondary_lines: 3,
                disclosure: true,
            ) {
                on activate: session.choose(s, option: "activity")
            }
        }
        ui.ListRow(
            if s.old_system != "" {
                "Bring your things from {s.old_system}"
            } else { "Bring your things over" },
            icon: .hard_drive,
            secondary: "Choose what to copy",
            description: "Review sources and choose what to copy into your workspace",
            wrap_title: true,
            secondary_lines: 3,
            disclosure: true,
        ) {
            on activate: session.choose(s, option: "migrate")
        }
        ui.ListRow(
            "Connect your accounts",
            icon: .user,
            secondary: "Mail, calendars and storage",
            description: "Mail, calendars and cloud storage you already use",
            wrap_title: true,
            secondary_lines: 3,
            disclosure: true,
        ) {
            on activate: session.choose(s, option: "accounts")
        }
        ui.ListRow(
            "Get help from Assistant",
            icon: .sparkles,
            secondary: "Plan your setup",
            description: "Choose a model or ask for a setup checklist",
            wrap_title: true,
            secondary_lines: 3,
            disclosure: true,
        ) {
            on activate: session.choose(s, option: "assistant")
        }
        if not returning(s) or s.step == "tour" {
            ui.ListRow(
                "Choose apps in the Store",
                icon: .store,
                secondary: "Find more apps",
                description: "Add what you need beside the apps Tilo comes with",
                wrap_title: true,
                secondary_lines: 3,
                disclosure: true,
            ) {
                on activate: session.choose(s, option: "store")
            }
        }
    }
}

// ---------------------------------------------------------------- the tour
/// Each page starts with something a person can try on the desktop.
view tour_page(s: session.Setup) {
    stack(gap: .section) {
        if s.tour == 1 {
            stack(gap: .related) {
                page_title("Everything is close at hand")
                if not space.compact {
                    paragraph("Find a note, run an app or return to an open window.")
                }
            }
            tour_tip(
                "Search",
                "Type Notes to open the app, or type the name of a file to open it directly.",
            ) {
                ui.Icon(.search, accent: true)
            }
            tour_tip("Overview", "Pinch or press Super+Tab to see all windows and workspaces.") {
                ui.Icon(.layout_grid, accent: true)
            }
            tour_tip(
                "Move between windows",
                "Hold Super and press Left or Right to switch windows.",
            ) {
                ui.Icon(.monitor, accent: true)
            }
            ui.KeyHints {
                ui.KeyHint(if s.mac { ["Command", "K"] } else { ["Super", "Space"] }, "Search")
            }
        } else if s.tour == 2 {
            stack(gap: .related) {
                page_title("A place for each kind of work")
                paragraph("Try planning a trip with a map beside your notes.")
            }
            tour_tip(
                "Put windows side by side",
                "Open Maps, then Notes. Tilo puts them side by side.",
            ) {
                ui.Icon(.layout_grid, accent: true)
            }
            tour_tip(
                "Keep related tabs together",
                "Drag a tab into another window to group them.",
            ) {
                ui.Icon(.layers, accent: true)
            }
            tour_tip(
                "Pick up on another device",
                "Use your Tilo identity to open the same workspace there.",
            ) {
                ui.Icon(.monitor_smartphone, accent: true)
            }
        } else if s.tour == 3 {
            stack(gap: .related) {
                page_title("Sharing stays deliberate")
                paragraph(
                    "Before you bring in files or connect mail, check who can open this workspace.",
                )
            }
            tour_tip("Check access", "People and access lists members and agents.") {
                ui.Icon(.users, accent: true)
            }
            tour_tip(
                "Invite someone",
                "In Workspace settings, choose Invite people and review their role.",
            ) {
                ui.Icon(.user, accent: true)
            }
            tour_tip("See what changed", "In Activity, review changes and undo your edits.") {
                ui.Icon(.history, accent: true)
            }
        } else {
            stack(gap: .related) {
                page_title("Your first five minutes")
                paragraph("Choose where to start, or find these apps later in Search.")
            }
            setup_choices(s)
        }
    }
}

view tour_tip(title: Text, body: Text, icon: View) {
    row(gap: if space.compact { .related } else { .group }, align: .start) {
        icon
        stack(gap: .tight, fill: 1.0) {
            ui.Text(title, role: .heading)
            paragraph(body)
        }
    }
}

// ---------------------------------------------------------------- the footer
/// Identity choices follow the question. Form actions stay below the scrolling body.
view footer(s: session.Setup, full_screen: Bool, can_join: Bool) {
    if s.step == "tour" {
        actions {
            if s.tour == 4 {
                ui.Button("Back") {
                    on press: session.back(s)
                }
                ui.Button("Enter Tilo", role: .primary, key: "Escape", default_focus: true) {
                    on press: session.finish(s)
                }
            } else {
                ui.Button("Skip tour", key: "Escape") {
                    on press: session.skip(s)
                }
                ui.Button("Back") {
                    on press: session.back(s)
                }
                ui.Button("Continue", role: .primary, default_focus: true) {
                    on press: session.continue(s)
                }
            }
        }
    } else if s.step == "intro" {
        // The two ways to begin, one row each; nothing to go back to.
        ui.Section {
            ui.ListRow(
                "Use my existing Tilo identity",
                icon: .user,
                secondary: "Code, 24 words or backup",
                description: "Code, 24 words or backup",
                wrap_title: true,
                secondary_lines: 3,
                disclosure: true,
            ) {
                on activate: session.choose(s, option: "existing")
            }
            ui.ListRow(
                "Create a new identity",
                icon: .plus,
                secondary: "Start your first workspace",
                description: "Start your first workspace",
                wrap_title: true,
                secondary_lines: 3,
                disclosure: true,
            ) {
                on activate: session.choose(s, option: "create")
            }
        }
    } else if s.step == "existing" {
        stack(gap: .related) {
            ui.Section {
                ui.ListRow(
                    "Use a code from another device",
                    icon: .monitor,
                    secondary: "Get a code in Settings",
                    description: "On your other device, open Settings. Under Devices and access, choose “Add a device”",
                    wrap_title: true,
                    secondary_lines: 3,
                    disclosure: true,
                ) {
                    on activate: session.choose(s, option: "nearby")
                }
                ui.ListRow(
                    "Enter your recovery key",
                    icon: .list_ordered,
                    secondary: "Type the 24 words you wrote down",
                    description: "Type the 24 words you wrote down",
                    wrap_title: true,
                    secondary_lines: 3,
                    disclosure: true,
                ) {
                    on activate: session.choose(s, option: "recovery-key")
                }
                ui.ListRow(
                    "Restore from a backup",
                    icon: .archive,
                    secondary: "File from Imager or Settings",
                    description: "Open an encrypted identity backup file",
                    wrap_title: true,
                    secondary_lines: 3,
                    disclosure: true,
                ) {
                    on activate: session.choose(s, option: "backup-file")
                }
            }
            actions {
                if s.recovery_only {
                    ui.Button("Try again", icon: .refresh) {
                        on press: session.retry(s)
                    }
                } else {
                    back_button(s)
                }
            }
        }
    } else if s.step == "nearby" {
        row(gap: .related, align: .center) {
            if s.nearby_active {
                spacer
                ui.Button("Cancel", key: "Escape") {
                    on press: session.cancel(s)
                }
            } else {
                back_button(s)
                spacer
                ui.Button(
                    "Join",
                    role: .primary,
                    enabled: can_join,
                    description: "Enter a code first",
                ) {
                    on press: session.retry(s)
                }
            }
        }
    } else if s.step == "recovery-key" {
        actions {
            back_button(s)
            ui.Button(
                "Restore identity",
                icon: .arrow_right,
                role: .primary,
                enabled: s.words_check == "ready" and not s.busy,
                description: "Type all 24 words of a recovery key first",
            ) {
                on press: session.continue(s)
            }
        }
    } else if s.step == "restore" {
        actions {
            back_button(s)
            ui.Button(
                "Restore identity",
                icon: .arrow_right,
                role: .primary,
                enabled: s.connect_path.trim() != "",
                description: "Choose a backup file first",
            ) {
                on press: session.continue(s)
            }
        }
    } else if s.step == "protect" {
        // The acknowledgement stays above the actions, never inside the scrolling explanation.
        stack(gap: .sibling) {
            ui.Checkbox(
                "I understand that losing this device without a backup means losing this identity.",
                bind: s.acknowledged,
            ) {
                on check: session.acknowledge(s, checked: not s.acknowledged)
            }
            actions {
                back_button(s)
                ui.Button(
                    "Create local identity",
                    icon: .shield,
                    role: .primary,
                    enabled: s.can_create,
                    description: "Tick the acknowledgement first",
                ) {
                    on press: session.continue(s)
                }
            }
        }
    } else if s.step == "codecs" {
        if codecs_choice(s) {
            actions {
                ui.Button(
                    if codecs_failed(s) { "Skip" } else { "Not now" },
                    key: "Escape",
                    role: .plain,
                ) {
                    on press: session.skip(s)
                }
                ui.Button(
                    if codecs_failed(s) { "Try again" } else { "Install" },
                    icon: .download,
                    role: .primary,
                    default_focus: true,
                ) {
                    on press: session.choose(s, option: "install-codecs")
                }
            }
        } else {
            actions {
                ui.Button(
                    "Continue",
                    icon: .arrow_right,
                    role: .primary,
                    size: .large,
                    default_focus: true,
                ) {
                    on press: session.continue(s)
                }
            }
        }
    } else if s.step == "ready" {
        // On compact screens the tour scrolls with the choices. Return always opens the desktop.
        if full_screen {
            row {
                ui.Button("Continue to desktop", role: .primary, default_focus: true, fill) {
                    on press: session.finish(s)
                }
            }
        } else {
            row(gap: .group, align: .center, distribute: .center) {
                ui.Button("Take a tour", role: .plain, size: .large) {
                    on press: session.choose(s, option: "tour")
                }
                ui.Button(
                    "Continue to desktop",
                    icon: .arrow_right,
                    role: .primary,
                    size: .large,
                    default_focus: true,
                ) {
                    on press: session.finish(s)
                }
            }
        }
    } else if s.step == "recovery-key-copy" {
        actions {
            ui.Button("Back") {
                on press: session.back(s)
            }
            ui.Button(
                "I wrote it down",
                role: .primary,
                enabled: s.key_confirmed,
                description: "Type the three words back first",
            ) {
                on press: session.continue(s)
            }
        }
    } else {
        backup_footer(s)
    }
}

/// The backup step's way on: past a verified backup, or past none once the person acknowledged
/// what that means.
view backup_footer(s: session.Setup) {
    if s.backup_form_open and not s.backup_verified {
        row(gap: .related, align: .center) {
            back_button(s)
            spacer
            ui.Button("Save backup…", role: .primary) {
                on press: session.browse(s)
            }
        }
    } else if s.portable_backup_only {
        actions {
            ui.Button("Cancel") {
                on press: session.finish(s)
            }
            ui.Button(
                "Done",
                role: .primary,
                enabled: s.backup_verified,
                description: "Save a verified backup first",
            ) {
                on press: session.continue(s)
            }
        }
    } else if s.backup_verified and s.backup_form_open {
        actions {
            ui.Button("Continue", role: .primary) {
                on press: session.continue(s)
            }
        }
    } else if s.backup_verified {
        actions {
            ui.Button("Save another copy") {
                on press: session.choose(s, option: "another-copy")
            }
            ui.Button("Continue", role: .primary) {
                on press: session.continue(s)
            }
        }
    } else if s.restored {
        actions {
            ui.Button("Continue", role: .primary) {
                on press: session.skip(s)
            }
        }
    } else {
        // The backup is offered, never forced: Devices keeps offering it once setup is done.
        stack(gap: .sibling) {
            paragraph(
                "Your identity is only on this computer. You can back it up later in Devices.",
            )
            actions {
                ui.Button("Later", description: "Back up from Devices whenever you like") {
                    on press: session.skip(s)
                }
            }
        }
    }
}
