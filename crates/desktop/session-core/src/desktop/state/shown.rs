//! Where the windows the shell shows stand, as the last layout left them: the whole of each window,
//! and the bounds of the tab it shows. Every display shows a strip of its own, so that is every row
//! the shell draws, not only the one the person works in.
use std::collections::HashMap;

use tilo_desktop_model::{LayoutKind, StripId, TileContent};
use ui::floating_layer::{FLOAT_CARD_MARGIN, FLOAT_CARD_SIZE};
use ui::kurbo::Rect;
use ui::widget::{HANDLE_SLOT_PX, STRIP_BOTTOM_GUTTER_PX, STRIP_EDGE_GUTTER_PX, STRIP_TOP_GAP_PX};

use super::{DesktopHandle, GroupId, Shared, TabId, displays, floats};

impl DesktopHandle {
    /// Where each window the shell draws draws its active tab, in the surface's coordinates, as of
    /// the last layout. Hidden tabs are absent, and so is a window whose display shows another
    /// strip than its own.
    pub fn shown_tabs(&self) -> Vec<(TabId, Rect)> {
        self.shared.borrow().shown_tabs.content()
    }

    /// Where the shell that draws the windows itself stood each tab's content, in the surface's
    /// coordinates: a tilolang shell lays its wells out in its own views, and each window stands in
    /// its tab's well. What the windows offer by name is found there from now on, and a tab not in
    /// `placed` is not drawn. Whether that moved anything.
    pub fn place_contents(&self, placed: HashMap<TabId, Rect>) -> bool {
        let mut shared = self.shared.borrow_mut();
        if shared.placed.as_ref() == Some(&placed) {
            return false;
        }
        // The initial layout may already have revealed the active group using
        // the policy's widths. Reveal it once with the shell's row measurements.
        // Later placement reports include the person's own pans.
        if shared.placed.is_none() {
            for pan in shared.pans.values_mut() {
                pan.revealed = None;
            }
        }
        shared.shown_tabs.place(&placed);
        shared.placed = Some(placed);
        true
    }

    /// Where each tab's client has drawn its own surface, in the surface's coordinates: the room
    /// the compositor holds its last commit in. A control the app describes outside it stands on
    /// no pixels the person can point at, so it is offered to no pointer: the tab's controls are
    /// listed only inside this room. Whether that moved anything.
    pub fn place_drawn_contents(&self, drawn: HashMap<TabId, Rect>) -> bool {
        let mut shared = self.shared.borrow_mut();
        if shared.drawn_contents.as_ref() == Some(&drawn) {
            return false;
        }
        shared.drawn_contents = Some(drawn);
        true
    }

    /// Where each drawn window's active tab stands, in the surface's coordinates, as of the last
    /// layout: the tab's content where it has laid out, and the whole window where it has not (a
    /// window this device shows but has not opened, whose position an offset on it still means
    /// something across). Hidden tabs are absent.
    pub fn shown_tiles(&self) -> Vec<(TabId, Rect)> {
        self.shared.borrow().shown_tabs.tiles()
    }

    /// Whether a window the shell draws shows `item` of `app` in the tab in front, as of the last
    /// layout: the window it opened on ([`DesktopHandle::set_window_items`]) stands on screen, so
    /// what lands in the item is before the person.
    #[must_use]
    pub fn shows_item(&self, app: &str, item: &str) -> bool {
        let shown = self.shown_tabs();
        let items = self.shared.borrow().items.clone();
        self.read(|tree| {
            tree.tabs().any(|tab| {
                items.get(&tab.id).is_some_and(|opened| opened == item)
                    && shown.iter().any(|(id, _)| *id == tab.id)
                    && tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                        .is_some_and(|id| tilo_desktop_model::apps::app_ids_match(&id, app))
            })
        })
    }

