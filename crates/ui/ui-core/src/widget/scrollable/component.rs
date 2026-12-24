//! [`Scrollable`] as a described component: a column's body that scrolls.

use tilo_ui_base::widget::Element;
use tilo_ui_base::{component::Component, component::Described, component::Event};
use tilo_ui_base::{component::PartViews, component::Value};

use super::Scrollable;

/// A body that scrolls under its column's fixed header, showing the part of the content the
/// column fits.
#[derive(Component, Default)]
#[component(name = "Scroll", role = "ScrollView", label = "label")]
pub struct ScrollProps {
    /// Open at the end of the content and stay there while it grows, unless the person scrolled
    /// away: a transcript, whose newest line is last.
    pub follow_end: bool,
    /// Scroll sideways instead: a row wider than its column, such as a board's lists.
    pub across: bool,
    /// One row or column of controls, such as a dock. Keep its scroll indicator compact,
    /// follow keyboard focus and let an ordinary wheel travel along the strip.
    pub strip: bool,
    /// Scroll both ways, for a 2D surface wider and taller than its column (a board of strips);
    /// takes precedence over `across`.
    pub both: bool,
    /// Show the bar for as long as the content overflows, not only while it is scrolled: a card
    /// held to a height whose words go on below it, so the person sees there is more.
    pub shows_bar: bool,
    /// Fill the height of the room it is given rather than standing as tall as its content: a page
    /// whose scroller takes the window, where a row of cards stands as tall as its cards.
    pub fill_height: bool,
    /// Limit a content-sized viewport to this many logical pixels. Zero
    /// leaves it uncapped. A column that fills its parent uses that height.
    pub max_height: f64,
    /// Stand the content in the middle of the room when it fits in it, and at its top when it is
    /// taller and scrolls: a prompt, whose few lines sit centred, or an empty state.
    pub centre: bool,
    /// What the region holds, for assistive technology: Tab stops on a region whose content
    /// overflows and announces it ("Identity setup, step 2 of 4: Protect").
    pub label: Option<String>,
    /// Scroll a control that takes the keyboard into view: a form held to a card's height, whose
    /// next field Tab reaches below the fold. Scrolling away from the same control stays put.
    pub reveals_focus: bool,
    /// Keep the descendant that names itself this (`Widget::kept_in_view`) in view when the one
    /// that is named changes: the front strip of a row a person pans, brought into view as they
    /// move between windows.
    #[component(data)]
    pub keep: Option<String>,
    /// How often the window was asked for a place: a new count shows `keep` again, though its
    /// name is the same and the person scrolled away from it. The window counts it; a view
    /// never writes it.
    pub asks: i64,
    /// What the content stands for: the page a sidebar chose, the item a list opened. When it
    /// stands for another, the region shows the new one from its top, not where the last was
    /// left; while it stands for the same one, an edit keeps the place the person scrolled to.
    #[component(data)]
    pub shows: Option<String>,
    /// Another part of the content came on screen: carries the part shown, in the content's
    /// own logical pixels from its top left corner, as its left, top, width and height. It fires
    /// once a frame at most and only when that part moved
    /// ([`Scrollable::set_on_in_view`]).
    #[component(event(value = Vec<f64>))]
    pub in_view: Event,
    /// What scrolls.
    #[component(part(default))]
    pub content: Option<Element>,
}

impl ScrollProps {
    pub(crate) fn height_limit(&self) -> Option<f32> {
        let px = self.max_height as f32;
        (!self.fill_height && px.is_finite() && px > 0.0).then_some(px)
    }
}

/// Have `scroll` tell `in_view` the part of its content on screen as it moves.
fn wire_in_view(scroll: &mut Scrollable, in_view: Event) {
    if in_view.is_none() {
        return;
    }
    scroll.set_on_in_view(Some(Box::new(move |shown| {
        in_view.fire(Some(Value::List(
            [shown.x0, shown.y0, shown.width(), shown.height()]
                .into_iter()
                .map(Value::Float)
                .collect(),
        )));
    })));
}

impl Described for Scrollable {
    type Props = ScrollProps;

