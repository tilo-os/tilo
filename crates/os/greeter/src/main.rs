// Thin binary entry point for the Tilo graphical greeter — all logic
// lives in the library (mirrors apps/file-explorer/src/main.rs).
//
// Modes:
//   * default — build a `GreeterApp`, hand it to `ui::App`, run the live
//     winit event loop. Launched at the greetd VT under `cage`:
//         cage -s -- /usr/libexec/tilo/tilo-greeter
//     The event-loop proxy is captured via `run_with_setup` so the
//     background auth worker can pump prompts/results back into the UI.
//   * `--boot --link-fd N --card-fd N [--input FD:PATH]...` — the sign-in
//     screen of the initramfs, started by tilo-boot-signin (see
//     `greeter::boot_screen`).
//   * `--shots <PATH> [--scenario <name>] [--direction split|poster]
//     [--displays WxH+WxH] [--input touch]` plus
//     the standard capture options (`--viewport`, `--text-scale`, `--theme`,
//     …, see `ui::launch::LaunchArgs`) — render one login-card state
//     into a PNG at `<PATH>` and exit. No window, no event loop. Headless
//     snapshot for CI / visual inspection (identical output to the live
//     binary). `--scenario` names one of `SCENARIOS` and defaults to `form`;
//     `--input touch` renders the card as a finger uses it.

use std::sync::{Arc, OnceLock};

use greeter::GreeterApp;
use greeter::greeter_app::AuthScenario;
use tilo_ui_base::InteractionEnvironment;
use ui::app::UserEvent;
use winit::event_loop::EventLoopProxy;

const DEFAULT_SHOTS_VIEWPORT: (u32, u32) = (1280, 800);

