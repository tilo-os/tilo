//! A grid of ten thousand cards a host renders: laid out in the columns its width holds in the
//! solve that first lays it out, costing the cards on screen as it scrolls, and keeping the cards
//! the person looks at where they are while someone else adds cards above them. A wallpaper
//! picker's grid of wide cards, in a section of a scrolling page in a narrow window, settles into
//! lines of the cards its width holds.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use crate::support::settle_within;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::headless::InspectionNode;
use tilo_ui_app::widget::{MediaGrid, MediaGridProps};
use tilo_ui_base::collection_transition::ListModelChange;
use tilo_ui_base::component::{
    BoundValue, Component, Described, Event, RowSource, SharedRows, Source, Value,
};
use tilo_ui_base::theme::Theme;
use vello::kurbo::Rect;

/// The cards a host holds, each titled by its key, and the changes to them since the grid last
/// asked.
struct Library {
    keys: Vec<String>,
    asked: Vec<Range<usize>>,
    changes: Vec<ListModelChange<String>>,
}

impl Library {
    fn add_at_start(&mut self, keys: &[&str]) {
        for (at, key) in keys.iter().enumerate() {
            self.keys.insert(at, (*key).to_owned());
        }
        self.changes.push(ListModelChange::RowsInserted {
            index: 0,
            count: keys.len(),
        });
    }
}

/// One card as the host renders it.
struct Card<'a>(&'a str);

impl Source for Card<'_> {
    fn key(&self) -> &str {
        self.0
    }

    fn prop(&mut self, name: &str) -> Option<Value> {
        (name == "title").then(|| Value::Text(self.0.to_owned()))
    }

    fn event(&mut self, _name: &str) -> Event {
        Event::None
    }

    fn binding(&mut self, _name: &str) -> Option<BoundValue> {
        None
    }

    fn children(&mut self, _part: &str) -> Vec<tilo_ui_base::widget::Element> {
        Vec::new()
    }

    fn components(
        &mut self,
        _part: &str,
        _read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<usize, String> {
        Ok(0)
    }
}

impl RowSource for Library {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key_at(&self, index: usize) -> Option<String> {
        self.keys.get(index).cloned()
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        self.keys.iter().position(|held| held == key)
    }

    fn request_range(&mut self, range: Range<usize>, _open: Option<String>) {
        self.asked.push(range);
    }

    fn rendered(&self, _key: &str) -> bool {
        true
    }

    fn read(
        &mut self,
        key: &str,
        read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<bool, String> {
        read(&mut Card(key))?;
        Ok(true)
    }

    fn key_presenting(&self, _id: &str) -> Option<String> {
        None
    }

    fn take_changes(&mut self) -> Vec<ListModelChange<String>> {
        std::mem::take(&mut self.changes)
    }

    fn has_changes(&self) -> bool {
        !self.changes.is_empty()
    }
}

/// The grid as a view gives it: its cards the host's.
struct Grid(SharedRows);

impl Source for Grid {
    fn key(&self) -> &str {
        "library"
    }

    fn prop(&mut self, _name: &str) -> Option<Value> {
        None
    }

    fn event(&mut self, _name: &str) -> Event {
        Event::None
    }

    fn binding(&mut self, _name: &str) -> Option<BoundValue> {
        None
    }

    fn children(&mut self, _part: &str) -> Vec<tilo_ui_base::widget::Element> {
        Vec::new()
    }