    fn from_props(_key: &str, props: ScrollProps) -> Self {
        let limit = props.height_limit();
        let ScrollProps {
            follow_end,
            across,
            strip,
            both,
            shows_bar,
            fill_height,
            max_height: _,
            centre,
            label,
            reveals_focus,
            keep,
            asks,
            shows,
            in_view,
            content,
        } = props;
        let mut scroll = if both {
            Self::new(super::ScrollAxis::Both)
        } else if across {
            Self::new_horizontal().with_content_min_viewport_width()
        } else {
            Self::new_vertical()
        };
        // Sideways, the edge that shows the view cuts it while more stands past: the fade says so.
        scroll.strip = strip && !both;
        if across || scroll.strip {
            scroll = scroll.with_edge_fade();
        }
        if follow_end {
            scroll = scroll.following_end();
        }
        if shows_bar {
            scroll = scroll.always_visible();
        }
        if fill_height {
            // A scroller that fills a column keeps its bar's gutter whether or not its content
            // happens to overflow this frame: that content's height follows its width, so a gutter
            // that comes and goes with the overflow makes the width, the content's height and the
            // overflow chase each other, and the frame never rests.
            scroll = scroll.with_stable_vertical_gutter();
        } else if let Some(px) = limit {
            scroll = scroll.with_max_height(px);
        } else {
            // The rule every box follows: it stands as tall as what it holds unless it is asked to
            // fill the room. A scroller that fills is the exception, not the first shape.
            scroll = scroll.fit_content_height();
        }
        if centre {
            scroll = scroll.centred(true);
        }
        if let Some(label) = label {
            scroll = scroll.with_label(label);
        }
        if reveals_focus || scroll.strip {
            scroll = scroll.with_focus_reveal();
        }
        if let Some(keep) = keep {
            scroll.keep_in_view_asked(keep, asks);
        }
        scroll.shows(shows);
        wire_in_view(&mut scroll, in_view);
        match content {
            Some(content) => scroll.with_child(content),
            None => scroll,
        }
    }

    fn set_props(&mut self, props: ScrollProps) -> bool {
        // How tall the scroller stands is part of how the view is built, not something one already
        // standing changes: a view that changes it is built again.
        let limit = props.height_limit();
        if (props.strip && !props.both) != self.strip
            || props.fill_height != self.max_height.is_none()
            || limit.is_some() != self.max_height.is_some_and(f32::is_finite)
            || props.centre != self.centre
        {
            return false;
        }
        if let Some(px) = limit {
            self.set_max_height(px);
        }
        let same_axis = if props.both {
            matches!(self.axis, super::ScrollAxis::Both)
        } else {
            matches!(
                (props.across, self.axis),
                (true, super::ScrollAxis::Horizontal) | (false, super::ScrollAxis::Vertical)
            )
        };
        if props.shows_bar == self.overlay {
            self.overlay = !props.shows_bar;
            self.bar_dirty = true;
        }
        self.label = props.label;
        self.reveal_focus = props.reveals_focus || self.strip;
        if let Some(keep) = &props.keep {
            self.keep_in_view_asked(keep.clone(), props.asks);
        }
        self.shows(props.shows);
        wire_in_view(self, props.in_view);
        props.follow_end == self.follow_end && same_axis
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "content").then_some(self as &mut dyn PartViews)
    }
}

impl PartViews for Scrollable {
    fn len(&self) -> usize {
        usize::from(self.child.is_some())
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        if index == 0 { self.child_mut() } else { None }
    }

    fn insert(&mut self, _index: usize, view: Element) {
        let _ = self.replace_child(view);
    }

    fn remove(&mut self, _index: usize) {
        let _ = self.replace_child(Box::new(tilo_ui_base::widget::Spacer::token(
            tilo_ui_base::tokens::SpacingStep::S0,
        )));
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        let _ = self.replace_child(view);
    }
}

#[cfg(test)]
mod tests {
    use super::{ScrollProps, Scrollable};
    use tilo_ui_base::component::Described;
    use tilo_ui_base::widget::Widget;

    fn name(scroll: &Scrollable) -> Option<String> {
        Widget::accessibility(scroll).and_then(|node| node.name)
    }

    #[test]
    fn a_named_region_says_what_it_holds_as_the_page_under_it_changes() {
        let mut scroll = Scrollable::from_props(
            "body",
            ScrollProps {
                label: Some("Identity setup, step 2 of 4: Protect".to_owned()),
                reveals_focus: true,
                shows_bar: true,
                ..ScrollProps::default()
            },
        );
        assert_eq!(
            name(&scroll).as_deref(),
            Some("Identity setup, step 2 of 4: Protect")
        );
        assert!(
            scroll.reveal_focus,
            "a form region scrolls the focused field into view"
        );
        assert!(!scroll.overlay, "the bar stays while the content overflows");

        assert!(scroll.set_props(ScrollProps {
            label: Some("Identity setup, step 3 of 4: Backup".to_owned()),
            shows_bar: true,
            ..ScrollProps::default()
        }));
        assert_eq!(
            name(&scroll).as_deref(),
            Some("Identity setup, step 3 of 4: Backup")
        );
        assert!(
            !scroll.reveal_focus,
            "a region that stops asking stops revealing"
        );

        assert!(scroll.set_props(ScrollProps {
            shows_bar: true,
            ..ScrollProps::default()
        }));
        assert_eq!(
            name(&scroll),
            None,
            "a region left unnamed is unnamed again"
        );
    }

