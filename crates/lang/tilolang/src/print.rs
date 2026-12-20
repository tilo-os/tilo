//! The canonical printer: syntax tree to the one fixed text projection.

use std::collections::HashMap;

use crate::ast::{
    ActionOpt, AppHeader, Arg, BinOp, Block, Expr, ExprKind, FieldDecl, Ident, Item, Module, Param,
    Pattern, SearchBlock, SearchEntryKind, Stmt, StmtKind, StrPart, TypeExpr, TypeExprKind, UiCall,
    UiKind, UiStmt, UnOp,
};
use crate::diag::Span;
use crate::lexer::Comment;

/// A block of one expression whose text is at most this long prints on one line: `{ x }`.
const INLINE_BLOCK: usize = 40;

/// The widest line the printer makes, the width rustfmt writes this repository's Rust at. Something
/// that does not fit breaks over its lines, one item per line.
const PAGE: usize = 100;

const MULTILINE: &str = "\n";

pub fn print_module(m: &Module) -> String {
    print_file(Some(&m.app), &m.items, &[])
}

/// Prints one file of a package in canonical form: the `app` header, then its items, a blank line
/// between them (consecutive `use`s stay together). `comments` are the file's comments, plain and
/// doc alike, each printed where it was written: above the node it was written over, or after the
/// line it was written beside.
pub fn print_file(header: Option<&AppHeader>, items: &[Item], comments: &[Comment]) -> String {
    let mut p = Printer {
        out: String::new(),
        level: 0,
        ctx: Ctx {
            comments,
            seen: 0,
            page: Some(PAGE),
            // With the source's own doc comments at hand, they are what prints: the tree's copy of
            // them holds the words but not where each line stood among the plain comments.
            stream_docs: comments.iter().any(|c| c.doc),
            probe_limit: None,
            memo: HashMap::new(),
        },
    };
    if let Some(app) = header {
        p.comments_before(app.span.start);
        let mut options = Vec::new();
        if let Some(icon) = &app.icon {
            options.push(format!("icon: .{icon}"));
        }
        if let Some(category) = &app.category {
            options.push(format!("category: .{category}"));
        }
        if let Some(tagline) = &app.tagline {
            options.push(format!("tagline: {}", quote(tagline)));
        }
        if let Some(engine) = &app.engine {
            options.push(format!("engine: {}", quote(engine)));
        }
        if let Some(rust) = &app.rust {
            options.push(format!("rust: {}", quote(rust)));
        }
        if let Some(native) = &app.native {
            options.push(format!("native: {}", quote(native)));
        }
        if !app.keywords.is_empty() {
            let words: Vec<String> = app.keywords.iter().map(|word| quote(word)).collect();
            options.push(format!("keywords: [{}]", words.join(", ")));
        }
        match app.previously.as_slice() {
            [] => {}
            [one] => options.push(format!("previously: {one}")),
            many => options.push(format!("previously: [{}]", many.join(", "))),
        }
        if let Some(ms) = app.splash_budget {
            options.push(format!("splash_budget: {ms}"));
        }
        if let Some(window) = &app.window {
            options.push(format!("window: {window}"));
        }
        if app.own_resources {
            options.push("resources: .own".to_owned());
        }
        if app.personal_windows {
            options.push("windows: .personal".to_owned());
        }
        if let Some(document) = &app.document {
            options.push(format!("document: {document}"));
        }
        if !app.web.is_empty() {
            let hosts: Vec<String> = app.web.iter().map(|host| quote(host)).collect();
            options.push(format!("web: [{}]", hosts.join(", ")));
        }
        if !app.connections.is_empty() {
            let kinds: Vec<String> = app.connections.iter().map(|kind| quote(kind)).collect();
            options.push(format!("connections: [{}]", kinds.join(", ")));
        }
        match app.schemes.as_slice() {
            [] => {}
            [one] => options.push(format!("schemes: {}", quote(one))),
            many => {
                let schemes: Vec<String> = many.iter().map(|scheme| quote(scheme)).collect();
                options.push(format!("schemes: [{}]", schemes.join(", ")));
            }
        }
        let one = format!(
            "app {} {}{}",
            app.id,
            quote(&app.title),
            opts_text(&options)
        );
        if options.is_empty() || fits(&one, 0, &p.ctx) {
            p.line(&one);
        } else {
            // An app with many options breaks them over their own lines.
            p.line(&format!("app {} {} (", app.id, quote(&app.title)));
            p.level += 1;
            for option in &options {
                p.line(&format!("{option},"));
            }
            p.level -= 1;
            p.line(")");
        }
    }
    let mut prev_use = false;
    let mut prev_op = false;
    for (index, item) in items.iter().enumerate() {
        let is_use = matches!(item, Item::Use(_));
        // The ops a package asks read as one list: one without a doc comment follows the one
        // before it with no blank line.
        let is_op = matches!(item, Item::Op(_));
        p.trailing_comments();
        let packed = (is_use && prev_use) || (is_op && prev_op && item.doc().is_empty());
        if !packed && (header.is_some() || index > 0) {
            p.out.push('\n');
        }
        prev_use = is_use;
        prev_op = is_op;
        p.item(item);
    }
    // Comments after the last item belong to no declaration.
    p.trailing_comments();
    p.comments_before(usize::MAX);
    p.out
}

fn indent(level: usize) -> String {
    "    ".repeat(level)
}

/// The state printing text shares: the file's comments still to place, and the widest line the
/// text may make.
struct Ctx<'a> {
    comments: &'a [Comment],
    /// How many comments have been printed: the printer writes nodes in source order, so a comment
    /// prints above the first node that starts after it.
    seen: usize,
    /// The widest line text may make, or `None` where it cannot take a newline: inside a string
    /// literal's `{}`, and in a description quoted on one line.
    page: Option<usize>,
    /// Whether the doc comments print from `comments` rather than from the tree's declarations.
    stream_docs: bool,
    probe_limit: Option<usize>,
    memo: HashMap<(usize, bool), Option<String>>,
}

impl Ctx<'_> {
    fn probe(&mut self, f: impl FnOnce(&mut Ctx) -> String) -> (String, usize) {
        let saved = (self.seen, self.page.take(), self.probe_limit);
        let default = if saved.1.is_some() { PAGE } else { usize::MAX };
        self.probe_limit = Some(saved.2.unwrap_or(default));
        let out = f(self);
        let probe_seen = self.seen;
        (self.seen, self.page, self.probe_limit) = saved;
        (out, probe_seen)
    }

    fn probe_exceeded(&self, len: usize) -> bool {
        self.probe_limit.is_some_and(|limit| len > limit)
    }

    fn probe_joined<'e, T>(
        &mut self,
        open: &str,
        close: &str,
        extra: usize,
        items: &'e [T],
        mut fmt: impl FnMut(&'e T, &mut Ctx) -> String,
    ) -> (String, usize) {
        self.probe(|p| {
            let mut out = String::from(open);
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let part = fmt(item, p);
                if part.contains('\n') {
                    return MULTILINE.to_owned();
                }
                out.push_str(&part);
                if p.probe_exceeded(out.len().saturating_add(close.len() + extra)) {
                    return MULTILINE.to_owned();
                }
            }
            out.push_str(close);
            out
        })
    }
}

/// Whether `text`, written from column `col`, keeps the page.
fn fits(text: &str, col: usize, ctx: &Ctx) -> bool {
    !text.contains('\n') && ctx.page.is_none_or(|page| col + text.len() <= page)
}

fn opts_text(opts: &[String]) -> String {
    if opts.is_empty() {
        String::new()
    } else {
        format!(" ({})", opts.join(", "))
    }
}

