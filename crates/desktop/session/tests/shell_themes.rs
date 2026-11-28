//! Acceptance step 9: switching the theme changes how the tilolang shell looks,
//! not its layout.
//!
//! The headless session's whole screen is the tilolang shell, with the seeded
//! notes and mail apps published and a note and the inbox placed on the canvas.
//! The theme changes the way Settings and Quick Settings change it: the person's
//! appearance section's own published setters (`set-mode`) on the settings
//! service the session hosts — never a theme poked straight into a host.
//!
//! Across the five looks, on both sides (Tilo dark, Paper light, Moss dark, Dusk
//! light and Mono dark), the test holds three things:
//!
//! 1. **The layout does not change.** Every node the shell lays out for assistive
//!    technology — its kind, its name, its order, and its rectangle — is the same
//!    in every theme, with one exception a theme role legitimately makes:
//!    `type.weights` sets the weight body text, labels and headings are drawn in,
//!    and a heavier weight measures a wider text run, so what follows it in a
//!    packed row starts a pixel or two further along. The shipped looks all keep
//!    the stock weights, so every rectangle is the same in every one of them.
//! 2. **The look does change.** The frames the compositor draws differ between
//!    every pair of themes.
//! 3. **Nothing is drawn while idle.** Once a switch settles, the shell's views
//!    run no more and the toolkit draws no frame.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::{OutputConfig, Screenshot};
use tilo_session::{Options, Session};
use tilo_ui_base::theme::PresetDesign;

use crate::common::{MAIL, NOTES};

const PERSON: &str = "Pat";
/// The person's appearance section, as the settings service publishes it: the resource whose
/// setters the theme is chosen through, and whose stored fields say what it holds.
const APPEARANCE: &str = "settings/appearance";

/// A node the shell lays out for assistive technology: what it is, what it says,
/// and where it stands, logical `(x0, y0, x1, y1)`.
#[derive(Clone, Debug, PartialEq)]
struct Node {
    role: String,
    label: Option<String>,
    bounds: Option<[f64; 4]>,
}

impl Node {
    /// The node, as the toolkit's accessibility tree is walked for it: every window's nodes in the
    /// order the exporter lists them.
    fn floor(&self) -> [f64; 4] {
        self.bounds.unwrap_or([0.0; 4])
    }
}

/// The theme a switch asks for, and how the appearance section names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Theme {
    /// The name the test prints it by.
    name: &'static str,
    /// The preset id `appearance.dark_theme` / `appearance.light_theme` holds.
    id: &'static str,
    /// The mode its palette is on (`appearance.mode`).
    light: bool,
}

impl Theme {
    const ALL: [Self; 5] = [
        Self {
            name: "Tilo dark",
            id: "tilo-dark",
            light: false,
        },
        Self {
            name: "Paper light",
            id: "paper-light",
            light: true,
        },
        Self {
            name: "Moss dark",
            id: "moss-dark",
            light: false,
        },
        Self {
            name: "Dusk light",
            id: "dusk-light",
            light: true,
        },
        Self {
            name: "Mono dark",
            id: "mono-dark",
            light: false,
        },
    ];

    /// Whether this theme's `type` role draws text at another weight than the stock one (the design
    /// language's 400 / 500 / 600), so its text runs measure a pixel wider or narrower.
    fn moves_type_metrics(self) -> bool {
        tilo_ui_base::theme::Preset::find(self.id)
            .expect("a shipped preset")
            .document()
            .type_
            .weights
            != tilo_ui_base::theme::ThemeWeights::STOCK
    }
}

/// The session the test runs in: the tilolang shell as the whole screen, the seeded notes, tasks,
/// chat and mail apps published, and the person's settings service beside them, which publishes the
/// appearance section the theme is chosen through.
fn session() -> Session {
    let mut services = crate::common::seeded_apps();
    services.push(Box::new(settings_sections::service::SettingsService::new()));
    crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        services,
        ..Options::default()
    })
}

/// Run `frames` frames of the session.
fn step(session: &mut Session, frames: usize) {
    for _ in 0..frames {
        session.step(Duration::from_millis(1)).expect("step");
    }
}

/// Run frames until `done` holds; `false` when it never did.
fn reached(session: &mut Session, mut done: impl FnMut(&Session) -> bool) -> bool {
    crate::common::reached(session, |session| done(session))
}

/// Set the field `field` of the appearance section to `value` through the field's own published
/// setter: what Settings' Appearance page and Quick Settings' Dark mode tile run, and what an
/// agent or a script runs.
fn set_field(session: &mut Session, field: &str, value: &Value) {
    let arguments: Map<String, Value> = json!({ "value": value })
        .as_object()
        .expect("an object")
        .clone();
    session
        .invoke(
            APPEARANCE,
            &settings_store::workspace::verb(field),
            &arguments,
        )
        .unwrap_or_else(|error| panic!("set {field}: {error:?}"));
}

