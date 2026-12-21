//! Words a view shows (i18n.md §2): a string literal a component shows is a message of the package's
//! catalogue, an attribute of the view's own message keyed by a slug of its words, resolved in the
//! reader's language where it is drawn, and the text as written when no catalogue has it.
//!
//! Only the literal a component shows is a message: the value given to a prop that shows words, or what
//! such a value takes from a branch, an option or a list — and the same value kept in a `let`, so where
//! the words were written is nothing the author has to know. A literal compared, passed to a function or
//! used as a key stays text.
//!
//! A view's text parameter is words it shows, so the literal a caller gives it is the caller's message
//! too. Which literals those are is known before any of them is lowered, so the pass that lowers reads
//! the answer of a pass that said it ([`super::check_module`]).
//!
//! A `fn` that hands words back is part of what the view shows: `answer_words(a)` shows the literals
//! its body returns, each a message of the fn's own declaration. Those bodies are checked again once
//! the pass that says which literals are words knows which of them a view shows
//! ([`super::Checker::shown_fns`]).

use super::{Checker, Ex};
use crate::abi::Imp;
use crate::ast::{self, BinOp, ExprKind, StmtKind, StrPart};
use crate::diag::Span;
use crate::ir::{Ek, Stmt};
use crate::meta::WordMeta;
use crate::resolve::CKind;
use crate::types::Ty;

/// The most words of a literal its key keeps.
const SLUG_WORDS: usize = 6;

