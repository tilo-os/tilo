//! A window at rest draws no frame. Each shared component here stands in a window as an app
//! shows it, then the window's own clock runs a second, a frame's step at a time, drawing only
//! the frames the window asks for, as a display's frame clock does: what moves asks for frames
//! until it settles, and what rests asks for none.

use tilo_process_services::time::testing::with_monotonic_time;
use tilo_process_services::time::{Duration, Instant};
use tilo_ui_app::app::driver::Painted;
use tilo_ui_app::headless::Driver;
use tilo_ui_app::widget::context_menu::MenuButton;
use tilo_ui_app::widget::{Button, MenuItem, Text};
use tilo_ui_base::theme::Theme;

/// The window's clock, which only the test moves.
pub(crate) struct Clock {
    at: Instant,
}

impl Clock {
    pub(crate) fn new() -> Self {
        Self {
            at: tilo_process_services::time::now(),
        }
    }

    /// Run `step` at the clock's instant.
    pub(crate) fn run<R>(&self, step: impl FnOnce() -> R) -> R {
        with_monotonic_time(self.at, step)
    }

    /// The frames `driver` draws in the next second: 63 steps of 16 ms, each drawing a frame only
    /// when one is owed.
    pub(crate) fn second(&mut self, driver: &mut Driver) -> usize {
        (0..63)
            .filter(|_| {
                self.at += Duration::from_millis(16);
                self.run(|| driver.poll_frame().expect("a frame draws"))
            })
            .count()
    }
}

fn reduced(theme: Theme) -> Theme {
    let mut theme = theme;
    theme.reduce_motion = true;
    theme
}

/// A menu a button opened stands at rest once it has come in: it draws while it comes in and
/// while a hover moves on its rows, and asks for nothing between.
#[test]
fn an_open_menu_at_rest_draws_no_frame() {
    for theme in [Theme::dark(), reduced(Theme::light())] {
        let mut clock = Clock::new();
        let button = Button::new("sort", "Sort").with_menu(vec![
            MenuItem::action("By name", || {}),
            MenuItem::action("By date", || {}),
        ]);
        let mut window = clock
            .run(|| Driver::for_root(tilo_ui_app::State::new(), button, (480, 360), theme.clone()));
        clock.second(&mut window);
        assert_eq!(
            clock.second(&mut window),
            0,
            "a closed menu's button at rest"
        );
        // The person presses the button: the menu comes in.
        let at = tilo_ui_base::widget::Widget::get_rect(window.root::<MenuButton>()).center();
        clock.run(|| window.click_at(at.x, at.y));
        assert!(
            window.root::<MenuButton>().is_open(),
            "the press opens the menu"
        );
        let coming = clock.second(&mut window);
        assert!(
            theme.reduce_motion || coming > 0,
            "the menu draws as it comes in"
        );
        let idle = clock.second(&mut window);
        assert_eq!(
            idle, 0,
            "an open menu at rest drew {idle} frames in a second"
        );
        if !theme.reduce_motion {
            // The window turns light: the frame that follows repaints the menu in it.
            clock.run(|| window.draws_only_damage(true));
            clock.second(&mut window);
            let _ = window.take_painted_damage();
            clock.run(|| window.set_theme(Theme::light()));
            let painted = window.take_painted_damage();
            let row = clock
                .run(|| window.root_mut::<MenuButton>().menu_mut().item_rect(0))
                .expect("the menu's first row stands");
            match painted {
                Painted::Whole => {}
                Painted::Damage(regions) => assert!(
                    regions.iter().any(|region| region.contains_rect(row)),
                    "the theme's frame repaints the menu: {regions:?}"
                ),
                Painted::Nothing => panic!("a theme change drew no frame"),
            }
            assert_eq!(clock.second(&mut window), 0, "in its new theme it rests");
        }
        let row = clock
            .run(|| window.root_mut::<MenuButton>().menu_mut().item_rect(1))
            .expect("the menu's second row stands")
            .center();
        clock.run(|| {
            window.dispatch_to_root(&tilo_ui_base::synthetic_input::cursor_moved(row.x, row.y));
        });
        assert!(
            tilo_ui_base::widget::Widget::needs_redraw(window.root::<MenuButton>()),
            "a hover over a row asks for the frame that shows it"
        );
        clock.second(&mut window);
        assert_eq!(clock.second(&mut window), 0, "and then it rests");
    }
}