/// How the session publishes the appearance section's field `field` .
fn published(session: &Session, field: &str) -> Value {
    session
        .read(APPEARANCE)
        .unwrap_or_else(|| panic!("the session publishes the appearance section"))
        .get(field)
        .cloned()
        .unwrap_or(Value::Null)
}

/// Choose `theme` the way a person does: the theme of its mode, then that mode.
fn choose_theme(session: &mut Session, theme: Theme) {
    let key = if theme.light {
        "light_theme"
    } else {
        "dark_theme"
    };
    set_field(session, key, &json!(theme.id));
    set_field(
        session,
        "mode",
        &json!(if theme.light { "light" } else { "dark" }),
    );
    // The section is what the shell reads its theme from; the shell has drawn the choice when the
    // session publishes it.
    assert!(
        reached(session, |session| {
            published(session, key) == json!(theme.id)
                && published(session, "mode") == json!(if theme.light { "light" } else { "dark" })
        }),
        "the appearance section holds {}: {:?}",
        theme.name,
        session.read(APPEARANCE)
    );
}

/// The resource of the type `ty` whose label is `label` , from `resources` .
fn find(resources: &[tilo_actions::ResourceSpec], ty: &str, label: &str) -> Option<String> {
    resources.iter().find_map(|resource| {
        if resource.kind == ty && resource.label == label {
            Some(resource.id.as_str().to_owned())
        } else {
            find(&resource.children, ty, label)
        }
    })
}

/// Place `resource` on the canvas of the workspace in front, at `(x, y)` and `width` by `height` ,
/// through the layout's published `place` : what an agent does when it puts something on the
/// canvas for the person.
fn place(session: &mut Session, resource: &str, x: i32, y: i32, width: i32, height: i32) {
    let (workspace, row, strip, place) = {
        let tree = session.handle().read(Clone::clone);
        let workspace = tree.active_workspace().expect("a workspace is in front");
        (
            workspace.id().to_string(),
            workspace.strips.first().expect("a row").id.0,
            session.handle().mint_id(),
            session.handle().mint_id(),
        )
    };
    let arguments: Map<String, Value> = json!({
        "workspace": workspace,
        "row": row,
        "strip": strip,
        "place": place,
        "resource": resource,
        "x": x,
        "y": y,
        "width": width,
        "height": height,
    })
    .as_object()
    .expect("an object")
    .clone();
    session
        .invoke("shell:layout", "place", &arguments)
        .unwrap_or_else(|error| panic!("place {resource}: {error:?}"));
}

/// The whole laid-out tree, in place: every window's node, as assistive technology reads it from
/// the session's own export.
fn laid_out(session: &Session) -> Vec<Node> {
    let mut out = Vec::new();
    for (_, _, tree) in session.a11y_windows() {
        for (_, node) in tree.nodes {
            out.push(Node {
                role: format!("{:?}", node.role()),
                label: node.label().map(str::to_owned),
                bounds: node
                    .bounds()
                    .map(|rect| [rect.x0, rect.y0, rect.x1, rect.y1]),
            });
        }
    }
    out
}

/// The frame the compositor draws for the whole output.
fn frame(session: &mut Session) -> Screenshot {
    session
        .compositor()
        .screenshot("HEADLESS-1")
        .expect("the session draws its display")
}

/// How many of `a` 's and `b` 's pixels differ.
fn differing_pixels(a: &Screenshot, b: &Screenshot) -> usize {
    assert_eq!(
        (a.width, a.height),
        (b.width, b.height),
        "both frames are of one display"
    );
    a.rgba
        .chunks_exact(4)
        .zip(b.rgba.chunks_exact(4))
        .filter(|(left, right)| left != right)
        .count()
}

/// The names the tree says, in order: what the shell shows, without a theme's hand in it.
fn names(nodes: &[Node]) -> Vec<(String, &str)> {
    nodes
        .iter()
        .map(|node| (node.role.clone(), node.label.as_deref().unwrap_or("")))
        .collect()
}