    fn components(
        &mut self,
        _part: &str,
        _read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<usize, String> {
        Ok(0)
    }

    fn rows(&mut self, part: &str) -> Option<SharedRows> {
        (part == "items").then(|| Rc::clone(&self.0))
    }
}

/// The cards shown, by title, where they stand.
fn cards(window: &Driver) -> Vec<(String, Rect)> {
    fn walk(node: &InspectionNode, out: &mut Vec<(String, Rect)>) {
        if node.widget == "MediaCard"
            && let Some(name) = node
                .semantics
                .as_ref()
                .and_then(|access| access.name.clone())
        {
            let [x, y, w, h] = node.rect;
            out.push((name, Rect::new(x, y, x + w, y + h)));
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(&window.inspection().root, &mut out);
    out
}

fn settle(window: &mut Driver) {
    while window.frame_owed() {
        let _ = window.poll_frame();
    }
}

#[test]
fn ten_thousand_cards_lay_out_in_columns_and_cost_what_shows() {
    let library = Rc::new(RefCell::new(Library {
        keys: (0..10_000).map(|card| format!("card {card}")).collect(),
        asked: Vec::new(),
        changes: Vec::new(),
    }));
    let rows: SharedRows = library.clone();
    let props = MediaGridProps::from_source(&mut Grid(rows)).expect("the grid reads");
    let solves = tilo_ui_base::widget::counts::read().solves;
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        MediaGrid::from_props("library", props),
        (1000, 700),
        Theme::dark(),
    );
    settle(&mut window);
    // The cards a line holds follow from the width the grid is laid out at, in the one solve that
    // lays it out first.
    assert_eq!(
        tilo_ui_base::widget::counts::read().solves - solves,
        1,
        "the grid is laid out in one solve"
    );
    let shown = cards(&window);
    let line = shown
        .iter()
        .take_while(|(_, rect)| (rect.y0 - shown[0].1.y0).abs() < 0.5)
        .count();
    assert!(line > 1, "a line holds several cards: {shown:?}");
    for pair in shown[..line].windows(2) {
        assert!(
            pair[0].1.x1 <= pair[1].1.x0,
            "a line's cards stand side by side"
        );
    }
    assert!(
        shown[line].1.y0 >= shown[0].1.y1,
        "the next card starts the next line"
    );
    assert_eq!(shown[0].0, "card 0");
    assert!(
        shown.len() < 200,
        "{} of 10,000 cards are built",
        shown.len()
    );
    let asked: usize = library.borrow().asked.iter().map(Range::len).sum();
    assert!(asked < 400, "the host is asked for {asked} cards");

    // A long scroll builds what it shows and lets go of what it leaves.
    window.hover_at(500.0, 350.0);
    let mut most = 0_usize;
    for _ in 0..150 {
        window.scroll(0.0, -3.0);
        settle(&mut window);
        most = most.max(cards(&window).len());
    }
    assert!(most < 200, "at most {most} cards are built at once");
    let shown = cards(&window);
    assert!(
        shown.iter().all(|(name, _)| name != "card 0"),
        "the first cards are let go"
    );

    // Someone adds a line's worth of cards above the ones shown: those stay where they stand.
    let seen = shown
        .iter()
        .find(|(_, rect)| rect.y0 >= 0.0 && rect.y1 <= 700.0)
        .cloned()
        .expect("a card in view");
    let added = (0..line)
        .map(|card| format!("new {card}"))
        .collect::<Vec<_>>();
    library
        .borrow_mut()
        .add_at_start(&added.iter().map(String::as_str).collect::<Vec<_>>());
    // The host's change wakes the grid, whose next frame takes it.
    assert!(window.frame_owed(), "the change asks for a frame");
    settle(&mut window);
    let after = cards(&window);
    let moved = after
        .iter()
        .find(|(name, _)| *name == seen.0)
        .expect("the card is still shown");
    assert!(
        (moved.1.y0 - seen.1.y0).abs() < 1.0 && (moved.1.x0 - seen.1.x0).abs() < 1.0,
        "{} stays where it stood: {:?} then {:?}",
        seen.0,
        seen.1,
        moved.1
    );
}

/// The card the keyboard is on: where the accessibility tree's focus is.
fn keyboard_card(window: &Driver) -> Option<usize> {
    let (_, node) = window.a11y_focus()?;
    node.label()?.strip_prefix("card ")?.parse().ok()
}

#[test]
fn arrows_move_a_line_of_cards_up_and_down_and_a_card_across() {
    let library = Rc::new(RefCell::new(Library {
        keys: (0..10_000).map(|card| format!("card {card}")).collect(),
        asked: Vec::new(),
        changes: Vec::new(),
    }));
    let rows: SharedRows = library.clone();
    let props = MediaGridProps::from_source(&mut Grid(rows)).expect("the grid reads");
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        MediaGrid::from_props("library", props),
        (1000, 700),
        Theme::dark(),
    );
    settle(&mut window);
    let shown = cards(&window);
    let line = shown
        .iter()
        .take_while(|(_, rect)| (rect.y0 - shown[0].1.y0).abs() < 0.5)
        .count();
    assert!(line > 1, "a line holds several cards: {shown:?}");
    // A reader puts the keyboard on the first card.
    let first = window
        .a11y_node_named("card 0")
        .expect("the first card is shown");
    window
        .perform_a11y_action(first, &tilo_ui_base::a11y::Action::Focus)
        .expect("the card takes the keyboard");
    settle(&mut window);
    assert_eq!(
        keyboard_card(&window),
        Some(0),
        "the keyboard is on the first card: {:?}",
        window.a11y_focus()
    );

    let mut press = |spec: &str| {
        window.key(spec);
        settle(&mut window);
        keyboard_card(&window)
    };
    assert_eq!(press("Right"), Some(1), "Right moves one card");
    assert_eq!(
        press("Down"),
        Some(1 + line),
        "Down moves a line, to the same column"
    );
    assert_eq!(press("Down"), Some(1 + 2 * line));
    assert_eq!(press("Left"), Some(2 * line), "Left moves one card");
    assert_eq!(press("Up"), Some(line), "Up moves a line");
    assert_eq!(press("Up"), Some(0));
    assert_eq!(press("Up"), Some(0), "the first line has none above it");
    assert_eq!(press("Left"), Some(0));

    // Far down the ten thousand, the last line holds what is left: Down from a column it has
    // no card in lands on the last card, and the last line has no line below it.
    assert_eq!(press("End"), Some(9_999));
    let last_line = 9_999 - 9_999 % line;
    if 9_999 % line + 1 < line {
        let above = last_line - 1;
        let mut at = None;
        for _ in 0..(9_999 - above) {
            at = press("Left");
        }
        assert_eq!(at, Some(above));
        assert_eq!(press("Down"), Some(9_999), "Down to a shorter last line");
    }
    assert_eq!(
        press("Down"),
        Some(9_999),
        "the last line has none below it"
    );
    let shown = cards(&window);
    assert!(
        shown.iter().any(|(name, _)| name == "card 9999"),
        "the keyboard's card is shown"
    );
}

/// The wallpaper picker's library: wide pictures, each titled and credited, as a host holds
/// them.
struct Wallpapers {
    keys: Vec<String>,
}

impl Wallpapers {
    fn of(count: usize) -> Self {
        Self {
            keys: (0..count).map(|card| format!("Wallpaper {card}")).collect(),
        }
    }
}

impl RowSource for Wallpapers {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key_at(&self, index: usize) -> Option<String> {
        self.keys.get(index).cloned()
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        self.keys.iter().position(|held| held == key)
    }

    fn request_range(&mut self, _range: Range<usize>, _open: Option<String>) {}

    fn rendered(&self, _key: &str) -> bool {
        true
    }

