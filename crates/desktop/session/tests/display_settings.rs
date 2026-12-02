//! The person's settings reaching the compositor, and what the compositor reports reaching
//! Settings: their display settings applied and kept, a change that could darken a
//! screen waiting for their answer and being put back when it does not come, and the keyboard
//! typing in the input source they chose.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::time::Duration;

use settings_store::display_tools::{DisplayTool, TrustedDisplayTools};
use settings_store::hardware::{
    DisplayConfig, DisplaySet, DisplayTransaction, DisplayTransactionState, OutputConfig,
    OutputMode, OutputTransform,
};
use tilo_compositor::{InputEvent, OutputConfig as CompositorOutput, Screenshot};
use tilo_session::{Options, Session, SessionConfig};
use wayland_client::protocol::{wl_registry, wl_registry::WlRegistry};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols_wlr::output_management::v1::client::{
    zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1,
    zwlr_output_configuration_v1::{self, ZwlrOutputConfigurationV1},
    zwlr_output_head_v1::{self, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, EVT_HEAD_OPCODE, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};

const WIDTH: i32 = 1280;
const HEIGHT: i32 = 800;

/// What a key sends, evdev codes.
const KEY_TAB: u32 = 15;
const KEY_ENTER: u32 = 28;
const KEY_ESCAPE: u32 = 1;

/// A session with `count` displays side by side.
fn session(count: usize) -> Session {
    let outputs: Vec<CompositorOutput> = (1..=count)
        .map(|index| {
            CompositorOutput::new(format!("HEADLESS-{index}"), WIDTH, HEIGHT)
                .at(WIDTH * i32::try_from(index - 1).unwrap(), 0)
        })
        .collect();
    crate::common::headless_on(
        &outputs,
        Options {
            ..Options::default()
        },
    )
}

/// The monitors attached now, as Settings sees them, and the set they make.
fn attached(session: &mut Session) -> (Vec<String>, DisplaySet) {
    let snapshot = session
        .compositor()
        .display_snapshot()
        .cloned()
        .expect("the displays are published");
    let descriptors: Vec<_> = snapshot
        .outputs
        .iter()
        .map(|output| output.descriptor.clone())
        .collect();
    let connectors = descriptors
        .iter()
        .map(|descriptor| descriptor.connector.clone())
        .collect();
    (connectors, DisplaySet::of_descriptors(&descriptors))
}

/// Whether the display `connector` is on.
fn lit(session: &mut Session, connector: &str) -> bool {
    session
        .compositor()
        .outputs()
        .into_iter()
        .find(|output| output.name == connector)
        .is_none_or(|output| output.enabled)
}

/// The scale clients render on the display `connector` at; `None` when no display says.
fn scale(session: &mut Session, connector: &str) -> Option<f64> {
    session
        .compositor()
        .display_snapshot()
        .and_then(|snapshot| {
            snapshot
                .outputs
                .iter()
                .find(|output| output.descriptor.connector == connector)
                .map(|output| output.scale)
        })
}

/// Let the session run until `done` holds.
/// Counting steps would not do: the display tool answers on its own socket and thread, and a loaded
/// machine can take many steps' worth of time to get to it.
#[track_caller]
fn until(session: &mut Session, mut done: impl FnMut(&mut Session) -> bool) {
    let at = std::panic::Location::caller();
    crate::common::wait_for(session, format!("the condition at {at}"), |session| {
        done(session).then_some(())
    });
}

/// What the question about a display change says now, as the session publishes it to the shell.
#[derive(Debug)]
struct Asked {
    title: String,
    status: String,
    /// The answer that also stops asking about the tool, offered for a known tool only.
    trust: Option<String>,
    answering: bool,
}

/// The question on the person's displays now, if one stands.
fn asking(session: &Session) -> Option<Asked> {
    let question = session.read("desktop:display-confirm")?;
    let text = |field: &str| question[field].as_str().unwrap_or_default().to_owned();
    (question["open"] == true).then(|| Asked {
        title: text("title"),
        status: text("status"),
        trust: question["trust"].as_str().map(str::to_owned),
        answering: question["answering"] == true,
    })
}

/// How many displays the shell draws the question on: its Keep, on each of them.
fn shown_on(session: &Session) -> usize {
    session.shell_controls("Keep").len()
}

/// Press and release `keycode` on the session's keyboard.
fn tap(session: &mut Session, keycode: u32) {
    for pressed in [true, false] {
        session
            .compositor()
            .input(InputEvent::Key { keycode, pressed })
            .expect("the key");
        session.step(Duration::from_millis(1)).expect("step");
    }
}

/// A frame of `output` , once the session has drawn what it has.
fn shot(session: &mut Session, output: &str) -> Screenshot {
    session
        .compositor()
        .screenshot(output)
        .unwrap_or_else(|error| panic!("a frame of {output}: {error}"))
}

fn pixel(frame: &Screenshot, x: i32, y: i32) -> [u8; 4] {
    let x = u32::try_from(x).expect("on the display");
    let y = u32::try_from(y).expect("on the display");
    frame.pixel(x, y).expect("a pixel of the frame")
}

/// How many pixels `after` has that `before` does not, and the rectangle they make.
fn changed(before: &Screenshot, after: &Screenshot) -> (usize, (u32, u32, u32, u32)) {
    let mut count = 0;
    let mut bounds = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..after.height {
        for x in 0..after.width {
            if before.pixel(x, y) != after.pixel(x, y) {
                count += 1;
                bounds = (
                    bounds.0.min(x),
                    bounds.1.min(y),
                    bounds.2.max(x),
                    bounds.3.max(y),
                );
            }
        }
    }
    (count, bounds)
}

/// Stage a change through Settings that turns `right` off and keeps `left` where it is: the one
/// that could leave the person with a dark screen.
fn stage_turning_off(set: &DisplaySet, left: &str, right: &str) {
    let mut candidate = DisplayConfig::default();
    candidate.outputs.insert(
        left.to_owned(),
        OutputConfig {
            x: 0,
            y: 0,
            ..OutputConfig::default()
        },
    );
    candidate.outputs.insert(
        right.to_owned(),
        OutputConfig {
            enabled: false,
            ..OutputConfig::default()
        },
    );
    DisplayTransaction::request(set.clone(), candidate).expect("a change staged");
}

#[test]
fn a_scale_chosen_in_settings_reaches_the_displays_and_is_kept() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(1);
    let (connectors, set) = attached(&mut session);
    let connector = connectors[0].clone();

    let mut baseline = DisplayConfig::default();
    baseline
        .outputs
        .insert(connector.clone(), OutputConfig::default());
    baseline.save_for(&set).expect("the settings so far");

    let mut candidate = DisplayConfig::default();
    candidate.outputs.insert(
        connector.clone(),
        OutputConfig {
            scale: 1.5,
            ..OutputConfig::default()
        },
    );
    DisplayTransaction::request(set.clone(), candidate).expect("a change staged");

    until(&mut session, |session| {
        scale(session, &connector) == Some(1.5)
    });
    assert_eq!(
        DisplayTransaction::load().map(|transaction| transaction.state),
        Some(DisplayTransactionState::Confirmed),
        "a scale cannot darken a screen, so it stays at once"
    );
    assert!(
        (DisplayConfig::load_for(&set).outputs[&connector].scale - 1.5).abs() < f64::EPSILON,
        "the choice outlasts this session"
    );
}

