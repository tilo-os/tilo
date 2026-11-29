app so.tilo.captures "Captures" (
    icon: .camera,
    category: .system,
    tagline: "Screenshots, recordings and the last half minute, from what is on screen",
    keywords: ["capture", "captures", "screenshot", "screenshots", "screen recording", "record", "recording", "replay", "clip", "annotation", "markup", "snipping", "print screen", "aufnahme", "aufnahmen", "bildschirmfoto", "bildschirmfotos", "bildschirmaufnahme", "aufnehmen", "markieren"],
)

use so.tilo.session as session

// The capture studio is a view of the session's `captures` reading: the bar the
// person takes a screenshot or a recording with, and what came of each capture.
// The session draws this view over the display the person works on, and takes
// the pointer and the keys while it is up. Every control calls the studio's
// verbs, so a key, the palette, a script and an agent take what a press does;
// the bar keeps its own choices (what to make, of what) and nothing of what the
// session made.
// ---------------------------------------------------------------- the studio
/// The studio over the desktop: the bar while it is up, what a capture that came
/// out says, and what became of one that did not.
view bar(c: session.Captures) {
    // What the bar is making, and how.
    state output: Int = 0
    state target: Int = 0
    state options: Bool = false
    state sending: Bool = false
    state picked: Text = ""
    state delay: Int = 0
    state pointer: Bool = false
    state sound: Bool = false
    state microphone: Bool = false
    state clipboard: Bool = false
    layers {
        if c.open {
            stack(align: .center) {
                spacer()
                if let recording = c.recording {
                    ui.Card {
                        row(gap: .related, align: .center) {
                            ui.Icon(.circle_dot, tone: .danger, description: "Recording")
                            ui.Text(clock(recording.seconds), role: .label, numeric: true)
                            if recording.skipped > 0 {
                                ui.Badge("{recording.skipped} skipped", tone: .warning)
                            }
                            if c.replay > 0 {
                                ui.Text(
                                    "Keeping the last {c.replay} s",
                                    role: .caption,
                                    secondary: true,
                                )
                                ui.Button("Save the last half minute", icon: .download) {
                                    on press: session.save_replay(c)
                                }
                                ui.Button("Stop keeping", icon: .square, icon_only: true) {
                                    on press: session.stop_replay(c)
                                }
                            }
                            spacer()
                            if recording.paused {
                                ui.Button("Resume recording", icon: .play, role: .primary) {
                                    on press: session.resume_recording(c)
                                }
                            } else {
                                ui.Button("Pause recording", icon: .pause) {
                                    on press: session.pause_recording(c)
                                }
                            }
                            ui.Button("Stop recording", icon: .square, role: .primary) {
                                on press: session.stop_recording(c)
                            }
                        }
                    }
                } else if target == 1 and c.windows.len() > 0 {
                    ui.Card {
                        stack(gap: .tight) {
                            ui.Text("Take a window", role: .heading)
                            scroll {
                                if output == 1 {
                                    for window in c.windows {
                                        ui.ListRow(
                                            window.title,
                                            secondary: app_name(window),
                                            selected: window.id == picked
                                                or picked == "" and window.focused,
                                        ) {
                                            on activate: session.record(
                                                c,
                                                source: "window",
                                                window: window.id,
                                                audio: audio_word(sound, microphone),
                                                pointer: pointer,
                                            )
                                        }
                                    }
                                } else {
                                    for window in c.windows {
                                        ui.ListRow(
                                            window.title,
                                            secondary: app_name(window),
                                            selected: window.id == picked
                                                or picked == "" and window.focused,
                                        ) {
                                            on activate: session.screenshot(
                                                c,
                                                source: "window",
                                                window: window.id,
                                                pointer: pointer,
                                                destination: destination_word(clipboard),
                                            )
                                        }
                                    }
                                }
                            }
                            row(gap: .tight) {
                                spacer()
                                ui.Button("Cancel") {
                                    on press: session.dismiss(c)
                                }
                            }
                        }
                    }
                } else {
                    ui.Card {
                        stack(gap: .related) {
                            row(gap: .related, align: .center) {
                                ui.ToggleGroup(selected: .some(output), label: "What to capture") {
                                    ui.Segment("Screenshot", icon: .camera) {
                                        on press: set(output, 0)
                                    }
                                    ui.Segment("Recording", icon: .circle_dot) {
                                        on press: set(output, 1)
                                    }
                                    ui.Segment("Picture in picture", icon: .picture_in_picture_2) {
                                        on press: set(output, 2)
                                    }
                                }
                                ui.ToggleGroup(selected: .some(target), label: "What of") {
                                    ui.Segment("Selection", icon: .square_dashed) {
                                        on press: set(target, 0)
                                    }
                                    ui.Segment("Window", icon: .app_window) {
                                        on press: set(target, 1)
                                    }
                                    ui.Segment("Screen", icon: .monitor) {
                                        on press: set(target, 2)
                                    }
                                    ui.Segment("Strip", icon: .gallery_horizontal) {
                                        on press: set(target, 3)
                                    }
                                }
                                spacer()
                                if output == 1 {
                                    ui.Button(
                                        "Start recording",
                                        icon: .circle_dot,
                                        role: .primary,
                                    ) {
                                        on press: session.record(
                                            c,
                                            source: source_word(target),
                                            audio: audio_word(sound, microphone),
                                            pointer: pointer,
                                        )
                                    }
                                } else {
                                    ui.Button("Take screenshot", icon: .camera, role: .primary) {
                                        on press: session.screenshot(
                                            c,
                                            source: source_word(target),
                                            pointer: pointer,
                                            destination: destination_word(clipboard),
                                        )
                                    }
                                }
                                ui.Button("Options", icon: .sliders_horizontal, icon_only: true) {
                                    on press: set(options, not options)
                                }
                            }
                            if options {
                                row(gap: .related, align: .center, wrap: true) {
                                    ui.ToggleGroup(
                                        selected: .some(delay_index(delay)),
                                        caption: "Delay",
                                    ) {
                                        ui.Segment("None") {
                                            on press: set(delay, 0)
                                        }
                                        ui.Segment("3 s") {
                                            on press: set(delay, 3)
                                        }
                                        ui.Segment("5 s") {
                                            on press: set(delay, 5)
                                        }
                                        ui.Segment("10 s") {
                                            on press: set(delay, 10)
                                        }
                                    }
                                    ui.Checkbox("Show pointer", bind: pointer)
                                    if c.system_audio {
                                        ui.Checkbox("System sound", bind: sound)
                                    }
                                    if c.microphone {
                                        ui.Checkbox("Microphone", bind: microphone)
                                    }
                                    if output != 1 {
                                        ui.Checkbox("Also copy", bind: clipboard)
                                    }
                                    if output == 1 and c.replay == 0 {
                                        ui.Button("Keep the last half minute", icon: .history) {
                                            on press: session.keep_replay(
                                                c,
                                                audio: audio_word(sound, microphone),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let kept = c.kept {
            stack(align: .center) {
                spacer()
                ui.Card(title: "Screenshot") {
                    stack(gap: .related) {
                        ui.Text(
                            if kept.saved and kept.copied {
                                "Copied and saved"
                            } else if kept.copied { "Copied" } else { "Saved" },
                            role: .label,
                        )
                        ui.Text("{kept.width} × {kept.height}", role: .caption, secondary: true)
                        row(gap: .tight, wrap: true) {
                            ui.Button("Copy", icon: .copy) {
                                on press: session.copy_last(c)
                            }
                            ui.Button("Edit", icon: .pencil) {
                                on press: session.annotate(c)
                            }
                            ui.Button("Open", icon: .external_link) {
                                on press: session.open_last(c)
                            }
                            ui.Button("Show in Files", icon: .folder) {
                                on press: session.reveal_last(c)
                            }
                            ui.Button("Send…", icon: .send) {
                                on press: set(sending, true)
                            }
                            spacer()
                            ui.Button("Done") {
                                on press: set(sending, false).then(session.dismiss(c))
                            }
                        }
                        if sending {
                            stack(gap: .tight) {
                                ui.Button("Save to this workspace's files", icon: .folder) {
                                    on press: set(sending, false)
                                        .then(
                                            session.send(c, to: "workspace"),
                                        )
                                }
                                if c.devices.len() == 0 {
                                    ui.Text(
                                        "No other device is online",
                                        role: .caption,
                                        secondary: true,
                                    )
                                }
                                for device in c.devices {
                                    ui.Button("Send to {device.label}", icon: .send) {
                                        on press: set(sending, false)
                                            .then(
                                                session.send(c, to: "device:" + device.id),
                                            )
                                    }
                                }
                            }
                        }
                        if let sent = c.sent {
                            ui.Text(sent_words(sent), role: .caption)
                        }
                    }
                }
                spacer()
            }
        }
        if let finished = c.finished {
            stack(align: .center) {
                spacer()
                ui.Card(title: "Recording") {
                    stack(gap: .related) {
                        if finished.failure == "" {
                            ui.Text("Recording saved", role: .label)
                        } else if finished.whole {
                            ui.Text("Recording incomplete: {finished.failure}", role: .label)
                        } else {
                            ui.Text("Recording not saved: {finished.failure}", role: .label)
                        }
                        if finished.skipped > 0 {
                            ui.Text(
                                "{finished.skipped} frames were skipped: the file is that much shorter",
                                role: .caption,
                                secondary: true,
                            )
                        }
                        row(gap: .tight) {
                            if finished.whole {
                                ui.Button("Play", icon: .play, role: .primary) {
                                    on press: session.open_last(c)
                                }
                            }
                            ui.Button("Show in Files", icon: .folder) {
                                on press: session.reveal_last(c)
                            }
                            spacer()
                            ui.Button("Done") {
                                on press: session.dismiss(c)
                            }
                        }
                    }
                }
                spacer()
            }
        }
        if let failed = c.failed {
            stack(align: .center) {
                spacer()
                ui.Badge(failed_words(failed), tone: .danger)
            }
        }
    }
}

// ---------------------------------------------------------------- the words
/// The app a window is of, where it says one.
fn app_name(window: session.CapturesWindow) -> Option<Text> {
    if window.app == "" { .none } else { .some(window.app) }
}

/// What of the desktop a capture takes, as the verbs name it.
fn source_word(target: Int) -> Text {
    if target == 0 {
        "region"
    } else if target == 1 { "window" } else if target == 2 { "display" } else { "strip" }
}

/// What sound a capture takes, as the verbs name it.
fn audio_word(sound: Bool, microphone: Bool) -> Text {
    if sound and microphone {
        "system-and-microphone"
    } else if sound { "system" } else if microphone { "microphone" } else { "none" }
}

/// Where a screenshot goes, as the verbs name it.
fn destination_word(clipboard: Bool) -> Text {
    if clipboard { "both" } else { "file" }
}

/// How long a recording has run, in minutes and seconds.
fn clock(total: Int) -> Text {
    let seconds = total - total / 60 * 60
    if seconds < 10 { "{total / 60}:0{seconds}" } else { "{total / 60}:{seconds}" }
}

/// The delay's place in its choices.
fn delay_index(delay: Int) -> Int {
    if delay == 3 { 1 } else if delay == 5 { 2 } else if delay == 10 { 3 } else { 0 }
}

/// What became of the last send, in the person's words.
fn sent_words(sent: session.CapturesSent) -> Text {
    if sent.kind == "offered" {
        "Offered to {sent.device}; accept it there to save"
    } else if sent.kind == "saved" {
        "Saved to this workspace's files as {sent.name}"
    } else { refusal_words(sent) }
}

/// Why a screenshot went nowhere, in the person's words.
fn refusal_words(sent: session.CapturesSent) -> Text {
    if sent.refusal == "sync-off" {
        "Device sync is not running"
    } else if sent.refusal == "offline" {
        "That device is no longer online"
    } else if sent.refusal == "gone" {
        "The screenshot {sent.path} is gone"
    } else if sent.refusal == "not-kept" {
        "There is no screenshot to send"
    } else if sent.refusal == "no-folder" {
        "{sent.path} has no folder"
    } else if sent.refusal == "too-large" {
        "A Nearby send is smaller than this screenshot"
    } else if sent.refusal == "no-workspace" {
        "This session has no workspace open"
    } else if sent.refusal == "no-file-name" {
        "{sent.path} has no file name"
    } else if sent.refusal == "create-failed" {
        "Cannot create {sent.path}: {sent.reason}"
    } else if sent.refusal == "save-failed" {
        "Cannot save to this workspace's files: {sent.reason}"
    } else if sent.refusal == "too-many" {
        "Every name in {sent.path} is taken"
    } else {
        "The screenshot was not offered: {sent.reason}"
    }
}

/// Why a capture the person took did not come out, in the person's words. The
/// system's own error is never what the person reads.
fn failed_words(failed: session.CapturesFailed) -> Text {
    if failed.kind == "not-written" {
        "Couldn't save the screenshot: {write_cause(failed)}"
    } else if failed.kind == "not-opened" {
        "{failed.path} could not be opened: {failed.error}"
    } else if failed.kind == "recording-not-started" {
        "A recording was not started: {failed.why}"
    } else if failed.kind == "recording-stopped" {
        "The recording stopped: {failed.why}"
    } else if failed.kind == "replay-not-started" {
        "The last half minute could not be kept: {failed.why}"
    } else if failed.kind == "replay-stopped" {
        "The last half minute is not kept any more: {failed.why}"
    } else if failed.kind == "sound-lost" {
        "The recording carries no more sound: its source stopped"
    } else if failed.kind == "not-taken" {
        "A screenshot was not taken: {failed.why}"
    } else if failed.kind == "not-copied" {
        "A screenshot was saved, but not copied: {failed.why}"
    } else if failed.kind == "not-read" {
        "A screenshot was not copied: {failed.why}"
    } else if failed.kind == "not-marked" {
        "Couldn't open the screenshot for marking up: {failed.why}"
    } else {
        "A clip of what just happened was not saved: {failed.why}"
    }
}

/// Why a folder refused a screenshot, as what it means for the person.
fn write_cause(failed: session.CapturesFailed) -> Text {
    if failed.cause == "permission" {
        "Tilo can't write to {failed.folder}"
    } else if failed.cause == "no-room" {
        "there's no room left in {failed.folder}"
    } else if failed.cause == "read-only" {
        "{failed.folder} is read-only"
    } else if failed.cause == "folder" {
        "there's no folder at {failed.folder}"
    } else {
        "the system wouldn't let Tilo write to {failed.folder}"
    }
}