    /// Each window floating over the shell, and the rect the shell draws over the windows under it
    /// for that window — its bar, its body and the shadow that lifts it, whole and opaque — in the
    /// surface's coordinates, as of the last draw. A window that has not finished fading in is
    /// absent: what the shell draws of it yet lets the windows it covers show through.
    pub fn float_covers(&self) -> Vec<(TabId, Rect)> {
        self.shared.borrow().float_covers.clone()
    }

    /// The application the window of `tab` runs, or `None` for a window that is not an
    /// application's.
    #[must_use]
    pub fn app_of(&self, tab: TabId) -> Option<String> {
        crate::desktop::host::records::app_of(&self.shared.borrow().tree, tab).map(str::to_owned)
    }

    /// Where the whole window of `tab` stands — its bar, and the tab's content in it — in the
    /// surface's coordinates, as of the last layout: where a menu for it hangs from.
    #[must_use]
    pub fn window_rect(&self, tab: TabId) -> Option<Rect> {
        self.shared.borrow().shown_tabs.window_rect(tab)
    }
}

/// Where a window the shell draws stands, and the bounds of the tab it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownTab {
    /// The tab the window shows: the active one of its bar.
    pub tab: TabId,
    /// The window group's own id, which a picture of it is named by.
    pub group: GroupId,
    /// The window's whole frame: its bar, and the tab's content in it.
    pub window: Rect,
    /// The bounds of the tab's content, once its window laid it out.
    pub content: Option<Rect>,
    /// Whether the window floats over the shell rather than laid out in its strip.
    pub floated: bool,
}

/// What one strip holds, window by window, as the last layout left it.
#[derive(Debug, Default, PartialEq)]
pub struct ShownTabs(pub Vec<ShownTab>);

impl ShownTabs {
    /// These windows and `other` 's together: every row the shell draws. A window in both (a group
    /// on its way from one strip to another) keeps `other` 's place, the row drawn over it.
    #[must_use]
    pub fn and(mut self, other: Self) -> Self {
        for shown in other.0 {
            match self.0.iter_mut().find(|have| have.tab == shown.tab) {
                Some(have) => *have = shown,
                None => self.0.push(shown),
            }
        }
        self
    }

    /// Stand each window's content where the shell that draws the windows placed it: a tab it
    /// gave no place is not drawn, whatever the layout reckoned.
    fn place(&mut self, placed: &HashMap<TabId, Rect>) {
        for shown in &mut self.0 {
            shown.content = placed.get(&shown.tab).copied();
        }
    }

    /// Where each window draws its active tab: absent while its app's window is not laid out.
    pub fn content(&self) -> Vec<(TabId, Rect)> {
        self.0
            .iter()
            .filter_map(|shown| Some((shown.tab, shown.content?)))
            .collect()
    }

    /// Where each window of the shown strip's active tab stands: the tab's content where its window
    /// laid one out, and the whole window where it has not. A window shown without its content laid
    /// out (one this device has open bit does not draw here) still has a place on the shell, and
    /// what is drawn on its tile — another person's pointer — keeps meaning there.
    pub fn tiles(&self) -> Vec<(TabId, Rect)> {
        self.0
            .iter()
            .map(|shown| (shown.tab, shown.content.unwrap_or(shown.window)))
            .collect()
    }

    /// Where the whole window of `tab` stands, its bar and content together.
    pub fn window_rect(&self, tab: TabId) -> Option<Rect> {
        let shown = self.0.iter().find(|shown| shown.tab == tab)?;
        Some(shown.window)
    }
}

impl DesktopHandle {
    /// The app of `tab` left a sideways wheel to the shell: its content did not scroll with it, so
    /// the strip its window is on moves by `travel` logical pixels, positive toward later windows,
    /// as the wheel over the strip's own canvas does. What the app scrolled with itself never
    /// arrives here, so a gesture is never split between its content and the strip: the app decided
    /// at its first event ([`tilo_ui_base::widget::sideways_travel`], and the app's own server of an event it
    /// left).
    pub fn sideways_wheel(&self, tab: TabId, travel: f64) {
        let mut shared = self.shared.borrow_mut();
        shared.sideways.push((tab, travel));
        // Where the windows are is nothing the workspace publishes: the shell draws the moved strip
        // in the frame this asks for, and nothing else.
        shared.wake.wake();
    }
}

