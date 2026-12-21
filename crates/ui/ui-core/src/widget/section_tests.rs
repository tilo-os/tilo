//! A header's title, in the lines its box has for it.
use super::*;

use crate::widget::scrollable::test_support::host_solve;
use tilo_ui_base::widget::Widget;

/// Every text box in `widget`, in tree order.
fn texts(widget: &dyn Widget, out: &mut Vec<Rect>) {
    if widget.name() == "Text" {
        out.push(widget.get_rect());
    }
    widget.for_each_child(&mut |child| texts(child, out));
}

/// The title's own box in a header laid out at `width`.
fn title_rect(header: SectionHeader, width: f32) -> Rect {
    let mut place = tilo_ui_controls::widget::Container::new()
        .with_no_padding()
        .with_width(width)
        .with_child(header.into_element());
    host_solve(&mut place, width, 200.0);
    let mut found = Vec::new();
    texts(&place, &mut found);
    *found.first().expect("the header holds its title")
}

/// A group's or a card's name may take the two lines its box has for it, so a name one line
/// cannot say is read whole rather than elided at once; a page's heading stays one band.
#[test]
fn a_groups_name_takes_two_lines_and_a_headings_one() {
    let long = "Screenshots for the documentation";
    let group = title_rect(SectionHeader::group(long), 90.0);
    let line = title_rect(SectionHeader::group("Short"), 90.0).height();
    assert!(
        group.height() > line * 1.5,
        "a group's long name wraps onto a second line: {group:?} against one line of {line}"
    );

    let heading = title_rect(SectionHeader::heading(long), 90.0);
    assert!(
        (heading.height() - line).abs() < 3.0,
        "a page's heading keeps one band: {heading:?} against {line}"
    );
    assert!(
        group.height() > heading.height() * 1.5,
        "the group's name says more lines than the page's heading: {group:?} against {heading:?}"
    );
}

/// Rows that lead with different things — a glyph column and none — share one leading column, so
/// their titles start at one edge.
#[test]
fn a_run_of_rows_shares_its_widest_leading_column() {
    use crate::widget::ListRow;
    use tilo_ui_base::text_render::TextRenderer;
    use tilo_ui_base::theme::Theme;

    let mut section = Section::new(vec![
        Box::new(ListRow::new("a", "Ada").leading_empty(true)),
        Box::new(ListRow::new("b", "Grace")),
    ]);
    section.sync_rows(&mut TextRenderer::new(), &Theme::dark());
    let widths: Vec<Option<f64>> = section
        .parts
        .children
        .iter_mut()
        .filter_map(Section::row_mut)
        .map(|row| row.shared_leading_for_tests())
        .collect();
    assert!(
        widths[0].is_some(),
        "a run shares its widest leading column"
    );
    assert_eq!(
        widths[0], widths[1],
        "both rows start their titles at one edge"
    );
}

/// A line between two rows is no break in the leading column: the section shares one column, so
/// the row that leads with nothing starts its title where the row with a face does.
#[test]
fn a_section_shares_its_leading_column_across_a_line_between_rows() {
    use crate::widget::ListRow;
    use tilo_ui_base::text_render::TextRenderer;
    use tilo_ui_base::theme::Theme;
    use tilo_ui_controls::widget::Text;

    let mut section = Section::new(vec![
        Box::new(ListRow::new("a", "Ada").avatar("Ada", "ada")),
        Box::new(Text::new("A line between")),
        Box::new(ListRow::new("b", "Grace")),
    ]);
    section.sync_rows(&mut TextRenderer::new(), &Theme::dark());
    let widths: Vec<Option<f64>> = section
        .parts
        .children
        .iter_mut()
        .filter_map(Section::row_mut)
        .map(|row| row.shared_leading_for_tests())
        .collect();
    assert!(
        widths[0].is_some_and(|width| width > 0.0),
        "the section shares the face column"
    );
    assert_eq!(
        widths[0], widths[1],
        "a line between two rows is no break in the leading column"
    );
}

/// Fixed-height headings share a surface with their first row. A long
/// workspace name must not paint into that row or over its count.
#[test]
fn a_list_heading_keeps_long_names_inside_its_band() {
    use tilo_ui_base::offscreen::OffscreenRenderer;
    let mut renderer = OffscreenRenderer::new(180, 120);
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    for theme in [Theme::light(), Theme::dark().with_text_scale(1.5)] {
        let mut draw = |title: &str, turn: f64| {
            let mut scene = vello::Scene::new();
            SectionHeaderFace::group(title)
                .trailing_count(Some(42))
                .paint_band(
                    &mut PaintCtx::new(&mut scene, Affine::IDENTITY, &mut text, &theme),
                    Rect::new(28.0, 0.0, 168.0, 48.0),
                    Interaction::default(),
                    turn,
                );
            renderer.render(&scene, theme.tokens.colors.surfaces.content)
        };
        let short = draw("A", 0.0);
        let long = draw(
            "A very long project name\nwith a second line and more words",
            0.0,
        );
        let turned = draw("A", 0.5);
        assert_ne!(short, long);
        assert_ne!(short, turned);
        for y in 0..120 {
            for x in 0..180 {
                if y >= 48 || x >= 146 {
                    assert_eq!(
                        OffscreenRenderer::sample(&short, 180, x, y),
                        OffscreenRenderer::sample(&long, 180, x, y),
                        "outside the title at {x}, {y}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_group_badge_yields_to_the_title_when_the_band_is_too_narrow() {
    use tilo_ui_base::offscreen::OffscreenRenderer;
    let mut renderer = OffscreenRenderer::new(260, 64);
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    for theme in [Theme::light(), Theme::dark().with_text_scale(1.5)] {
        let mut draw = |right: f64, header: SectionHeaderFace<'_>| {
            let mut scene = vello::Scene::new();
            header.paint_band(
                &mut PaintCtx::new(&mut scene, Affine::IDENTITY, &mut text, &theme),
                Rect::new(28.0, 0.0, right, 48.0),
                Interaction::default(),
                1.0,
            );
            renderer.render(&scene, theme.tokens.colors.surfaces.content)
        };
        let header = SectionHeaderFace::group("Today");
        let counted = header.clone().count(10_000);
        assert_ne!(draw(240.0, header.clone()), draw(240.0, counted.clone()));
        assert_eq!(draw(76.0, header), draw(76.0, counted));
    }
}