#[test]
fn a_change_that_could_dark_a_screen_waits_and_is_put_back() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(2);
    let (connectors, set) = attached(&mut session);
    let (left, right) = (connectors[0].clone(), connectors[1].clone());

    let mut candidate = DisplayConfig::default();
    candidate.outputs.insert(
        left.clone(),
        OutputConfig {
            x: 0,
            y: 0,
            ..OutputConfig::default()
        },
    );
    candidate.outputs.insert(
        right.clone(),
        OutputConfig {
            enabled: false,
            ..OutputConfig::default()
        },
    );
    DisplayTransaction::request(set, candidate).expect("a change staged");

    until(&mut session, |session| !lit(session, &right));
    let mut transaction = DisplayTransaction::load().expect("the change is staged");
    assert_eq!(
        transaction.state,
        DisplayTransactionState::AwaitingConfirmation,
        "turning a display off waits for the person"
    );
    let deadline = transaction
        .deadline_unix_ms
        .expect("a deadline to answer by");
    assert!(
        deadline.abs_diff(unix_now_ms()) <= DisplayTransaction::CONFIRM_TIMEOUT_MS,
        "the answer has fifteen seconds"
    );

    // The person does not answer; the deadline passes.
    transaction.deadline_unix_ms = Some(unix_now_ms());
    transaction.save().expect("the deadline moved");
    until(&mut session, |session| lit(session, &right));
    assert_eq!(
        DisplayTransaction::load().map(|transaction| transaction.state),
        Some(DisplayTransactionState::Reverted),
        "the previous settings are back"
    );
    assert!(
        lit(&mut session, &left),
        "the screen in use never went dark"
    );
}