impl Checker<'_> {
    /// Marks the literals `value` shows as its result: the value itself, a branch's, an option's or a list's,
    /// or one a `let` kept under the name it is given by.
    pub(super) fn mark_shown(&mut self, value: &ast::Expr) {
        match &value.kind {
            // The words show the text as written, and what each interpolation puts in it: a `fn`'s or a
            // branch's words are shown too.
            ExprKind::Str(parts) => {
                self.shown.insert(value.span);
                for part in parts {
                    if let StrPart::Interp(inner) = part {
                        self.mark_shown(inner);
                    }
                }
            }
            // A `fn` of this package that answers text, called where words are shown: its result is
            // shown, so the literals its body returns are messages of that fn's own declaration.
            ExprKind::Call { callee, .. } => {
                // A case label can also be compared or stored as data.
                // Resolve its declaration only where these words are shown.
                if matches!(&callee.kind, ExprKind::Field { name, .. } if name.name == "label") {
                    self.shown.insert(value.span);
                }
                if let ExprKind::Ident(name) = &callee.kind
                    && self.lookup(name).is_none()
                {
                    let shown = self
                        .env
                        .callables
                        .iter()
                        .find(|c| {
                            c.own && c.kind == CKind::Fn && c.name == *name && c.result == Ty::Text
                        })
                        .and_then(|c| c.func);
                    if let Some(func) = shown {
                        self.shown_fns.insert(func);
                    }
                }
            }
            // A name a `let` bound is the value it was written as: the literals inside it are the ones the
            // prop shows, whichever branch or binding chose them. Each binding is followed once: a `let`
            // whose value names the binding it makes (`let label = if let label = ... { label }`) is
            // followed to itself, since the name inside the branch resolves to that same binding.
            ExprKind::Ident(name) => {
                let followed = self
                    .lookup(name)
                    .and_then(|(id, _)| self.st.lets.get(&id).map(|written| (id, written.clone())));
                if let Some((id, written)) = followed
                    && self.st.followed_lets.insert(id)
                {
                    self.mark_shown(&written);
                }
            }
            // `chosen?.label ?? "Tasks"`: the words where the value on the left is none; and a list of
            // words joined with others: a control's own choices before the ones another list adds.
            ExprKind::Binary {
                op: BinOp::Coalesce | BinOp::Add,
                lhs,
                rhs,
            } => {
                self.mark_shown(lhs);
                self.mark_shown(rhs);
            }
            ExprKind::If { then, els, .. } | ExprKind::IfLet { then, els, .. } => {
                self.mark_shown_block(then);
                if let Some(els) = els {
                    self.mark_shown(els);
                }
            }
            ExprKind::Block(block) => self.mark_shown_block(block),
            ExprKind::Match { arms, .. } => {
                for arm in arms {
                    self.mark_shown(&arm.body);
                }
            }
            ExprKind::Variant {
                name,
                args: Some(args),
            } if name.name == "some" => {
                for arg in args {
                    self.mark_shown(&arg.value);
                }
            }
            ExprKind::List(items) => {
                for item in items {
                    self.mark_shown(item);
                }
            }
            _ => {}
        }
    }

    fn mark_shown_block(&mut self, block: &ast::Block) {
        if let Some(ast::Stmt {
            kind: StmtKind::Expr(tail),
            ..
        }) = block.stmts.last()
        {
            self.mark_shown(tail);
        }
    }

    /// The declaration whose message the words being checked are attributes of: the view or action being
    /// checked, or the one [`super::FnState::words_of`] names.
    fn words_owner(&self) -> String {
        self.st
            .words_of
            .clone()
            .unwrap_or_else(|| self.st.view_id.clone())
    }

    /// `std.say("Morning: {n} done")`: words the code writes for a person to read, as a message of the
    /// declaration it is written in. They read in the language of whoever runs the code.
    pub(super) fn builtin_say(&mut self, args: &[ast::Arg], span: Span) -> Ex {
        match args {
            [ast::Arg { name: None, value }] if matches!(value.kind, ExprKind::Str(_)) => {
                self.mark_shown(value);
                self.expr_as(value, &Ty::Text)
            }
            _ => {
                self.err(
                    "E022",
                    span,
                    "`std.say` takes the words in quotes, as a person reads them: `std.say(\"Morning: {n} done\")`",
                );
                for a in args {
                    let _ = self.expr(&a.value, None);
                }
                Ex::error()
            }
        }
    }

    pub(super) fn shows(&self, span: Span) -> bool {
        self.shown.contains(&span)
    }

    /// A literal a view shows: its message, with each interpolation its argument. The text as written is
    /// the package's source catalogue's, which the module carries and the runtime reads it from, so the
    /// call gives none of its own. A literal of no words (`"{n}"`, `"·"`) is text.
    pub(super) fn words(&mut self, parts: &[StrPart]) -> Ex {
        let has_words = parts.iter().any(
            |part| matches!(part, StrPart::Lit(text) if text.chars().any(char::is_alphabetic)),
        );
        if !has_words {
            return self.string(parts);
        }
        // Each interpolation is evaluated once, into a local the message's arguments read.
        let mut stmts = Vec::new();
        let mut text = String::new();
        let mut args: Vec<(String, Ex)> = Vec::new();
        for part in parts {
            match part {
                StrPart::Lit(lit) => text.push_str(lit),
                StrPart::Interp(x) => {
                    let v = self.expr(x, None);
                    let v = self.text_of(v, x.span);
                    let local = self.fresh(Ty::Text);
                    stmts.push(Stmt::Set(local, v));
                    let name = variable(x, &args);
                    text.push('{');
                    text.push_str(&name);
                    text.push('}');
                    args.push((name, Ex::local(local, Ty::Text)));
                }
            }
        }
        let key = crate::messages::module_word_key(&self.word_key(&text));
        let message = format!("{}.{key}", crate::messages::key_of(&self.words_owner()));
        let list = self.text_pairs(args);
        let call = Ex::host(
            Imp::Word,
            vec![Ex::str(&message), list, Ex::str("")],
            Ty::Text,
        );
        Ex::new(Ek::Seq(stmts, Box::new(call)), Ty::Text)
    }

    /// `words: ["Add one", "{n} left"]` of `engine.view`: the words the view the package's Rust
    /// draws says, each a message of the view as a literal it shows is, its `{name}`s the
    /// variables the Rust fills. They are handed to the view as each text with its message, which
    /// the window reads in the person's language.
    pub(super) fn view_words(&mut self, list: &ast::Expr) -> Ex {
        let shape = "`words:` lists the words the package's Rust says, as written: \
                     `words: [\"Add one\"]`";
        let ast::ExprKind::List(items) = &list.kind else {
            self.err("E022", list.span, shape);
            return Ex::error();
        };
        let mut pairs = Vec::new();
        for item in items {
            let ExprKind::Str(parts) = &item.kind else {
                self.err("E022", item.span, shape);
                continue;
            };
            let mut text = String::new();
            for part in parts {
                match part {
                    StrPart::Lit(lit) => text.push_str(lit),
                    StrPart::Interp(_) => {
                        self.err("E022", item.span, shape);
                    }
                }
            }
            let key = crate::messages::module_word_key(&self.word_key(&text));
            let message = format!("{}.{key}", crate::messages::key_of(&self.words_owner()));
            pairs.push((text, Ex::str(&message)));
        }
        self.text_pairs(pairs)
    }

    /// The attribute naming `text` under the view's message: a slug of its words, numbered when another text
    /// of the view has the same slug.
    fn word_key(&mut self, text: &str) -> String {
        let view = self.words_owner();
        let base = format!("w-{}", slug(text));
        let mut key = base.clone();
        let mut n = 1;
        loop {
            match self.words.iter().find(|w| w.view == view && w.key == key) {
                Some(w) if w.text == text => return key,
                Some(_) => {
                    n += 1;
                    key = format!("{base}-{n}");
                }
                None => break,
            }
        }
        let short = crate::messages::module_word_key(&key);
        assert!(
            !self
                .words
                .iter()
                .any(|w| w.view == view && crate::messages::module_word_key(&w.key) == short),
            "the words {text:?} and another text of the same view hash to one key; reword one"
        );
        self.words.push(WordMeta {
            view,
            key: key.clone(),
            text: text.to_string(),
        });
        key
    }
}