/// The shell at rest with a note and the inbox on the canvas: the seeded apps published, both
/// places drawing their app, and the shell's views settled.
fn own_session() -> Session {
    let mut session = session();
    step(&mut session, 200);

    // A note and the inbox on the canvas, at two places of their own, so the shell's own views and
    // two apps' views all stand on what is compared.
    let resources = session.resources();
    let note = find(&resources, "tl.so.tilo.notes.Note", "Groceries").expect("a seeded note");
    let inbox = find(&resources, "tl.so.tilo.mail.Mailbox", "Inbox").expect("the seeded inbox");
    place(&mut session, &note, 80, 60, 480, 360);
    place(&mut session, &inbox, 700, 60, 480, 360);
    // Notes and Mail are made with Discussion, whose record they keep their comments in, so the
    // shell loads it beside them: what the two places show is what is asked here, not how many.
    assert!(
        reached(&mut session, |session| {
            let apps = session.shell_apps();
            apps.iter().any(|app| app == NOTES) && apps.iter().any(|app| app == MAIL)
        }),
        "both places show their app: {:?}",
        session.shell_apps()
    );
    assert!(
        reached(&mut session, |session| {
            session.shell_says("Groceries") && session.shell_says("Inbox")
        }),
        "both places stand on the canvas: {:?}",
        session.accessible_labels()
    );
    session
}

/// Choose `theme` , wait for the switch to settle, and read what the shell lays out and draws; then
/// prove the shell runs no view and draws no frame while it stays at rest.
fn settle_into(session: &mut Session, theme: Theme) -> (Vec<Node>, Screenshot) {
    choose_theme(session, theme);
    // The switch is a change of the theme every part is drawn in; once it has settled the shell is
    // at rest.
    step(session, 300);

    let tree = laid_out(session);
    assert!(
        tree.len() > 40,
        "{}: the shell lays out its whole screen: {} nodes",
        theme.name,
        tree.len()
    );
    let shot = frame(session);

    // Nothing is drawn while idle: two windows of frames each draw no frame and run no view.
    for window in 0..2 {
        let before = session.shell_work().expect("the shell runs");
        step(session, 200);
        let after = session.shell_work().expect("the shell runs");
        assert_eq!(
            (after.turns, after.drawn),
            (before.turns, before.drawn),
            "{}: idle window {window} runs the shell's views and draws no frame",
            theme.name
        );
    }
    (tree, shot)
}

/// The layout does not change: `theme` 's tree is `default` 's node for node — the same kinds in
/// the same order, the same names, the same heights, and the same boxes — except where a theme's
/// own `type` role moves a text run's width. A run set in a heavier weight measures wider; in a
/// packed row, what stands after it starts a pixel further along and keeps the row's own gaps.
/// Nothing else moves: a box a view lays out (a place, a strip, a panel, a heading's block) stands
/// exactly where the default theme stands it.
fn assert_same_layout(default: &[Node], theme: Theme, tree: &[Node]) {
    assert_eq!(
        names(tree),
        names(default),
        "{}: the shell lays out the same nodes, kinds and names as Default",
        theme.name
    );
    assert_eq!(
        tree.len(),
        default.len(),
        "{}: as many nodes as Default",
        theme.name
    );
    let mut moved = 0;
    for (index, (default, themed)) in default.iter().zip(tree).enumerate() {
        let [dx0, dy0, dx1, dy1] = default.floor();
        let [x0, y0, x1, y1] = themed.floor();
        // The vertical never moves: a text weight changes how wide a run measures, not its leading,
        // its row or its line.
        assert_eq!(
            (y0, y1),
            (dy0, dy1),
            "{}: node {index} ({:?}) keeps Default's line and height",
            theme.name,
            default.label
        );
        if (x0, x1) == (dx0, dx1) {
            continue;
        }
        // This node moved across. Only a theme whose `type` role moves text weights may move
        // anything at all.
        assert!(
            theme.moves_type_metrics(),
            "{}: node {index} ({:?}) stands at ({x0}, {x1}) where Default stands it at \
             ({dx0}, {dx1}); only a theme whose type role moves text weights may move a run, \
             and this theme's type role is the stock one",
            theme.name,
            default.label
        );
        moved += 1;
        // A run set in another weight measures a pixel or two wider or narrower at this text size:
        // never a step a view asked for.
        let own_delta = ((x1 - x0) - (dx1 - dx0)).abs();
        assert!(
            own_delta <= 3.0,
            "{}: node {index} ({:?}) measures {} where Default measures {}: a text weight \
             moves a run by a pixel or two, not by {own_delta}",
            theme.name,
            default.label,
            x1 - x0,
            dx1 - dx0
        );
        // A run pushed out by one before it in a packed row starts further along by what that one
        // took — a pixel or two a run, never a gap or a margin the view lays out.
        assert!(
            (-0.01..=6.0).contains(&(x0 - dx0)),
            "{}: node {index} ({:?}) starts {} px from Default's {dx0}",
            theme.name,
            default.label,
            x0 - dx0
        );
    }
    // Nothing but a theme's type role moves anything: a theme whose type role is the stock one lays
    // out Default's rectangles exactly.
    if theme.moves_type_metrics() {
        println!(
            "{}: {} nodes, {moved} moved across by its type role's weights, all heights and \
             boxes held",
            theme.name,
            tree.len()
        );
    } else {
        assert!(
            tree.iter()
                .zip(default)
                .all(|(themed, default)| themed.bounds == default.bounds),
            "{}: the shell lays out Default's rectangles exactly",
            theme.name
        );
        println!(
            "{}: {} nodes, the same rectangles as Default",
            theme.name,
            tree.len()
        );
    }
}

