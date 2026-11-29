// What a device says of itself and does for the person, as one view two apps draw: a compact row
// where a list of the person's devices stands (Settings), a page where one device is opened on
// its own (Remote). It is a template, so its nodes are the caller's and it runs there; every fact
// it shows is read from the device's own record, and its one control is the record's action.
template view device_view(devices: Devices, key: Text, place: Text) {
    let found = devices.devices.find(d -> d.id == key)
    let one = devices.access.find(a -> a.id == key)
    if place == "page" {
        if found == .none {
            ui.EmptyState(
                "This device isn't one of yours",
                icon: .monitor_smartphone,
                message: "Add it from Settings, under Devices, or its access was removed there. A workspace's roles never reach a device.",
                error: true,
            )
        }
    }
    ui.PropertyList {
        // What the device is: the page's title already names it, so these stand on a page alone.
        if place == "page" {
            if let d = found {
                ui.Property("Name", d.label)
                ui.Property(
                    "Here now",
                    if d.local {
                        "This device"
                    } else if d.nearby {
                        "On your network"
                    } else if d.online {
                        "Over the internet"
                    } else {
                        "Away"
                    },
                )
                if not d.displays.is_empty() {
                    ui.Property("Screens", "{d.displays.len()}")
                }
            }
        }
        // What it does for the person, from the records that decide it.
        if let one = one {
            ui.Property(
                "Workspaces it keeps",
                if one.keeps.is_empty() { "None here" } else { one.keeps.join(", ") },
            )
            ui.Property(
                "Your shortcuts",
                if one.runs_work { "Runs them" } else { "Does not run them" },
            )
            ui.Property(
                "Your agents' turns",
                if one.offers_compute { "Takes them" } else { "Does not take them" },
            )
            ui.Property(
                "Offloaded work",
                if one.offers_compute and one.runs_work { "Takes it" } else { "Does not take it" },
            )
            ui.Property("Your work here", if one.runs_work { "Runs" } else { "Stopped" })
        }
    }
    if let one = one {
        ui.Button(
            if one.runs_work { "Stop my work here" } else { "Run my work here" },
            size: .small,
        ) {
            on press: run_work(devices, device: one.id, runs: not one.runs_work)
        }
    }
}