/// # Errors
///
/// Returns an error for a malformed command line or an unknown `--scenario`;
/// the live event-loop path does not return.
pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Settings this process's host installed none of are what the profile's session left
    // for processes outside it.
    settings_store::register_outside();
    tilo_startup_metrics::init();
    let _startup_metrics = tilo_startup_metrics::ScopedDumper;
    tilo_startup_metrics::mark("greeter-main-start");
    let _detached = tilo_process_services::wake::WakeScope::enter_detached();
    init_logging();

    if greeter::boot_screen::requested(std::env::args().skip(1)) {
        return greeter::boot_screen::run(std::env::args().skip(1));
    }

    let args = ui::launch::LaunchArgs::from_env(&["--direction", "--displays", "--input"])?;
    if let Some(out) = &args.shots {
        let scenario = match args.scenario.as_deref() {
            None => AuthScenario::Form,
            Some(name) => scenario_named(name)?,
        };
        let mut widget = GreeterApp::for_shot(scenario);
        match args.value("--direction") {
            Some("split") => widget.set_direction(greeter::greeter_app::Direction::Split),
            Some("poster") => widget.set_direction(greeter::greeter_app::Direction::Poster),
            _ => {}
        }
        if let Some((username, password)) = shot_credentials(scenario) {
            widget.seed_shot_username(username);
            widget.seed_shot_password(password);
        }
        tilo_ui_base::clock::freeze_for_capture();
        let mut viewport = args.viewport.unwrap_or(DEFAULT_SHOTS_VIEWPORT);
        if let Some(spec) = args.value("--displays") {
            let layout = shot_displays(spec)?;
            if let Some(extent) = layout.extent() {
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "display sizes parsed from u32 values"
                )]
                let size = (extent.width() as u32, extent.height() as u32);
                viewport = size;
            }
            widget = widget.with_displays(greeter::output_scale::Displays::fixed(layout));
        }
        let mut frame = ui::headless::Driver::new_with_theme(
            ui::State::new(),
            Box::new(widget),
            viewport,
            ui::launch::shot_theme(&args),
        );
        match args.value("--input") {
            Some("touch") => frame.set_interaction_environment(InteractionEnvironment::TOUCH),
            Some("pointer") | None => {}
            Some(other) => return Err(format!("unknown --input {other}: touch or pointer").into()),
        }
        frame.settle_for_capture(ui::launch::CAPTURE_SETTLE_BOUND);
        frame.render_png(out);
        println!("tilo-greeter: wrote shot to {}", out.display());
        return Ok(());
    }

    // Configure the kiosk outputs before winit observes the window's scale,
    // and keep them configured (hotplug) for as long as the greeter runs.
    // Session and sign-in use the same physical panel-DPI policy.
    let displays = greeter::output_scale::start();
    // Record, for the boot assessment, the first keyboard or touch screen
    // the kiosk gives this window.
    greeter::seat_input::start();

    let wake_scope = tilo_process_services::wake::WakeScope::new();
    let _wake_entry = wake_scope.enter();
    // Slot the event loop populates once it starts; the greeter reads it to
    // spawn the background auth worker.
    let proxy_slot: Arc<OnceLock<EventLoopProxy<UserEvent>>> = Arc::new(OnceLock::new());
    let console = console_control::ConsoleServer::new(greeter::greeter_app::CONSOLE_PROVIDER);
    // The device's sign-in comforts: a screen reader user hears this screen
    // from its first frame, on every boot.
    let socket = std::path::Path::new(greeter::handoff::DEFAULT_SOCKET);
    let comforts = greeter::comforts::load(socket);
    if let Some(language) = comforts.as_ref().and_then(|c| c.language.as_deref()) {
        greeter::i18n::CATALOG.set_locale(language);
    }
    let widget = GreeterApp::new()
        .with_proxy_slot(proxy_slot.clone())
        .with_console(console.clone())
        .with_displays(displays.clone())
        .with_sign_in_comforts(
            comforts.as_ref().is_some_and(|c| c.screen_reader),
            greeter::comforts::Changes::to(socket.to_owned()),
        )
        .with_keyboard_probe();
    let state = ui::State::new();
    let mut app = ui::App::from_scoped_parts(wake_scope, state, Box::new(widget))
        .without_native_document_chrome();
    // With none chosen, what the kiosk was started with stays.
    if let Some(comforts) = &comforts {
        app.set_text_scale(comforts.text_scale);
        app.set_high_contrast(comforts.high_contrast);
        app.apply_screen_reader_settings(&comforts.screen_reader_settings());
    }
    // The chord turns the reader over here as everywhere; the toggle on the
    // card follows it and the login screens keep it, not a settings file.
    let chord = proxy_slot.clone();
    app.on_screen_reader_chord(move |on| {
        if let Some(proxy) = chord.get() {
            let _ = proxy.send_event(UserEvent::External(greeter::comforts::chord_payload(on)));
        }
    });
    tilo_startup_metrics::mark("greeter-app-ready");
    // On a personal machine with one unambiguous interactive account, the
    // greeter hides the redundant username field and this lands on Passcode.
    // Zero/multiple candidates retain the two-field fallback and autofocus
    // lands on Username. Either way, typing can begin without a click.
    app.autofocus_first = true;
    // Preserve keyboard focus across the structural rebuilds triggered by
    // session, status, and Caps-Lock changes — without this the caret and
    // focus are dropped on every status update. Those rebuilds leave
    // `take_focus_reset` clear, so focus is *preserved* at the same
    // focusable ordinal; only an auth-phase transition raises it, because
    // that one enables/disables the inputs and so changes which widgets are
    // focusable at all.
    app.autofocus_on_structure_change = true;
    tilo_startup_metrics::mark("greeter-run-start");
    app.run_with_setup(move |proxy| {
        serve_console(&console, proxy.clone());
        wake_on_device_changes(&displays, &proxy);
        let _ = proxy_slot.set(proxy);
    });
    Ok(())
}