#[test]
fn a_countdown_tick_keeps_the_keyboard_where_the_person_tabbed() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let _clock = tilo_test_env::held_wall_clock();
    let mut session = session(2);
    attached(&mut session);
    let mine = DisplayTool::new(
        std::env::current_exe()
            .expect("the test binary")
            .to_string_lossy(),
    );
    let mut tool = Tool::connect(&mut session);
    tool.until_heads(&mut session);

    // The clock the question and its countdown are read on is the test's, so the countdown ticks
    // when this test says it does and not when the machine gets to the next second.
    let start = tilo_clock::now();
    let asked = tilo_clock::testing::with_monotonic_time(start, || {
        tool.rescale(&mut session, "HEADLESS-1", 2.0);
        until(&mut session, |session| {
            asking(session).is_some() && shown_on(session) == 2
        });
        // The question opens on Keep; the person tabs on to the answer after it: keep, and stop
        // asking about this tool.
        tap(&mut session, KEY_TAB);
        asking(&session).expect("the question stands").status
    });
    tilo_clock::testing::with_monotonic_time(start + Duration::from_secs(1), || {
        // A second goes by while the person is still choosing: the sheet is drawn again under their
        // hands.
        until(&mut session, |session| {
            asking(session).is_some_and(|question| question.status != asked)
        });
        // The answer they tabbed to is still theirs: Enter gives it.
        tap(&mut session, KEY_ENTER);
        until(&mut session, |session| asking(session).is_none());
    });
    assert!(
        TrustedDisplayTools::load().contains(&mine),
        "the answer the person tabbed to is the one Enter gives"
    );
}

#[test]
fn a_change_that_could_dark_a_screen_asks_and_keep_leaves_it() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(2);
    let (connectors, set) = attached(&mut session);
    let (left, right) = (connectors[0].clone(), connectors[1].clone());
    stage_turning_off(&set, &left, &right);

    // The change applies, and the person is asked about it on the display that is still on, with
    // the time they have left.
    until(&mut session, |session| {
        asking(session).is_some() && shown_on(session) == 1
    });
    let asked = asking(&session).expect("the question stands");
    assert_eq!(
        asked.title, "Keep these display settings?",
        "Settings made the change"
    );
    assert_eq!(asked.trust, None, "no tool to stop asking about");
    assert!(!asked.answering);
    assert!(
        asked.status.starts_with("Reverting in "),
        "the countdown shows: {:?}",
        asked.status
    );
    assert!(!lit(&mut session, &right), "the change applied first");
    assert!(lit(&mut session, &left));

    // Keep leaves the layout as it is.
    tap(&mut session, KEY_ENTER);
    until(&mut session, |session| {
        asking(session).is_none()
            && DisplayTransaction::load().map(|transaction| transaction.state)
                == Some(DisplayTransactionState::Confirmed)
    });
    assert!(!lit(&mut session, &right), "keeping keeps the layout");
    assert!(lit(&mut session, &left));
}