/// The look does change: every pair of themes draws a different frame.
fn assert_different_frames(frames: &[(Theme, Screenshot)]) {
    for (index, (theme, shot)) in frames.iter().enumerate() {
        for (other, theirs) in &frames[index + 1..] {
            let differing = differing_pixels(shot, theirs);
            assert!(
                differing > 1000,
                "{} and {} draw different frames; {differing} pixels differ",
                theme.name,
                other.name
            );
            println!(
                "{} vs {}: {differing} of {} pixels differ",
                theme.name,
                other.name,
                shot.rgba.len() / 4
            );
        }
    }
}

/// Acceptance step 9: switching the theme changes how the tilolang shell looks,
/// not its layout.
#[test]
fn switching_the_theme_changes_how_the_shell_looks_not_its_layout() {
    // This test's own home, beside the run's app store the session's apps come from.
    let _home = tilo_test_env::TestHome::new().expect("a home of its own");
    let _settled = tilo_ui_base::motion::testing::settled();
    // The bar draws the time, and a minute turning over is a change, not idle work: the test holds
    // the clock at the minute it runs in, as a capture does, so what it watches at rest is the
    // shell and nothing else.
    let at = ui::time::wall()
        .checked_sub(Duration::from_secs(
            u64::try_from(
                tilo_ui_base::clock::local_now()
                    .timestamp()
                    .as_second()
                    .rem_euclid(60),
            )
            .expect("a second of the minute"),
        ))
        .expect("the minute the test runs in");
    ui::time::testing::with_wall(at, || {
        let mut session = own_session();
        let read: Vec<(Theme, Vec<Node>, Screenshot)> = Theme::ALL
            .into_iter()
            .map(|theme| {
                let (tree, shot) = settle_into(&mut session, theme);
                (theme, tree, shot)
            })
            .collect();
        let (_, default, _) = &read[0];
        for (theme, tree, _) in &read[1..] {
            assert_same_layout(default, *theme, tree);
        }
        let frames: Vec<(Theme, Screenshot)> = read
            .into_iter()
            .map(|(theme, _, shot)| (theme, shot))
            .collect();
        assert_different_frames(&frames);
    });
}

/// The window in front wears the focus ring: the shell's layout names the window the session has in
/// front — the one the keyboard goes to — and its frames draw that one in the accent, following the
/// keyboard wherever it goes. A press on another window's bar asks the session to bring it forward,
/// so the press, a key and an agent's `session.focus` move the one keyboard.
#[test]
fn the_shells_window_in_front_is_the_sessions() {
    let _home = tilo_test_env::TestHome::new().expect("a home of its own");
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    crate::common::show_preset(&mut session, "so.tilo.shell:strips");
    step(&mut session, 30);

    let resources = session.resources();
    let note = find(&resources, "tl.so.tilo.notes.Note", "Groceries").expect("a seeded note");
    let inbox = find(&resources, "tl.so.tilo.mail.Mailbox", "Inbox").expect("the seeded inbox");
    place(&mut session, &note, 80, 60, 480, 360);
    place(&mut session, &inbox, 700, 60, 480, 360);
    step(&mut session, 40);

    // The shell's layout names the window the session has in front, whichever window that is:
    // what its frame's `focused` is read from.
    let first = front_window(&session).expect("a window in front");
    assert_eq!(
        framed(&session).as_deref(),
        Some(first.as_str()),
        "the shell frames the window in front, the one the session gave the keyboard to"
    );

    // Bringing another window forward — a key to it, or an agent's `session.focus` — moves the
    // shell's frame with the keyboard.
    let other = tab_outside(&session, &first);
    session
        .invoke(
            &tilo_session_core::desktop::verbs::tab_resource_id(other),
            "focus",
            &Map::new(),
        )
        .expect("the other window comes forward");
    step(&mut session, 40);
    let front = front_window(&session).expect("a window in front");
    assert_ne!(front, first, "the session brought another window forward");
    assert_eq!(
        framed(&session).as_deref(),
        Some(front.as_str()),
        "the shell's frame follows the window the session brought forward"
    );

    // A press on the first window's bar brings it back: the shell asks the session, and the
    // keyboard and the frame go there together.
    let name = window_name(&session, &first);
    crate::common::press_where(&mut session, &format!("{name}'s bar"), |session| {
        session
            .shell_controls(&name)
            .into_iter()
            .max_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
            .map(|(x, y, w, _)| (x, y, w, 16.0))
    });
    step(&mut session, 40);
    assert_eq!(
        front_window(&session).as_deref(),
        Some(first.as_str()),
        "a press on a window's bar gives that window the keyboard"
    );
    assert_eq!(
        framed(&session).as_deref(),
        Some(first.as_str()),
        "and the shell frames it as the one in front"
    );
}