/// The greeter's log: whatever `RUST_LOG` asks for (errors only when it is unset, as the toolkit's
/// own `fmt::init` left it), and always the content-free record of each keystroke's way to the
/// frame that shows it (`tilo_ui_base::input_frame`). Its last one is in the console state, so a
/// check outside the guest asks the screen how long its own keystroke took instead of inferring it
/// from a capture loop as slow as the host.
fn init_logging() {
    // `fmt::init` read `RUST_LOG` and kept errors when it names nothing; adding the keystroke's
    // target to a filter that names something would have dropped that default, so it is kept here.
    let filter = tracing_subscriber::EnvFilter::builder()
        .with_default_directive(tracing_subscriber::filter::LevelFilter::ERROR.into())
        .parse_lossy(std::env::var("RUST_LOG").unwrap_or_default());
    let filter = match tilo_ui_base::input_frame::DIRECTIVE.parse() {
        Ok(directive) => filter.add_directive(directive),
        Err(_) => filter,
    };
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

/// Wake the screen when a display is plugged, removed or rescaled, and when
/// a keyboard comes or goes, which shows or hides the on-screen one.
fn wake_on_device_changes(
    displays: &greeter::output_scale::Displays,
    proxy: &EventLoopProxy<UserEvent>,
) {
    let outputs = proxy.clone();
    displays.set_wake(move || {
        let _ = outputs.send_event(UserEvent::External(
            greeter::output_scale::OUTPUTS_WAKE.to_owned(),
        ));
    });
    let keyboards = proxy.clone();
    greeter::keyboards::watch(
        std::path::Path::new(greeter::keyboards::DEV_INPUT),
        move || {
            let _ = keyboards.send_event(UserEvent::External(
                greeter::keyboards::KEYBOARDS_WAKE.to_owned(),
            ));
        },
    );
}

/// Start the console endpoints that exist here: the greeter user's private
/// runtime socket, and the virtio port only a hypervisor can attach.
fn serve_console(console: &console_control::ConsoleServer, proxy: EventLoopProxy<UserEvent>) {
    console.serve_discovered(Arc::new(move || {
        let _ = proxy.send_event(UserEvent::External(
            greeter::greeter_app::CONSOLE_WAKE.to_owned(),
        ));
    }));
}

/// `--displays 1472x920+1920x1080`: the kiosk's outputs left to right, in
/// logical pixels, the first a built-in panel. The shot's viewport becomes
/// their span, as the kiosk stretches the window over them.
fn shot_displays(spec: &str) -> Result<greeter::output_scale::Layout, String> {
    let mut displays = Vec::new();
    let mut x = 0.0;
    for (index, size) in spec.split('+').enumerate() {
        let (width, height) = size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .filter(|&(w, h)| w > 0 && h > 0)
            .ok_or_else(|| format!("--displays {spec:?}: expected WxH+WxH..."))?;
        let rect = vello::kurbo::Rect::new(x, 0.0, x + f64::from(width), f64::from(height));
        x = rect.x1;
        displays.push(greeter::output_scale::Display {
            rect,
            internal: index == 0,
        });
    }
    Ok(greeter::output_scale::Layout { displays })
}

/// Every `--scenario` name and the login-card state it captures.
const SCENARIOS: [(&str, AuthScenario); 23] = [
    ("form", AuthScenario::Form),
    ("error", AuthScenario::Error),
    ("authenticating", AuthScenario::Authenticating),
    ("fingerprint", AuthScenario::Fingerprint),
    ("caps", AuthScenario::CapsLock),
    ("hint", AuthScenario::Hint),
    ("starting", AuthScenario::Starting),
    ("longname", AuthScenario::LongName),
    ("personal", AuthScenario::Personal),
    ("personal-error", AuthScenario::PersonalError),
    (
        "personal-authenticating",
        AuthScenario::PersonalAuthenticating,
    ),
    ("personal-caps", AuthScenario::PersonalCapsLock),
    ("personal-hint", AuthScenario::PersonalHint),
    ("personal-starting", AuthScenario::PersonalStarting),
    (
        "personal-no-fingerprint",
        AuthScenario::PersonalNoFingerprint,
    ),
    ("personal-locked", AuthScenario::PersonalLocked),
    (
        "personal-session-failed",
        AuthScenario::PersonalSessionFailed,
    ),
    ("personal-service-down", AuthScenario::PersonalServiceDown),
    (
        "personal-passcode-expired",
        AuthScenario::PersonalPasscodeExpired,
    ),
    ("personal-sessions", AuthScenario::PersonalSessions),
    (
        "personal-repeated-error",
        AuthScenario::PersonalRepeatedError,
    ),
    ("accounts", AuthScenario::Accounts),
    ("personal-pin", AuthScenario::PersonalPin),
];

/// The login-card state a `--scenario` name captures; an unknown name's error
/// lists the known ones.
fn scenario_named(name: &str) -> Result<AuthScenario, String> {
    SCENARIOS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|&(_, scenario)| scenario)
        .ok_or_else(|| {
            let known: Vec<&str> = SCENARIOS.iter().map(|(known, _)| *known).collect();
            format!("unknown --scenario {name:?}; one of: {}", known.join(", "))
        })
}

