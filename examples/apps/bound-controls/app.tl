app so.tilo.example.bound-controls "Bound Controls" (icon: .settings, category: .utility)

// Bound controls: every standard control, bound to a field.
//
// A control written with `bind:` shows the value the resource holds in that field and changes it
// there with each value the person commits. It keeps no state of its own, so it follows changes
// made anywhere else (another member, an agent, an undo) with no code to notice them, and it is
// disabled for someone who may only read.
//
// A field whose value has rules names the action that sets it with `settles:`. Every write of it
// from outside the app's own code then runs that action: the control's, an agent's field edit and
// a script's alike. So the rules live in one place, and each change is that action's, with its
// requirements, permission, history and undo.

/// The regions a profile can choose. A region is a case, not text: a value that is no case is
/// refused before anything is written.
enum Region {
    /// Europe/Berlin
    berlin
    /// America/New_York
    new_york
    /// Asia/Tokyo
    tokyo
}

/// One field per kind of control.
type Preferences (label: "Preferences") {
    /// The name people read: collaborative text, so typing at once merges.
    name: Text (label: "Display name")
    /// Whether updates come.
    updates: Bool (label: "Receive updates") = true
    /// How often, in minutes, from 1 to 120.
    refresh_minutes: Float (label: "Refresh interval") = 15.0
    /// How loud, from 0 to 1.
    volume: Float = 0.5
    /// Where the profile is: written whole, last writer wins.
    region: Region = .berlin
}

root Preferences

default view preferences for Preferences

/// Sets how often the profile refreshes, in minutes.
action set_refresh(p: Preferences, refresh_minutes: Float) (
    label: "Set the refresh interval",
    settles: p.refresh_minutes,
) {
    require refresh_minutes >= 1.0 and refresh_minutes <= 120.0 "the refresh interval is 1 to 120 minutes"
    p.refresh_minutes = refresh_minutes
}

/// Sets how loud the profile is, from 0 to 1.
action set_volume(p: Preferences, volume: Float) (label: "Set the volume", settles: p.volume) {
    require volume >= 0.0 and volume <= 1.0 "the volume is between 0 and 1"
    p.volume = volume
}

/// Restores every preference to its default: the one thing a field edit cannot say.
action reset(p: Preferences) (icon: .refresh, label: "Restore defaults", did: "restored the defaults") {
    p.name = ""
    p.updates = true
    p.refresh_minutes = 15.0
    p.volume = 0.5
    p.region = .berlin
}

/// The preferences, one control for each field. Each control names the field it shows with
/// `bind:`; nothing here copies a value or listens for a change.
view preferences(p: Preferences) {
    std.page(p) {
        ui.ControlRow(label: "Display name") {
            ui.TextInput(bind: p.name, placeholder: "Type your name", fill: 1.0) as name_input
        }
        ui.Checkbox(bind: p.updates, label: "Receive updates") as updates_checkbox
        ui.ControlRow(label: "Refresh interval") {
            ui.NumberInput(bind: p.refresh_minutes, min: 1.0, max: 120.0, step: 5.0, suffix: "min") as refresh_input
        }
        ui.ControlRow(label: "Volume") {
            ui.Slider(bind: p.volume, label: "Volume", min: 0.0, max: 1.0) as volume_slider
        }
        ui.ControlRow(label: "Region") {
            ui.EnumField(bind: p.region, label: "Region") as region_select
        }
        button(label: "Restore defaults", on: reset(p)) as reset_button
    }
}
