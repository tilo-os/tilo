/// The phone's shell, signed out: the page asks for the ticket another device printed.
scenario "the phone, signed out" {
    stage(device.devices, device.Devices(signed_in: false))
}