/// The variable an interpolation is in the message: the last name it reads (`{t.count}` is `count`), numbered
/// when the literal already has one of that name.
fn variable(x: &ast::Expr, taken: &[(String, Ex)]) -> String {
    let base = match &x.kind {
        ExprKind::Ident(name) => name.clone(),
        ExprKind::Field { name, .. } | ExprKind::OptChain { name, .. } => name.name.clone(),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Ident(name) => name.clone(),
            ExprKind::Field { name, .. } => name.name.clone(),
            _ => "value".to_string(),
        },
        _ => "value".to_string(),
    };
    let mut name = base.clone();
    let mut n = 1;
    while taken.iter().any(|(t, _)| *t == name) {
        n += 1;
        name = format!("{base}{n}");
    }
    name
}

/// A literal's words as a key: lower case, joined by `-`, at most [`SLUG_WORDS`] of them. A Fluent name is
/// ASCII, so other letters are left out.
fn slug(text: &str) -> String {
    let mut words = Vec::new();
    let mut in_var = false;
    let mut word = String::new();
    for c in text.chars() {
        match c {
            '{' => in_var = true,
            '}' => in_var = false,
            c if !in_var && c.is_ascii_alphanumeric() => word.push(c.to_ascii_lowercase()),
            _ => {}
        }
        if !c.is_ascii_alphanumeric() && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words.truncate(SLUG_WORDS);
    let slug = words.join("-");
    if slug.is_empty() {
        "text".to_string()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn a_slug_is_the_first_words_without_variables() {
        assert_eq!(slug("{count} new messages"), "new-messages");
        assert_eq!(
            slug("No conversation selected."),
            "no-conversation-selected"
        );
        assert_eq!(
            slug("Über uns, und mehr als sechs Wörter"),
            "ber-uns-und-mehr-als-sechs"
        );
        assert_eq!(slug("·"), "text");
    }
}