    fn read(
        &mut self,
        key: &str,
        read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<bool, String> {
        read(&mut Wallpaper(key))?;
        Ok(true)
    }

    fn key_presenting(&self, _id: &str) -> Option<String> {
        None
    }

    fn take_changes(&mut self) -> Vec<ListModelChange<String>> {
        Vec::new()
    }

    fn has_changes(&self) -> bool {
        false
    }
}

/// The catalogue a window answers for: the keys at once, and each row's card when the list asks
/// for the range it shows, as a window's rows arrive.
struct LazyWallpapers {
    keys: Vec<String>,
    rendered: std::collections::HashSet<String>,
    changes: Vec<ListModelChange<String>>,
}

impl LazyWallpapers {
    fn of(count: usize) -> Self {
        Self {
            keys: (0..count).map(|card| format!("Wallpaper {card}")).collect(),
            rendered: std::collections::HashSet::new(),
            changes: Vec::new(),
        }
    }
}

impl RowSource for LazyWallpapers {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key_at(&self, index: usize) -> Option<String> {
        self.keys.get(index).cloned()
    }

    fn index_of(&self, key: &str) -> Option<usize> {
        self.keys.iter().position(|held| held == key)
    }

    fn request_range(&mut self, range: Range<usize>, _open: Option<String>) {
        let mut arrived = Vec::new();
        for index in range {
            let Some(key) = self.keys.get(index) else {
                continue;
            };
            if self.rendered.insert(key.clone()) {
                arrived.push(key.clone());
            }
        }
        if !arrived.is_empty() {
            self.changes
                .push(ListModelChange::RowsChanged { keys: arrived });
        }
    }

    fn rendered(&self, key: &str) -> bool {
        self.rendered.contains(key)
    }

    fn read(
        &mut self,
        key: &str,
        read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<bool, String> {
        if !self.rendered.contains(key) {
            return Ok(false);
        }
        read(&mut Wallpaper(key))?;
        Ok(true)
    }

    fn key_presenting(&self, _id: &str) -> Option<String> {
        None
    }

    fn take_changes(&mut self) -> Vec<ListModelChange<String>> {
        std::mem::take(&mut self.changes)
    }

    fn has_changes(&self) -> bool {
        !self.changes.is_empty()
    }
}

/// One wallpaper, as the host renders it: a wide picture with a title and its credit under it.
struct Wallpaper<'a>(&'a str);

impl Source for Wallpaper<'_> {
    fn key(&self) -> &str {
        self.0
    }

    fn prop(&mut self, name: &str) -> Option<Value> {
        match name {
            "title" => Some(Value::Text(self.0.to_owned())),
            "aspect" => Some(Value::Choice("wide".to_owned())),
            "meta" => Some(Value::List(vec![
                Value::Text("An Author".to_owned()),
                Value::Text("CC0".to_owned()),
            ])),
            _ => None,
        }
    }

    fn event(&mut self, _name: &str) -> Event {
        Event::None
    }

    fn binding(&mut self, _name: &str) -> Option<BoundValue> {
        None
    }

    fn children(&mut self, _part: &str) -> Vec<tilo_ui_base::widget::Element> {
        Vec::new()
    }

    fn components(
        &mut self,
        _part: &str,
        _read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<usize, String> {
        Ok(0)
    }
}

/// The wallpaper grid as the Settings view gives it: small cards, the host's.
struct WallpaperGrid(SharedRows);

impl Source for WallpaperGrid {
    fn key(&self) -> &str {
        "wallpaper"
    }

    fn prop(&mut self, name: &str) -> Option<Value> {
        (name == "size").then(|| Value::Choice("small".to_owned()))
    }

    fn event(&mut self, _name: &str) -> Event {
        Event::None
    }

    fn binding(&mut self, _name: &str) -> Option<BoundValue> {
        None
    }

    fn children(&mut self, _part: &str) -> Vec<tilo_ui_base::widget::Element> {
        Vec::new()
    }

    fn components(
        &mut self,
        _part: &str,
        _read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<usize, String> {
        Ok(0)
    }

    fn rows(&mut self, part: &str) -> Option<SharedRows> {
        (part == "items").then(|| Rc::clone(&self.0))
    }
}

/// The grid, built over `rows` as the Settings view gives it.
fn wallpaper_grid(rows: SharedRows) -> MediaGrid {
    let props = MediaGridProps::from_source(&mut WallpaperGrid(rows)).expect("the grid reads");
    MediaGrid::from_props("wallpaper", props)
}

/// The Settings window's Appearance page: the wallpaper picker's grid of wide cards in a
/// section of a scrolling page, as the view lays it out.
fn appearance_page(rows: SharedRows, viewport: (u32, u32)) -> Driver {
    use tilo_ui_app::widget::{Page, Section};
    let page = Page::new().full_width().section(Box::new(Section::titled(
        "Wallpaper",
        vec![Box::new(wallpaper_grid(rows))],
    )));
    Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(page),
        viewport,
        Theme::dark(),
    )
}

/// The widths a strip window gives the page, the page keeping a gutter each side: the
/// narrowest that holds two cards a line, the next that holds three, the session's own window,
/// and a wide one.
const NARROW_WINDOWS: [u32; 4] = [388, 518 + 48, 604, 760];

/// The wallpaper picker lays out in the narrow column the Settings window gives it: its frames
/// settle, no layout is skipped, and the pictures stand as cards.
#[test]
fn the_wallpaper_grid_lays_out_on_the_appearance_page_at_every_narrow_width() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    for width in NARROW_WINDOWS {
        for count in [6, 16, 30] {
            let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(count)));
            let mut window = appearance_page(rows, (width, 784));
            assert!(
                settle_within(&mut window, 60),
                "the {count}-card grid at {width}px settles"
            );
            assert_eq!(
                window.take_skip_report(),
                None,
                "the {count}-card grid is laid out at {width}px"
            );
            assert!(
                !cards(&window).is_empty(),
                "the pictures stand as cards at {width}px"
            );
        }
    }
}

