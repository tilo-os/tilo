//! Project a document without losing the editor's row identities. The
//! header stays put while a long code sample scrolls or grows below it.
use super::{Context, Element, Page, synthetic_key};
use tilo_ui_base::a11y::{AccessNode, BlockFace, Role};

impl Page {
    pub(super) fn document_children(
        &mut self,
        article: &mut Element,
        prefix: &str,
        document: &AccessNode,
    ) {
        let mut rows = document.children.iter().enumerate().peekable();
        while let Some((index, node)) = rows.next() {
            // The native copy controls cover only painted rows. The browser
            // copies the visible text locally, including after scrolling.
            if node.role == Role::Button
                && node
                    .action_target
                    .as_deref()
                    .is_some_and(|target| target.starts_with("notes.code-copy:"))
            {
                continue;
            }
            let key = format!("{prefix}{}", synthetic_key(node, index));
            let row = self.synthetic(&key, node, Context::Document);
            let Some(BlockFace::Code { language, .. }) = &node.block_face else {
                article.children.push(row);
                continue;
            };
            let mut group = Element::new("div");
            group.id = Some(self.id(&format!("{key}/code-group")));
            group.attr("class", "w-code-block");
            tilo_ui_base::page_css::write_code_header(&mut group.own, language.as_deref());
            let mut body = Element::new("div");
            body.id = Some(self.id(&format!("{key}/code-body")));
            body.attr("class", "tilo-code-body");
            body.attr("dir", "ltr");
            body.children.push(row);
            while let Some((index, line)) = rows.next_if(|(_, line)| {
                matches!(
                    line.block_face,
                    Some(BlockFace::Code {
                        continued: true,
                        ..
                    })
                )
            }) {
                let key = format!("{prefix}{}", synthetic_key(line, index));
                body.children
                    .push(self.synthetic(&key, line, Context::Document));
            }
            group.children.push(body);
            article.children.push(group);
        }
    }
}
