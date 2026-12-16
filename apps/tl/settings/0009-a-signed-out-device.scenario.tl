scenario "a signed-out device" {
    stage(device.devices, device.Devices(signed_in: false))
    let s = root Settings
    s.pane = "devices"
}