/// Writes every comment written before the node that starts at `start`: the plain ones and the doc
/// comments, each on a line of its own indented to `level`, in the order they were written. A plain
/// comment written beside code (`let n = 1 // why`) that `out` already holds is appended to that
/// line instead. The context's `seen` moves past them.
fn comments_into(out: &mut String, level: usize, ctx: &mut Ctx, start: usize) {
    let mut prev_doc = false;
    loop {
        let next = ctx
            .comments
            .get(ctx.seen)
            .filter(|c| c.span.start < start)
            .map(|c| (c.text.clone(), c.doc, c.trailing, c.blank_before));
        let Some((text, doc, trailing, blank_before)) = next else {
            break;
        };
        ctx.seen += 1;
        if trailing && !doc && append_comment(out, &text) {
            prev_doc = false;
            continue;
        }
        // A blank line between two doc comments is a paragraph break: the canonical form writes it
        // as a `///` line of its own, since a doc comment is prose.
        if doc && blank_before && prev_doc {
            write_comment_line(out, level, true, "");
        }
        write_comment_line(out, level, doc, &text);
        prev_doc = doc;
    }
}

fn write_comment_line(out: &mut String, level: usize, doc: bool, text: &str) {
    out.push_str(&indent(level));
    match (doc, text.is_empty()) {
        (true, true) => out.push_str("///"),
        (true, false) => {
            out.push_str("/// ");
            out.push_str(text);
        }
        (false, true) => out.push_str("//"),
        (false, false) => {
            out.push_str("// ");
            out.push_str(text);
        }
    }
    out.push('\n');
}

/// Writes `text` after the last line `out` holds, when that line is not blank: the place a comment
/// written beside code keeps. `false` when there is no line to append it to.
fn append_comment(out: &mut String, text: &str) -> bool {
    let Some(rest) = out.strip_suffix('\n') else {
        return false;
    };
    let last = rest.rsplit('\n').next().unwrap_or_default();
    if last.trim().is_empty() {
        return false;
    }
    out.pop();
    if text.is_empty() {
        out.push_str(" //");
    } else {
        out.push_str(" // ");
        out.push_str(text);
    }
    out.push('\n');
    true
}

fn holds_comment(ctx: &Ctx, span: Span) -> bool {
    let rest = ctx.comments.get(ctx.seen..).unwrap_or_default();
    let idx = rest.partition_point(|c| c.span.start < span.start);
    rest.get(idx).is_some_and(|c| c.span.start < span.end)
}

/// `open`, the `items` separated by commas and `close`: on one line when that fits the page from
/// `col`, otherwise one item per line, one level deeper than `level`, each with a trailing comma.
fn comma_group<'e, T>(
    items: &'e [T],
    col: usize,
    level: usize,
    ctx: &mut Ctx,
    open: &str,
    close: &str,
    item: impl Fn(&'e T, usize, usize, &mut Ctx) -> String,
) -> String {
    let (one, probe_seen) = ctx.probe_joined(open, close, 0, items, |i, p| item(i, col, level, p));
    if fits(&one, col, ctx) {
        ctx.seen = probe_seen;
        return one;
    }
    if ctx.probe_limit.is_some() {
        return MULTILINE.to_owned();
    }
    let inner = level + 1;
    // The comma that follows each item is part of its line: an item is measured one column shorter.
    let page = ctx.page;
    if let Some(p) = page {
        ctx.page = Some(p.saturating_sub(1));
    }
    let mut out = String::from(open);
    out.push('\n');
    for i in items {
        out.push_str(&indent(inner));
        out.push_str(&item(i, inner * 4, inner, ctx));
        out.push_str(",\n");
    }
    ctx.page = page;
    out.push_str(&indent(level));
    out.push_str(close);
    out
}

/// A block as text: on one line when it is one short expression, otherwise one statement per line,
/// one level deeper than `level`. A block whose statements carry a `//` comment takes several lines,
/// so the comment has a line of its own.
fn block_text(b: &Block, col: usize, level: usize, ctx: &mut Ctx, inline: bool) -> String {
    if b.stmts.is_empty() && !holds_comment(ctx, b.span) {
        return "{}".to_owned();
    }
    if inline
        && let [
            Stmt {
                kind: StmtKind::Expr(e),
                ..
            },
        ] = b.stmts.as_slice()
        && !holds_comment(ctx, b.span)
    {
        let (one, probe_seen) = ctx.probe(|probe| expr_with(e, 0, col + 2, level, probe));
        if !one.contains('\n')
            && one.len() <= INLINE_BLOCK
            && fits(&format!("{{ {one} }}"), col, ctx)
        {
            ctx.seen = probe_seen;
            return format!("{{ {one} }}");
        }
    }
    if ctx.probe_limit.is_some() {
        return MULTILINE.to_owned();
    }
    let mut sub = Printer {
        out: String::new(),
        level: level + 1,
        ctx: Ctx {
            comments: ctx.comments,
            seen: ctx.seen,
            page: ctx.page,
            stream_docs: ctx.stream_docs,
            probe_limit: None,
            memo: std::mem::take(&mut ctx.memo),
        },
    };
    for s in &b.stmts {
        sub.stmt(s);
    }
    // A comment after the last statement is the block's, not the next one's.
    sub.comments_before(b.span.end);
    ctx.seen = sub.ctx.seen;
    ctx.memo = sub.ctx.memo;
    format!("{{\n{}{}}}", sub.out, indent(level))
}

fn pattern_text(p: &Pattern) -> String {
    if let Some(ty) = &p.ty {
        return format!("{}: {}", p.variant.name, print_type(ty));
    }
    if p.binds.is_empty() {
        format!(".{}", p.variant.name)
    } else {
        let names: Vec<&str> = p.binds.iter().map(|b| b.name.as_str()).collect();
        format!(".{}({})", p.variant.name, names.join(", "))
    }
}

fn arg_text(a: &Arg, col: usize, level: usize, ctx: &mut Ctx) -> String {
    match &a.name {
        Some(n) => {
            let value = expr_with(&a.value, 0, col + n.name.len() + 2, level, ctx);
            format!("{}: {value}", n.name)
        }
        None => expr_with(&a.value, 0, col, level, ctx),
    }
}

fn param_text(p: &Param, col: usize, level: usize, ctx: &mut Ctx) -> String {
    let ty = print_type(&p.ty);
    let mut head = format!("{}: {ty}", p.name.name);
    if let Some(place) = &p.place {
        head = format!("{head} ({})", place.name);
    }
    if p.secret {
        head = format!("{head} (secret)");
    }
    if let Some(label) = &p.label {
        let mut quoted = String::new();
        escape_into(label, &mut quoted);
        head = format!("{head} (label: \"{quoted}\")");
    }
    match &p.default {
        Some(default) => {
            let value = expr_with(default, 0, col + head.len() + 3, level, ctx);
            format!("{head} = {value}")
        }
        None => head,
    }
}

pub fn print_type(t: &TypeExpr) -> String {
    match &t.kind {
        TypeExprKind::Named(path) => path
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
            .join("."),
        TypeExprKind::Generic(name, args) => {
            let inner: Vec<String> = args.iter().map(print_type).collect();
            format!("{}<{}>", name.name, inner.join(", "))
        }
        TypeExprKind::Tuple(items) => {
            let inner: Vec<String> = items.iter().map(print_type).collect();
            format!("({})", inner.join(", "))
        }
        TypeExprKind::Fn(params, result) => {
            let inner: Vec<String> = params.iter().map(print_type).collect();
            format!("({}) -> {}", inner.join(", "), print_type(result))
        }
        TypeExprKind::Union(cases) => {
            let inner: Vec<String> = cases.iter().map(print_type).collect();
            inner.join(" | ")
        }
    }
}