/// The height of the area a host lays the shell out on before it names a display: a 16:10 display
/// as wide as the viewport ([`DesktopHandle::set_viewport_width`]).
const UNNAMED_DISPLAY_ASPECT: f64 = 10.0 / 16.0;

/// How far one strip shown on one display is panned, and the window it last brought into view
/// there: a strip pans to the window the person moves to, and stays where they panned it until
/// they move to another.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StripPan {
    /// How far the strip's windows are moved left, in logical pixels.
    pub scroll: f64,
    /// The window last brought into view.
    pub revealed: Option<GroupId>,
    /// How much of the strip the display shows, and how wide its windows stand: what a pan
    /// moves within, and what the navigation snapshot presents.
    pub viewport: f64,
    pub content: f64,
    /// The furthest the strip scrolls: `content` less `viewport`, never below zero.
    pub max: f64,
}

/// One strip as one display shows it: the windows it lays out there, in order, over `area`.
struct Section {
    strip: StripId,
    display: Option<u32>,
    area: Rect,
    groups: Vec<GroupId>,
}

/// The area the shell is laid out on for `display`: that display, or with none named the display
/// the person works on, else the one the host last named first, else the viewport.
#[must_use]
pub fn work_area(shared: &Shared, display: Option<u32>) -> Rect {
    let named = display.and_then(|id| shared.displays.iter().find(|shown| shown.id == id));
    let focused = shared.tree.outputs.focused_display();
    named
        .or_else(|| {
            shared
                .displays
                .iter()
                .find(|shown| Some(shown.id) == focused)
        })
        .or_else(|| shared.displays.iter().find(|shown| shown.primary))
        .or_else(|| shared.displays.first())
        .map_or_else(
            || {
                let width = shared.viewport_width.max(1.0);
                Rect::new(0.0, 0.0, width, (width * UNNAMED_DISPLAY_ASPECT).round())
            },
            crate::desktop::display_rect,
        )
}