/// The window's rows arrive after the list asks for them: the grid settles with them, and the
/// cards that came stand in lines of the window's width.
#[test]
fn the_wallpaper_grid_settles_as_its_pictures_arrive() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    for width in [388, 604] {
        for count in [6, 16] {
            let rows: SharedRows = Rc::new(RefCell::new(LazyWallpapers::of(count)));
            let mut window = appearance_page(rows, (width, 784));
            assert!(
                settle_within(&mut window, 60),
                "the {count}-card grid settles as its rows arrive at {width}px"
            );
            assert_eq!(
                window.take_skip_report(),
                None,
                "the {count}-card grid is laid out as its rows arrive at {width}px"
            );
            assert!(
                !cards(&window).is_empty(),
                "the rows that arrived stand as cards at {width}px"
            );
        }
    }
}

/// A display of one and a half device pixels per point rounds each edge to another pixel: the
/// grid still settles, on the pixels its rows are drawn at.
#[test]
fn the_wallpaper_grid_settles_on_a_high_density_display() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    for width in [388, 604] {
        for count in [6, 16] {
            let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(count)));
            let mut window = appearance_page(rows, (width, 784));
            window
                .set_input_scale(1.5)
                .expect("a display of one and a half device pixels per point");
            assert!(
                settle_within(&mut window, 60),
                "the {count}-card grid settles at {width}px at 1.5x"
            );
            assert_eq!(
                window.take_skip_report(),
                None,
                "the {count}-card grid is laid out at {width}px at 1.5x"
            );
            assert!(!cards(&window).is_empty());
        }
    }
}

/// The same grid on its own, as the existing tests give it: at a narrow width its cards stand
/// two to a line, and the window settles.
#[test]
fn the_wallpaper_grid_lays_out_on_its_own_at_a_narrow_width() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(6)));
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        wallpaper_grid(rows),
        (340, 784),
        Theme::dark(),
    );
    assert!(
        settle_within(&mut window, 60),
        "the grid on its own at 340px settles"
    );
    assert_eq!(
        window.take_skip_report(),
        None,
        "the grid on its own is laid out at 340px"
    );
    let shown = cards(&window);
    let line = shown
        .iter()
        .take_while(|(_, rect)| (rect.y0 - shown[0].1.y0).abs() < 0.5)
        .count();
    assert_eq!(line, 2, "two cards to a line at 340px: {shown:?}");
}

/// The Appearance page with a section after the wallpaper picker, as a settings page holds one:
/// what stands under the grid tells where the grid's content ends.
fn page_with_section_after_the_grid(rows: SharedRows, viewport: (u32, u32)) -> Driver {
    use tilo_ui_app::widget::{Page, Section, Text};
    let page = Page::new().full_width().section(Box::new(Section::titled(
        "Wallpaper",
        vec![Box::new(wallpaper_grid(rows))],
    )));
    let page = page.section(Box::new(Section::titled(
        "Colour",
        vec![Box::new(Text::new(
            "Pick a colour for the window's background.",
        ))],
    )));
    Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(page),
        viewport,
        Theme::dark(),
    )
}

/// The rects of every widget named `name` in the window, the outer before what it holds.
fn widgets(window: &Driver, name: &str) -> Vec<Rect> {
    fn walk(node: &InspectionNode, name: &str, out: &mut Vec<Rect>) {
        if node.widget == name {
            let [x, y, w, h] = node.rect;
            out.push(Rect::new(x, y, x + w, y + h));
        }
        for child in &node.children {
            walk(child, name, out);
        }
    }
    let mut out = Vec::new();
    walk(&window.inspection().root, name, &mut out);
    out
}

/// How many of the cards stand in the first line.
fn first_line(shown: &[(String, Rect)]) -> usize {
    let Some((_, first)) = shown.first() else {
        return 0;
    };
    shown
        .iter()
        .take_while(|(_, rect)| (rect.y0 - first.y0).abs() < 0.5)
        .count()
}

/// The page ends where the pictures end: the grid's box is as tall as its cards, and the
/// section under it stands the page's section gap below them.
#[test]
fn the_page_ends_where_the_wallpaper_grid_does() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let gap = f64::from(Theme::dark().tokens.spacing.rhythm.group);
    for width in [388, 604] {
        let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(6)));
        let mut window = page_with_section_after_the_grid(rows, (width, 784));
        assert!(
            settle_within(&mut window, 60),
            "the page at {width}px settles"
        );
        assert_eq!(window.take_skip_report(), None, "the page at {width}px");
        let grid = widgets(&window, "MediaGrid");
        assert_eq!(grid.len(), 1, "one grid on the page at {width}px");
        let shown = cards(&window);
        assert!(
            !shown.is_empty(),
            "the pictures stand as cards at {width}px"
        );
        let pictures_end = shown
            .iter()
            .map(|(_, rect)| rect.y1)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (grid[0].y1 - pictures_end).abs() < 1.5,
            "the grid's box ends where its pictures do at {width}px: {:?} then {pictures_end}",
            grid[0]
        );
        let sections = widgets(&window, "Section");
        assert_eq!(sections.len(), 2, "two sections at {width}px");
        assert!(
            (sections[1].y0 - grid[0].y1 - gap).abs() < 1.5,
            "the section after the grid stands one section gap below it at {width}px: {:?} then {:?}",
            grid[0],
            sections[1]
        );
    }
}

