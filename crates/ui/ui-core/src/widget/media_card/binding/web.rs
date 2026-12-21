//! A responsive HTML title and byline above the same print as the native jacket.
use super::{Affine, Color, Jacket, Print, Rect, Shape};
use crate::widget::color_swatch::swatch_css_color;
use std::fmt::Write as _;
use tilo_ui_base::{page_css::escape, theme::Theme, widget::initials_for_name};
use vello::kurbo::PathEl;

struct Svg<'a>(&'a mut String);

impl Svg<'_> {
    // The 1000-unit view box keeps curves smooth at shelf sizes without
    // serialising full double-precision coordinates for every petal.
    fn path(&mut self, transform: Affine, shape: &impl Shape) {
        self.0.push_str(" d=\"");
        let scale = transform.determinant().abs().sqrt();
        for el in shape.path_elements(0.25 / scale) {
            let _ = match transform * el {
                PathEl::MoveTo(p) => write!(self.0, "M{:.0} {:.0}", p.x, p.y),
                PathEl::LineTo(p) => write!(self.0, "L{:.0} {:.0}", p.x, p.y),
                PathEl::QuadTo(p, q) => {
                    write!(self.0, "Q{:.0} {:.0} {:.0} {:.0}", p.x, p.y, q.x, q.y)
                }
                PathEl::CurveTo(p, q, r) => write!(
                    self.0,
                    "C{:.0} {:.0} {:.0} {:.0} {:.0} {:.0}",
                    p.x, p.y, q.x, q.y, r.x, r.y
                ),
                PathEl::ClosePath => self.0.write_char('Z'),
            };
        }
        self.0.push_str("\"/>");
    }
}

impl Print for Svg<'_> {
    fn transform(&self) -> Affine {
        Affine::IDENTITY
    }
    fn solid(&mut self, transform: Affine, color: Color, shape: &impl Shape) {
        let _ = write!(self.0, r#"<path fill="{}""#, swatch_css_color(color));
        self.path(transform, shape);
    }
    fn outline(&mut self, width: f64, transform: Affine, color: Color, shape: &impl Shape) {
        let _ = write!(
            self.0,
            r#"<path fill="none" stroke="{}" stroke-width="{:.1}""#,
            swatch_css_color(color),
            width * transform.determinant().abs().sqrt()
        );
        self.path(transform, shape);
    }
}

pub(crate) fn write_jacket(out: &mut String, theme: &Theme, title: &str, author: Option<&str>) {
    let jacket = Jacket::new(theme, title);
    let classic = if jacket.seed & 1024 == 0 {
        " classic"
    } else {
        ""
    };
    let _ = write!(
        out,
        r#"<span class="w-jacket{classic}" style="background:{};color:{}"><svg viewBox="0 0 1000 1500" focusable="false">"#,
        swatch_css_color(jacket.cloth),
        swatch_css_color(jacket.ink)
    );
    jacket.illustrate(&mut Svg(out), Rect::new(0., 0., 1000., 1500.));
    out.push_str("</svg>");
    if let Some(author) = author {
        let size = match title.chars().count() {
            0..=24 => "12.5",
            25..=38 => "10.3",
            _ => "8.5",
        };
        let _ = write!(
            out,
            r#"<span style="font-size:{size}cqw">{}</span><small>{}</small>"#,
            escape(title),
            escape(author)
        );
    } else {
        let _ = write!(out, "<span>{}</span>", escape(&initials_for_name(title)));
    }
    out.push_str("</span>");
}
