// What a device does for the person, from the records that decide it: the workspaces it keeps,
// the work it runs, and the one control that stops it. It stands under the device's own row in a
// list and beside its name on a page, never in a list of its own.
template view device_work(devices: Devices, one: AccessKey) {
    ui.PropertyList {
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
        ui.Property(
            "Not on this device",
            if one.runs_work { "Your work runs here" } else { "Your work is stopped here" },
        )
    }
    ui.Button(
        if one.runs_work { "Stop my work here" } else { "Run my work here" },
        size: .small,
    ) {
        on press: run_work(devices, device: one.id, runs: not one.runs_work)
    }
}
