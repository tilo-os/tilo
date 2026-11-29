// What a device says of itself and does for the person, as one view two apps draw: a compact row
// where a list of the person's devices stands (Settings), a page where one device is opened on
// its own (Remote). It is a template, so its nodes are the caller's and it runs there; every fact
// it shows is read from the device's own record, and its one control is the record's action.
template view device_view(devices: Devices, key: Text, place: Text) {
    let found = devices.devices.find(d -> d.id == key)
    let one = devices.access.find(a -> a.id == key)
    if place == "page" {
        stack(gap: .related, fill) {
            if let d = found {
                ui.Section("This device") {
                    ui.PropertyList {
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
            } else {
                ui.EmptyState(
                    "This device isn't one of yours",
                    icon: .monitor_smartphone,
                    message: "Add it from Settings ▸ Devices, or its access was removed there. A workspace's roles never reach a device.",
                    error: true,
                )
            }
            if let one = one {
                device_work(devices, one)
            }
        }
    } else if let one = one {
        device_work(devices, one)
    }
}