/// A library of ten thousand pictures scrolls through line after line in its window: every step
/// settles, no layout is skipped, and each step lays the window out once more, not once a pass.
#[test]
fn a_long_wallpaper_grid_scrolls_without_remounting_each_pass() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(10_000)));
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        wallpaper_grid(rows),
        (604, 784),
        Theme::dark(),
    );
    assert!(settle_within(&mut window, 60), "the library loads");
    assert_eq!(window.take_skip_report(), None, "the library is laid out");
    window.hover_at(302.0, 392.0);
    let first = cards(&window)
        .first()
        .map(|(name, _)| name.clone())
        .expect("a picture stands");
    let mut built_most = 0;
    for step in 0..6 {
        window.scroll(0.0, -6.0);
        assert!(
            settle_within(&mut window, 600),
            "scroll step {step} settles"
        );
        assert_eq!(
            window.take_skip_report(),
            None,
            "scroll step {step} lays the window out"
        );
        assert!(!window.frame_owed(), "scroll step {step} rests");
        built_most = built_most.max(cards(&window).len());
    }
    assert!(built_most < 400, "at most {built_most} pictures are built");
    assert!(
        cards(&window).iter().all(|(name, _)| *name != first),
        "the scroll leaves the first pictures behind"
    );
}

/// The wallpaper picker's own library scrolls with the page it stands on: every step of the page
/// settles and nothing is skipped on the way.
#[test]
fn a_wallpaper_grid_scrolls_with_the_page_it_stands_on() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(30)));
    let mut window = appearance_page(rows, (604, 784));
    assert!(settle_within(&mut window, 60), "the page loads");
    assert_eq!(window.take_skip_report(), None, "the page is laid out");
    window.hover_at(302.0, 600.0);
    let top = widgets(&window, "MediaGrid")[0].y0;
    for step in 0..3 {
        window.scroll(0.0, -6.0);
        assert!(
            settle_within(&mut window, 600),
            "page scroll step {step} settles"
        );
        assert_eq!(
            window.take_skip_report(),
            None,
            "page scroll step {step} lays the window out"
        );
    }
    let moved = widgets(&window, "MediaGrid")[0].y0;
    assert!(
        moved < top,
        "the page scrolled the grid up: {top} then {moved}"
    );
}

/// The first turn of a wheel over the picker moves the page it stands on: the grid shows every
/// card it holds, so it has nothing of its own to scroll and leaves the wheel to the page.
#[test]
fn the_first_wheel_over_the_wallpaper_grid_scrolls_the_page() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(30)));
    let mut window = appearance_page(rows, (604, 784));
    assert!(settle_within(&mut window, 60), "the page loads");
    window.hover_at(302.0, 600.0);
    let top = widgets(&window, "MediaGrid")[0].y0;
    window.scroll(0.0, -6.0);
    assert!(settle_within(&mut window, 600), "the scroll settles");
    let moved = widgets(&window, "MediaGrid")[0].y0;
    assert!(
        moved < top - 1.0,
        "the page scrolled the grid up: {top} then {moved}"
    );
}

/// How many wheel turns a scroll through the library may take: far past what ten thousand need.
const SCROLL_STEPS: usize = 200;

/// The `q` quantile of `samples` (0.5 the median, 0.95 the near-worst).
fn quantile(samples: &mut [f64], q: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    let Some(last) = samples.len().checked_sub(1) else {
        return 0.0;
    };
    samples[((last as f64) * q).round() as usize]
}

/// A library of ten thousand cards costs what a person feels: the frame that first stands it,
/// and each frame of a scroll through it from the first card to the last. The line is what a
/// paired run reads its metrics from, and the bounds catch a scroll that stopped being one.
#[test]
#[ignore = "timed: the grid-scroll check runs it"]
fn ten_thousand_cards_scroll_from_top_to_bottom_within_a_frame() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(10_000)));

    let wall = std::time::Instant::now();
    let mut window = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(wallpaper_grid(rows)),
        (1000, 700),
        Theme::dark(),
    );
    assert!(
        settle_within(&mut window, 600),
        "the library's first frame stands"
    );
    let first_ms = wall.elapsed().as_secs_f64() * 1000.0;

    // Each frame's own work, by the profiler the app keeps for a window's frames.
    window.begin_profiling();
    window.hover_at(500.0, 350.0);
    let mut reached = false;
    for _ in 0..SCROLL_STEPS {
        window.scroll(0.0, -60.0);
        live_frames(&mut window, 600);
        reached = cards(&window)
            .iter()
            .any(|(name, rect)| name == "Wallpaper 9999" && rect.y0 < 700.0 && rect.y1 > 0.0);
        if reached {
            break;
        }
    }
    let samples = window.take_profile_samples();
    assert!(
        reached,
        "the scroll reaches the last of ten thousand cards in {SCROLL_STEPS} turns"
    );
    let mut per_frame: Vec<f64> = samples
        .iter()
        .map(|sample| sample.total_us as f64 / 1000.0)
        .collect();
    assert!(
        per_frame.len() >= 50,
        "the scroll ran {} frames, too few to measure",
        per_frame.len()
    );
    let p50 = quantile(&mut per_frame, 0.5);
    let p95 = quantile(&mut per_frame, 0.95);
    eprintln!(
        "grid of 10000: first frame {first_ms:.1} ms | scroll frame p50 {p50:.2} ms | \
         scroll frame p95 {p95:.2} ms over {} frames",
        per_frame.len()
    );
    assert!(
        first_ms < 120_000.0,
        "the first frame takes {first_ms:.1} ms, past 2 min"
    );
    assert!(p50 < 5_000.0, "frame p50 {p50:.2} ms, past 5 s");
    assert!(p95 < 10_000.0, "frame p95 {p95:.2} ms, past 10 s");
}
/// A window widened from a narrow column to a wider one lays the library out at the columns the
/// new width holds, and settles there.
#[test]
fn a_wallpaper_grid_settles_as_the_window_widens() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(16)));
    let mut window = appearance_page(rows, (388, 784));
    assert!(settle_within(&mut window, 60), "the narrow window settles");
    assert_eq!(
        window.take_skip_report(),
        None,
        "the narrow window is laid out"
    );
    let narrow = first_line(&cards(&window));
    assert!(narrow >= 1, "pictures stand at 388px");
    window
        .resize((604, 784))
        .expect("the window widens to 604px");
    assert!(settle_within(&mut window, 60), "the wide window settles");
    assert_eq!(
        window.take_skip_report(),
        None,
        "the wide window is laid out"
    );
    let wide = first_line(&cards(&window));
    assert!(
        wide > narrow,
        "the wider window holds {wide} pictures a line, more than {narrow} at 388px"
    );
}