#[test]
fn escape_puts_the_previous_layout_back_at_once() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(2);
    let (connectors, set) = attached(&mut session);
    let (left, right) = (connectors[0].clone(), connectors[1].clone());
    stage_turning_off(&set, &left, &right);

    until(&mut session, |session| {
        asking(session).is_some() && shown_on(session) == 1
    });
    assert!(!lit(&mut session, &right), "the change applied first");

    // Escape is Revert, without waiting for the countdown.
    tap(&mut session, KEY_ESCAPE);
    until(&mut session, |session| {
        asking(session).is_none() && lit(session, &right)
    });
    assert_eq!(
        DisplayTransaction::load().map(|transaction| transaction.state),
        Some(DisplayTransactionState::Reverted),
        "the previous layout is back"
    );
}

#[test]
fn walking_away_puts_the_previous_layout_back_and_takes_the_question_down() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(2);
    let (connectors, set) = attached(&mut session);
    let (left, right) = (connectors[0].clone(), connectors[1].clone());
    stage_turning_off(&set, &left, &right);

    until(&mut session, |session| asking(session).is_some());
    assert!(!lit(&mut session, &right), "the change applied first");
    // The card asks to keep the settings and counts down to putting them back.
    let asked = asking(&session).expect("the question stands");
    assert_eq!(asked.title, "Keep these display settings?");
    assert!(
        asked.status.starts_with("Reverting in "),
        "the countdown shows: {:?}",
        asked.status
    );

    // The person does not answer; the deadline passes.
    let mut transaction = DisplayTransaction::load().expect("the change waits");
    transaction.deadline_unix_ms = Some(unix_now_ms());
    transaction.save().expect("the deadline moved");
    until(&mut session, |session| {
        asking(session).is_none() && lit(session, &right)
    });
    assert_eq!(
        DisplayTransaction::load().map(|transaction| transaction.state),
        Some(DisplayTransactionState::Reverted),
        "the previous layout is back"
    );
    assert!(
        lit(&mut session, &left),
        "the screen in use never went dark"
    );
}