    /// A scroller follows the rule every box follows: it stands as tall as what it holds. Only a
    /// page that takes the window says it fills the room. How tall it stands is how it is built,
    /// so a view that changes it is built again.
    #[test]
    fn a_scroller_stands_as_tall_as_its_content_unless_it_is_asked_to_fill() {
        use crate::widget::arrange::Stack;
        use crate::widget::scrollable::test_support::host_solve;
        use tilo_ui_controls::widget::Container;
        use tilo_ui_controls::widget::Text;

        fn find(widget: &dyn Widget, name: &str, out: &mut Vec<f64>) {
            if widget.name() == name {
                out.push(widget.get_rect().height());
            }
            widget.for_each_child(&mut |child| find(child, name, out));
        }

        fn height(fill_height: bool) -> f64 {
            let content = Stack::stack()
                .push(Box::new(Text::new("one line")))
                .push(Box::new(Text::new("another")));
            let scroll = Scrollable::from_props(
                "body",
                ScrollProps {
                    content: Some(Box::new(content)),
                    fill_height,
                    ..ScrollProps::default()
                },
            );
            let mut host = Container::new()
                .with_no_padding()
                .with_size(200.0, 300.0)
                .with_child(Box::new(scroll));
            host_solve(&mut host, 200.0, 300.0);
            let mut found = Vec::new();
            find(&host, "Scrollable", &mut found);
            *found.first().expect("the scroller stands")
        }

        let held = height(false);
        assert!(
            held < 150.0,
            "a 300-tall room holding two lines leaves the scroller their height: {held}"
        );
        let filling = height(true);
        assert!(
            (filling - 300.0).abs() < 1.0,
            "asked to fill, it takes the room: {filling}"
        );

        let mut scroll = Scrollable::from_props("body", ScrollProps::default());
        assert!(
            !scroll.set_props(ScrollProps {
                fill_height: true,
                ..ScrollProps::default()
            }),
            "a view that changes how tall it stands is built again"
        );
        assert!(
            scroll.set_props(ScrollProps::default()),
            "the same height is no rebuild"
        );
    }

    #[test]
    fn a_document_gives_up_vertical_space_before_it_scrolls() {
        use crate::widget::arrange::{Page, Stack};
        use crate::widget::scrollable::test_support::host_solve;
        use tilo_ui_base::widget::Spacer;

        let body = Stack::stack().push(Box::new(Spacer::fixed(410.)));
        let mut scroll = Scrollable::from_props(
            "document",
            ScrollProps {
                fill_height: true,
                content: Some(Box::new(Page::new().push(Box::new(body)))),
                ..Default::default()
            },
        );
        let mut layout = |height| {
            host_solve(&mut scroll, 320., height);
            let body = scroll.children()[0].children()[0].get_rect();
            assert_eq!(
                scroll.vertical_track().is_some(),
                f64::from(height) < body.height()
            );
            body
        };
        let tall = layout(720.);
        let short = layout(444.);
        let keyboard = layout(260.);
        assert!(short.y0 > 0. && short.y0 < tall.y0 && short.y1 < 444.);
        assert_eq!(short.x0, tall.x0);
        assert_eq!(short.width(), keyboard.width());
        assert_eq!(short.height(), keyboard.height());
        assert_eq!(layout(720.), tall);
    }

    #[test]
    fn a_centred_prompt_keeps_its_margins_as_the_keyboard_opens() {
        use crate::widget::arrange::{Align, Stack};
        use crate::widget::scrollable::test_support::host_solve;
        use tilo_ui_base::tokens::Rhythm;
        use tilo_ui_base::widget::Spacer;

        for persistent in [false, true] {
            let body = Stack::stack().push(Box::new(Spacer::fixed(240.)));
            let prompt = Stack::stack()
                .fill_width()
                .align(Align::Center)
                .padding(Rhythm::Section)
                .push(Box::new(body));
            let mut scroll = Scrollable::from_props(
                "prompt",
                ScrollProps {
                    fill_height: true,
                    centre: true,
                    shows_bar: persistent,
                    content: Some(Box::new(prompt)),
                    ..Default::default()
                },
            );
            let mut layout = |height| {
                host_solve(&mut scroll, 320., height);
                let body = scroll.children()[0].children()[0].get_rect();
                let centred = (body.center().x - scroll.get_rect().center().x).abs() < 1.;
                assert_eq!(centred, !persistent, "{body:?}");
                if height < 240. {
                    assert!(scroll.vertical_track().unwrap().x0 > body.x1);
                }
                (body.x0, body.x1)
            };
            assert_eq!(layout(480.), layout(180.));
        }
    }

