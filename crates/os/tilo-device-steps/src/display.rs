//! `tilo-device-step display-apply`: give a headful account's monitors the modes and scales
//! `--outputs` asked for, the way the Settings app does. It runs as the account's
//! user, reads the monitors the account's compositor published, stages the layout as a
//! display transaction in the user's settings, waits for the compositor to apply it
//! and confirms it. Nothing here talks to the compositor directly, so the display
//! path is the production one.

use std::time::{Duration, Instant};

use settings_store::display_mode::attached_set;
use settings_store::hardware::{
    DisplayConfig, DisplayHardwareSnapshot, DisplayOutputSnapshot, DisplayTransaction,
    DisplayTransactionState, OutputTransform, logical_extent,
};
use tilo_device_protocol::OutputSpec;
use tilo_device_protocol::display::format_outputs;

/// The layout for `outputs` on `specs`: the n-th connector, in connector order as vkms numbers
/// them, gets the n-th spec; they sit left to right, top-aligned, edge to edge in logical pixels,
/// the first one primary ([`settings_store::hardware::plan_layout`], which the session lays an
/// account's recorded outputs out with too).
pub fn plan(
    outputs: &[DisplayOutputSnapshot],
    specs: &[OutputSpec],
) -> Result<DisplayConfig, String> {
    let sizes: Vec<(u32, u32, f64)> = specs
        .iter()
        .map(|spec| (spec.width, spec.height, spec.scale))
        .collect();
    settings_store::hardware::plan_layout(outputs, &sizes)
}

/// The combined logical desktop `specs` make when laid out by [`plan`]. An absolute pointer spans
/// exactly this, so `tilo-vm input move X Y` lands on desktop pixel X, Y.
pub fn desktop_extent(specs: &[OutputSpec]) -> (u32, u32) {
    specs.iter().fold((0, 0), |(width, height), spec| {
        let (w, h) = logical_extent(
            (spec.width, spec.height),
            spec.scale,
            OutputTransform::Normal,
        );
        (width.saturating_add(w), height.max(h))
    })
}

/// Stage, wait for and confirm the layout for `specs`, as the account's user with its `HOME` and
/// `XDG_RUNTIME_DIR`.
pub fn apply(specs: &[OutputSpec], timeout: Duration) -> Result<String, String> {
    // A change is staged as a section of the device whose session holds the settings, and that
    // session names its device in the settings it leaves as it starts. An account made a moment
    // ago has no such session yet: its own session lays the outputs it was made with out the
    // first time it holds the device's settings, from the record the create writes beside them.
    // Nothing is waited for here; running the create again once the session holds the settings
    // applies the layout from this side, and ends with the compositor's answer.
    if settings_store::installed_source().is_none() && settings_store::outside::device().is_none() {
        return Ok(format!(
            "outputs {} recorded for the account's first session",
            format_outputs(specs)
        ));
    }
    let started = Instant::now();
    let left = || timeout.saturating_sub(started.elapsed());
    let snapshot = wait_for(left(), || {
        DisplayHardwareSnapshot::load().filter(|s| s.outputs.len() >= specs.len())
    })
    .ok_or_else(|| {
        let seen = DisplayHardwareSnapshot::load().map_or_else(
            || "no display-state.json from a running compositor".to_owned(),
            |s| format!("{} output(s)", s.outputs.len()),
        );
        format!(
            "the compositor did not publish {} outputs within {}s ({seen})",
            specs.len(),
            timeout.as_secs()
        )
    })?;
    let candidate = plan(&snapshot.outputs, specs)?;
    let set = attached_set(&snapshot.outputs);
    let staged = DisplayTransaction::request(set, candidate)
        .map_err(|e| format!("could not stage the display change: {e}"))?;
    let mut transaction = wait_for(left(), || {
        DisplayTransaction::load().filter(|t| {
            t.id == staged.id
                && matches!(
                    t.state,
                    DisplayTransactionState::AwaitingConfirmation
                        | DisplayTransactionState::Confirmed
                        | DisplayTransactionState::Rejected
                        | DisplayTransactionState::Reverted
                )
        })
    })
    .ok_or("the compositor did not pick up the display change")?;
    // A change that cannot darken a screen (a scale alone, or the layout the monitors already have)
    // is kept at once, with nothing to confirm.
    if transaction.state == DisplayTransactionState::Confirmed {
        return Ok(format!("outputs set to {}", format_outputs(specs)));
    }
    if transaction.state != DisplayTransactionState::AwaitingConfirmation {
        return Err(format!(
            "the compositor rejected the layout: {}",
            transaction.message.as_deref().unwrap_or("no reason given")
        ));
    }
    transaction
        .request_confirmation()
        .map_err(|e| format!("could not confirm the display change: {e}"))?;
    wait_for(left(), || {
        DisplayTransaction::load()
            .filter(|t| t.id == staged.id && t.state == DisplayTransactionState::Confirmed)
    })
    .ok_or("the compositor did not confirm the display change")?;
    Ok(format!("outputs set to {}", format_outputs(specs)))
}