/// What the shell names the window `strip`: the name its frame is read by.
fn window_name(session: &Session, strip: &str) -> String {
    let reading = session.layout_reading();
    let strip = reading
        .strips
        .iter()
        .find(|held| held.key == strip)
        .expect("the window's strip");
    reading
        .places
        .iter()
        .find(|place| place.key == strip.active)
        .or_else(|| reading.places.iter().find(|place| place.strip == strip.key))
        .map(|place| place.name.clone())
        .expect("a place in the window")
}

/// The window the session has in front, by its key: the one the keyboard goes to.
fn front_window(session: &Session) -> Option<String> {
    session.handle().read(|tree| {
        tilo_session_core::desktop::navigation::active_route(tree)
            .map(|route| route.group.to_string())
    })
}

/// The window the shell frames as the one in front, as the session publishes it in the shell's
/// layout.
fn framed(session: &Session) -> Option<String> {
    Some(session.layout_reading().front).filter(|front| !front.is_empty())
}

/// A window that is not the one in front `front`, as its tab's id: one of the shell's places
/// outside that window's strip.
fn tab_outside(session: &Session, front: &str) -> u64 {
    let reading = session.layout().borrow().reading();
    reading
        .places
        .iter()
        .find(|place| place.strip != front)
        .and_then(|place| place.key.parse().ok())
        .expect("a window outside the one in front")
}

/// The card the window switcher's walk reached wears the person's own accent at its edge, and the
/// cards the walk passed do not, in a light theme and a dark one: which window letting go goes to
/// reads at a glance whatever the person chose. The accent is the person's, set the way Settings
/// sets it (the appearance section's `field-edit`), and the walk is the shell's published
/// `walk-switcher`, as Alt+Tab asks it.
#[test]
fn the_walked_switcher_card_wears_the_persons_accent_at_its_edge() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    step(&mut session, 200);
    for app in [NOTES, MAIL, NOTES] {
        open_window(&mut session, app);
    }
    assert!(
        reached(&mut session, |session| crate::common::windows(session)
            .len()
            == 3),
        "the shell holds three windows: {:?}",
        crate::common::windows(&session)
    );
    set_field(&mut session, "accent", &json!("magenta"));
    for theme in [Theme::ALL[1], Theme::ALL[0]] {
        choose_theme(&mut session, theme);
        let accent = persons_accent(&session);
        session
            .invoke(
                "desktop:overlays",
                "walk-switcher",
                json!({ "steps": 1, "scope": "workspace" })
                    .as_object()
                    .expect("an object"),
            )
            .unwrap_or_else(|error| panic!("the walk starts: {error:?}"));
        assert!(
            reached(&mut session, crate::common::switcher_revealed),
            "the switcher's panel comes up once the walk is held"
        );
        step(&mut session, 60);
        let shot = frame(&mut session);
        let walked = crate::common::windows(&session);
        let mut seen = 0;
        for window in &walked {
            let card = switcher_card(&session, window)
                .unwrap_or_else(|| panic!("{} stands in the switcher as a card", window.key));
            let distance = nearest_on_edge(&shot, card, accent);
            if window.focused {
                assert!(
                    distance <= 24,
                    "in {} the card the walk reached is edged in the person's accent {accent:?}: \
                     its nearest edge pixel is {distance} away",
                    theme.name
                );
            } else {
                assert!(
                    distance > 60,
                    "in {} the card {} the walk passed wears no accent: {distance} from \
                     {accent:?}",
                    theme.name,
                    window.key
                );
            }
            seen += usize::from(window.focused);
        }
        assert_eq!(seen, 1, "the walk reached one window: {walked:?}");
        session
            .invoke("desktop:overlays", "commit-switcher", &Map::new())
            .unwrap_or_else(|error| panic!("the walk ends: {error:?}"));
        assert!(
            reached(&mut session, |session| crate::common::shell_here(session)
                == "none"),
            "the panel goes down when the walk is let go"
        );
    }
}