    #[test]
    fn a_document_stays_centred_when_its_scrollbar_appears() {
        use crate::widget::arrange::{Page, Stack};
        use crate::widget::scrollable::test_support::host_solve;
        use tilo_ui_base::widget::Spacer;

        for width in [320.0, 960.0] {
            let column = |height| {
                let body = Stack::stack().push(Box::new(Spacer::fixed(height)));
                let mut scroll = Scrollable::from_props(
                    "document",
                    ScrollProps {
                        fill_height: true,
                        content: Some(Box::new(Page::new().push(Box::new(body)))),
                        ..Default::default()
                    },
                );
                host_solve(&mut scroll, width, 300.0);
                let page = scroll.children()[0];
                let body = page.children()[0].get_rect();
                let viewport = scroll.get_rect();
                assert!(
                    (body.center().x - viewport.center().x).abs() < 1.,
                    "{body:?} in {viewport:?}"
                );
                if height > 300.0 {
                    let track = scroll.vertical_track().expect("the long page scrolls");
                    assert!(track.x0 > body.x1, "{track:?} over {body:?}");
                } else {
                    assert!(scroll.vertical_track().is_none());
                }
                body.width()
            };
            assert_eq!(column(40.), column(900.));
        }
    }

    /// A view is told the part of the content on screen once a frame at most, only when it
    /// moved, and not again for a view built again over the same scroll.
    #[test]
    fn a_scroll_tells_the_part_of_its_content_on_screen_as_it_moves() {
        use crate::widget::scrollable::test_support::host_solve;
        use tilo_ui_base::component::{Event, Intent, Value};
        use tilo_ui_controls::widget::Container;

        fn find(widget: &mut dyn Widget) -> Option<&mut Scrollable> {
            if widget.name() == "Scrollable" {
                return widget.as_any_mut()?.downcast_mut::<Scrollable>();
            }
            widget.children_mut().into_iter().find_map(find)
        }

        let queue = tilo_ui_base::Intents::default();
        let props = || ScrollProps {
            fill_height: true,
            in_view: Event::View(Intent::new(&queue, "body", "in_view")),
            content: Some(Box::new(tilo_ui_base::widget::Spacer::fixed(1_000.0))),
            ..ScrollProps::default()
        };
        let mut host = Container::new()
            .with_no_padding()
            .with_size(200.0, 300.0)
            .with_child(Box::new(Scrollable::from_props("body", props())));
        let theme = tilo_ui_base::theme::Theme::dark();
        let frame = |host: &mut Container| {
            host_solve(host, 200.0, 300.0);
            let _ = crate::test_support::draw_widget(host, &theme);
        };
        let told = |queue: &tilo_ui_base::Intents<tilo_ui_base::component::Fired>| {
            queue
                .take()
                .into_iter()
                .map(|fired| match fired.value {
                    Some(Value::List(values)) => values
                        .into_iter()
                        .map(|value| match value {
                            Value::Float(number) => number,
                            other => panic!("a part is told in numbers: {other:?}"),
                        })
                        .collect::<Vec<_>>(),
                    other => panic!("a part is told as a list: {other:?}"),
                })
                .collect::<Vec<_>>()
        };

        frame(&mut host);
        let first = told(&queue);
        assert_eq!(first.len(), 1, "the first frame tells its part: {first:?}");
        let [x, y, width, height] = first[0][..] else {
            panic!("a part is its left, top, width and height: {first:?}");
        };
        assert_eq!((x, y), (0.0, 0.0));
        assert!(width > 0.0 && height > 0.0 && height < 1_000.0, "{first:?}");

        frame(&mut host);
        assert!(
            told(&queue).is_empty(),
            "a frame that moved nothing tells nothing"
        );

        let scroll = find(&mut host).expect("the scroll stands");
        scroll.set_offset_y(100.0);
        scroll.set_offset_y(300.0);
        frame(&mut host);
        frame(&mut host);
        let moved = told(&queue);
        assert_eq!(moved.len(), 1, "once a frame at most: {moved:?}");
        assert_eq!(moved[0][1], 300.0, "told where it landed: {moved:?}");

        // The view is built again over the same scroll: it hands the scroll its event again,
        // and the part on screen has not moved.
        let scroll = find(&mut host).expect("the scroll stands");
        assert!(scroll.set_props(props()));
        frame(&mut host);
        assert!(
            told(&queue).is_empty(),
            "a view built again is not told again"
        );
    }
}