fn uses_text(uses: &[Ident]) -> String {
    if uses.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = uses.iter().map(|u| u.name.as_str()).collect();
    format!(" uses {}", names.join(", "))
}

pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    escape_into(s, &mut out);
    out.push('"');
    out
}

/// Words a field's `changed:` gives, quoted with the values they read left as they read them.
fn quote_words(s: &str) -> String {
    quote(s)
        .replace("\\{before\\}", "{before}")
        .replace("\\{after\\}", "{after}")
}

fn escape_into(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            c => out.push(c),
        }
    }
}

fn float_text(v: f64) -> String {
    let s = format!("{v:?}");
    if s.contains('e') && !s.contains('.') {
        // `1e300` lexes as a float already.
        return s;
    }
    s
}

/// Whether a long expression may break the line before this operator: the lexer reads a line that
/// starts with one as the line before it continuing. `-`, `not` and `/` may not, since each can begin
/// an expression or a literal of its own.
fn leads_line(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Or
            | BinOp::And
            | BinOp::Eq
            | BinOp::Ne
            | BinOp::Lt
            | BinOp::Le
            | BinOp::Gt
            | BinOp::Ge
            | BinOp::Add
            | BinOp::Mul
            | BinOp::Rem
            | BinOp::Coalesce
    )
}

/// Binding strength, which decides the parentheses.
fn prec_of(e: &Expr) -> u8 {
    match &e.kind {
        ExprKind::Lambda { .. } | ExprKind::Range { .. } => 0,
        ExprKind::Binary { op, .. } => op.prec(),
        ExprKind::Unary { op: UnOp::Not, .. } => 3,
        // Without parentheses the type parser consumes a following field as part of the path.
        ExprKind::Root(_)
        | ExprKind::Unary { op: UnOp::Neg, .. }
        | ExprKind::Try(_)
        | ExprKind::Suggest(_) => 7,
        _ => 9,
    }
}

fn binds_text(binds: &[crate::ast::LetBind], col: usize, level: usize, ctx: &mut Ctx) -> String {
    let (one, probe_seen) =
        ctx.probe_joined("let ", "", 0, binds, |b, p| bind_text(b, col + 4, level, p));
    if fits(&one, col, ctx) {
        ctx.seen = probe_seen;
        return one;
    }
    if ctx.probe_limit.is_some() {
        return MULTILINE.to_owned();
    }
    // The binds break after their commas, one level in, each on a line of its own.
    let inner = level + 1;
    let page = ctx.page;
    if let Some(p) = page {
        ctx.page = Some(p.saturating_sub(1));
    }
    let mut out = String::from("let ");
    for (i, b) in binds.iter().enumerate() {
        if i > 0 {
            out.push_str(",\n");
            out.push_str(&indent(inner));
        }
        let at = if i == 0 { col + 4 } else { inner * 4 };
        out.push_str(&bind_text(b, at, inner, ctx));
    }
    ctx.page = page;
    out
}

fn bind_text(b: &crate::ast::LetBind, col: usize, level: usize, ctx: &mut Ctx) -> String {
    let head = format!("{} = ", b.name.name);
    let value = expr_with(&b.value, 0, col + head.len(), level, ctx);
    format!("{head}{value}")
}

/// A calendar literal as written: an instant without its seconds when they are zero.
fn calendar_text(text: &str) -> String {
    match text.strip_suffix(":00Z") {
        Some(minutes) if text.len() == 20 => format!("{minutes}Z"),
        _ => match text.strip_suffix(":00") {
            Some(minutes) if text.len() == 19 => minutes.to_owned(),
            _ => text.to_owned(),
        },
    }
}

/// An expression in its canonical text, on one line where it fits: how a description quotes what the
/// source wrote.
pub(crate) fn expr_source(e: &Expr) -> String {
    expr_text(e, 0, 0)
}

fn expr_text(e: &Expr, min: u8, level: usize) -> String {
    let mut ctx = Ctx {
        comments: &[],
        seen: 0,
        page: None,
        stream_docs: false,
        probe_limit: None,
        memo: HashMap::new(),
    };
    expr_with(e, min, 0, level, &mut ctx)
}

