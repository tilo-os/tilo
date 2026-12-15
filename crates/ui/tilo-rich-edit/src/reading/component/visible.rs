//! Map the current spread to source passages in reading order.
use super::super::page::PageWindow;
use super::{Laid, LaidBlock, LayoutKind, Reading, ReadingMode, Rect};
use tilo_ui_base::a11y::{AccessNode, Role};

pub(super) struct Fragment<'a> {
    block: &'a LaidBlock,
    start: usize,
    end: usize,
    pub(super) bounds: Rect,
}

impl<'a> Fragment<'a> {
    fn new(window: &PageWindow, block: &'a LaidBlock) -> Option<Self> {
        if let Some(bounds) = window.math_bounds(block) {
            return Some(Self {
                block,
                start: 0,
                end: block.char_len,
                bounds,
            });
        }
        let mut runs = window.runs(block);
        let (first, mut bounds) = runs.next()?;
        let mut start = first.char_start;
        let mut end = start + first.char_len;
        // Visual order may differ from source order for bidirectional text.
        for (run, rect) in runs {
            start = start.min(run.char_start);
            end = end.max(run.char_start + run.char_len);
            bounds = bounds.union(rect);
        }
        Some(Self {
            block,
            start,
            end,
            bounds,
        })
    }

    fn text(&self) -> String {
        self.block
            .text
            .chars()
            .enumerate()
            .skip(self.start)
            .take(self.end - self.start)
            .map(|(i, c)| {
                if self.block.hard_breaks.binary_search(&i).is_ok() {
                    '\n'
                } else {
                    c
                }
            })
            .collect()
    }
}

impl Reading {
    pub(super) fn columns(&self, laid: &Laid, start: usize) -> impl Iterator<Item = (usize, Rect)> {
        let content = self.text_rect(laid);
        let (first, second) = match self.mode {
            ReadingMode::TwoUp => {
                let x = content.center().x;
                (
                    (
                        start,
                        Rect {
                            x1: x - 24.0,
                            ..content
                        },
                    ),
                    Some((
                        start + 1,
                        Rect {
                            x0: x + 24.0,
                            ..content
                        },
                    )),
                )
            }
            ReadingMode::Continuous => {
                let viewport = Rect {
                    y0: self.rect.y0,
                    y1: self.rect.y1,
                    ..content
                };
                ((usize::MAX, viewport), None)
            }
            ReadingMode::Paged => ((start, content), None),
        };
        std::iter::once(first).chain(second)
    }

    pub(super) fn windows(&self, laid: &Laid) -> impl Iterator<Item = PageWindow> {
        self.columns(laid, self.first_page())
            .filter_map(move |(page, rect)| {
                PageWindow::new(&laid.layout, page, rect, self.viewport_offset(laid))
            })
    }

    pub(super) fn visible_blocks<'a>(&self, laid: &'a Laid) -> impl Iterator<Item = Fragment<'a>> {
        self.windows(laid).flat_map(move |window| {
            window
                .blocks(&laid.layout)
                .iter()
                .filter_map(move |block| Fragment::new(&window, block))
        })
    }

    pub(super) fn document(&self, laid: &Laid) -> AccessNode {
        let mut node = AccessNode::new(Role::Document);
        let mut name = String::new();
        let mut previous = None;
        for fragment in self.visible_blocks(laid) {
            let block = fragment.block;
            if let Some((index, end)) = previous {
                if index != block.index || block.hard_breaks.binary_search(&end).is_ok() {
                    name.push('\n');
                } else if end < fragment.start {
                    name.push(' ');
                }
            }
            previous = Some((block.index, fragment.end));
            let text = fragment.text();
            name.push_str(&text);
            let role = match block.kind {
                LayoutKind::Heading => Role::Heading { level: block.level },
                LayoutKind::Separator => Role::StaticText,
                _ => Role::Paragraph,
            };
            node.children.push(
                AccessNode::new(role)
                    .with_name(text)
                    .with_bounds(fragment.bounds),
            );
        }
        node.with_name(name)
    }
}
