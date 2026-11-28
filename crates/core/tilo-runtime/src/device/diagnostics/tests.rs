//! This device's timing diagnostics: the setting its person changes, and the flags its
//! launches are measured with.

use super::*;

/// A setting kept at a file of its own under a temporary directory.
fn served() -> (tempfile::TempDir, Served) {
    let home = tempfile::tempdir().expect("a temporary directory");
    let served = Served::at(Some(home.path().join(FILE)));
    (home, served)
}

tilo_test_env::scenario! {
    fn the_timing_setting_is_the_devices_and_its_launches_read_it;

    phase a_setting_is_written_where_the_device_keeps_it_and_read_back;
    {
        let (home, mut served) = served();
        assert!(!served.reading().configured, "a new device measures nothing");
        assert_eq!(served.flags_for("so.tilo.notes"), Flags::default());

        served
            .apply(
                "set-timing",
                &serde_json::from_value(serde_json::json!({
                    "gpu_stages": true,
                    "presentation": true,
                }))
                .expect("an object"),
            )
            .expect("every app is measured");
        let reading = served.reading();
        assert!(reading.configured);
        assert_eq!(
            reading.timing.all,
            Flags {
                gpu_stages: true,
                presentation: true
            }
        );
        assert_eq!(served.flags_for("so.tilo.notes"), reading.timing.all);

        // One app measured with flags of its own, and the rest still measured as all are.
        served
            .apply(
                "set-timing",
                &serde_json::from_value(serde_json::json!({
                    "app": "so.tilo.notes",
                    "gpu_stages": false,
                    "presentation": true,
                }))
                .expect("an object"),
            )
            .expect("the app is measured");
        let notes = Flags {
            gpu_stages: false,
            presentation: true,
        };
        assert_eq!(served.flags_for("so.tilo.notes"), notes);
        assert_eq!(
            served.flags_for("so.tilo.mail"),
            Flags {
                gpu_stages: true,
                presentation: true
            },
            "an app the person did not name is measured as every app is"
        );

        // What the device keeps reads back: the setting survives its process.
        let kept = home.path().join(FILE);
        let reread = Served::at(Some(kept));
        assert_eq!(reread.flags_for("so.tilo.notes"), notes);
        assert_eq!(reread.reading().timing, served.reading().timing);
    }

    phase an_unknown_flag_or_no_setting_is_refused_and_the_setting_stays;
    {
        let (_home, mut served) = served();
        let refused = served.apply(
            "set-timing",
            &serde_json::from_value(serde_json::json!({ "gpu_stages": "yes" }))
                .expect("an object"),
        );
        assert!(refused.is_err(), "a flag is a yes or no, not a word");
        assert!(!served.reading().configured, "a refused action changes nothing");
    }
}

/// The environment a measured launch is given: each flag set when it applies, and removed
/// when it does not, so the daemon's own environment never reaches the app.
#[test]
fn a_launch_is_given_the_flags_that_apply_and_no_others() {
    let env = |flags: Flags| {
        let names: Vec<(&'static str, Option<String>)> = vec![
            (GPU_STAGES_ENV, flags.gpu_stages.then(|| "1".to_owned())),
            (PRESENTATION_ENV, flags.presentation.then(|| "1".to_owned())),
        ];
        names
    };
    assert_eq!(
        env(Flags {
            gpu_stages: true,
            presentation: false
        }),
        vec![
            (GPU_STAGES_ENV, Some("1".to_owned())),
            (PRESENTATION_ENV, None)
        ]
    );
    assert!(
        env(Flags::default())
            .iter()
            .all(|(_, value)| value.is_none())
    );
}

/// A measured launch is named in its environment, and the first frame its process says of it
/// lands in the history as the time from its start.
#[test]
fn a_measured_launch_is_named_and_its_first_frame_lands_in_the_history() {
    keep(Served::at(None));
    kept()
        .lock()
        .expect("the setting")
        .apply(
            "set-timing",
            &serde_json::from_value(
                serde_json::json!({ "gpu_stages": false, "presentation": true }),
            )
            .expect("an object"),
        )
        .expect("every app is measured");
    let env = begun("so.tilo.notes", "studio");
    assert_eq!(env[0], (GPU_STAGES_ENV, None), "gpu stages are off");
    assert_eq!(
        env[1],
        (PRESENTATION_ENV, Some("1".to_owned())),
        "presentation timing is on"
    );
    let launch_id = env[2].1.clone().expect("a measured launch is named");
    assert!(heard(&format!(
        "app=so.tilo.notes INFO launch_id={launch_id} application first frame presented"
    )));
    let listed = reading()
        .launches
        .into_iter()
        .find(|launch| launch.launch_id.as_deref() == Some(launch_id.as_str()))
        .expect("the launch is in the history");
    assert_eq!(
        (listed.app.as_str(), listed.workspace.as_str()),
        ("so.tilo.notes", "studio")
    );
    assert!(listed.first_frame_ms.is_some(), "{listed:?}");
    assert!(listed.flags.presentation && !listed.flags.gpu_stages);
    assert!(
        !heard("launch_id=nobody application first frame presented"),
        "a launch this device did not make is not its history's"
    );
}
