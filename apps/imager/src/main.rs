//! The installer's binary entry point. All logic lives in the library.

// Explorer, the Start menu and the setup program all launch the same GUI.
#![cfg_attr(
    all(windows, feature = "host-media-writer"),
    windows_subsystem = "windows"
)]

fn main() {
    // Settings this process's host installed none of are what the profile's session left
    // for processes outside it.
    settings_store::register_outside();
    imager::run();
}