/// Credentials to seed for a `--shots` render, as `(username, password)`,
/// or `None` to leave both fields empty.
///
/// Live runs always start empty; these exist only so each snapshot shows a
/// representative frame of the state it is named after.
fn shot_credentials(scenario: AuthScenario) -> Option<(&'static str, &'static str)> {
    match scenario {
        // The first frame anyone ever sees: both fields empty.
        AuthScenario::Form
        | AuthScenario::Personal
        | AuthScenario::PersonalNoFingerprint
        | AuthScenario::PersonalSessions
        | AuthScenario::Accounts => None,
        // Hint/error states deliberately show the missing passcode. Busy
        // states do too, for a more important reason: the live submit path
        // moves the passcode into a zeroizing worker value before entering
        // either busy phase, while fingerprint submission scrubs any typed
        // passcode outright. Keep visual evidence honest; it must never imply
        // that a secret remains in the disabled field after submission.
        AuthScenario::Hint
        | AuthScenario::Error
        | AuthScenario::PersonalHint
        | AuthScenario::PersonalError
        | AuthScenario::PersonalRepeatedError
        | AuthScenario::PersonalLocked
        | AuthScenario::PersonalSessionFailed
        | AuthScenario::PersonalServiceDown
        | AuthScenario::PersonalPasscodeExpired
        | AuthScenario::Authenticating
        | AuthScenario::Fingerprint
        | AuthScenario::Starting
        | AuthScenario::PersonalAuthenticating
        | AuthScenario::PersonalStarting => Some(("kai", "")),
        // Long enough to overrun the field, so the snapshot proves how it
        // degrades rather than leaving it to chance.
        AuthScenario::LongName => Some(("bartholomew.featherstonehaugh-worthington", "hunter2")),
        AuthScenario::PersonalPin => Some(("kai", "2580")),
        _ => Some(("kai", "hunter2")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn shot_scenarios_are_named_and_keep_no_passcode;

        phase personal_transient_scenarios_are_capturable;
        {
            for (name, expected) in [
                ("personal-error", AuthScenario::PersonalError),
                (
                    "personal-authenticating",
                    AuthScenario::PersonalAuthenticating,
                ),
                ("personal-caps", AuthScenario::PersonalCapsLock),
                ("personal-hint", AuthScenario::PersonalHint),
                ("personal-starting", AuthScenario::PersonalStarting),
            ] {
                assert_eq!(scenario_named(name), Ok(expected));
            }
        }

        phase busy_shots_do_not_retain_representative_passcodes;
        {
            for scenario in [
                AuthScenario::Authenticating,
                AuthScenario::Fingerprint,
                AuthScenario::Starting,
                AuthScenario::PersonalAuthenticating,
                AuthScenario::PersonalStarting,
            ] {
                assert_eq!(
                    shot_credentials(scenario).map(|(_, passcode)| passcode),
                    Some(""),
                    "{scenario:?} must mirror the live path after secret handoff"
                );
            }
        }
    }
}