/// Run every frame the window owes, as a live window does, checking each lays out: a frame due
/// now runs at once, and one due later is waited for. How many ran.
fn live_frames(window: &mut Driver, most: usize) -> usize {
    let mut frames = 0;
    loop {
        assert!(frames < most, "the window rests inside {most} frames");
        if window.frame_owed() {
            let _ = window.poll_frame();
            assert_eq!(
                window.take_skip_report(),
                None,
                "frame {frames} is laid out"
            );
            frames += 1;
            continue;
        }
        match window.next_frame() {
            Some(at) => {
                let _ = window.park_until(at);
            }
            None => return frames,
        }
    }
}

/// A wheel turned over the picker is a run of frames, not a settled step: the grid lays itself
/// out on every one of them, with no motion held still, and none is skipped.
#[test]
fn the_wallpaper_grid_lays_out_on_every_frame_of_a_scroll() {
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(30)));
    let mut window = appearance_page(rows, (604, 784));
    window.relayout();
    assert_eq!(window.take_skip_report(), None, "the page is laid out");
    window.hover_at(302.0, 600.0);
    window.scroll(0.0, -6.0);
    let frames = live_frames(&mut window, 600);
    assert!(
        frames > 1,
        "the scroll runs over more than one frame, not {frames}"
    );
}

/// The cards a grid shows, by index, in the order they stand.
fn shown_cards(window: &Driver) -> Vec<(usize, Rect)> {
    let mut shown: Vec<(usize, Rect)> = cards(window)
        .into_iter()
        .filter_map(|(name, rect)| Some((name.strip_prefix("card ")?.parse().ok()?, rect)))
        .collect();
    shown.sort_by_key(|(index, _)| *index);
    shown
}

/// Bring `index`'s card whole into the grid's view: the wheel turned by the lines that reach it,
/// the way a person flings through a long grid, and then the row itself asked to come into view.
fn show_card(window: &mut Driver, index: usize) -> bool {
    let view = 700.0;
    // What a wheel line moves, learnt from the turns themselves: the first turn only has to get
    // near, and each turn after it measures what the one before moved.
    let mut per_line = 120.0_f64;
    for _ in 0..32 {
        let shown = shown_cards(window);
        let Some(rect) = shown
            .iter()
            .find_map(|(at, rect)| (*at == index).then_some(*rect))
        else {
            let lines: usize = shown
                .iter()
                .take_while(|(_, rect)| (rect.y0 - shown[0].1.y0).abs() < 0.5)
                .count()
                .max(1);
            let first = shown[0].0;
            let last = shown.last().map_or(first, |(at, _)| *at);
            let line = shown[0].1.height() + f64::from(Theme::dark().tokens.spacing.rhythm.group);
            // The lines between the cards shown and the one asked for: back towards the top where
            // it stands above them, on towards the foot where it stands below.
            let rows = if index > last {
                (index - last).div_ceil(lines) as f64
            } else {
                -((first.saturating_sub(index)).div_ceil(lines) as f64)
            };
            let near = (rows.abs() * line - view / 2.0).max(line / 2.0);
            let turn = (near / per_line).max(1.0);
            // A wheel turned towards the card: negative lines move the rows up the view.
            window.scroll(0.0, if rows > 0.0 { -turn } else { turn });
            if !settle_within(window, 600) {
                return false;
            }
            let moved = shown_cards(window)
                .first()
                .map_or(0.0, |(at, _)| *at as f64 - first as f64)
                .abs()
                * line
                / lines as f64;
            if turn > 2.0 && moved > 0.0 {
                per_line = moved / turn;
            }
            continue;
        };
        if rect.y0 >= -0.5 && rect.y1 <= view + 0.5 {
            return true;
        }
        // It stands, part above or below the view: the row asked to come into view lands it, and
        // the wheel turns out what the row's own estimate left over.
        let name = format!("card {index}");
        window
            .perform_semantic_named(
                &name,
                Some(&format!("key:{name}")),
                &tilo_ui_base::a11y::Action::ScrollIntoView,
            )
            .expect("the grid brings the row into view");
        if !settle_within(window, 600) {
            return false;
        }
        let after = shown_cards(window)
            .iter()
            .find_map(|(at, rect)| (*at == index).then_some(*rect));
        let Some(after) = after else {
            return false;
        };
        if after.y0 >= -0.5 && after.y1 <= view + 0.5 {
            return true;
        }
        let over = if after.y0 < -0.5 {
            after.y0
        } else {
            after.y1 - view
        };
        window.scroll(0.0, -over / per_line);
        if !settle_within(window, 600) {
            return false;
        }
    }
    false
}