/// The person's accent as the shell draws it: the theme the appearance section the session
/// publishes resolves to, with the accent the person chose over it.
fn persons_accent(session: &Session) -> [u8; 3] {
    let settings =
        json!({ "appearance": session.read(APPEARANCE).expect("the appearance section") });
    let accent = tilo_ui_base::theme::Theme::resolved_from_settings(&settings.to_string())
        .tokens
        .colors
        .intent
        .accent
        .to_rgba8();
    [accent.r, accent.g, accent.b]
}

/// Where the switcher's card for `window` stands, logical `(x0, y0, x1, y1)`: the smallest control
/// the shell lays out around the window's name in the panel.
fn switcher_card(session: &Session, window: &tilo_session::windows::Window) -> Option<[f64; 4]> {
    let name = tilo_desktop_search::names::window_name_of(
        &window.app_key,
        &window.origin_app,
        &window.title,
    );
    let named: Vec<_> = session.shell_controls(&name);
    laid_out(session)
        .into_iter()
        .filter(|node| node.role == "Button")
        .filter_map(|node| node.bounds)
        .filter(|[x0, y0, x1, y1]| {
            named.iter().any(|(x, y, w, h)| {
                *x0 <= *x && *y0 <= *y && x + w <= *x1 && y + h <= *y1 && (x1 - x0) > w + 1.0
            })
        })
        .min_by(|a, b| ((a[2] - a[0]) * (a[3] - a[1])).total_cmp(&((b[2] - b[0]) * (b[3] - b[1]))))
}

/// How near any pixel on the outline of `card` comes to `to`, summed over the three channels: a
/// few pixels either side of each of its four edges, at a quarter, a half and three quarters along.
fn nearest_on_edge(shot: &Screenshot, card: [f64; 4], to: [u8; 3]) -> u32 {
    let scale = f64::from(shot.width) / f64::from(crate::common::WIDTH);
    let [x0, y0, x1, y1] = card.map(|value| value * scale);
    let along = [0.25, 0.5, 0.75];
    let mut points = Vec::new();
    for offset in -3..=3 {
        let offset = f64::from(offset);
        for share in along {
            let x = x0 + (x1 - x0) * share;
            let y = y0 + (y1 - y0) * share;
            points.extend([
                (x, y0 + offset),
                (x, y1 + offset),
                (x0 + offset, y),
                (x1 + offset, y),
            ]);
        }
    }
    points
        .into_iter()
        .filter_map(|(x, y)| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a place on the display, rounded to its pixel; a negative one is off it"
            )]
            let at = (x.round().max(0.0) as u32, y.round().max(0.0) as u32);
            shot.pixel(at.0, at.1)
        })
        .map(|pixel| {
            (0..3)
                .map(|channel| u32::from(pixel[channel].abs_diff(to[channel])))
                .sum()
        })
        .min()
        .unwrap_or(u32::MAX)
}

/// A window of `app` in the strip in front, as its tab's id.
fn open_window(session: &mut Session, app: &str) -> u64 {
    let handle = session.handle().clone();
    let mut tree = handle.read(Clone::clone);
    let tab = handle.mint_id();
    let group = handle.mint_id();
    let active = tree.active;
    let workspace = tree
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == active)
        .expect("a workspace is in front");
    let strip = workspace.strips.first_mut().expect("a strip is in front");
    strip.window_groups.push(tilo_desktop_model::WindowGroup {
        id: group,
        tabs: vec![tilo_desktop_model::Tab {
            id: tab,
            title: app.to_owned(),
            tile: tilo_desktop_model::TileContent::LocalApp {
                app_id: app.to_owned(),
                label: app.to_owned(),
                note: String::new(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }],
        active_tab: tab,
        width: tilo_desktop_model::WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    });
    handle.replace_tree(tree);
    step(session, 1);
    tab
}

/// The switcher dims what it covers, in a light theme and a dark one: the panel holds the screen
/// while it is up, so the page behind it is darker under the theme's scrim (and lighter again
/// once it goes), never the shell at full brightness.
#[test]
fn the_switcher_dims_what_it_covers_in_light_and_dark() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session();
    step(&mut session, 200);
    for app in [NOTES, MAIL] {
        open_window(&mut session, app);
    }
    assert!(
        reached(&mut session, |session| crate::common::windows(session)
            .len()
            == 2),
        "the shell holds two windows: {:?}",
        crate::common::windows(&session)
    );

    // A point at the leading edge of the screen, half way down: well clear of the panel the
    // switcher centres, under the bar and off the dock.
    let at = (8, crate::common::HEIGHT / 2);
    for theme in [Theme::ALL[1], Theme::ALL[0]] {
        choose_theme(&mut session, theme);
        step(&mut session, 40);
        let plain = frame(&mut session);
        let before =
            brightness(&plain, at).unwrap_or_else(|| panic!("{} has a screen", theme.name));

        session
            .invoke(
                "desktop:overlays",
                "walk-switcher",
                json!({ "steps": 1, "scope": "workspace" })
                    .as_object()
                    .expect("an object"),
            )
            .unwrap_or_else(|error| panic!("the walk starts: {error:?}"));
        assert!(
            reached(&mut session, crate::common::switcher_revealed),
            "in {} the switcher's panel comes up once the walk is held",
            theme.name
        );
        step(&mut session, 60);
        let up = crate::common::shot(
            &mut session,
            if theme.light {
                "switcher-dimmed-light"
            } else {
                "switcher-dimmed-dark"
            },
        );
        let dimmed = brightness(&up, at).unwrap_or_else(|| panic!("{} has a screen", theme.name));

        // The sampled point is outside the panel: the cards stand a card's width away.
        let card = crate::common::windows(&session)
            .first()
            .and_then(|window| switcher_card(&session, window))
            .unwrap_or_else(|| panic!("in {} a card stands in the switcher", theme.name));
        assert!(
            card[0] > f64::from(at.0) + 40.0,
            "in {} the point stands clear of the panel: {card:?}",
            theme.name
        );
        assert!(
            dimmed + 10 < before,
            "in {} the switcher dims what it covers: {before} to {dimmed}",
            theme.name
        );

        session
            .invoke("desktop:overlays", "commit-switcher", &Map::new())
            .unwrap_or_else(|error| panic!("the walk ends: {error:?}"));
        assert!(
            reached(&mut session, |session| crate::common::shell_here(session)
                == "none"),
            "in {} the panel goes down when the walk is let go",
            theme.name
        );
    }
}