/// A popover a button opened stands at rest once it has come in.
#[test]
fn an_open_popover_at_rest_draws_no_frame() {
    let mut clock = Clock::new();
    let button = Button::new("info", "Info").with_popover(Text::new("Details"));
    let mut window = clock
        .run(|| Driver::for_root(tilo_ui_app::State::new(), button, (480, 360), Theme::dark()));
    clock.second(&mut window);
    clock.run(|| {
        window
            .root_mut::<tilo_ui_app::widget::popover::PopoverButton<Text>>()
            .open();
    });
    assert!(
        clock.second(&mut window) > 0,
        "the popover draws as it comes in"
    );
    let idle = clock.second(&mut window);
    assert_eq!(
        idle, 0,
        "an open popover at rest drew {idle} frames in a second"
    );
}

/// A row's overflow menu, open at rest, asks for no frame.
#[test]
fn an_open_overflow_menu_at_rest_draws_no_frame() {
    let mut clock = Clock::new();
    let mut more = tilo_ui_app::widget::OverflowButton::new("more");
    more.set_shown(true);
    let mut window =
        clock.run(|| Driver::for_root(tilo_ui_app::State::new(), more, (480, 360), Theme::dark()));
    clock.second(&mut window);
    clock.run(|| {
        window
            .root_mut::<tilo_ui_app::widget::OverflowButton>()
            .open(
                vec![
                    MenuItem::action("Share", || {}),
                    MenuItem::action("Print", || {}),
                ],
                vello::kurbo::Rect::new(0.0, 0.0, 480.0, 360.0),
            );
    });
    // The host opened it, no press of the person's: it stands at once.
    clock.second(&mut window);
    let idle = clock.second(&mut window);
    assert_eq!(
        idle, 0,
        "an open overflow menu at rest drew {idle} frames in a second"
    );
}

/// A picture viewer whose source has not answered asks for no frame while it waits, and draws
/// the picture once the answer comes: the answer wakes the window.
#[test]
fn a_picture_viewer_waiting_on_its_source_draws_no_frame() {
    let mut clock = Clock::new();
    let (store, mut source) = tilo_ui_base::ImageStore::host_driven();
    let viewer = tilo_ui_media_widgets::ZoomableImage::of(
        tilo_ui_app::pictures::Pictures::new(store),
        tilo_ui_app::widget::PictureSource {
            src: "https://pictures.example/tile.png".into(),
        },
    );
    let mut window = clock
        .run(|| Driver::for_root(tilo_ui_app::State::new(), viewer, (480, 360), Theme::dark()));
    clock.second(&mut window);
    let idle = clock.second(&mut window);
    assert_eq!(
        idle, 0,
        "a viewer waiting on its source drew {idle} frames in a second"
    );
    assert!(
        window
            .root::<tilo_ui_media_widgets::ZoomableImage>()
            .viewer()
            .is_none()
    );

    // The source answers: the window wakes and shows the picture, then rests again.
    let png = tilo_ui_app::png::encode_rgba8(4, 4, &[255; 4].repeat(16)).expect("a picture");
    for url in source.take_requests() {
        source.complete(&url, Some(&png));
    }
    assert!(clock.second(&mut window) > 0, "the answer is drawn");
    assert!(
        window
            .root::<tilo_ui_media_widgets::ZoomableImage>()
            .viewer()
            .is_some(),
        "the picture shows"
    );
    assert_eq!(clock.second(&mut window), 0, "and then it rests");
}

