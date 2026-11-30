/// A display change waiting for the person: keep it, put the previous layout back, or keep it and
/// stop asking about the tool that made it.
scenario "a display change to keep" {
    stage(
        device.display_confirm,
        device.DisplayConfirm(
            open: true,
            title: "Keep this display layout?",
            status: "Putting the previous layout back in 14 seconds",
            description: "The tool gnome-randr changed the screens. Keep the change, or the previous layout comes back.",
            keep: "Keep",
            revert: "Put it back",
            trust: .some("Keep it and stop asking about gnome-randr"),
        ),
    )
}