#[test]
fn a_tools_risky_change_asks_on_every_display_and_keeping_it_for_good_is_remembered() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    // The card is what changed between the pictures this test compares: the bar's own minute
    // turning over is not.
    let _clock = tilo_test_env::held_wall_clock();
    let mut session = session(2);
    attached(&mut session);
    let mine = DisplayTool::new(
        std::env::current_exe()
            .expect("the test binary")
            .to_string_lossy(),
    );
    let mut tool = Tool::connect(&mut session);
    tool.until_heads(&mut session);

    let before_right = shot(&mut session, "HEADLESS-2");
    // The question waits for the person and not for the machine: the clock
    // the change's wait is counted on is held from the change to the answer,
    // so drawing the pictures this test checks cannot run it out.
    let (card_left, card_right) =
        tilo_clock::testing::with_monotonic_time(tilo_clock::now(), || {
            // A scale the display in use never showed: risky, so it is asked about.
            tool.rescale(&mut session, "HEADLESS-1", 2.0);

            until(&mut session, |session| {
                asking(session).is_some() && shown_on(session) == 2
            });
            let asked = asking(&session).expect("the question stands");
            assert!(
                asked.title.contains(mine.name()),
                "the question names the tool that made the change: {}",
                asked.title
            );
            assert!(
                asked.trust.is_some_and(|trust| trust.contains(mine.name())),
                "a known tool can be trusted from now on"
            );
            assert!(lit(&mut session, "HEADLESS-1") && lit(&mut session, "HEADLESS-2"));
            assert!(
                (scale(&mut session, "HEADLESS-1").expect("the display") - 2.0).abs()
                    < f64::EPSILON
            );

            // The card stands on the display the change did not touch, and on the one it did.
            let card_left = shot(&mut session, "HEADLESS-1");
            let card_right = shot(&mut session, "HEADLESS-2");

            // Keep and stop asking about this tool: the question opens on Keep, and this answer is
            // the next in the keyboard's order.
            tap(&mut session, KEY_TAB);
            tap(&mut session, KEY_ENTER);
            until(&mut session, |session| asking(session).is_none());
            for _ in 0..5 {
                session.step(Duration::from_millis(2)).expect("step");
            }
            assert!(asking(&session).is_none(), "the question stays down");
            (card_left, card_right)
        });

    // The card is centred on the display the change did not touch: what the person would miss is
    // drawn in the middle of every display.
    let (_, (x0, y0, x1, y1)) = changed(&before_right, &card_right);
    assert!(x1 > x0 && y1 > y0, "nothing was drawn on it");
    let middle = (
        i64::midpoint(i64::from(x0), i64::from(x1)) - i64::from(WIDTH / 2),
        i64::midpoint(i64::from(y0), i64::from(y1)) - i64::from(HEIGHT / 2),
    );
    assert!(
        middle.0.abs() < 40 && middle.1.abs() < 40,
        "the card sits at the middle of the display: {x0} {y0} {x1} {y1}"
    );

    // Answering took the card down on every display: each one's middle shows the desktop again.
    let (centre_x, centre_y) = (WIDTH / 2, HEIGHT / 2);
    for (name, card) in [("HEADLESS-1", &card_left), ("HEADLESS-2", &card_right)] {
        assert_ne!(
            pixel(card, centre_x, centre_y),
            pixel(&shot(&mut session, name), centre_x, centre_y),
            "the card stood in the middle of {name}"
        );
    }
    assert!(
        TrustedDisplayTools::load().contains(&mine),
        "the tool is trusted from now on"
    );
    assert!(
        (scale(&mut session, "HEADLESS-1").expect("the display") - 2.0).abs() < f64::EPSILON,
        "the change is kept"
    );
    assert!(lit(&mut session, "HEADLESS-1") && lit(&mut session, "HEADLESS-2"));
}

/// A display tool on the privileged display socket, speaking `wlr-output-management` to the
/// session's compositor.
struct Tool {
    connection: Connection,
    queue: EventQueue<ToolState>,
    state: ToolState,
}

/// What the tool has heard.
#[derive(Default)]
struct ToolState {
    manager: Option<ZwlrOutputManagerV1>,
    heads: Vec<ToolHead>,
    serial: Option<u32>,
    /// Whether the last configuration applied.
    outcome: Option<bool>,
}

#[derive(Default, Debug)]
struct ToolHead {
    object: Option<ZwlrOutputHeadV1>,
    name: String,
    scale: f64,
}

impl Tool {
    fn connect(session: &mut Session) -> Self {
        let socket = session
            .compositor()
            .connect_trusted_client()
            .expect("a client socket");
        let connection = Connection::from_socket(socket).expect("connection");
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        Self {
            connection,
            queue,
            state: ToolState::default(),
        }
    }

    fn exchange(&mut self) {
        self.connection.flush().expect("flush");
        if let Some(guard) = self.connection.prepare_read() {
            let _ = guard.read();
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .expect("client dispatch");
        self.connection.flush().expect("flush");
    }

    /// Let the tool and the session talk until `done` holds, for as long as a loaded machine takes:
    /// the answer comes over the tool's own socket.
    #[track_caller]
    fn pump(&mut self, session: &mut Session, mut done: impl FnMut(&ToolState) -> bool) {
        let deadline = tilo_test_env::hang_deadline();
        loop {
            self.exchange();
            session.step(Duration::from_millis(2)).expect("step");
            self.exchange();
            if done(&self.state) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "condition not reached"
            );
        }
    }

    fn until_heads(&mut self, session: &mut Session) {
        self.pump(session, |state| {
            state.serial.is_some() && state.heads.len() == 2
        });
    }

