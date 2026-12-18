//! A read-only paragraph owns its inline markup. Keep it together when
//! patching so the offsets of a changed run never apply to old text.
use super::{Element, Page, act, escape};
use std::fmt::Write as _;
use tilo_ui_base::a11y::{AccessNode, BlockFace, InlineLink, InlineStyle};

fn tag(style: InlineStyle) -> &'static str {
    match style {
        InlineStyle::Bold => "strong",
        InlineStyle::Italic => "em",
        InlineStyle::Code => "code",
        InlineStyle::Underline => "u",
        InlineStyle::Strike => "s",
        InlineStyle::Subscript => "sub",
        InlineStyle::Superscript => "sup",
    }
}

impl Page {
    pub(super) fn paragraph_words(&mut self, key: &str, node: &AccessNode) -> String {
        let text = node.value.as_deref().unwrap_or_default();
        let Some(BlockFace::Inline(runs)) = &node.block_face else {
            return escape(text);
        };
        let mut out = String::new();
        let mut start = 0;
        let mut runs = runs.iter().peekable();
        while let Some(&first) = runs.peek() {
            let link = first.link.as_ref();
            let mut words = String::new();
            let offset = start;
            while let Some(run) = runs.next_if(|run| run.link.as_ref() == link) {
                let Some(part) = text.get(start..run.end) else {
                    return escape(text);
                };
                for style in &run.styles {
                    let _ = write!(words, "<{}>", tag(*style));
                }
                words.push_str(&escape(part));
                for style in run.styles.iter().rev() {
                    let _ = write!(words, "</{}>", tag(*style));
                }
                start = run.end;
            }
            let mut element = match link {
                Some(InlineLink::Web(url)) if crate::widget::marks::opens_safely(url) => {
                    let mut anchor = Element::new("a");
                    anchor.attr("href", url.trim_start());
                    anchor
                }
                Some(InlineLink::Action(target)) => {
                    let mut button = Element::new("button");
                    button.id = Some(self.id_targeted(&format!("{key}/link/{offset}"), target));
                    button.attr("type", "button");
                    act(&mut button, "activate", Some(target));
                    button
                }
                _ => {
                    out.push_str(&words);
                    continue;
                }
            };
            element.own = words;
            element.write(&mut out);
        }
        if start == text.len() {
            out
        } else {
            escape(text)
        }
    }
}