/// Assert the grid's cards run on without a missing index, no card clips or overlaps another,
/// and no line stands further than the grid's `gap` below the one before it.
fn assert_lines_whole(window: &Driver, gap: f64, what: &str) {
    let shown = shown_cards(window);
    assert!(!shown.is_empty(), "the grid shows cards {what}");
    for pair in shown.windows(2) {
        assert_eq!(
            pair[1].0,
            pair[0].0 + 1,
            "the cards run on without a missing index {what}: {} then {}",
            pair[0].0,
            pair[1].0
        );
    }
    for (at, (_, a)) in shown.iter().enumerate() {
        for (_, b) in &shown[at + 1..] {
            assert!(
                a.x1 <= b.x0 + 0.5
                    || b.x1 <= a.x0 + 0.5
                    || a.y1 <= b.y0 + 0.5
                    || b.y1 <= a.y0 + 0.5,
                "no card clips or overlaps another {what}: {a:?} and {b:?}"
            );
        }
    }
    let mut line: Option<(f64, f64)> = None;
    for (index, rect) in &shown {
        if line.is_none_or(|(top, _)| (rect.y0 - top).abs() > 0.5) {
            if let Some((_, bottom)) = line {
                assert!(
                    rect.y0 - bottom <= gap + 0.5,
                    "a line stands no further than {gap} px below the last one {what}, at card \
                     {index}: {bottom} then {}",
                    rect.y0
                );
            }
            line = Some((rect.y0, rect.y1));
        } else if let Some((_, bottom)) = &mut line {
            *bottom = bottom.max(rect.y1);
        }
    }
}

/// A screen reader can reach a mounted card beyond the clip. It has no wheel
/// to finish revealing the rest of the line after ScrollIntoView.
#[test]
fn a_reader_reveals_a_whole_card_in_either_direction() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let library = Rc::new(RefCell::new(Library {
        keys: (0..10_000).map(|card| format!("card {card}")).collect(),
        asked: Vec::new(),
        changes: Vec::new(),
    }));
    let props = MediaGridProps::from_source(&mut Grid(library)).expect("the grid reads");
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        MediaGrid::from_props("library", props),
        (1280, 700),
        Theme::dark(),
    );
    assert!(settle_within(&mut window, 600));
    let shown = shown_cards(&window);
    let first_below = shown
        .iter()
        .find(|(_, rect)| rect.y0 >= 700.0)
        .expect("a line mounted below the viewport")
        .0;
    let last_above = shown
        .iter()
        .take_while(|(_, rect)| rect.y0 == shown[0].1.y0)
        .last()
        .expect("a first line")
        .0;
    assert!(last_above > 0);
    for index in [first_below, last_above, first_below] {
        let name = format!("card {index}");
        window
            .perform_semantic_named(
                &name,
                Some(&format!("key:{name}")),
                &tilo_ui_base::a11y::Action::ScrollIntoView,
            )
            .expect("the reader can address the mounted card");
        assert!(settle_within(&mut window, 600));
        let (_, rect) = shown_cards(&window)
            .into_iter()
            .find(|(at, _)| *at == index)
            .expect("the requested card stays mounted");
        assert!(
            rect.y0 >= -0.5 && rect.y1 <= 700.5,
            "{name} must be fully visible after one request: {rect:?}"
        );
    }
}

/// Ten thousand cards, scrolled by a reader's own scroll-into-view to the middle and the end:
/// the lines run on whole at every width, no card clips or overlaps another, and the last card
/// stands whole in the window.
#[test]
fn a_grid_of_ten_thousand_keeps_its_lines_whole_from_the_middle_to_the_end() {
    // What arrives fades in: the grid is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let gap = f64::from(Theme::dark().tokens.spacing.rhythm.group);
    for width in [320, 390, 1280] {
        let library = Rc::new(RefCell::new(Library {
            keys: (0..10_000).map(|card| format!("card {card}")).collect(),
            asked: Vec::new(),
            changes: Vec::new(),
        }));
        let props = MediaGridProps::from_source(&mut Grid(library)).expect("the grid reads");
        let mut window = Driver::for_root(
            tilo_ui_app::State::new(),
            MediaGrid::from_props("library", props),
            (width, 700),
            Theme::dark(),
        );
        assert!(
            settle_within(&mut window, 600),
            "the grid rests at {width}px"
        );
        window.hover_at(f64::from(width) / 2.0, 350.0);
        assert!(
            show_card(&mut window, 5_000),
            "the grid shows card 5000 at {width}px"
        );
        assert_lines_whole(&window, gap, &format!("at the middle, {width}px wide"));
        assert!(
            shown_cards(&window).len() < 200,
            "the grid lays out what it shows at {width}px, not the whole library"
        );
        assert!(
            show_card(&mut window, 9_999),
            "the grid shows card 9999 at {width}px"
        );
        assert_lines_whole(&window, gap, &format!("at the end, {width}px wide"));
        let last = shown_cards(&window)
            .into_iter()
            .find_map(|(index, rect)| (index == 9_999).then_some(rect))
            .expect("the last card stands");
        assert!(
            last.x0 >= -0.5
                && last.x1 <= f64::from(width) + 0.5
                && last.y0 >= -0.5
                && last.y1 <= 700.5,
            "the last card stands whole in the window at {width}px: {last:?}"
        );
    }
}