/// One step of an access chain: a name after a `.`, or the arguments that follow one.
enum Seg<'a> {
    Field(&'a Ident),
    Optional(&'a Ident),
    Args(&'a [Arg]),
    Types(&'a [TypeExpr]),
}

fn seg_text(seg: &Seg<'_>, col: usize, level: usize, ctx: &mut Ctx) -> String {
    match seg {
        Seg::Field(name) => format!(".{}", name.name),
        Seg::Optional(name) => format!("?.{}", name.name),
        Seg::Args(args) => comma_group(args, col, level, ctx, "(", ")", arg_text),
        Seg::Types(types) => {
            let written: Vec<String> = types.iter().map(print_type).collect();
            format!("<{}>", written.join(", "))
        }
    }
}

/// The base of an access chain and its steps, outermost last: `a.b(x)?.c` is `a` then `.b`, `(x)`,
/// `?.c`.
fn chain_of(e: &Expr) -> (&Expr, Vec<Seg<'_>>) {
    let mut segs = Vec::new();
    let mut cur = e;
    loop {
        match &cur.kind {
            ExprKind::Call {
                callee,
                types,
                args,
                ..
            } => {
                segs.push(Seg::Args(args));
                if !types.is_empty() {
                    segs.push(Seg::Types(types));
                }
                cur = callee;
            }
            ExprKind::OptChain { base, name, args } => {
                if let Some(a) = args {
                    segs.push(Seg::Args(a));
                }
                segs.push(Seg::Optional(name));
                cur = base;
            }
            ExprKind::Field { base, name } => {
                segs.push(Seg::Field(name));
                cur = base;
            }
            _ => break,
        }
    }
    segs.reverse();
    (cur, segs)
}

/// A name with its accesses: `a.b`, `f(x).g(y)`, `a?.b(x)`. On one line when it fits the page;
/// otherwise a call breaks its arguments one per line, and a chain that reads a call's result breaks
/// before each `.`.
fn postfix(e: &Expr, col: usize, level: usize, ctx: &mut Ctx) -> String {
    let (base, segs) = chain_of(e);
    let (one, probe_seen) = ctx.probe(|p| {
        let mut one = expr_with(base, 8, col, level, p);
        if one.contains('\n') || p.probe_exceeded(one.len()) {
            return MULTILINE.to_owned();
        }
        for seg in &segs {
            let part = seg_text(seg, col + one.len(), level, p);
            if part.contains('\n') {
                return MULTILINE.to_owned();
            }
            one.push_str(&part);
            if p.probe_exceeded(one.len()) {
                return MULTILINE.to_owned();
            }
        }
        one
    });
    if fits(&one, col, ctx) {
        ctx.seen = probe_seen;
        return one;
    }
    if ctx.probe_limit.is_some() {
        return MULTILINE.to_owned();
    }
    let last = segs.len().saturating_sub(1);
    if matches!(base.kind, ExprKind::Ident(_))
        && matches!(segs.get(last), Some(Seg::Args(_)))
        && segs[..last].iter().all(|s| !matches!(s, Seg::Args(_)))
        && let [.., Seg::Args(args)] = segs.as_slice()
    {
        let mut name = expr_with(base, 8, col, level, ctx);
        for seg in &segs[..last] {
            name.push_str(&seg_text(seg, col + name.len(), level, ctx));
        }
        let open = col + name.len();
        let args = comma_group(args, open, level, ctx, "(", ")", arg_text);
        return format!("{name}{args}");
    }
    // A chain over a call's result breaks before each `.`: the leading fields stay on the first line.
    let inner = level + 1;
    let mut out = expr_with(base, 8, col, level, ctx);
    let mut line_start = out.rfind('\n').map_or(0, |i| i + 1);
    let mut broken = false;
    for (i, seg) in segs.iter().enumerate() {
        let line = if broken { inner * 4 } else { col };
        let at = line + out.len().saturating_sub(line_start);
        match seg {
            Seg::Args(_) | Seg::Types(_) => {
                let text = seg_text(seg, at, inner, ctx);
                out.push_str(&text);
                if let Some(nl) = text.rfind('\n') {
                    line_start = out.len().saturating_sub(text.len().saturating_sub(nl + 1));
                }
            }
            Seg::Field(_) | Seg::Optional(_) => {
                let text = seg_text(seg, at, inner, ctx);
                let call = matches!(segs.get(i + 1), Some(Seg::Args(_)));
                if !broken && !call && fits(&text, at, ctx) {
                    out.push_str(&text);
                } else {
                    broken = true;
                    out.push('\n');
                    line_start = out.len();
                    out.push_str(&indent(inner));
                    let at = inner * 4 + seg_text_len(seg);
                    out.push_str(&seg_text(seg, at, inner, ctx));
                }
            }
        }
    }
    out
}

fn seg_text_len(seg: &Seg<'_>) -> usize {
    match seg {
        Seg::Field(name) => name.name.len() + 1,
        Seg::Optional(name) => name.name.len() + 2,
        Seg::Args(_) | Seg::Types(_) => 0,
    }
}

/// An expression in its canonical text from column `col`, printing the `//` comments inside its
/// blocks and match arms above what they were written over.
fn expr_with(e: &Expr, min: u8, col: usize, level: usize, ctx: &mut Ctx) -> String {
    let probe_key = ctx
        .probe_limit
        .map(|l| (std::ptr::from_ref(e) as usize, l < usize::MAX));
    if let Some(cached) = probe_key.and_then(|k| ctx.memo.get(&k)) {
        return match cached {
            Some(body) if prec_of(e) < min => format!("({body})"),
            Some(body) => body.clone(),
            None => MULTILINE.to_owned(),
        };
    }
    let body = match &e.kind {
        ExprKind::Int(v) => v.to_string(),
        ExprKind::Float(v) => float_text(*v),
        ExprKind::Length(v, u) => format!("{v}{}", u.text()),
        ExprKind::Duration(v, u) => format!("{v}{u}"),
        ExprKind::Calendar(text) => calendar_text(text),
        ExprKind::Range { lo, hi } => {
            let mut end = |x: &Option<Box<Expr>>| {
                x.as_deref()
                    .map(|x| expr_with(x, 1, col, level, ctx))
                    .unwrap_or_default()
            };
            format!("{}..{}", end(lo), end(hi))
        }
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Str(parts) => {
            // A string literal cannot take a newline: what its `{}` prints stays on one line.
            let page = ctx.page.take();
            let mut out = String::from("\"");
            let mut broke = false;
            for part in parts {
                match part {
                    StrPart::Lit(s) => escape_into(s, &mut out),
                    StrPart::Interp(x) => {
                        out.push('{');
                        let inner = expr_with(x, 0, col, level, ctx);
                        if ctx.probe_limit.is_some() && inner.contains('\n') {
                            broke = true;
                            break;
                        }
                        out.push_str(&inner);
                        out.push('}');
                    }
                }
                if ctx.probe_exceeded(out.len().saturating_add(1)) {
                    broke = true;
                    break;
                }
            }
            ctx.page = page;
            if broke {
                MULTILINE.to_owned()
            } else {
                out.push('"');
                out
            }
        }
        ExprKind::Ref(r) => {
            let app = if r.app.is_empty() {
                String::new()
            } else {
                format!("{}.", r.app)
            };
            let ver = r
                .version
                .as_ref()
                .map(|v| format!("@{v}"))
                .unwrap_or_default();
            format!("@{app}{}:{}{ver}", r.ty, r.id)
        }
        ExprKind::Ident(n) => n.clone(),
        ExprKind::Tuple(items) => comma_group(items, col, level, ctx, "(", ")", |x, c, l, ctx| {
            expr_with(x, 0, c, l, ctx)
        }),
        ExprKind::List(items) => comma_group(items, col, level, ctx, "[", "]", |x, c, l, ctx| {
            expr_with(x, 0, c, l, ctx)
        }),
        ExprKind::If { cond, then, els } => {
            let cond = expr_with(cond, 0, col + 3, level, ctx);
            if_text(&format!("if {cond}"), then, els.as_deref(), col, level, ctx)
        }
        ExprKind::IfLet { binds, then, els } => {
            let binds = binds_text(binds, col + 3, level, ctx);
            if_text(
                &format!("if {binds}"),
                then,
                els.as_deref(),
                col,
                level,
                ctx,
            )
        }
        ExprKind::Block(b) => block_text(b, col, level, ctx, true),
        ExprKind::Match { .. } if ctx.probe_limit.is_some() => MULTILINE.to_owned(),
        ExprKind::Match { scrutinee, arms } => {
            let mut out = format!(
                "match {} {{\n",
                expr_with(scrutinee, 0, col + 6, level, ctx)
            );
            for arm in arms {
                comments_into(&mut out, level + 1, ctx, arm.pattern.span.start);
                let pattern = pattern_text(&arm.pattern);
                let body_col = (level + 1) * 4 + pattern.len() + 4;
                let body = expr_with(&arm.body, 0, body_col, level + 1, ctx);
                let comma = if matches!(arm.body.kind, ExprKind::Block(_)) {
                    ""
                } else {
                    ","
                };
                out.push_str(&format!(
                    "{}{pattern} => {body}{comma}\n",
                    indent(level + 1)
                ));
            }
            // A comment after the last arm is the match's, not the next statement's.
            comments_into(&mut out, level + 1, ctx, e.span.end);
            out.push_str(&indent(level));
            out.push('}');
            out
        }
        ExprKind::Variant { name, args } => match args {
            None => format!(".{}", name.name),
            Some(args) => {
                let lead = format!(".{}", name.name);
                let open = col + lead.len();
                let args = comma_group(args, open, level, ctx, "(", ")", arg_text);
                format!("{lead}{args}")
            }
        },
        ExprKind::Lambda { params, body } => {
            let names: Vec<&str> = params.iter().map(|param| param.name.as_str()).collect();
            let head = if names.len() == 1 {
                names[0].to_owned()
            } else {
                format!("({})", names.join(", "))
            };
            let body = expr_with(body, 0, col + head.len() + 4, level, ctx);
            format!("{head} -> {body}")
        }
        ExprKind::Unary {
            op: UnOp::Neg,
            operand,
        } => format!("-{}", expr_with(operand, 7, col + 1, level, ctx)),
        ExprKind::Unary {
            op: UnOp::Not,
            operand,
        } => format!("not {}", expr_with(operand, 3, col + 4, level, ctx)),
        ExprKind::Binary { op, lhs, rhs } => {
            let p = op.prec();
            // Comparisons do not chain: both sides must bind tighter.
            let left_min = if p == 4 { 5 } else { p };
            let pair = |c: &mut Ctx| {
                let left = expr_with(lhs, left_min, col, level, c);
                let gap = op.text().len() + 2;
                if c.probe_limit.is_some()
                    && (left.contains('\n') || c.probe_exceeded(left.len() + gap))
                {
                    return MULTILINE.to_owned();
                }
                let right = expr_with(rhs, p.saturating_add(1), col + left.len() + gap, level, c);
                let one = format!("{left} {} {right}", op.text());
                if c.probe_limit.is_some() && (right.contains('\n') || c.probe_exceeded(one.len()))
                {
                    return MULTILINE.to_owned();
                }
                one
            };
            let flat_pair = |c: &mut Ctx| {
                let page = c.page.take();
                let one = pair(c);
                c.page = page;
                one
            };
            if !leads_line(*op) && ctx.probe_limit.is_none() {
                flat_pair(ctx)
            } else if let (one, probe_seen) = ctx.probe(pair)
                && fits(&one, col, ctx)
            {
                ctx.seen = probe_seen;
                one
            } else if ctx.probe_limit.is_some() {
                MULTILINE.to_owned()
            } else {
                // Every operator of the chain leads a line of its own, one level in.
                let inner = level + 1;
                let mut spine = vec![(*op, rhs.as_ref())];
                let mut base = lhs.as_ref();
                while let ExprKind::Binary {
                    op: below,
                    lhs: l,
                    rhs: r,
                } = &base.kind
                {
                    if below.prec() != p || !leads_line(*below) {
                        break;
                    }
                    spine.push((*below, r.as_ref()));
                    base = l.as_ref();
                }
                spine.reverse();
                let saved_seen = ctx.seen;
                let mut out = expr_with(base, left_min, col, level, ctx);
                let mut broke = true;
                for (below, x) in &spine {
                    // A line that ends a block ends a statement too: it cannot be continued.
                    if out.ends_with('}') {
                        broke = false;
                        break;
                    }
                    let at = inner * 4 + below.text().len() + 1;
                    let text = expr_with(x, p.saturating_add(1), at, inner, ctx);
                    out.push_str(&format!("\n{}{} {text}", indent(inner), below.text()));
                }
                if broke {
                    out
                } else {
                    ctx.seen = saved_seen;
                    flat_pair(ctx)
                }
            }
        }
        ExprKind::Field { .. } | ExprKind::OptChain { .. } | ExprKind::Call { .. } => {
            postfix(e, col, level, ctx)
        }
        ExprKind::Try(x) => format!("try {}", expr_with(x, 7, col + 4, level, ctx)),
        ExprKind::Suggest(x) => format!("suggest {}", expr_with(x, 7, col + 8, level, ctx)),
        ExprKind::Root(t) => format!("root {}", print_type(t)),
    };
    if let Some(key) = probe_key {
        let fits_probe = !body.contains('\n') && !ctx.probe_exceeded(body.len());
        ctx.memo.insert(key, fits_probe.then(|| body.clone()));
        if !fits_probe {
            return MULTILINE.to_owned();
        }
    }
    if prec_of(e) < min {
        format!("({body})")
    } else {
        body
    }
}

/// `if` and its branches. The whole branch prints on one line when it fits, its blocks one
/// expression each; otherwise every block takes lines of its own.
fn if_text(
    head: &str,
    then: &Block,
    els: Option<&Expr>,
    col: usize,
    level: usize,
    ctx: &mut Ctx,
) -> String {
    if ctx.probe_limit.is_some() && head.contains('\n') {
        return MULTILINE.to_owned();
    }
    let (one, probe_seen) = ctx.probe(|probe| branch(head, then, els, col, level, probe, true));
    if fits(&one, col, ctx) {
        ctx.seen = probe_seen;
        return one;
    }
    if ctx.probe_limit.is_some() {
        return MULTILINE.to_owned();
    }
    branch(head, then, els, col, level, ctx, false)
}

/// A branch with its blocks on one line (`inline`) or over their lines. The `else` decides for
/// itself: it lands on a line of its own, so a short one stays one line even beside a block that took
/// several.
fn branch(
    head: &str,
    then: &Block,
    els: Option<&Expr>,
    col: usize,
    level: usize,
    ctx: &mut Ctx,
    inline: bool,
) -> String {
    let open = match head.rfind('\n') {
        Some(i) => head.len() - i,
        None => col + head.len() + 1,
    };
    let then_text = block_text(then, open, level, ctx, inline);
    if ctx.probe_limit.is_some()
        && (then_text.contains('\n') || ctx.probe_exceeded(head.len() + 1 + then_text.len()))
    {
        return MULTILINE.to_owned();
    }
    let mut out = format!("{head} {then_text}");
    if let Some(els) = els {
        let at = match out.rfind('\n') {
            Some(i) => out.len() - i - 1 + 6,
            None => col + out.len() + 6,
        };
        match &els.kind {
            ExprKind::Block(b) => {
                let block = block_text(b, at, level, ctx, true);
                out.push_str(&format!(" else {block}"));
            }
            _ => {
                let text = expr_with(els, 0, at, level, ctx);
                out.push_str(&format!(" else {text}"));
            }
        }
    }
    out
}

struct Printer<'a> {
    out: String,
    level: usize,
    ctx: Ctx<'a>,
}

impl Printer<'_> {
    fn ex(&mut self, e: &Expr) -> String {
        let col = self.level * 4;
        expr_with(e, 0, col, self.level, &mut self.ctx)
    }

    /// An expression that starts at column `col` rather than at this level's indentation, as one does
    /// after `let x = ` or `return `.
    fn ex_at(&mut self, e: &Expr, col: usize) -> String {
        expr_with(e, 0, col, self.level, &mut self.ctx)
    }

    fn ex_before(&mut self, e: &Expr, after: usize) -> String {
        let page = self.ctx.page;
        if let Some(p) = page {
            self.ctx.page = Some(p.saturating_sub(after));
        }
        let text = self.ex(e);
        self.ctx.page = page;
        text
    }

    fn fits(&self, col: usize, text: &str) -> bool {
        fits(text, col, &self.ctx)
    }

    fn line(&mut self, text: &str) {
        for _ in 0..self.level {
            self.out.push_str("    ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn docs(&mut self, doc: &[String]) {
        if self.ctx.stream_docs {
            return;
        }
        for d in doc {
            if d.is_empty() {
                self.line("///");
            } else {
                self.line(&format!("/// {d}"));
            }
        }
    }

    /// The plain `//` comments written above the node that starts at `start`.
    fn comments_before(&mut self, start: usize) {
        comments_into(&mut self.out, self.level, &mut self.ctx, start);
    }

    /// The comments written beside code, after the line they followed. Call this before writing a
    /// blank line between nodes: the line the comment belongs to is the one before it.
    fn trailing_comments(&mut self) {
        while let Some((text, doc)) = self
            .ctx
            .comments
            .get(self.ctx.seen)
            .filter(|c| c.trailing)
            .map(|c| (c.text.clone(), c.doc))
        {
            self.ctx.seen += 1;
            if doc || !append_comment(&mut self.out, &text) {
                write_comment_line(&mut self.out, self.level, doc, &text);
            }
        }
    }

    /// A declaration's head: `lead(items)tail` and then the parenthesised `opts` and `close`.
    /// It prints on one line when it fits the page; otherwise the part too long for the page breaks,
    /// the `items` or the `opts` one per line.
    fn head<T>(
        &mut self,
        lead: &str,
        items: &[T],
        tail: &str,
        opts: &[String],
        close: &str,
        item: impl Fn(&T, usize, usize, &mut Ctx) -> String,
    ) {
        let col = self.level * 4;
        let opts_one = opts_text(opts);
        if items.is_empty() {
            let head = format!("{lead}(){tail}");
            let one = format!("{head}{opts_one}{close}");
            if opts.is_empty() || self.fits(col, &one) {
                self.line(&one);
                return;
            }
            self.line(&format!("{head} ("));
            self.level += 1;
            for o in opts {
                self.line(&format!("{o},"));
            }
            self.level -= 1;
            self.line(&format!("){close}"));
            return;
        }
        let level = self.level;
        let (flat_joined, probe_seen) =
            self.ctx
                .probe_joined("", "", lead.len() + tail.len() + 2, items, |i, p| {
                    item(i, col, level, p)
                });
        let one = format!("{lead}({flat_joined}){tail}{opts_one}{close}");
        if fits(&one, col, &self.ctx) {
            self.ctx.seen = probe_seen;
            self.line(&one);
            return;
        }
        // Options too long for the page break while the items stay on the head.
        let opens = format!("{lead}({flat_joined}){tail} (");
        if !opts.is_empty() && self.fits(col, &opens) {
            self.ctx.seen = probe_seen;
            self.line(&opens);
            self.level += 1;
            for o in opts {
                self.line(&format!("{o},"));
            }
            self.level -= 1;
            self.line(&format!("){close}"));
            return;
        }
        self.line(&format!("{lead}("));
        self.level += 1;
        let inner = self.level;
        // Each item's line ends with its comma, which the page has to hold too.
        let page = self.ctx.page;
        if let Some(p) = page {
            self.ctx.page = Some(p.saturating_sub(1));
        }
        for i in items {
            let text = item(i, inner * 4, inner, &mut self.ctx);
            self.line(&format!("{text},"));
        }
        self.ctx.page = page;
        self.level -= 1;
        let closes = format!("){tail}{opts_one}{close}");
        if opts.is_empty() || self.fits(col, &closes) {
            self.line(&closes);
            return;
        }
        self.line(&format!("){tail} ("));
        self.level += 1;
        for o in opts {
            self.line(&format!("{o},"));
        }
        self.level -= 1;
        self.line(&format!("){close}"));
    }

    fn item(&mut self, item: &Item) {
        self.docs(item.doc());
        self.comments_before(item.span().start);
        match item {
            Item::Use(u) => {
                let alias = u
                    .alias
                    .as_ref()
                    .map(|a| format!(" as {}", a.name))
                    .unwrap_or_default();
                self.line(&format!("use {}{alias}", u.app));
            }
            Item::Type(t) => {
                let mut options = Vec::new();
                if let Some(origin) = &t.origin {
                    options.push(format!("origin: {}", origin.name));
                }
                if let Some(title) = &t.title {
                    options.push(format!("title: {}", title.field.name));
                }
                if let Some(untitled) = &t.untitled {
                    options.push(format!("untitled: {}", quote(&untitled.words)));
                }
                if let Some(label) = &t.label {
                    options.push(format!("label: {}", quote(label)));
                }
                if let Some(noun) = &t.noun {
                    options.push(format!("noun: {}", quote(noun)));
                }
                if let Some(readers) = &t.readers {
                    options.push(format!("readers: {}", readers.rule));
                }
                if t.sealed {
                    options.push("sealed: true".to_owned());
                }
                let options = if options.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", options.join(", "))
                };
                let keyword = if t.prefs { "prefs" } else { "type" };
                self.line(&format!("{keyword} {}{options} {{", t.name.name));
                self.level += 1;
                for f in &t.fields {
                    self.field(f);
                }
                for (index, group) in t.groups.iter().enumerate() {
                    if index == 0 && !t.fields.is_empty() {
                        self.trailing_comments();
                        self.out.push('\n');
                    }
                    self.comments_before(group.span.start);
                    let fields: Vec<&str> = group.fields.iter().map(|f| f.name.as_str()).collect();
                    self.line(&format!("group {}: {}", group.name.name, fields.join(", ")));
                }
                if let Some(live) = &t.live {
                    if !t.fields.is_empty() || !t.groups.is_empty() {
                        self.trailing_comments();
                        self.out.push('\n');
                    }
                    self.comments_before(live.span.start);
                    let head = "live when ";
                    let value = self.ex_at(&live.when, self.level * 4 + head.len());
                    self.line(&format!("{head}{value}"));
                }
                if let Some(search) = &t.search {
                    if !t.fields.is_empty() || !t.groups.is_empty() || t.live.is_some() {
                        self.trailing_comments();
                        self.out.push('\n');
                    }
                    self.comments_before(search.span.start);
                    self.search(search);
                }
                // A comment after the last field is the type's, not the next item's.
                self.trailing_comments();
                self.comments_before(t.span.end);
                self.level -= 1;
                self.line("}");
            }
            Item::Enum(e) => {
                self.line(&format!("enum {} {{", e.name.name));
                self.level += 1;
                for v in &e.variants {
                    self.docs(&v.doc);
                    self.comments_before(v.span.start);
                    let opts = self.opts(&v.opts);
                    if v.fields.is_empty() {
                        let text = format!("{}{}", v.name.name, opts_text(&opts));
                        self.line(&text);
                    } else {
                        self.head(&v.name.name, &v.fields, "", &opts, "", param_text);
                    }
                }
                // A comment after the last variant is the enum's, not the next item's.
                self.trailing_comments();
                self.comments_before(e.span.end);
                self.level -= 1;
                self.line("}");
            }
            Item::Root(r) => {
                let device = if r.device { "device " } else { "" };
                match &r.name {
                    Some(name) => self.line(&format!(
                        "{device}root {}: {}",
                        name.name,
                        print_type(&r.ty)
                    )),
                    None => self.line(&format!("{device}root {}", print_type(&r.ty))),
                }
            }
            Item::Alias(a) => {
                self.line(&format!("type {} = {}", a.name.name, print_type(&a.ty)));
            }
            Item::DefaultView(d) => self.line(&format!(
                "default view {} for {}",
                d.view.name,
                print_type(&d.ty)
            )),
            Item::RowView(d) => self.line(&format!(
                "row view {} for {}",
                d.view.name,
                print_type(&d.ty)
            )),
            Item::PlaceView(d) => self.line(&format!(
                "place view {} for {}",
                d.view.name,
                print_type(&d.ty)
            )),
            Item::Views(d) => {
                let views = d
                    .views
                    .iter()
                    .map(|view| {
                        let opts = self.opts(&view.opts);
                        format!("{}{}", view.view.name, opts_text(&opts))
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                self.line(&format!("views {views} for {}", print_type(&d.ty)));
            }
            Item::Op(op) => {
                let facts = op
                    .facts
                    .iter()
                    .map(|(fact, _)| fact.words())
                    .collect::<Vec<_>>()
                    .join(", ");
                let sep = if facts.is_empty() { "" } else { " " };
                self.line(&format!("op {}{sep}{facts}", quote(&op.name)));
            }
            Item::Scenario(sc) => {
                let result = sc
                    .result
                    .as_ref()
                    .map(|r| format!(" -> {}", print_type(r)))
                    .unwrap_or_default();
                self.line(&format!("scenario {}{result} {{", quote(&sc.name)));
                self.block_body(&sc.body);
                self.line("}");
            }
            Item::Trigger(t) => {
                let params = t.param.as_ref().map_or_else(String::new, |p| {
                    format!("({}: {})", p.name.name, print_type(&p.ty))
                });
                let when = match &t.when {
                    crate::ast::TriggerWhen::Every { amount, unit, .. } => {
                        format!("every {amount}{unit}")
                    }
                    crate::ast::TriggerWhen::At { expr, .. } => {
                        format!("at {}", self.ex(expr))
                    }
                };
                let device = t
                    .device
                    .as_ref()
                    .map_or_else(String::new, |device| format!(" on {}", self.ex(device)));
                let call = self.ex(&t.call);
                self.line(&format!(
                    "trigger {}{params} {when}{device}: {call}",
                    t.name.name
                ));
            }
            Item::Action(a) => {
                let role = a
                    .role
                    .map(|(r, _)| format!("{} ", r.word()))
                    .unwrap_or_default();
                let mut tail = String::new();
                if let Some(r) = &a.result {
                    tail.push_str(&format!(" -> {}", print_type(r)));
                }
                tail.push_str(&uses_text(&a.uses));
                let opts = self.opts(&a.opts);
                let lead = format!("{role}action {}", a.name.name);
                self.head(&lead, &a.params, &tail, &opts, " {", param_text);
                self.level += 1;
                for (word, lines) in [("require", &a.requires), ("applies", &a.applies)] {
                    for r in lines {
                        self.comments_before(r.span.start);
                        let col = self.level * 4;
                        let cond = self.ex_at(&r.cond, col + 8);
                        let reason = self.ex_at(&r.reason, col + 8 + cond.len() + 1);
                        self.line(&format!("{word} {cond} {reason}"));
                    }
                }
                self.level -= 1;
                self.block_body(&a.body);
                self.line("}");
            }
            Item::Fn(f) => {
                let tail = format!(" -> {}", print_type(&f.result));
                let lead = format!("fn {}", f.name.name);
                self.head(&lead, &f.params, &tail, &[], " {", param_text);
                self.block_body(&f.body);
                self.line("}");
            }
            Item::View(v) => {
                let types = if v.type_params.is_empty() {
                    String::new()
                } else {
                    let names: Vec<&str> = v.type_params.iter().map(|t| t.name.as_str()).collect();
                    format!("<{}>", names.join(", "))
                };
                let lead = format!(
                    "{}view {}{types}",
                    if v.template { "template " } else { "" },
                    v.name.name
                );
                let surface = [("window", &v.window), ("screen", &v.screen)]
                    .into_iter()
                    .filter_map(|(kind, name)| {
                        name.as_ref().map(|name| format!(" {kind} {}", quote(name)))
                    })
                    .collect::<String>();
                self.head(&lead, &v.params, &surface, &[], " {", param_text);
                self.level += 1;
                for protect in &v.protect {
                    self.comments_before(protect.span.start);
                    self.line(&format!("protect {}", protect.what.name));
                }
                self.level -= 1;
                self.ui_body(&v.body, Some(v.body_span.end));
                self.line("}");
            }
        }
    }

    fn opts(&mut self, opts: &[ActionOpt]) -> Vec<String> {
        opts.iter()
            .map(|o| {
                let value = self.ex(&o.value);
                format!("{}: {value}", o.name.name)
            })
            .collect()
    }

    fn field(&mut self, f: &FieldDecl) {
        self.docs(&f.doc);
        self.comments_before(f.span.start);
        let mut text = format!("{}: {}", f.name.name, print_type(&f.ty));
        if let Some(m) = &f.merge {
            text.push_str(&format!(" merge {}", m.kind.name()));
        }
        let mut options: Vec<String> = Vec::new();
        if f.secret {
            options.push("secret".to_owned());
        }
        if f.readonly {
            options.push("readonly".to_owned());
        }
        if let Some(label) = &f.label {
            options.push(format!("label: {}", quote(label)));
        }
        if let Some(changed) = &f.changed {
            options.push(format!("changed: {}", quote_words(&changed.words)));
            if let Some(one) = &changed.one {
                options.push(format!("changed_one: {}", quote_words(one)));
            }
        }
        if !options.is_empty() {
            text.push_str(&format!(" ({})", options.join(", ")));
        }
        if let Some(d) = &f.default {
            let col = self.level * 4 + text.len() + 3;
            let value = self.ex_at(d, col);
            text.push_str(&format!(" = {value}"));
        }
        self.line(&text);
    }

    fn search(&mut self, search: &SearchBlock) {
        self.line("search {");
        self.level += 1;
        for entry in &search.entries {
            self.comments_before(entry.span.start);
            let text = match &entry.kind {
                SearchEntryKind::Field { field, label, opts } => {
                    let opts = opts_text(&self.opts(opts));
                    match label {
                        Some(label) => format!("filter {} {}{opts}", field.name, quote(label)),
                        None => format!("filter {}{opts}", field.name),
                    }
                }
                SearchEntryKind::Named {
                    label, expr, opts, ..
                } => {
                    let label = quote(label);
                    let opts = opts_text(&self.opts(opts));
                    let head = format!("filter {label} = ");
                    // The options come after the condition on its last line.
                    let page = self.ctx.page;
                    if let Some(p) = page {
                        self.ctx.page = Some(p.saturating_sub(opts.len()));
                    }
                    let value = self.ex_at(expr, self.level * 4 + head.len());
                    self.ctx.page = page;
                    format!("{head}{value}{opts}")
                }
                SearchEntryKind::Sort { field, order } => {
                    format!("sort {} {}", field.name, order.name)
                }
                SearchEntryKind::Hide { field } => format!("hide {}", field.name),
                SearchEntryKind::Conceal { field } => format!("conceal {}", field.name),
                SearchEntryKind::Kind { kind } => format!("kind {}", kind.name),
                SearchEntryKind::People { field } => format!("people {}", field.name),
                SearchEntryKind::Identity { field } => format!("identity {}", field.name),
                SearchEntryKind::Key { field } => format!("key {}", field.name),
            };
            self.line(&text);
        }
        // A comment after the last entry is the block's, not the next item's.
        self.trailing_comments();
        self.comments_before(search.span.end);
        self.level -= 1;
        self.line("}");
    }

    fn block_body(&mut self, b: &Block) {
        self.level += 1;
        for s in &b.stmts {
            self.stmt(s);
        }
        // A comment after the last statement is the block's, not the next one's.
        self.trailing_comments();
        self.comments_before(b.span.end);
        self.level -= 1;
    }

    fn stmt(&mut self, s: &Stmt) {
        self.comments_before(s.span.start);
        match &s.kind {
            StmtKind::Let { name, ty, value } => {
                let ann = ty
                    .as_ref()
                    .map(|t| format!(": {}", print_type(t)))
                    .unwrap_or_default();
                let head = format!("let {}{ann} = ", name.name);
                let col = self.level * 4 + head.len();
                let v = self.ex_at(value, col);
                self.line(&format!("{head}{v}"));
            }
            StmtKind::Assign { place, op, value } => {
                let path: Vec<&str> = place.segs.iter().map(|i| i.name.as_str()).collect();
                let head = format!("{} {} ", path.join("."), op.text());
                let col = self.level * 4 + head.len();
                let v = self.ex_at(value, col);
                self.line(&format!("{head}{v}"));
            }
            StmtKind::For { var, iter, body } => {
                let head = format!("for {} in ", var.name);
                let col = self.level * 4 + head.len();
                let it = self.ex_at(iter, col);
                self.line(&format!("{head}{it} {{"));
                self.block_body(body);
                self.line("}");
            }
            StmtKind::Return(None) => self.line("return"),
            StmtKind::Return(Some(e)) => {
                let col = self.level * 4 + 7;
                let v = self.ex_at(e, col);
                self.line(&format!("return {v}"));
            }
            StmtKind::Expr(e) => {
                let v = self.ex(e);
                self.line(&v);
            }
        }
    }

    /// A view body's statements, one per line. `end` is where the block closes, so a comment written
    /// after the last statement stays inside it; `None` when that position is not at hand.
    fn ui_body(&mut self, stmts: &[UiStmt], end: Option<usize>) {
        self.level += 1;
        for s in stmts {
            self.trailing_comments();
            self.ui_stmt(s);
        }
        self.trailing_comments();
        if let Some(end) = end {
            self.comments_before(end);
        }
        self.level -= 1;
    }

    fn ui_stmt(&mut self, s: &UiStmt) {
        self.comments_before(s.span.start);
        match &s.kind {
            UiKind::Let { name, ty, value } => {
                let ty = ty
                    .as_ref()
                    .map(|t| format!(": {}", print_type(t)))
                    .unwrap_or_default();
                let head = format!("let {}{ty} = ", name.name);
                let col = self.level * 4 + head.len();
                let v = self.ex_at(value, col);
                self.line(&format!("{head}{v}"));
            }
            UiKind::State(d) => {
                let kept = match &d.scope {
                    Some(key) => format!(" kept({})", key.name),
                    None if d.kept => " kept".to_owned(),
                    None => String::new(),
                };
                let head = format!("state {}: {}", d.name.name, print_type(&d.ty));
                let default = match &d.default {
                    Some(e) => {
                        let col = self.level * 4 + head.len() + 3;
                        format!(" = {}", self.ex_at(e, col))
                    }
                    None => String::new(),
                };
                self.line(&format!("{head}{default}{kept}"));
            }
            UiKind::For { var, iter, body } => {
                let head = format!("for {} in ", var.name);
                let col = self.level * 4 + head.len();
                let it = self.ex_at(iter, col);
                self.line(&format!("{head}{it} {{"));
                self.ui_body(body, Some(s.span.end));
                self.line("}");
            }
            UiKind::If { .. } | UiKind::IfLet { .. } => self.ui_if(s, "if"),
            UiKind::Match { scrutinee, arms } => {
                let head = "match ";
                let col = self.level * 4 + head.len();
                let m = self.ex_at(scrutinee, col);
                self.line(&format!("{head}{m} {{"));
                self.level += 1;
                for arm in arms {
                    self.comments_before(arm.pattern.span.start);
                    let pat = pattern_text(&arm.pattern);
                    // A comment inside the arm's body needs lines of its own, which a body written
                    // after `{pat} => ` does not have.
                    let braced = arm.braced
                        || holds_comment(
                            &self.ctx,
                            Span::new(arm.pattern.span.start, arm.span.end),
                        );
                    if braced {
                        if arm.body.is_empty() {
                            self.line(&format!("{pat} => {{}}"));
                        } else {
                            self.line(&format!("{pat} => {{"));
                            self.ui_body(&arm.body, Some(arm.span.end));
                            self.line("}");
                        }
                        continue;
                    }
                    // The arm's body stands after `{pat} => `: what it prints keeps that much room free
                    // on its first line.
                    let page = self.ctx.page;
                    let mut sub = Printer {
                        out: String::new(),
                        level: self.level,
                        ctx: Ctx {
                            comments: &[],
                            seen: 0,
                            page: page.map(|p| p.saturating_sub(pat.len() + 4)),
                            stream_docs: false,
                            probe_limit: None,
                            memo: std::mem::take(&mut self.ctx.memo),
                        },
                    };
                    for st in &arm.body {
                        sub.ui_stmt(st);
                    }
                    self.ctx.memo = sub.ctx.memo;
                    let text = sub.out.trim_start().trim_end_matches('\n').to_owned();
                    self.line(&format!("{pat} => {text},"));
                }
                self.level -= 1;
                self.line("}");
            }
            UiKind::Fact { label, value, .. } => {
                let col = self.level * 4;
                let l = self.ex_at(label, col);
                let v = self.ex_at(value, col + l.len() + 2);
                self.line(&format!("{l}: {v}"));
            }
            UiKind::Part { name, body, .. } => {
                self.line(&format!("{}: {{", name.name));
                self.ui_body(body, Some(s.span.end));
                self.line("}");
            }
            UiKind::On {
                event,
                param,
                at,
                action,
                binds,
            } => {
                let named = |p: &crate::ast::EventParam| match &p.ty {
                    Some(ty) => format!("{}: {}", p.name.name, print_type(ty)),
                    None => p.name.name.clone(),
                };
                let place_opts = param
                    .as_ref()
                    .map(|p| opts_text(&self.opts(&p.opts)))
                    .unwrap_or_default();
                let carried = match (param, at.as_deref()) {
                    // A place of the window: `on show week "Label" (key: "1"): ...`.
                    (Some(p), None) if event.name == "show" && p.ty.is_none() => match &p.label {
                        Some(label) => format!(" {} {}{place_opts}", p.name.name, quote(label)),
                        None => format!(" {}{place_opts}", p.name.name),
                    },
                    (Some(p), Some(at)) => format!("({}, {})", named(p), named(at)),
                    (Some(p), None) => format!("({})", named(p)),
                    _ => String::new(),
                };
                let binds = binds
                    .as_ref()
                    .map(|field| format!(" binds .{}", field.name))
                    .unwrap_or_default();
                let head = format!("on {}{carried}: ", event.name);
                let col = self.level * 4 + head.len();
                let a = self.ex_at(action, col);
                self.line(&format!("{head}{a}{binds}"));
            }
            UiKind::Call(c) => match clock_parts(c) {
                Some((clock, length, action)) => {
                    let head = format!("{} {}: ", clock.word(), self.ex_at(length, 0));
                    let col = self.level * 4 + head.len();
                    let a = self.ex_at(action, col);
                    self.line(&format!("{head}{a}"));
                }
                None => self.ui_call(c, s.span.end),
            },
        }
    }

    /// `if`, `else if` and `else` of a view body; `lead` is the text before the condition.
    fn ui_if(&mut self, s: &UiStmt, lead: &str) {
        let (c, then, els) = match &s.kind {
            UiKind::If { cond, then, els } => {
                let col = self.level * 4 + lead.len() + 1;
                (self.ex_at(cond, col), then, els)
            }
            UiKind::IfLet { binds, then, els } => {
                let col = self.level * 4 + lead.len() + 1;
                (binds_text(binds, col, self.level, &mut self.ctx), then, els)
            }
            _ => return,
        };
        self.line(&format!("{lead} {c} {{"));
        // An `else` follows the then-block, so a comment written after its last statement is only
        // the block's when no `else` does.
        self.ui_body(then, els.is_none().then_some(s.span.end));
        match els.as_deref() {
            None => self.line("}"),
            Some(
                [
                    next @ UiStmt {
                        kind: UiKind::If { .. } | UiKind::IfLet { .. },
                        ..
                    },
                ],
            ) => self.ui_if(next, "} else if"),
            Some(e) => {
                self.line("} else {");
                self.ui_body(e, Some(s.span.end));
                self.line("}");
            }
        }
    }

    fn ui_call(&mut self, c: &UiCall, end: usize) {
        let anchor = c
            .anchor
            .as_ref()
            .map(|a| format!(" as {}", a.name))
            .unwrap_or_default();
        let item = match c.params.as_slice() {
            [] => String::new(),
            [one] => format!(" {} ->", one.name),
            many => {
                let names: Vec<&str> = many.iter().map(|p| p.name.as_str()).collect();
                format!(" ({}) ->", names.join(", "))
            }
        };
        // What follows the call on its line: the block it opens, or the name it is anchored to.
        let after = match &c.block {
            None => anchor.clone(),
            Some(_) => format!(" {{{item}"),
        };
        let head = self.ex_before(&c.call, after.len());
        match &c.block {
            None => self.line(&format!("{head}{anchor}")),
            Some(stmts) => {
                self.line(&format!("{head} {{{item}"));
                self.ui_body(stmts, Some(end));
                self.line(&format!("}}{anchor}"));
            }
        }
    }
}

/// A view's clock written short (`every 1s: tick(c)`): what it is, its length and its handler,
/// read back from the `ui.Timer` call the parser made of it.
fn clock_parts(
    c: &crate::ast::UiCall,
) -> Option<(crate::ast::Clock, &crate::ast::Expr, &crate::ast::Expr)> {
    use crate::ast::ExprKind;
    let clock = c.clock?;
    let ExprKind::Call { args, .. } = &c.call.kind else {
        return None;
    };
    let ExprKind::Call { callee, .. } = &args.first()?.value.kind else {
        return None;
    };
    let ExprKind::Field { base, .. } = &callee.kind else {
        return None;
    };
    let [tick] = c.block.as_deref()? else {
        return None;
    };
    let UiKind::On { action, .. } = &tick.kind else {
        return None;
    };
    Some((clock, base, action))
}