    /// Give the display `name` the scale `scale` , as a layout tool does.
    #[track_caller]
    fn rescale(&mut self, session: &mut Session, name: &str, scale: f64) {
        let head = self
            .state
            .heads
            .iter()
            .find(|head| head.name == name)
            .and_then(|head| head.object.clone())
            .expect("head");
        let handle = self.queue.handle();
        let manager = self.state.manager.clone().expect("manager");
        self.state.outcome = None;
        let configuration =
            manager.create_configuration(self.state.serial.expect("serial"), &handle, ());
        configuration
            .enable_head(&head, &handle, ())
            .set_scale(scale);
        configuration.apply();
        self.pump(session, |state| state.outcome.is_some());
        assert_eq!(self.state.outcome, Some(true), "the compositor takes it");
    }
}

impl Dispatch<WlRegistry, ()> for ToolState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _connection: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
            && interface == "zwlr_output_manager_v1"
        {
            state.manager = Some(registry.bind(name, 4, handle, ()));
        }
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for ToolState {
    fn event(
        state: &mut Self,
        _manager: &ZwlrOutputManagerV1,
        event: zwlr_output_manager_v1::Event,
        (): &(),
        _connection: &Connection,
        _handle: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_manager_v1::Event::Head { head } => state.heads.push(ToolHead {
                object: Some(head),
                ..ToolHead::default()
            }),
            zwlr_output_manager_v1::Event::Done { serial } => state.serial = Some(serial),
            _ => {}
        }
    }

    event_created_child!(ToolState, ZwlrOutputManagerV1, [
        EVT_HEAD_OPCODE => (ZwlrOutputHeadV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputHeadV1, ()> for ToolState {
    fn event(
        state: &mut Self,
        object: &ZwlrOutputHeadV1,
        event: zwlr_output_head_v1::Event,
        (): &(),
        _connection: &Connection,
        _handle: &QueueHandle<Self>,
    ) {
        let Some(head) = state
            .heads
            .iter_mut()
            .find(|head| head.object.as_ref() == Some(object))
        else {
            return;
        };
        match event {
            zwlr_output_head_v1::Event::Name { name } => head.name = name,
            zwlr_output_head_v1::Event::Scale { scale } => head.scale = scale,
            _ => {}
        }
    }

    event_created_child!(ToolState, ZwlrOutputHeadV1, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ZwlrOutputModeV1, ()),
    ]);
}

impl Dispatch<ZwlrOutputModeV1, ()> for ToolState {
    fn event(
        _state: &mut Self,
        _mode: &ZwlrOutputModeV1,
        _event: zwlr_output_mode_v1::Event,
        (): &(),
        _connection: &Connection,
        _handle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputConfigurationV1, ()> for ToolState {
    fn event(
        state: &mut Self,
        _configuration: &ZwlrOutputConfigurationV1,
        event: zwlr_output_configuration_v1::Event,
        (): &(),
        _connection: &Connection,
        _handle: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_configuration_v1::Event::Succeeded => state.outcome = Some(true),
            zwlr_output_configuration_v1::Event::Failed
            | zwlr_output_configuration_v1::Event::Cancelled => state.outcome = Some(false),
            _ => {}
        }
    }
}

delegate_noop!(ToolState: ignore ZwlrOutputConfigurationHeadV1);

#[test]
fn the_mode_scale_and_rotation_chosen_in_settings_are_back_after_a_restart() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut first = session(1);
    let (connectors, set) = attached(&mut first);
    let connector = connectors[0].clone();
    let chosen_mode = OutputMode {
        width: 800,
        height: 600,
        refresh_mhz: 75_000,
    };
    let mut chosen = DisplayConfig::default();
    chosen.outputs.insert(
        connector.clone(),
        OutputConfig {
            scale: 1.25,
            transform: OutputTransform::Rotate90,
            mode: Some(chosen_mode),
            ..OutputConfig::default()
        },
    );
    chosen.save_for(&set).expect("the settings are kept");
    drop(first);

    // The next session starts from nothing and reads the same choices.
    let mut restarted = session(1);
    until(&mut restarted, |session| {
        scale(session, &connector) == Some(1.25)
    });
    let shown = restarted
        .compositor()
        .display_snapshot()
        .and_then(|snapshot| {
            snapshot
                .outputs
                .iter()
                .find(|output| output.descriptor.connector == connector)
                .map(|output| output.current_mode)
        })
        .expect("the display is published");
    assert_eq!(shown, chosen_mode, "the mode and refresh rate hold");
    let rect = restarted
        .compositor()
        .outputs()
        .into_iter()
        .find(|output| output.name == connector)
        .and_then(|output| output.rect)
        .expect("the display is on");
    assert_eq!(
        (rect.2, rect.3),
        (480, 640),
        "800x600 at 1.25 turned on its side is 480x640: {rect:?}"
    );
}

#[test]
fn the_keyboard_types_in_the_next_input_source_and_keeps_the_choice() {
    let _home = tilo_test_env::TestHome::new().unwrap();
    let _settled = tilo_ui_base::motion::testing::settled();
    // The sources are chosen on a device whose session is not running, as `tilo` chooses them
    // there: kept for the session that follows, which types in the source the person chose.
    let input =
        settings_store::placement::address(settings_store::hardware::INPUT_SECTION, None, "").id;
    settings_store::outside::set_on_this_device(
        &input,
        &settings_store::workspace::verb("keyboard_layout"),
        &serde_json::json!("us"),
    )
    .expect("the person's chosen source is kept");
    settings_store::outside::set_on_this_device(
        &input,
        &settings_store::workspace::verb("keyboard_layouts"),
        &serde_json::json!(["us", "de"]),
    )
    .expect("the person's sources are kept");
    let mut session = crate::common::headless_on(
        &[CompositorOutput::new("HEADLESS-1", WIDTH, HEIGHT)],
        Options {
            config: SessionConfig::load(),
            ..Options::default()
        },
    );
    assert_eq!(
        session.active_input_source(),
        "us",
        "the person types in the source they chose: {:?}",
        session.input_sources()
    );
    assert_eq!(
        session.compositor().keyboard_layout().as_deref(),
        Some("English (US)")
    );

    session
        .invoke("session:input", "next-source", &serde_json::Map::new())
        .expect("the session publishes the source switch");
    until(&mut session, |session| {
        session.active_input_source() == "de"
    });
    assert_eq!(
        session.compositor().keyboard_layout().as_deref(),
        Some("German"),
        "the state types in German now"
    );
    assert_eq!(
        settings_store::load_section(settings_store::hardware::INPUT_SECTION)
            .get("keyboard_layout")
            .cloned(),
        Some(serde_json::Value::String("de".into())),
        "the choice survives the session"
    );
}

/// An account made with outputs before any session held the device's settings: the account's own
/// session lays the recorded outputs out the first time it holds them, keeps them without
/// asking anybody (the create that recorded them asked on the person's behalf), and a layout
/// remembered for the monitors attached is never overwritten by them.
#[test]
fn an_account_made_with_outputs_is_laid_out_by_its_first_session() {
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_ACCOUNT_OUTPUTS", "[[1280,800,1.0]]");
    let mut session = session(1);
    let remembered = crate::common::wait_for(&mut session, "the account's layout", |session| {
        let (_, set) = attached(session);
        let remembered = DisplayConfig::load_for(&set);
        (!remembered.outputs.is_empty()).then_some(remembered)
    });
    let (connector, output) = remembered.outputs.iter().next().expect("one monitor");
    assert_eq!(
        output.mode.map(|mode| (mode.width, mode.height)),
        Some((WIDTH as u32, HEIGHT as u32)),
        "the account's size on {connector}"
    );
    assert!(output.primary, "the first monitor is primary");
    assert!((output.scale - 1.0).abs() < f64::EPSILON);
}

/// Milliseconds since the Unix epoch.
fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}