/// The most the Appearance page's first frame over ten thousand wallpapers takes, in ms. Five
/// paired rounds on one node stood it in 19.0 to 23.3 ms, and single runs of the suite in up to
/// 28.8: the bound is three and a half times the slowest, room for a busy node.
const IN_PAGE_FIRST_FRAME_MS: f64 = 100.0;

/// The most one wheel turn of that page takes to rest, in ms. The same rounds' slowest turns
/// were 102.7 to 107.1 ms, and a single run's 128.9: the bound is three times the slowest. A
/// grid that grows with what it mounts takes over 11 s for one turn.
const IN_PAGE_TURN_MS: f64 = 400.0;

/// The Appearance page with ten thousand wallpapers: its first frame stands the lines of cards
/// the window shows, not the library, and every wheel turn over the grid moves the page, which
/// carries the grid to its last card with a band of cards mounted at every turn.
#[test]
fn a_ten_thousand_card_grid_in_a_page_mounts_its_window_and_the_page_scrolls_to_its_end() {
    // What arrives fades in: the page is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(10_000)));
    let wall = std::time::Instant::now();
    let mut window = appearance_page(rows, (1000, 700));
    assert!(
        settle_within(&mut window, 600),
        "the page's first frame rests"
    );
    let first_ms = wall.elapsed().as_secs_f64() * 1000.0;
    let first = cards(&window).len();
    window.hover_at(500.0, 350.0);
    let (mut slowest_ms, mut most, mut carried) = (0.0_f64, 0, true);
    let mut reached = None;
    for turn in 0..SCROLL_STEPS * 2 {
        let top = widgets(&window, "MediaGrid")[0].y0;
        let wall = std::time::Instant::now();
        window.scroll(0.0, -60.0);
        assert!(settle_within(&mut window, 600), "page turn {turn} rests");
        slowest_ms = slowest_ms.max(wall.elapsed().as_secs_f64() * 1000.0);
        let shown = cards(&window);
        most = most.max(shown.len());
        reached = shown
            .iter()
            .any(|(name, rect)| name == "Wallpaper 9999" && rect.y0 >= -0.5 && rect.y1 <= 700.5)
            .then_some(turn);
        // Until the last card stands, each turn is the page's: it moves the grid up the window.
        carried &= reached.is_some() || widgets(&window, "MediaGrid")[0].y0 < top - 1.0;
        if reached.is_some() {
            break;
        }
    }
    eprintln!(
        "grid of 10000 in a page: first frame {first_ms:.1} ms | slowest page turn \
         {slowest_ms:.1} ms | {first} cards on the first frame | at most {most} | card 9999 at \
         turn {reached:?}"
    );
    assert!(
        first <= 36,
        "the first frame mounts the five lines the window shows and a line past them, not \
         {first} cards"
    );
    assert!(
        reached.is_some() && carried,
        "the page's own scroll carries the grid to its last card at every turn: reached at \
         {reached:?}, every turn the page's: {carried}"
    );
    assert!(
        most < 60,
        "the grid mounts a band of the library at every turn, not {most} cards"
    );
    assert!(
        first_ms < IN_PAGE_FIRST_FRAME_MS,
        "the first frame stands in {first_ms:.1} ms, past {IN_PAGE_FIRST_FRAME_MS} ms"
    );
    assert!(
        slowest_ms < IN_PAGE_TURN_MS,
        "the slowest page turn rests in {slowest_ms:.1} ms, past {IN_PAGE_TURN_MS} ms"
    );
}

/// Ten thousand wallpapers in a page, scrolled from the first card to the last: each layout pass
/// walks the heights the grid has kept at most once, however many cards it measured in it, so a
/// turn near card 9999 places the cards it measured at the cost of a turn near the top.
#[test]
fn a_page_turn_places_the_cards_it_measured_once_from_the_top_to_card_9999() {
    // What arrives fades in: the page is held to its layout settling, not to the fade's clock.
    let _settled = tilo_ui_base::motion::testing::settled();
    let rows: SharedRows = Rc::new(RefCell::new(Wallpapers::of(10_000)));
    let mut window = appearance_page(rows, (1000, 700));
    assert!(settle_within(&mut window, 600), "the page rests");
    window.hover_at(500.0, 350.0);
    let mut reached = false;
    let mut turns = Vec::new();
    for turn in 0..SCROLL_STEPS * 2 {
        let before = tilo_ui_base::widget::counts::read();
        let wall = std::time::Instant::now();
        window.scroll(0.0, -60.0);
        assert!(settle_within(&mut window, 600), "page turn {turn} rests");
        let ms = wall.elapsed().as_secs_f64() * 1000.0;
        let after = tilo_ui_base::widget::counts::read();
        let (rebuilds, passes) = (
            after.prefix_rebuilds - before.prefix_rebuilds,
            after.passes - before.passes,
        );
        turns.push((rebuilds, passes, ms));
        reached = cards(&window)
            .iter()
            .any(|(name, rect)| name == "Wallpaper 9999" && rect.y0 >= -0.5 && rect.y1 <= 700.5);
        if reached {
            break;
        }
    }
    assert!(reached, "the page reaches card 9999");
    let (top, end) = (
        turns[..5].to_vec(),
        turns[turns.len() - 6..turns.len() - 1].to_vec(),
    );
    eprintln!("page turns near the top {top:?} | near card 9999 {end:?} (rebuilds, passes, ms)");
    for (turn, (rebuilds, passes, _)) in turns.iter().enumerate() {
        assert!(
            rebuilds <= passes,
            "page turn {turn} walks the kept heights {rebuilds} times in {passes} layout passes"
        );
    }
}
