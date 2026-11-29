/// This device's timing diagnostics: which of its apps it measures, with which flags, and the
/// launches it made lately with how long each took to draw its first frame. The daemon keeps
/// these, so the setting reaches every launch it starts, whichever launcher starts it.
view device_diagnostics_pane() {
    let d = device.diagnostics
    ui.Section("Launch timing") {
        if let problem = d.problem {
            ui.StatusLine(problem, status: .error)
        }
        ui.Text(
            "How long this device's apps take to draw their first frame. A measured app is told its flags in its environment, and the launches below say what it measured.",
            role: .caption,
            secondary: true,
        )
        setting("GPU stage timing", "Records the time each stage of the GPU's work takes.") {
            ui.Button(
                on_off(d.timing.all.gpu_stages),
                toggled: d.timing.all.gpu_stages,
                role: .plain,
            ) {
                on press: device.set_timing(
                    device.diagnostics,
                    gpu_stages: not d.timing.all.gpu_stages,
                    presentation: d.timing.all.presentation,
                )
            }
        }
        setting("Presentation timing", "Records what input and what drawing on screen cost.") {
            ui.Button(
                on_off(d.timing.all.presentation),
                toggled: d.timing.all.presentation,
                role: .plain,
            ) {
                on press: device.set_timing(
                    device.diagnostics,
                    gpu_stages: d.timing.all.gpu_stages,
                    presentation: not d.timing.all.presentation,
                )
            }
        }
    }
    if not d.timing.apps.is_empty() {
        ui.Section("Apps measured on their own") {
            for timed in d.timing.apps {
                ui.ListRow(
                    timed.app,
                    secondary: flags_word(timed.flags.gpu_stages, timed.flags.presentation),
                    icon: .app_window,
                )
            }
        }
    }
    ui.Section("Recent launches") {
        if d.launches.is_empty() {
            ui.EmptyState(
                "No app has started here lately",
                message: "Every app this device starts is listed here once it runs.",
                icon: .activity,
                inline: true,
            )
        } else {
            for launch in d.launches {
                ui.ListRow(
                    launch.app,
                    secondary: launch_words(launch),
                    meta: ago(d.now_ms - launch.started_ms),
                    icon: .app_window,
                )
            }
        }
    }
}

/// Whether a flag is on, in one word.
fn on_off(on: Bool) -> Text {
    return if on { "On" } else { "Off" }
}

/// What an app is measured with, in one line.
fn flags_word(gpu_stages: Bool, presentation: Bool) -> Text {
    if gpu_stages and presentation {
        return "GPU stages and presentation"
    } else if gpu_stages {
        return "GPU stages"
    } else if presentation {
        return "Presentation"
    }
    return "Not measured"
}

/// One launch in the history: how long its first frame took. When it started is the row's own
/// fact.
fn launch_words(launch: device.Launch) -> Text {
    if let first = launch.first_frame_ms {
        return "First frame in {first} ms"
    }
    return "No frame measured"
}

/// How long ago `ms` milliseconds were, as a person reads it.
fn ago(ms: Int) -> Text {
    if ms < 60000 {
        return "Just now"
    }
    let minutes = ms / 60000
    if minutes < 60 {
        return "{minutes} min ago"
    }
    let hours = minutes / 60
    if hours < 24 {
        return "{hours} h ago"
    }
    let days = hours / 24
    return "{days} d ago"
}