/// A rail of page thumbnails whose page picture has not arrived asks for no frame while it
/// waits, and draws the page once its bytes come: their arrival wakes the window.
#[test]
fn a_page_rail_waiting_on_a_picture_draws_no_frame() {
    use tilo_ui_app::pictures::Pictures;
    use tilo_ui_base::ImageStore;
    use tilo_ui_base::component::Described;
    let address = "https://pages.example/1.png";
    let (answer, answered) = std::sync::mpsc::channel::<Vec<u8>>();
    let answered = std::sync::Mutex::new(answered);
    tilo_ui_app::pictures::set_remote_fetcher(Some(std::sync::Arc::new(move |_url: &str| {
        answered.lock().ok()?.recv().ok()
    })));
    let mut clock = Clock::new();
    let rail = tilo_ui_window_widgets::DeclaredRail::from_props(
        "pages",
        tilo_ui_window_widgets::PageSidebarProps {
            aspect: 1.414,
            count: 2,
            current: 0,
            pictures: vec![address.to_owned(), String::new()],
            ..tilo_ui_window_widgets::PageSidebarProps::default()
        },
    );
    let mut window =
        clock.run(|| Driver::for_root(tilo_ui_app::State::new(), rail, (240, 900), Theme::dark()));
    clock.second(&mut window);
    let idle = clock.second(&mut window);
    assert_eq!(
        idle, 0,
        "a rail waiting on a page's picture drew {idle} frames in a second"
    );

    // The clock runs outside the frame. Wait on the very store the rail asked.
    let pictures = {
        let _entered = window.app().enter_wake_scope();
        Pictures::window()
    };
    assert!(pictures.store().is_known(address));
    assert_eq!(pictures.store().pending(), 1);
    let png = tilo_ui_app::png::encode_rgba8(4, 4, &[255; 4].repeat(16)).expect("a picture");

    // A host drawing two windows can ask about one while in the other. The same
    // address being ready there does not make the waiting rail owe a frame.
    {
        let other = tilo_ui_base::WakeScope::new();
        let _entered = other.enter();
        let (store, mut loader) = ImageStore::host_driven();
        ImageStore::serve_window(&other.handle(), std::rc::Rc::new(move |_, _| store.clone()));
        assert!(Pictures::window().store().get(address).is_none());
        assert_eq!(loader.take_requests(), [address]);
        assert!(loader.complete(address, Some(&png)));
        assert!(!window.frame_owed(), "the other window's picture is ready");
    }

    // The page's bytes come: the window wakes and draws the page, then rests again.
    answer.send(png).expect("the source is waiting");
    pictures
        .store()
        .block_until_idle(std::time::Duration::from_secs(5));
    assert!(pictures.store().loaded(address).is_some());
    assert!(clock.second(&mut window) > 0, "the page's picture is drawn");
    assert_eq!(clock.second(&mut window), 0, "and then it rests");
}

/// A picture asked for while the store's queue is full is turned away, not lost: the next answer
/// frees room and wakes the window, which asks again and shows the picture once it comes.
#[test]
fn a_picture_turned_away_by_a_full_queue_is_asked_for_again() {
    let mut clock = Clock::new();
    let (store, mut source) = tilo_ui_base::ImageStore::host_driven();
    // Other pictures fill the queue before the viewer asks.
    for other in 0..64 {
        assert!(
            store
                .get(&format!("https://pictures.example/{other}.png"))
                .is_none()
        );
    }
    let viewer = tilo_ui_media_widgets::ZoomableImage::of(
        tilo_ui_app::pictures::Pictures::new(store),
        tilo_ui_app::widget::PictureSource {
            src: "https://pictures.example/tile.png".into(),
        },
    );
    let mut window = clock
        .run(|| Driver::for_root(tilo_ui_app::State::new(), viewer, (480, 360), Theme::dark()));
    clock.second(&mut window);
    assert_eq!(
        clock.second(&mut window),
        0,
        "turned away, the viewer rests"
    );

    // One of the others is answered: the window wakes and asks for its picture again.
    let png = tilo_ui_app::png::encode_rgba8(4, 4, &[255; 4].repeat(16)).expect("a picture");
    let others = source.take_requests();
    assert!(
        !others.iter().any(|url| url.ends_with("tile.png")),
        "the viewer's request was turned away: {others:?}"
    );
    source.complete(&others[0], Some(&png));
    clock.second(&mut window);
    let asked = source.take_requests();
    assert!(
        asked.iter().any(|url| url.ends_with("tile.png")),
        "the answer wakes the window, which asks again: {asked:?}"
    );
    for url in asked {
        source.complete(&url, Some(&png));
    }
    assert!(clock.second(&mut window) > 0, "the picture is drawn");
    assert!(
        window
            .root::<tilo_ui_media_widgets::ZoomableImage>()
            .viewer()
            .is_some(),
        "the picture shows"
    );
    assert_eq!(clock.second(&mut window), 0, "and then it rests");
}