/// Every strip the shell shows, one section per display it is shown on.
fn sections(shared: &Shared) -> Vec<Section> {
    let tree = &shared.tree;
    if tree.is_partitioned() {
        return displays::display_strips(tree)
            .into_iter()
            .flat_map(|plan| {
                plan.displays
                    .iter()
                    .map(|display| Section {
                        strip: plan.strip,
                        display: Some(*display),
                        area: work_area(shared, Some(*display)),
                        groups: plan
                            .groups
                            .iter()
                            .copied()
                            .filter(|group| plan.assignment.get(group) == Some(display))
                            .collect(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    let Some(strip) = tree.active_strip_id() else {
        return Vec::new();
    };
    let groups = floats::workspace_with(tree, strip)
        .and_then(|workspace| workspace.strips.iter().find(|held| held.id == strip))
        .map(|held| held.window_groups.iter().map(|group| group.id).collect())
        .unwrap_or_default();
    vec![Section {
        strip,
        display: None,
        area: work_area(shared, None),
        groups,
    }]
}

/// The strip the window `group` is laid out in and the work area it is laid out on: what a float of
/// it is placed against.
pub fn section_holding(shared: &Shared, group: GroupId) -> Option<(StripId, Rect)> {
    sections(shared)
        .into_iter()
        .find(|section| section.groups.contains(&group))
        .map(|section| (section.strip, section.area))
}

/// The offset that brings the window spanning `x0..x1` of a strip's canvas into a view `width`
/// wide panned to `scroll`, with `max` travel: clear of the view's edges by
/// the gap between two windows, its start first when it is wider than the view, and flush with
/// either end of the strip when it is within a gutter of it.
fn revealing(scroll: f64, x0: f64, x1: f64, width: f64, max: f64) -> f64 {
    let wide = x1 - x0;
    let margin = HANDLE_SLOT_PX.min((width - wide).max(0.0) / 2.0);
    let (left, right) = (scroll + margin, scroll + width - margin);
    let mut to = scroll;
    if wide > right - left {
        to += x0 - left;
    } else if x1 > right {
        to += x1 - right;
    } else if x0 < left {
        to -= left - x0;
    }
    if to > 0.0 && to <= STRIP_EDGE_GUTTER_PX + 0.5 && x1 <= width - margin + 0.5 {
        to = 0.0;
    } else if to < max && to >= max - STRIP_EDGE_GUTTER_PX - 0.5 && x0 - max >= margin - 0.5 {
        to = max;
    }
    to.clamp(0.0, max)
}

/// Lay out every strip the shell shows from the tree: each window where its strip puts it on its
/// display, panned to the window the person moved to, and each window floating over the shell
/// where the workspace holds it. The windows a host places and the ones it tiers by what is in
/// view read this ([`DesktopHandle::shown_tabs`], [`DesktopHandle::float_covers`]). Whether
/// anything moved.
pub fn lay_out(shared: &mut Shared) -> bool {
    let reveal_asked = std::mem::take(&mut shared.reveal_asked);
    let mut laid = Laid::default();
    for section in sections(shared) {
        lay_out_section(shared, &section, &reveal_asked, &mut laid);
    }
    let mut shown = ShownTabs(laid.shown);
    if let Some(placed) = &shared.placed {
        shown.place(placed);
    }
    let moved = shared.shown_tabs != shown
        || shared.float_covers != laid.covers
        || shared.pans != laid.pans;
    shared.shown_tabs = shown;
    shared.float_covers = laid.covers;
    shared.pans = laid.pans;
    moved
}

/// What one layout gathers across the strips the shell shows.
#[derive(Default)]
struct Laid {
    shown: Vec<ShownTab>,
    covers: Vec<(TabId, Rect)>,
    pans: std::collections::HashMap<(StripId, Option<u32>), StripPan>,
}

/// Lay out the windows of one strip on one display into `laid`.
fn lay_out_section(
    shared: &Shared,
    section: &Section,
    reveal_asked: &[(StripId, GroupId)],
    laid: &mut Laid,
) {
    let Some(workspace) = floats::workspace_with(&shared.tree, section.strip) else {
        return;
    };
    let Some(strip) = workspace
        .strips
        .iter()
        .find(|held| held.id == section.strip)
    else {
        return;
    };
    let area = section.area;
    let groups: Vec<&tilo_desktop_model::WindowGroup> = section
        .groups
        .iter()
        .filter_map(|id| strip.window_groups.iter().find(|group| group.id == *id))
        .collect();
    let floating = floats::floats_of(shared, section.strip, floats::area_of(area));
    let top = area.y0 + shared.top_overlay + STRIP_TOP_GAP_PX;
    let bottom = (area.y1 - STRIP_BOTTOM_GUTTER_PX).max(top + 1.0);
    let bar = ui::widget::tabs::TAB_BAR_HEIGHT.min(bottom - top);
    let framed = |group: &tilo_desktop_model::WindowGroup, window: Rect, floated: bool| ShownTab {
        tab: group.active_tab,
        group: group.id,
        window,
        content: Some(Rect::new(window.x0, window.y0 + bar, window.x1, window.y1)),
        floated,
    };
    // A window covering its display, or one the person maximised, is the one its display shows:
    // the others on it are out of sight until it gives the display back, and the row is kept
    // scrolled where the person left it for when it does.
    let key = (section.strip, section.display);
    if let Some(pan) = shared.pans.get(&key) {
        laid.pans.insert(key, *pan);
    }
    let fullscreen = shared.tree.fullscreen_group();
    if let Some(group) = groups.iter().find(|group| Some(group.id) == fullscreen) {
        laid.shown.push(ShownTab {
            content: Some(area),
            ..framed(group, area, false)
        });
        return;
    }
    if let Some(group) = groups
        .iter()
        .find(|group| shared.tree.maximized_here(group))
    {
        let window = Rect::new(
            area.x0 + STRIP_EDGE_GUTTER_PX,
            top,
            area.x1 - STRIP_EDGE_GUTTER_PX,
            bottom,
        );
        laid.shown.push(framed(group, window, false));
        return;
    }
    let in_strip: Vec<&tilo_desktop_model::WindowGroup> = groups
        .iter()
        .copied()
        .filter(|group| !floating.contains_key(&group.id))
        .collect();
    let spans = section_spans(
        &in_strip,
        workspace.layout.kind,
        area.width(),
        shared.placed.as_ref().map(|_| f64::from(shared.pan_rem)),
    );
    let pan = pan_section(shared, section, &spans, reveal_asked);
    laid.pans.insert(key, pan);
    if workspace.layout.kind == LayoutKind::Canvas {
        // A place of a canvas keeps the point the person put it at: its window stands there,
        // never at the run's.
        for group in in_strip {
            if let Some(place) = workspace.layout.place_of(group.id) {
                laid.shown
                    .push(framed(group, on_area(floats::rect_of(place), area), false));
            }
        }
    } else {
        for (group, (_, x0, x1)) in in_strip.iter().zip(spans) {
            let window = Rect::new(
                area.x0 + x0 - pan.scroll,
                top,
                area.x0 + x1 - pan.scroll,
                bottom,
            );
            laid.shown.push(framed(group, window, false));
        }
    }
    for group in groups {
        let Some(at) = floating.get(&group.id) else {
            continue;
        };
        laid.shown.push(framed(group, *at, true));
        // What the shell draws whole over the windows under a floating window: its card, once a
        // window fills it. A place still waiting for its window draws nothing over them.
        let filled = group.tabs.iter().any(|tab| {
            tab.id == group.active_tab && matches!(tab.tile, TileContent::Foreign { .. })
        });
        if filled {
            laid.covers.push((group.active_tab, *at));
        }
    }
}

/// Present the pan of the strip the person works on beside the tree: how far it is scrolled, the
/// view its windows are seen through and how far it may scroll. The navigation snapshot and the
/// `pan` verb read it, and a host that pans a strip by a swipe presents it here. A workspace's
/// layout says what its places keep, not how the shell shows it: a canvas kind is shown as the
/// strip's run by the strips style, so its front strip has a pan like any other.
pub fn present_pan(shared: &mut Shared) {
    let Some(strip) = shared.tree.active_strip_id() else {
        let mut next = shared.presentation.clone();
        next.pan = None;
        shared.present(next);
        return;
    };
    let focused = shared.tree.outputs.focused_display();
    let pan = focused
        .and_then(|display| shared.pans.get(&(strip, Some(display))).copied())
        .or_else(|| shared.pans.get(&(strip, None)).copied())
        .or_else(|| {
            shared
                .pans
                .iter()
                .find_map(|((shown, _), pan)| (*shown == strip).then_some(*pan))
        });
    // The row is drawn as the shell draws it — each window at the share of the row its width
    // names, never narrower than the `44rem` its bar, its tabs and an app need, with the `1.5rem`
    // gap between two — so the pan beside the tree measures the extent the row really scrolls,
    // whatever the strip's own cells resolve to.
    let mut next = shared.presentation.clone();
    next.pan = pan.map(|pan| {
        let (content, max) = row_extent(shared, strip, pan.viewport);
        crate::desktop::navigation::DesktopPan {
            workspace: shared.tree.active.to_string(),
            strip: strip.0.to_string(),
            offset: pan.scroll.clamp(0.0, max),
            viewport: pan.viewport,
            content,
            max,
            // The strip's motion is the shell's own drawing now: the desktop has no frame to
            // coast it into, so it presents where the pan stands, never a motion in flight.
            moving: false,
        }
    });
    shared.present(next);
}

/// How wide the row `strip` is drawn, and how far it scrolls, on a view `viewport` wide: the
/// extent the strips style draws and the extent it pans, so the navigation snapshot's `max` is
/// what the row really scrolls.
pub(crate) fn row_extent(shared: &Shared, strip: StripId, viewport: f64) -> (f64, f64) {
    let weights: Vec<f64> = floats::workspace_with(&shared.tree, strip)
        .and_then(|workspace| workspace.strips.iter().find(|held| held.id == strip))
        .map(|held| {
            held.window_groups
                .iter()
                .filter(|group| !is_floating(&shared.tree, group.id))
                .map(|group| f64::from(group.width.permille()))
                .collect()
        })
        .unwrap_or_default();
    row_extent_of(&weights, viewport, f64::from(shared.pan_rem))
}

/// [`row_extent`] over the row's windows' `weights`.
fn row_extent_of(weights: &[f64], viewport: f64, rem: f64) -> (f64, f64) {
    let shares = row_shares(weights, viewport, rem);
    let content = shares.last().map_or(0.0, |(at, wide)| at + wide);
    (content, (content - viewport).max(0.0))
}

/// Whether `group` floats over its row: a floated window stands over the shell, not in the row,
/// and names no width of the row's.
fn is_floating(tree: &tilo_desktop_model::Layout, group: GroupId) -> bool {
    tree.workspaces
        .iter()
        .any(|workspace| workspace.layout.float_of(group).is_some())
}

/// The widest a window of a row is drawn, in rem: the `44rem` the strips style keeps every window
/// it shares out.
const ROW_WINDOW_LEAST_REM: f64 = 44.0;
/// The room between two windows of a row, in rem: the strips style's `1.5rem` gap.
const ROW_GAP_REM: f64 = 1.5;

/// The windows of a row across `viewport`, by their `weights`, in order: each takes its weight's
/// share of the room the gaps leave, and a window whose share falls under the least the row keeps
/// is held at it, the rest sharing what is left — what a flex row with those floors draws. A rem
/// is `rem` pixels. Each window's left edge and width, in the row's pixels.
fn row_shares(weights: &[f64], viewport: f64, rem: f64) -> Vec<(f64, f64)> {
    let gap = ROW_GAP_REM * rem;
    let least = ROW_WINDOW_LEAST_REM * rem;
    let n = weights.len();
    let gaps = f64::from(u32::try_from(n.saturating_sub(1)).unwrap_or(u32::MAX));
    let mut room = (viewport - gap * gaps).max(0.0);
    let mut widths: Vec<f64> = vec![0.0; n];
    let mut open: Vec<usize> = (0..n).collect();
    while !open.is_empty() {
        let left: f64 = open.iter().filter_map(|at| weights.get(*at)).sum();
        let share = |weight: f64| {
            if left > 0.0 {
                room * weight / left
            } else {
                0.0
            }
        };
        let (floored, sharing): (Vec<usize>, Vec<usize>) = open.iter().copied().partition(|at| {
            weights
                .get(*at)
                .is_some_and(|weight| share(*weight) < least)
        });
        if floored.is_empty() {
            for at in sharing {
                if let (Some(weight), Some(width)) = (weights.get(at), widths.get_mut(at)) {
                    *width = share(*weight);
                }
            }
            open.clear();
            break;
        }
        for at in &floored {
            if let Some(width) = widths.get_mut(*at) {
                *width = least;
            }
        }
        let frozen = f64::from(u32::try_from(floored.len()).unwrap_or(u32::MAX));
        room = (room - least * frozen).max(0.0);
        open = sharing;
    }
    let mut x = 0.0;
    widths
        .into_iter()
        .map(|wide| {
            let at = x;
            x += wide + gap;
            (at, wide)
        })
        .collect()
}

/// `at`, a place on the canvas of the work area `area`, in the surface's coordinates.
fn on_area(at: Rect, area: Rect) -> Rect {
    Rect::new(
        area.x0 + at.x0,
        area.y0 + at.y0,
        area.x0 + at.x1,
        area.y0 + at.y1,
    )
}

/// The windows on this display, in the pixels the row pans through. A split
/// needs the same width floor and gaps as `row_of_windows` and `row_extent`.
/// Otherwise a focused window can have its trailing controls outside the display
/// even after the desktop reports it has panned all the way to that window.
fn section_spans(
    groups: &[&tilo_desktop_model::WindowGroup],
    kind: LayoutKind,
    viewport: f64,
    shell_rem: Option<f64>,
) -> Vec<(GroupId, f64, f64)> {
    if kind == LayoutKind::Strips
        && groups.len() > 1
        && let Some(rem) = shell_rem
    {
        let weights: Vec<_> = groups
            .iter()
            .map(|group| f64::from(group.width.permille()))
            .collect();
        return groups
            .iter()
            .zip(row_shares(&weights, viewport, rem))
            .map(|(group, (left, width))| (group.id, left, left + width))
            .collect();
    }
    // Without a shell placing the contents, the window policy draws the
    // requested widths with its own gutters. Canvas and lone windows use
    // that placement too.
    let usable = (viewport - 2.0 * STRIP_EDGE_GUTTER_PX).max(1.0);
    let mut x = STRIP_EDGE_GUTTER_PX;
    groups
        .iter()
        .map(|group| {
            let width = group.width.resolve_in_strip(usable, groups.len() == 1);
            let span = (group.id, x, x + width);
            x += width + HANDLE_SLOT_PX;
            span
        })
        .collect()
}

/// How far the strip of `section`, its windows at `spans` of its canvas, is panned now: to the
/// window asked into view since the last layout, else to the window the person moved to, else
/// where it was.
fn pan_section(
    shared: &Shared,
    section: &Section,
    spans: &[(GroupId, f64, f64)],
    reveal_asked: &[(StripId, GroupId)],
) -> StripPan {
    let width = section.area.width();
    // Both ends have the same gutter. A split runs flush to the edges.
    let gutter = spans.first().map_or(0.0, |(_, x0, _)| *x0);
    let end = spans.last().map_or(0.0, |(_, _, x1)| *x1);
    let max = (end + gutter - width).max(0.0);
    let mut pan = shared
        .pans
        .get(&(section.strip, section.display))
        .copied()
        .unwrap_or_default();
    let laid_here = |group: GroupId| spans.iter().any(|span| span.0 == group);
    let active = shared
        .tree
        .active_group_for(section.strip)
        .filter(|group| laid_here(*group));
    let asked = reveal_asked
        .iter()
        .rev()
        .find(|(strip, group)| *strip == section.strip && laid_here(*group))
        .map(|(_, group)| *group);
    let moved_to = active.filter(|group| pan.revealed != Some(*group));
    if let Some((_, x0, x1)) = asked
        .or(moved_to)
        .and_then(|target| spans.iter().find(|span| span.0 == target))
    {
        pan.scroll = revealing(pan.scroll, *x0, *x1, width, max);
    }
    if active.is_some() {
        pan.revealed = active;
    }
    pan.max = max;
    pan.viewport = width;
    pan.content = width + pan.max;
    pan.scroll = pan.scroll.clamp(0.0, pan.max);
    pan
}

/// The room the card of a window opened over the shell takes beside the window it opened next to:
/// the card, and the margin it keeps on either side.
#[must_use]
pub fn float_card_room() -> f64 {
    FLOAT_CARD_SIZE.0 + 2.0 * FLOAT_CARD_MARGIN
}
