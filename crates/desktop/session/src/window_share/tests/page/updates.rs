//! The watching shell's actual output as one display list changes. A scroll advances
//! neither the layout nor the share reading, so only the well can ask for the new frame.

use super::{ASKED, LINK, Payload, StreamState, Two, page_objects_of, unwatch, wait_for_pixels};
use tilo_ui_webview::paint::stream::Frame;

const SCROLLED: &str =
    include_str!("../../../../../../platform/paint-stream/tests/fixtures/layers.scrolled.json");

fn key(objects: &[(bool, Vec<u8>)]) -> Frame {
    let (_, key) = objects.iter().find(|(whole, _)| *whole).expect("keyframe");
    let Payload::Key(frame) = Payload::decode(key).expect("page") else {
        panic!("the first object must be a whole page");
    };
    frame
}

fn shows(two: &Two, here: &[&str], gone: &[&str]) -> bool {
    let controls = two.viewer.session.controls();
    let says = |word: &str| controls.iter().any(|c| c.name == word && !c.pressable);
    here.iter().all(|word| says(word)) && gone.iter().all(|word| !says(word))
}

/// The sticky header stays orange as the translucent green box beside “half” scrolls
/// out of view. A later control tree alone cannot tell us either actually reached the display.
#[derive(Debug)]
struct Pixels {
    orange: usize,
    at: (u32, u32),
    color: [u8; 4],
}

impl Pixels {
    fn green(&self) -> bool {
        let [r, g, b, _] = self.color;
        g > r.saturating_add(12) && g > b.saturating_add(12)
    }
}

fn screen(
    two: &mut Two,
    sample: (u32, u32),
    wanted: &str,
    presented: impl Fn(&Pixels) -> bool,
) -> Pixels {
    wait_for_pixels(
        &mut two.host,
        &mut two.window,
        &mut two.viewer,
        wanted,
        |frame| Pixels {
            orange: frame
                .rgba
                .chunks_exact(4)
                .filter(|pixel| pixel[0] >= 250 && pixel[1].abs_diff(102) < 5 && pixel[2] < 5)
                .count(),
            at: sample,
            color: frame
                .pixel(sample.0, sample.1)
                .expect("sample lies on the output"),
        },
        presented,
    )
}

#[test]
fn a_scroll_repaints_a_watched_page_and_leaving_removes_its_pixels_and_text() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut two = Two::sharing_from_its_app([0xed, 0xee]);
    assert!(two.within(ASKED, false, Two::app_asked), "{}", two.said());
    two.app_hands_over();
    assert!(
        two.within(LINK, false, |two| {
            shows(two, &["Alpha", "Action", "half"], &["Nine", "Lima"])
        }),
        "the first viewport did not arrive: {}",
        two.said()
    );
    let (x, y, w, h) = two
        .viewer
        .session
        .controls()
        .into_iter()
        .find(|c| c.name == "half")
        .expect("translucent green box")
        .rect;
    let sample = ((x + 2.0 * w).round() as u32, (y + h / 2.0).round() as u32);
    let top_visible = |pixels: &Pixels| pixels.orange > 512 && pixels.green();
    let before = screen(
        &mut two,
        sample,
        "the orange header and green box",
        top_visible,
    );

    // A single delta, handed over on the app's own connection, with no fresh whole
    // frame to hide a lost repaint and no press on the receiving shell.
    let top = key(&two.page);
    let mut scrolled = key(&page_objects_of(SCROLLED));
    scrolled.seq = top.seq.wrapping_add(1);
    let scroll = Payload::Patches(vec![top.diff(&scrolled)])
        .encode()
        .expect("scroll");
    let update = [(false, scroll)];
    two.app
        .as_mut()
        .expect("publisher")
        .hand_over(&update, None);
    assert!(
        two.within(LINK, false, |two| {
            shows(two, &["Nine", "Action"], &["Alpha", "half", "Lima"])
        }),
        "the new viewport did not arrive: {}",
        two.said()
    );
    let scrolled = screen(
        &mut two,
        before.at,
        "the sticky header and scrolled body",
        |pixels| pixels.orange > 512 && !pixels.green() && pixels.color != before.color,
    );

    // The same delta again refers to a base this viewer no longer has. The watch
    // remains active but its old contents go away, and the app hears a keyframe ask.
    let app = two.app.as_mut().expect("publisher");
    app.told.clear();
    app.hand_over(&update, None);
    assert!(
        two.within(LINK, false, |two| {
            two.app_asked()
                && two
                    .tile()
                    .is_some_and(|tile| tile.state == StreamState::Started)
                && shows(two, &[], &["Nine", "Paint stream", "Action"])
        }),
        "the broken chain did not request a fresh page: {}",
        two.said()
    );
    two.app_hands_over();
    assert!(
        two.within(LINK, false, |two| {
            shows(two, &["Alpha", "half", "Action"], &["Nine"])
        }),
        "a whole page did not restore this watch: {}",
        two.said()
    );
    screen(&mut two, sample, "the recovered page", top_visible);

    unwatch(&mut two.viewer, two.tab);
    assert!(
        two.within(LINK, false, |two| {
            two.available()
                && two.tile().is_none()
                && shows(
                    two,
                    &[],
                    &["Alpha", "half", "Nine", "Paint stream", "Action"],
                )
        }),
        "the viewer kept the page after leaving: {}",
        two.said()
    );
    screen(&mut two, sample, "the page to leave the output", |pixels| {
        pixels.orange < 512 && pixels.orange < scrolled.orange / 2 && !pixels.green()
    });
}