/// How bright the pixel at `(x, y)` is, as the sum of its channels: what a scrim lowers.
fn brightness(shot: &Screenshot, at: (i32, i32)) -> Option<u32> {
    let pixel = shot.pixel(u32::try_from(at.0).ok()?, u32::try_from(at.1).ok()?)?;
    Some(pixel[..3].iter().map(|channel| u32::from(*channel)).sum())
}

/// How light a pixel reads, on the WCAG scale: 0 is black, 1 is white.
fn relative_luminance(pixel: &[u8]) -> f64 {
    let channel = |value: u8| {
        let value = f64::from(value) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(pixel[0]) + 0.7152 * channel(pixel[1]) + 0.0722 * channel(pixel[2])
}

/// How far apart two pixels read, on the WCAG scale: 1 is the same colour, 21 black on white.
fn contrast(a: &[u8], b: &[u8]) -> f64 {
    let (light, dark) = {
        let (a, b) = (relative_luminance(a), relative_luminance(b));
        if a >= b { (a, b) } else { (b, a) }
    };
    (light + 0.05) / (dark + 0.05)
}

/// The theme and fonts a session starts with, as a real one does: the theme the person's
/// appearance settings hold, not the fixed fixture theme a capture starts in.
fn light_presentation() -> ui::application::ComponentRunnerInputs {
    ui::application::ComponentRunnerInputs {
        theme: tilo_ui_base::Theme::light(),
        ..ui::headless::fixture_runner_inputs()
    }
}

/// The same session as [`session`], started in the light theme the person's settings hold.
fn light_session() -> Session {
    let mut services = crate::common::seeded_apps();
    services.push(Box::new(settings_sections::service::SettingsService::new()));
    Session::headless(
        Options {
            person: PERSON.to_owned(),
            collab: false,
            services,
            presentation: light_presentation,
            ..Options::default()
        },
        &[OutputConfig::new(
            "HEADLESS-1",
            crate::common::WIDTH,
            crate::common::HEIGHT,
        )],
    )
    .expect("session")
}

#[test]
fn the_bars_labels_and_glyphs_follow_a_live_switch_to_dark() {
    let _home = tilo_test_env::TestHome::new().expect("a home of its own");
    let _settled = tilo_ui_base::motion::testing::settled();
    let at = ui::time::wall()
        .checked_sub(Duration::from_secs(
            u64::try_from(
                tilo_ui_base::clock::local_now()
                    .timestamp()
                    .as_second()
                    .rem_euclid(60),
            )
            .expect("a second of the minute"),
        ))
        .expect("the minute the test runs in");
    ui::time::testing::with_wall(at, || {
        // The session starts in a light theme, the way a person who chose one starts it: its
        // presentation theme is the light one, as a real session reads the person's settings for
        // it, and the settings document says the same, so no pass turns it back.
        let waiting =
            settings_store::config_path(std::path::Path::new(settings_store::outside::WAITING))
                .expect("a settings document beneath the test's home");
        settings_store::workspace::keep_waiting(
            &waiting,
            &[settings_store::workspace::WaitingStep {
                sections: std::collections::BTreeMap::from([(
                    "appearance".to_owned(),
                    json!({ "mode": "light", "light_theme": "paper-light" })
                        .as_object()
                        .expect("an object")
                        .clone(),
                )]),
                actor: None,
                action: None,
            }],
        )
        .expect("the appearance waits for the session");
        let mut session = light_session();
        step(&mut session, 200);
        let light = bar_inks(&mut session);
        println!(
            "the bar starts in the light theme: ground {:?}",
            light.ground
        );
        assert!(
            relative_luminance(&light.ground) > 0.5,
            "the session starts in the light theme the appearance section holds: the bar's \
             ground is {:?}",
            light.ground
        );
        // Then the person chooses Tilo dark, live.
        choose_theme(&mut session, Theme::ALL[0]);
        step(&mut session, 300);
        let dark = bar_inks(&mut session);
        println!("after the live switch: ground {:?}", dark.ground);
        for (role, label, bounds, ink, ratio) in &dark.labels {
            if role == "Button" {
                println!(
                    "  {label:?} at {bounds:?}: {ink:?} on {:?} reads {ratio:.2}:1",
                    dark.ground
                );
            }
        }
        assert!(
            relative_luminance(&dark.ground) < 0.2,
            "the live switch makes the bar's ground dark: {:?}",
            dark.ground
        );

        let mut failures = Vec::new();
        let mut read = 0;
        for (role, label, bounds, ink, ratio) in &dark.labels {
            // The bar's labels and glyphs are its buttons; a part's box or the bar's own group
            // is not ink a person reads.
            if role != "Button" {
                continue;
            }
            read += 1;
            if *ratio < 4.5 {
                failures.push(format!(
                    "{label:?} ({role}) at {bounds:?} draws {ink:?} at {ratio:.2}:1 on the \
                     bar's {:?}",
                    dark.ground
                ));
            }
        }
        assert!(
            read > 3,
            "the bar's labels and glyphs are buttons the sample reads: {read} of {}",
            dark.labels.len()
        );
        assert!(
            failures.is_empty(),
            "after a live switch to dark, the bar's labels and glyphs read at 4.5:1 or more:\n  {}",
            failures.join("\n  ")
        );
    });
}

/// The bar's ground, and the ink each labelled node in its band draws, as the label reads on
/// the ground: what a person reads the bar by.
#[derive(Debug)]
struct BarInks {
    ground: [u8; 3],
    labels: Vec<(String, String, [f64; 4], [u8; 3], f64)>,
}

/// Sample the top bar of the session's whole screen: the bar's ground, and for every node it
/// lays out in the bar's band that says something, the pixel in its box that reads furthest
/// from the ground and how far that is.
fn bar_inks(session: &mut Session) -> BarInks {
    let shot = frame(session);
    // The bar band: every node the shell lays out at the top of the screen, above the tallest
    // bar the person's size setting draws.
    let scale = f64::from(shot.width) / f64::from(crate::common::WIDTH);
    let band = 48.0 * scale;
    let bar: Vec<Node> = laid_out(session)
        .into_iter()
        .filter(|node| {
            node.bounds
                .is_some_and(|[_, y0, _, y1]| y1 <= band && y0 < band)
        })
        .collect();

    // The ground: the colour most of the band's pixels are.
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for y in 0..shot.height.min(u32::try_from(band as i64).unwrap_or(0)) {
        for x in 0..shot.width {
            if let Some(pixel) = shot.pixel(x, y) {
                *counts.entry([pixel[0], pixel[1], pixel[2]]).or_default() += 1;
            }
        }
    }
    let ground = counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(color, _)| color)
        .expect("the bar has pixels");

    let mut labels = Vec::new();
    for node in &bar {
        let Some(bounds) = node.bounds else { continue };
        let [x0, y0, x1, y1] = bounds.map(|value| value * scale);
        let mut best = 0.0f64;
        let mut ink = ground;
        for y in (y0.round().max(0.0) as u32)..(y1.round().max(0.0) as u32) {
            for x in (x0.round().max(0.0) as u32)..(x1.round().max(0.0) as u32) {
                if let Some(pixel) = shot.pixel(x, y) {
                    let ratio = contrast(&pixel, &ground);
                    if ratio > best {
                        best = ratio;
                        ink = [pixel[0], pixel[1], pixel[2]];
                    }
                }
            }
        }
        // A node's box is not a label's: the bar's own ground fills most of it, and a control
        // with no ink of its own reads back as its ground. What a person reads is what stands
        // out of the ground.
        labels.push((
            node.role.clone(),
            node.label.clone().unwrap_or_default(),
            bounds,
            ink,
            best,
        ));
    }
    BarInks { ground, labels }
}