fn wait_for<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    let started = Instant::now();
    loop {
        if let Some(value) = probe() {
            return Some(value);
        }
        if started.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use settings_store::hardware::{OutputDescriptor, OutputMode};
    use tilo_device_protocol::display::parse_outputs;

    use super::*;

    fn mode(width: u32, height: u32, refresh_mhz: u32) -> OutputMode {
        OutputMode {
            width,
            height,
            refresh_mhz,
        }
    }

    fn vkms_output(label: &str) -> DisplayOutputSnapshot {
        let modes = vec![
            mode(1024, 768, 60_004),
            mode(2560, 1600, 59_972),
            mode(2560, 1600, 59_987),
            mode(1920, 1080, 60_000),
            mode(800, 600, 60_317),
        ];
        DisplayOutputSnapshot {
            descriptor: OutputDescriptor {
                connector: label.into(),
                connector_label: label.into(),
                modes,
                hdr: false,
                vrr: false,
                color_profiles: vec![],
                monitor: None,
            },
            current_mode: mode(1024, 768, 60_004),
            scale: 1.0,
            builtin: false,
            sink_hdr: false,
            hdr_unavailable_reason: None,
            sink_vrr: false,
            vrr_unavailable_reason: None,
            unavailable_reason: None,
            color_profile_labels: BTreeMap::new(),
        }
    }

    #[test]
    fn a_change_the_compositor_keeps_at_once_is_applied() {
        let _home = tilo_test_env::TestHome::new().unwrap();
        // The session's settings, which the step stages its change in and the compositor
        // answers in.
        settings_store::install_source(Some(std::sync::Arc::new(
            settings_store::HostDocument::new(serde_json::Map::new(), |_| Ok(())),
        )));
        let (publisher_pid, publisher_start_ticks) =
            settings_store::hardware::publisher_identity().unwrap();
        DisplayHardwareSnapshot {
            publisher_pid,
            publisher_start_ticks,
            outputs: vec![vkms_output("Virtual-1")],
            ..DisplayHardwareSnapshot::default()
        }
        .save()
        .unwrap();
        // The compositor's answer to the mode it already shows: kept, with
        // nothing to confirm.
        let compositor = std::thread::spawn(|| {
            let mut transaction = tilo_test_env::wait_for("the staged display change", || {
                DisplayTransaction::load().filter(|t| t.state == DisplayTransactionState::Requested)
            });
            transaction.state = DisplayTransactionState::Confirmed;
            transaction.save().unwrap();
        });
        let applied = apply(
            &parse_outputs("1024x768").unwrap(),
            tilo_test_env::hang_bound(),
        );
        compositor.join().unwrap();
        assert_eq!(applied, Ok("outputs set to 1024x768@1".to_owned()));
    }

    /// An account made a moment ago has no session that has left this device's settings: its
    /// create records the outputs it was made with and returns, and its own session lays them out
    /// when it first holds them. Nothing is staged or waited for from here.
    #[test]
    fn an_account_before_its_first_session_has_its_outputs_recorded() {
        let home = tempfile::tempdir().unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("HOME", home.path())
            .set("XDG_CONFIG_HOME", home.path().join("config"))
            .set("XDG_RUNTIME_DIR", home.path().join("run"));
        settings_store::install_source(None);
        let recorded = apply(
            &parse_outputs("1280x800@1").unwrap(),
            Duration::from_millis(1),
        );
        assert_eq!(
            recorded,
            Ok("outputs 1280x800@1 recorded for the account's first session".to_owned())
        );
    }
}
