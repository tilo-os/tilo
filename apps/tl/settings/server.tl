/// This device as a server: the work it takes from your other devices, what it keeps free so
/// the people at it never wait, and the services it offers. The daemon keeps these, so every
/// window and every device reads the same settings.
view device_server_pane() {
    let s = device.server
    ui.Section("This device as a server") {
        if let problem = s.problem {
            ui.StatusLine(problem, status: .error)
        }
        ui.Text(
            "What this device takes and offers to your other devices. A device without a server configuration writes one when you change something here.",
            role: .caption,
            secondary: true,
        )
        ui.ToggleGroup(selected: work_index(s.work.from), label: "Whose work this device takes") {
            ui.Segment("Nobody") {
                on press: device.set_work(device.server, "nobody")
            }
            ui.Segment("My devices") {
                on press: device.set_work(device.server, "own-devices")
            }
            ui.Segment("Anyone whose workspace it holds") {
                on press: device.set_work(device.server, "anyone")
            }
        }
        ui.Text(
            "Anyone's work includes the shortcuts other members saved in the workspaces it holds.",
            role: .caption,
            secondary: true,
        )
        for workspace in s.waits_for_admin_in {
            ui.StatusLine("Waiting for an admin of {workspace} to allow this.", status: .warning)
        }
        row(gap: .related, align: .center, wrap: true) {
            ui.Button(
                if s.work.when.charging_only {
                    "Taking work only while charging"
                } else { "Taking work while on the battery" },
                icon: .battery_charging,
                toggled: s.work.when.charging_only,
            ) {
                on press: device.set_work_while_charging(
                    device.server,
                    not s.work.when.charging_only,
                )
            }
        }
    }
    ui.Section("Kept free for the people at this device") {
        ui.ListRow("Processors") {
            trailing: {
                ui.Slider(
                    value: s.work.when.free_cpu_percent.to_float() / 100.0,
                    label: "Processors kept free",
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                    shows_value: true,
                ) {
                    on change(v): set_processors_room(v)
                }
            }
        }
        ui.ListRow("Memory") {
            trailing: {
                ui.Slider(
                    value: s.work.when.free_memory_percent.to_float() / 100.0,
                    label: "Memory kept free",
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                    shows_value: true,
                ) {
                    on change(v): set_memory_room(v)
                }
            }
        }
        setting(
            "Keep a process ready to open apps",
            "An app starts without waiting for its process to start and enter its sandbox",
        ) {
            ui.Button(
                if device.spares.keeping { "On" } else { "Off" },
                toggled: device.spares.keeping,
            ) {
                on press: device.keep(device.spares, on: not device.spares.keeping)
            }
        }
        ui.Text(
            "This device then keeps one spare process for each workspace, and the memory it holds until an app opens.",
            role: .caption,
            secondary: true,
        )
    }
    ui.Section("Services this device offers") {
        service_row(
            s.services.app_serving,
            "Serve apps",
            "Run the workspace's apps for devices that cannot",
            "app_serving",
        )
    }
    let web = s.web
    ui.Section("The web page it serves") {
        if let domain = web.domain {
            ui.PropertyList {
                ui.Property("Domain name", domain)
            }
        } else {
            ui.StatusLine(
                "Browsers outside your workspace will warn that this server's certificate is not trusted.",
                status: .warning,
            )
        }
    }
}

/// One service of this device, with what offering it means and the control that offers or
/// withdraws it.
view service_row(offered: Bool, title: Text, about: Text, service: Text) {
    setting(title, about) {
        ui.Button(if offered { "Offered" } else { "Not offered" }, toggled: offered, role: .plain) {
            on press: device.set_service(device.server, service, not offered)
        }
    }
}

/// Where the person's choice stands in the work chooser: nobody, their devices, or anyone.
fn work_index(from: device.WorkFrom) -> Int {
    if from == .own-devices { 1 } else if from == .anyone { 2 } else { 0 }
}

/// The processors this device keeps free for the people at it: the slider's share of them,
/// kept as a whole per cent.
action set_processors_room(share: Float) (label: "Keep processors free") {
    device.set_work_room(device.server, "processors", (share * 100.0).round())
}

/// The memory this device keeps free for the people at it: the slider's share of it, kept as a
/// whole per cent.
action set_memory_room(share: Float) (label: "Keep memory free") {
    device.set_work_room(device.server, "memory", (share * 100.0).round())
}
