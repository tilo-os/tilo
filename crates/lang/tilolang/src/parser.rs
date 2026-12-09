//! The parser: tokens to the syntax tree. `grammar.md` next to the crate's README writes out
//! the grammar it reads.
//!
//! Syntax errors are recovered at statement and item boundaries, so one run reports several.

use crate::ast::{
    ActionDecl, ActionOpt, ActionRole, AliasDecl, AppHeader, AppWindow, Arg, AssignOp, BinOp,
    Block, DefaultViewDecl, EnumDecl, Expr, ExprKind, FieldDecl, FnDecl, GroupDecl, Ident, Item,
    LetBind, LiveDecl, MatchArm, MergeSpec, Module, NodeId, Param, Pattern, Place, ReadersDecl,
    RootDecl, ScenarioDecl, SearchBlock, SearchEntry, SearchEntryKind, StateDecl, Stmt, StmtKind,
    StrPart, TitleDecl, TypeDecl, TypeExpr, TypeExprKind, UiArm, UiCall, UiKind, UiStmt, UnOp,
    UntitledDecl, UseDecl, VariantDecl, ViewDecl, ViewsDecl, WindowDocument,
};
use crate::diag::{Diagnostic, Span};
use crate::lexer::{Comment, StrPiece, Tok, Token, lex, lex_at};
use crate::meta::ChangedWords;
use crate::types::MergeKind;

fn only_opts(args: &[Arg]) -> bool {
    !args.is_empty()
        && args
            .iter()
            .all(|a| a.name.as_ref().is_some_and(|n| n.name == "icon"))
}

fn opts_of(args: Vec<Arg>) -> Vec<ActionOpt> {
    args.into_iter()
        .filter_map(|a| {
            Some(ActionOpt {
                name: a.name?,
                value: a.value,
            })
        })
        .collect()
}

/// Whether the expression so far can take type arguments: a name (`json.decode`) or a dotted path
/// to one (`ui.Chart`).
fn names_a_call(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(_) => true,
        ExprKind::Field { base, name } => !name.name.is_empty() && names_a_call(base),
        _ => false,
    }
}

/// A named filter's predicate and the options written after it: `not done (icon: .circle)` parses as
/// a call of `done`, each told from what it reads like by naming only options.
fn split_opts(e: Expr) -> (Expr, Vec<ActionOpt>) {
    let span = e.span;
    match e.kind {
        ExprKind::Variant {
            name,
            args: Some(args),
        } if only_opts(&args) => {
            let span = Span::new(span.start, name.span.end);
            let kind = ExprKind::Variant { name, args: None };
            (Expr { kind, span }, opts_of(args))
        }
        ExprKind::Call { callee, args, .. } if only_opts(&args) => (*callee, opts_of(args)),
        ExprKind::Unary { op, operand } => {
            let (inner, opts) = split_opts(*operand);
            let span = Span::new(span.start, inner.span.end);
            let kind = ExprKind::Unary {
                op,
                operand: Box::new(inner),
            };
            (Expr { kind, span }, opts)
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let (inner, opts) = split_opts(*rhs);
            let span = Span::new(span.start, inner.span.end);
            let kind = ExprKind::Binary {
                op,
                lhs,
                rhs: Box::new(inner),
            };
            (Expr { kind, span }, opts)
        }
        kind => (Expr { kind, span }, Vec::new()),
    }
}

/// A syntax error that was already reported.
struct Abort;

type PResult<T> = Result<T, Abort>;

pub fn parse_module(src: &str) -> (Option<Module>, Vec<Diagnostic>) {
    let (toks, mut diags) = lex(src);
    let mut p = Parser::new(toks, src);
    let module = p.module();
    diags.append(&mut p.diags);
    (module, diags)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedFile {
    pub header: Option<AppHeader>,
    pub items: Vec<Item>,
    /// The file's comments, plain and doc alike, in the package's span space: the canonical printer
    /// keeps each where it was written.
    pub comments: Vec<Comment>,
    /// The first node id after this file's: the next file of the package starts there.
    pub next_node: NodeId,
}

/// Parses one file of a package whose first byte sits at `base` and whose first node id is
/// `first_node`. The `app` header is optional here; the package decides which file must hold it.
pub fn parse_file_at(src: &str, base: usize, first_node: NodeId) -> (ParsedFile, Vec<Diagnostic>) {
    let (toks, mut diags) = lex_at(src, base);
    let mut p = Parser::new_at(toks, src, base);
    p.next_node = first_node;
    let (header, items) = p.file();
    diags.append(&mut p.diags);
    let parsed = ParsedFile {
        header,
        items,
        comments: crate::lexer::comments_at(src, base),
        next_node: p.next_node,
    };
    (parsed, diags)
}

/// Parses one expression (a block of an agent answer); `None` when the text is not a single
/// expression.
pub fn parse_expr_source(src: &str) -> (Option<Expr>, Vec<Diagnostic>) {
    let (toks, mut diags) = lex(src);
    let mut p = Parser::new(toks, src);
    p.skip_nl();
    let expr = p.expr().ok();
    p.skip_nl();
    let complete = matches!(p.peek(), Tok::Eof);
    diags.append(&mut p.diags);
    (if complete { expr } else { None }, diags)
}

/// Parses the text as the statements of an agent's program: `let`, `for`, assignments and
/// expressions, one per line.
pub fn parse_program_source(src: &str) -> (Vec<Stmt>, Vec<Diagnostic>) {
    let (toks, mut diags) = lex(src);
    let mut p = Parser::new(toks, src);
    let mut out = Vec::new();
    p.skip_nl();
    while !matches!(p.peek(), Tok::Eof) {
        match p.stmt() {
            Ok(s) => out.push(s),
            Err(Abort) => p.recover_stmt(),
        }
        p.skip_nl();
        if matches!(p.peek(), Tok::RBrace) {
            p.unexpected::<()>("a statement").ok();
            p.bump();
        }
    }
    diags.append(&mut p.diags);
    (out, diags)
}

pub fn parse_ui_source(src: &str) -> (Vec<UiStmt>, Vec<Diagnostic>) {
    let (toks, mut diags) = lex(src);
    let mut p = Parser::new(toks, src);
    let mut out = Vec::new();
    p.skip_nl();
    while !matches!(p.peek(), Tok::Eof) {
        match p.ui_stmt() {
            Ok(s) => out.push(s),
            Err(Abort) => p.recover_stmt(),
        }
        p.skip_nl();
    }
    diags.append(&mut p.diags);
    (out, diags)
}

fn bin(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    let span = lhs.span.to(rhs.span);
    Expr {
        kind: ExprKind::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        span,
    }
}

struct Parser<'a> {
    toks: Vec<Token>,
    pos: usize,
    src: &'a str,
    /// Where `src` starts in the span space: spans are `base` + the offset in `src`.
    base: usize,
    diags: Vec<Diagnostic>,
    next_node: NodeId,
    /// The next argument list is a UI call's, whose named blocks fill the view's parts.
    ui_args: bool,
    /// The parts a UI call's arguments gave: `std.page(x, header: { ... })` fills the part
    /// `header`, as the call's block does.
    ui_parts: Vec<(Ident, Vec<UiStmt>)>,
}

#[derive(Default)]
struct AppOptions {
    icon: Option<String>,
    category: Option<String>,
    tagline: Option<String>,
    keywords: Vec<String>,
    previously: Vec<String>,
    schemes: Vec<String>,
    own_resources: bool,
    personal_windows: bool,
    document: Option<WindowDocument>,
    web: Vec<String>,
    connections: Vec<String>,
    engine: Option<String>,
    rust: Option<String>,
    native: Option<String>,
    splash_budget: Option<u32>,
    window: Option<AppWindow>,
}

/// The launcher categories an app declares (`category: .office`), in lower case.
pub const APP_CATEGORIES: &[&str] = &[
    "office",
    "development",
    "graphics",
    "multimedia",
    "network",
    "education",
    "science",
    "game",
    "utility",
    "system",
];
const ITEM_KWS: &[&str] = &["use", "type", "enum", "action", "view", "fn"];
const TYPE_ARGS: &[&str] = &[
    "List",
    "Set",
    "Map",
    "Collection",
    "Option",
    "Filter",
    "Sort",
    "Result",
    "State",
];
const ITEM_EXPECTED: &str = "`use`, `type`, `enum`, `root`, `device root`, `default view`, `row view`, `action`, `view`, `template view`, `fn`, `scenario` or `trigger`";

impl<'a> Parser<'a> {
    fn new(toks: Vec<Token>, src: &'a str) -> Self {
        Self::new_at(toks, src, 0)
    }

    fn new_at(mut toks: Vec<Token>, src: &'a str, base: usize) -> Self {
        if toks.last().is_none_or(|t| t.tok != Tok::Eof) {
            let end = base + src.len();
            toks.push(Token {
                tok: Tok::Eof,
                span: Span::new(end, end),
            });
        }
        Self {
            toks,
            pos: 0,
            src,
            base,
            diags: Vec::new(),
            next_node: 0,
            ui_args: false,
            ui_parts: Vec::new(),
        }
    }

    fn node(&mut self) -> NodeId {
        let n = self.next_node;
        self.next_node += 1;
        n
    }

    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).map_or(&Tok::Eof, |t| &t.tok)
    }

    fn peek_at(&self, n: usize) -> &Tok {
        self.toks.get(self.pos + n).map_or(&Tok::Eof, |t| &t.tok)
    }

    /// How many doc comments stand before the next token: a declaration is documented by them, and
    /// reads them itself.
    fn docs_ahead(&self) -> usize {
        let mut at = 0;
        while matches!(self.peek_at(at), Tok::Doc(_) | Tok::Newline) {
            at += 1;
        }
        at
    }

    fn span(&self) -> Span {
        self.toks
            .get(self.pos)
            .map_or_else(Span::default, |t| t.span)
    }

    fn prev_end(&self) -> usize {
        self.pos
            .checked_sub(1)
            .and_then(|i| self.toks.get(i))
            .map_or(0, |t| t.span.end)
    }

    fn bump(&mut self) -> Token {
        let t = self.toks.get(self.pos).cloned().unwrap_or_else(|| Token {
            tok: Tok::Eof,
            span: Span::default(),
        });
        if !matches!(t.tok, Tok::Eof) {
            self.pos += 1;
        }
        t
    }

    fn is(&self, t: &Tok) -> bool {
        self.peek() == t
    }

    fn is_kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Kw(x) if *x == k)
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.is(t) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, k: &str) -> bool {
        if self.is_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Whether an `(` at the cursor opens the parameters of a lambda, `(a, b) ->`.
    fn params_arrow(&self) -> bool {
        self.params_arrow_at(0)
    }

    fn params_arrow_at(&self, at: usize) -> bool {
        if !matches!(self.peek_at(at), Tok::LParen) {
            return false;
        }
        let mut at = at + 1;
        loop {
            if !matches!(self.peek_at(at), Tok::Ident(_)) {
                return false;
            }
            at += 1;
            match self.peek_at(at) {
                Tok::Comma => at += 1,
                Tok::RParen => return matches!(self.peek_at(at + 1), Tok::Arrow),
                _ => return false,
            }
        }
    }

    fn skip_nl(&mut self) {
        while matches!(self.peek(), Tok::Newline) {
            self.bump();
        }
    }

    fn fail<T>(&mut self, span: Span, msg: impl Into<String>) -> PResult<T> {
        self.diags.push(Diagnostic::new("E003", span, msg));
        Err(Abort)
    }

    fn unexpected<T>(&mut self, expected: &str) -> PResult<T> {
        let found = self.peek().describe();
        let span = self.span();
        self.fail(span, format!("expected {expected}, found {found}"))
    }

    fn expect(&mut self, t: &Tok) -> PResult<Span> {
        if self.is(t) {
            Ok(self.bump().span)
        } else {
            self.unexpected(&t.describe())
        }
    }

    fn expect_kw(&mut self, k: &str) -> PResult<Span> {
        if self.is_kw(k) {
            Ok(self.bump().span)
        } else {
            self.unexpected(&format!("`{k}`"))
        }
    }

    fn ident(&mut self, what: &str) -> PResult<Ident> {
        match self.peek().clone() {
            Tok::Ident(name) => {
                let span = self.bump().span;
                Ok(Ident {
                    name,
                    span,
                    from_template_of: None,
                })
            }
            Tok::Kw(k) => {
                let span = self.span();
                self.fail(
                    span,
                    format!(
                        "expected {what}, found the keyword `{k}`, which cannot be used as a name"
                    ),
                )
            }
            _ => self.unexpected(what),
        }
    }

    /// A case's name after `.`: an identifier, or a keyword the platform names a case by (the
    /// icon `.type`). A declaration still cannot be named by a keyword.
    fn variant_name(&mut self) -> PResult<Ident> {
        self.name_after_dot("a variant name")
    }

    /// A name after `.` or `?.`: an identifier, or a keyword the platform names a case or a field
    /// by (the icon `.type`, an invocation's `.action`). A declaration still cannot be named by
    /// a keyword, so only what the platform declares is reached this way.
    fn name_after_dot(&mut self, what: &str) -> PResult<Ident> {
        let mut out = self.name_segment(what)?;
        // A case or field the platform names with a hyphen (`.surround-left`): the hyphen is
        // written where a word would otherwise end, with no space after the name.
        while self.is(&Tok::Minus)
            && self.span().start == self.prev_end()
            && matches!(self.peek_at(1), Tok::Ident(_) | Tok::Kw(_))
        {
            self.bump();
            let next = self.name_segment(what)?;
            out.name.push('-');
            out.name.push_str(&next.name);
            out.span = out.span.to(next.span);
        }
        Ok(out)
    }

    /// One word of a name after `.`: an identifier, or a keyword the platform names it by.
    fn name_segment(&mut self, what: &str) -> PResult<Ident> {
        match self.peek().clone() {
            Tok::Ident(name) => {
                let span = self.bump().span;
                Ok(Ident {
                    name,
                    span,
                    from_template_of: None,
                })
            }
            Tok::Kw(k) => {
                let span = self.bump().span;
                Ok(Ident {
                    name: k.to_owned(),
                    span,
                    from_template_of: None,
                })
            }
            _ => self.unexpected(what),
        }
    }

    fn app_id(&mut self) -> PResult<String> {
        let mut out = self.ident("an app id such as `so.tilo.counter`")?.name;
        loop {
            // A segment may carry a hyphen, as the ids of apps that came before tilolang do
            // (`so.tilo.file-explorer`): it writes one where a word would otherwise end.
            let separator = if self.is(&Tok::Minus) {
                '-'
            } else if self.is(&Tok::Dot) {
                '.'
            } else {
                break;
            };
            // A segment after the first is only a name: one that spells a keyword
            // (`local.dev.my-app`, `so.tilo.type`) is still that name.
            let segment = match self.peek_at(1) {
                Tok::Ident(name) => name.clone(),
                Tok::Kw(word) => (*word).to_owned(),
                _ => break,
            };
            self.bump();
            self.bump();
            out.push(separator);
            out.push_str(&segment);
        }
        Ok(out)
    }

    /// The options after the app's title, each at most once. `previously:` takes an app id, or
    /// several in brackets; so does `schemes:`, each a URI scheme (`"tube"`).
    fn app_options(&mut self) -> PResult<AppOptions> {
        let mut out = AppOptions::default();
        let mut seen_previously = false;
        let mut seen_web = false;
        let mut seen_schemes = false;
        let mut seen_connections = false;
        let mut resources: Option<String> = None;
        let mut windows: Option<String> = None;
        if !self.eat(&Tok::LParen) {
            return Ok(out);
        }
        loop {
            self.skip_nl();
            if self.eat(&Tok::RParen) {
                break;
            }
            let key = self.ident(
                "`icon`, `category`, `tagline`, `keywords`, `previously`, `splash_budget`, \
                 `window`, `resources`, `windows`, `document`, `web`, `connections`, `schemes` or \
                 `engine`",
            )?;
            self.expect(&Tok::Colon)?;
            if key.name == "tagline" {
                if out.tagline.is_some() {
                    return self.fail(key.span, "`tagline:` is given twice".to_owned());
                }
                out.tagline = Some(self.plain_string(
                    "the app's tag line in quotes, such as \"Notes you write together\"",
                )?);
            } else if key.name == "keywords" {
                if !out.keywords.is_empty() {
                    return self.fail(key.span, "`keywords:` is given twice".to_owned());
                }
                if self.eat(&Tok::LBracket) {
                    loop {
                        self.skip_nl();
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        out.keywords.push(self.plain_string(
                            "a word people know the app by, in quotes, such as \"note\"",
                        )?);
                        self.skip_nl();
                        if !self.eat(&Tok::Comma) {
                            self.skip_nl();
                            self.expect(&Tok::RBracket)?;
                            break;
                        }
                    }
                } else {
                    out.keywords.push(self.plain_string(
                        "a word people know the app by, in quotes, such as \"note\"",
                    )?);
                }
            } else if key.name == "web" {
                if std::mem::replace(&mut seen_web, true) {
                    return self.fail(key.span, "`web:` is given twice".to_owned());
                }
                if self.eat(&Tok::LBracket) {
                    loop {
                        self.skip_nl();
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        out.web
                            .push(self.plain_string("a host in quotes, such as \"example.com\"")?);
                        self.skip_nl();
                        if !self.eat(&Tok::Comma) {
                            self.skip_nl();
                            self.expect(&Tok::RBracket)?;
                            break;
                        }
                    }
                } else {
                    out.web
                        .push(self.plain_string("a host in quotes, such as \"example.com\"")?);
                }
            } else if key.name == "connections" {
                if std::mem::replace(&mut seen_connections, true) {
                    return self.fail(key.span, "`connections:` is given twice".to_owned());
                }
                let what = "a kind of held connection in quotes, such as \"lsp\"";
                let mut kinds = Vec::new();
                if self.eat(&Tok::LBracket) {
                    loop {
                        self.skip_nl();
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        kinds.push((self.span(), self.plain_string(what)?));
                        self.skip_nl();
                        if !self.eat(&Tok::Comma) {
                            self.skip_nl();
                            self.expect(&Tok::RBracket)?;
                            break;
                        }
                    }
                } else {
                    kinds.push((self.span(), self.plain_string(what)?));
                }
                for (span, kind) in kinds {
                    if crate::connections::kind(&kind).is_none() {
                        return self.fail(
                            span,
                            format!(
                                "`{kind}` is no kind of held connection the platform keeps: it \
                                 keeps {}",
                                crate::connections::names()
                            ),
                        );
                    }
                    if !out.connections.contains(&kind) {
                        out.connections.push(kind);
                    }
                }
            } else if key.name == "schemes" {
                if std::mem::replace(&mut seen_schemes, true) {
                    return self.fail(key.span, "`schemes:` is given twice".to_owned());
                }
                if self.eat(&Tok::LBracket) {
                    loop {
                        self.skip_nl();
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        out.schemes
                            .push(self.plain_string("a URI scheme in quotes, such as \"tube\"")?);
                        self.skip_nl();
                        if !self.eat(&Tok::Comma) {
                            self.skip_nl();
                            self.expect(&Tok::RBracket)?;
                            break;
                        }
                    }
                } else {
                    out.schemes
                        .push(self.plain_string("a URI scheme in quotes, such as \"tube\"")?);
                }
            } else if key.name == "engine" {
                if out.engine.is_some() {
                    return self.fail(key.span, "`engine:` is given twice".to_owned());
                }
                out.engine = Some(self.plain_string(
                    "the runtime bundle the app shows a page with, such as \
                     \"tilo-runtime/2026.10.23-chromium\"",
                )?);
            } else if key.name == "rust" || key.name == "native" {
                let native = key.name == "native";
                let given = if native { &out.native } else { &out.rust };
                if given.is_some() {
                    return self.fail(key.span, format!("`{}:` is given twice", key.name));
                }
                let span = self.span();
                let dir = self.plain_string(if native {
                    "the directory of the native program's Rust crate the package carries, beside \
                     its sources, such as \"native\""
                } else {
                    "the directory of the Rust crate the package carries, beside its sources, \
                     such as \"rust\""
                })?;
                let path = std::path::Path::new(&dir);
                if dir.is_empty()
                    || path.is_absolute()
                    || path
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
                {
                    return self.fail(
                        span,
                        format!(
                            "`{key}: {dir:?}` is no directory of the package: it names one beside \
                             its sources, such as `{key}: \"{key}\"`",
                            key = key.name
                        ),
                    );
                }
                if native {
                    out.native = Some(dir);
                } else {
                    out.rust = Some(dir);
                }
            } else if key.name == "splash_budget" {
                if out.splash_budget.is_some() {
                    return self.fail(key.span, "`splash_budget:` is given twice".to_owned());
                }
                let span = self.span();
                let value = self.bump();
                let Tok::Int(ms) = value.tok else {
                    return self.fail(
                        span,
                        "`splash_budget:` is the milliseconds a person may wait for the app's \
                         first frame, such as `splash_budget: 250`"
                            .to_owned(),
                    );
                };
                let Some(ms) = u32::try_from(ms).ok().filter(|ms| *ms > 0) else {
                    return self.fail(
                        span,
                        format!(
                            "`splash_budget: {ms}` is no budget: it is a positive number of \
                             milliseconds"
                        ),
                    );
                };
                out.splash_budget = Some(ms);
            } else if key.name == "window" {
                if out.window.is_some() {
                    return self.fail(key.span, "`window:` is given twice".to_owned());
                }
                let view = self.ident(
                    "the view the app's window opens, such as `shell_settings` in `window: \
                     shell_settings for Shell`",
                )?;
                self.expect_kw("for")?;
                let root = self.ident(
                    "the root the app's window opens over, such as `Shell` or a named root like \
                     `layout`, in `window: shell_settings for Shell`",
                )?;
                out.window = Some(AppWindow { view, root });
            } else if key.name == "document" {
                if out.document.is_some() {
                    return self.fail(key.span, "`document:` is given twice".to_owned());
                }
                let root = self.ident(
                    "the name of the root each window shows one of, such as `document: workbook`, \
                     or of its items, such as `document: library.documents`",
                )?;
                let items = if self.eat(&Tok::Dot) {
                    Some(self.ident(
                        "the collection of the root each window shows one item of, such as \
                         `documents` in `document: library.documents`",
                    )?)
                } else {
                    None
                };
                out.document = Some(WindowDocument { root, items });
            } else if key.name == "previously" {
                if std::mem::replace(&mut seen_previously, true) {
                    return self.fail(key.span, "`previously:` is given twice".to_owned());
                }
                if self.eat(&Tok::LBracket) {
                    loop {
                        self.skip_nl();
                        if self.eat(&Tok::RBracket) {
                            break;
                        }
                        out.previously.push(self.app_id()?);
                        self.skip_nl();
                        if !self.eat(&Tok::Comma) {
                            self.skip_nl();
                            self.expect(&Tok::RBracket)?;
                            break;
                        }
                    }
                } else {
                    out.previously.push(self.app_id()?);
                }
            } else {
                if !matches!(
                    key.name.as_str(),
                    "icon" | "category" | "resources" | "windows"
                ) {
                    return self.fail(
                        key.span,
                        format!(
                            "an app has an `icon:`, a `category:`, a `tagline:`, `keywords:`, \
                             `previously:`, `splash_budget:`, `window:`, `resources:`, \
                             `windows:`, `document:`, `web:`, `connections:`, `schemes:`, \
                             `engine:`, `rust:` and `native:`, not `{}:`",
                            key.name
                        ),
                    );
                }
                self.expect(&Tok::Dot)?;
                let value = self.ident("a name after the dot, such as `.note`")?;
                let part = match key.name.as_str() {
                    "icon" => &mut out.icon,
                    "category" => {
                        if !APP_CATEGORIES.contains(&value.name.as_str()) {
                            return self.fail(
                                value.span,
                                format!(
                                    "`.{}` is not a category; an app is one of {}",
                                    value.name,
                                    APP_CATEGORIES
                                        .iter()
                                        .map(|c| format!("`.{c}`"))
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                ),
                            );
                        }
                        &mut out.category
                    }
                    "resources" => {
                        if !matches!(value.name.as_str(), "shared" | "own") {
                            return self.fail(
                                value.span,
                                format!(
                                    "`.{}` is not where resources are kept; an app's resources are \
                                     `.shared` with the workspace or each member's `.own`",
                                    value.name
                                ),
                            );
                        }
                        &mut resources
                    }
                    "windows" => {
                        if !matches!(value.name.as_str(), "shared" | "personal") {
                            return self.fail(
                                value.span,
                                format!(
                                    "`.{}` is not whose windows are; an app's windows are \
                                     `.shared` on the workspace's desktop or each person's \
                                     `.personal`",
                                    value.name
                                ),
                            );
                        }
                        &mut windows
                    }
                    other => {
                        return self.fail(
                            key.span,
                            format!(
                                "an app has an `icon:`, a `category:`, a `tagline:`, `keywords:`, \
                                 `previously:`, `splash_budget:`, `window:`, `resources:`, `windows:` \
                                 and `web:`, not `{other}:`"
                            ),
                        );
                    }
                };
                if part.replace(value.name).is_some() {
                    return self.fail(key.span, format!("`{}:` is given twice", key.name));
                }
            }
            self.skip_nl();
            if !self.eat(&Tok::Comma) {
                self.skip_nl();
                self.expect(&Tok::RParen)?;
                break;
            }
        }
        out.own_resources = resources.as_deref() == Some("own");
        out.personal_windows = windows.as_deref() == Some("personal");
        Ok(out)
    }

    fn plain_string(&mut self, what: &str) -> PResult<String> {
        if let Tok::Str(pieces) = self.peek().clone() {
            let span = self.bump().span;
            let mut out = String::new();
            for piece in pieces {
                match piece {
                    StrPiece::Lit(s) => out.push_str(&s),
                    StrPiece::Interp { .. } => {
                        return self
                            .fail(span, format!("{what} cannot contain `{{ }}` interpolation"));
                    }
                }
            }
            Ok(out)
        } else {
            self.unexpected(what)
        }
    }

    fn recover_stmt(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.peek() {
                Tok::Eof => return,
                Tok::Newline if depth == 0 => return,
                Tok::LBrace => depth += 1,
                Tok::RBrace => {
                    if depth == 0 {
                        return;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.bump();
        }
    }

    fn at_item_start(&self) -> bool {
        matches!(self.peek(), Tok::Doc(_))
            || ITEM_KWS.iter().any(|k| self.is_kw(k))
            || self.at_root_decl()
            || self.at_device_root_decl()
            || self.at_default_view()
            || self.at_row_view()
            || self.at_place_view()
            || self.at_template_view()
            || self.at_scenario()
            || self.at_action_role().is_some()
    }

    fn at_row_view(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "row")
            && matches!(self.peek_at(1), Tok::Kw("view"))
    }

    /// `place view v for T` at the start of an item.
    fn at_place_view(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "place")
            && matches!(self.peek_at(1), Tok::Kw("view"))
    }

    /// `template view v(...) { ... }` at the start of an item: a view that expands where it is
    /// called.
    fn at_template_view(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "template")
            && matches!(self.peek_at(1), Tok::Kw("view"))
    }

    fn at_views(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "views")
            && matches!(self.peek_at(1), Tok::Ident(_) | Tok::Kw("view"))
    }

    fn at_scenario(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "scenario")
            && matches!(self.peek_at(1), Tok::Str(_))
    }

    fn at_op(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "op") && matches!(self.peek_at(1), Tok::Str(_))
    }

    /// `op "name"` and what it does besides answering, on the rest of its line: `changes
    /// device`, `reaches outside` and `leaves`, separated by commas.
    fn op_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<crate::ast::OpDecl> {
        use crate::ast::{OpDecl, OpFact};
        self.bump();
        let node = self.node();
        let name_span = self.span();
        let name = self.plain_string("the op's name in quotes")?;
        let mut facts = Vec::new();
        while !matches!(self.peek(), Tok::Newline | Tok::Eof) {
            if !facts.is_empty() && !self.eat(&Tok::Comma) {
                return self.unexpected("`,` before the next thing the op does");
            }
            let first = self.span();
            let (fact, words) = match self.peek() {
                Tok::Ident(w) if w == "changes" => (OpFact::ChangesDevice, 2),
                Tok::Ident(w) if w == "reaches" => (OpFact::ReachesOutside, 2),
                Tok::Ident(w) if w == "leaves" => (OpFact::Leaves, 1),
                _ => {
                    return self.unexpected(
                        "what the op does besides answering: `changes device`, `reaches outside` \
                         or `leaves`",
                    );
                }
            };
            self.bump();
            if words == 2 {
                let second = if fact == OpFact::ChangesDevice {
                    "device"
                } else {
                    "outside"
                };
                if !matches!(self.peek(), Tok::Ident(w) if w == second) {
                    return self.unexpected(&format!("`{}`", fact.words()));
                }
                self.bump();
            }
            facts.push((fact, first.to(Span::new(self.prev_end(), self.prev_end()))));
        }
        Ok(OpDecl {
            node,
            doc,
            name,
            name_span,
            facts,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn at_trigger(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "trigger")
            && matches!(self.peek_at(1), Tok::Ident(_))
    }

    fn trigger_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<crate::ast::TriggerDecl> {
        use crate::ast::{TriggerDecl, TriggerWhen};
        self.bump();
        let node = self.node();
        let name = self.ident("the trigger's name")?;
        let mut params = if self.is(&Tok::LParen) {
            self.params()?
        } else {
            Vec::new()
        };
        let param = params.first().cloned();
        for extra in params.drain(1..) {
            self.diags.push(Diagnostic::new(
                "E003",
                extra.name.span,
                "a trigger runs for one record: `trigger remind(t: Task) ...` walks the resources of Task. Declare another trigger for another type",
            ));
        }
        let when = if matches!(self.peek(), Tok::Ident(n) if n == "every") {
            let span = self.bump().span;
            let (amount, unit) = match self.peek() {
                Tok::Duration(amount, unit) => (*amount, *unit),
                _ => return self.unexpected("a length of time, such as `30m`"),
            };
            self.bump();
            TriggerWhen::Every { amount, unit, span }
        } else if matches!(self.peek(), Tok::Ident(n) if n == "at") {
            let span = self.bump().span;
            let expr = self.expr()?;
            TriggerWhen::At { expr, span }
        } else {
            return self
                .unexpected("`every` and a length of time, or `at` and a time the record holds");
        };
        let device = if matches!(self.peek(), Tok::Ident(n) if n == "on") {
            self.bump();
            Some(self.expr()?)
        } else {
            None
        };
        self.expect(&Tok::Colon)?;
        let call = self.expr()?;
        Ok(TriggerDecl {
            node,
            doc,
            name,
            param,
            when,
            device,
            call,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn at_action_role(&self) -> Option<ActionRole> {
        let role = match self.peek() {
            Tok::Ident(n) if n == "primary" => ActionRole::Primary,
            Tok::Ident(n) if n == "destructive" => ActionRole::Destructive,
            Tok::Ident(n) if n == "migration" => ActionRole::Migration,
            Tok::Ident(n) if n == "initial" => ActionRole::Initial,
            Tok::Ident(n) if n == "opened" => ActionRole::Opened,
            Tok::Ident(n) if n == "closed" => ActionRole::Closed,
            Tok::Ident(n) if n == "agents" => ActionRole::Agents,
            _ => return None,
        };
        let next_is_role = matches!(self.peek_at(1), Tok::Ident(n) if matches!(n.as_str(), "primary" | "destructive" | "migration" | "initial" | "opened" | "closed" | "agents"));
        (matches!(self.peek_at(1), Tok::Kw("action" | "flow")) || next_is_role).then_some(role)
    }

    fn at_root_decl(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "root")
            && matches!(self.peek_at(1), Tok::Ident(_))
    }

    /// `device root T` or `device root name: T` at the start of an item: a root each device
    /// keeps its own.
    fn at_device_root_decl(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "device")
            && matches!(self.peek_at(1), Tok::Ident(n) if n == "root")
            && matches!(self.peek_at(2), Tok::Ident(_))
    }

    fn at_default_view(&self) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == "default")
            && matches!(self.peek_at(1), Tok::Kw("view"))
    }

    /// `x` or `x: T`: a value an event carries, with its type when written.
    fn event_param(&mut self, what: &str) -> Result<crate::ast::EventParam, Abort> {
        let name = self.ident(what)?;
        let ty = if self.eat(&Tok::Colon) {
            Some(self.type_expr()?)
        } else {
            None
        };
        Ok(crate::ast::EventParam {
            name,
            ty,
            label: None,
            opts: Vec::new(),
        })
    }

    fn recover_item(&mut self) {
        let mut depth = 0usize;
        let mut first = true;
        loop {
            match self.peek() {
                Tok::Eof => return,
                Tok::LBrace => depth += 1,
                Tok::RBrace => depth = depth.saturating_sub(1),
                Tok::Newline if depth == 0 => {
                    self.skip_nl();
                    if self.at_item_start() {
                        return;
                    }
                    continue;
                }
                _ => {
                    if depth == 0 && !first && self.at_item_start() && self.pos > 0 {
                        return;
                    }
                }
            }
            first = false;
            self.bump();
        }
    }

    fn module(&mut self) -> Option<Module> {
        self.skip_nl();
        let start = self.span();
        let header = if self.is_kw("app") {
            self.bump();
            let id = self.app_id().ok()?;
            let title = self.plain_string("the app title in quotes").ok()?;
            let options = self.app_options().ok()?;
            AppHeader {
                id,
                title,
                icon: options.icon,
                category: options.category,
                tagline: options.tagline,
                keywords: options.keywords,
                previously: options.previously,
                splash_budget: options.splash_budget,
                window: options.window,
                own_resources: options.own_resources,
                personal_windows: options.personal_windows,
                document: options.document,
                web: options.web,
                connections: options.connections,
                schemes: options.schemes,
                engine: options.engine,
                rust: options.rust,
                native: options.native,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }
        } else {
            self.diags.push(Diagnostic::new(
                "E010",
                start,
                "a module starts with `app <app id> \"<title>\"`, for example `app so.tilo.counter \"Counter\"`",
            ));
            return None;
        };
        let mut items = Vec::new();
        loop {
            self.skip_nl();
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            match self.item() {
                Ok(item) => items.push(item),
                Err(Abort) => self.recover_item(),
            }
        }
        Some(Module { app: header, items })
    }

    fn file(&mut self) -> (Option<AppHeader>, Vec<Item>) {
        self.skip_nl();
        let start = self.span();
        let mut header = None;
        if self.is_kw("app") {
            self.bump();
            let id = self.app_id();
            let title = id
                .and_then(|id| {
                    let title = self.plain_string("the app title in quotes")?;
                    Ok((id, title, self.app_options()?))
                })
                .ok();
            match title {
                Some((id, title, options)) => {
                    header = Some(AppHeader {
                        id,
                        title,
                        icon: options.icon,
                        category: options.category,
                        tagline: options.tagline,
                        keywords: options.keywords,
                        previously: options.previously,
                        splash_budget: options.splash_budget,
                        window: options.window,
                        own_resources: options.own_resources,
                        personal_windows: options.personal_windows,
                        document: options.document,
                        web: options.web,
                        connections: options.connections,
                        schemes: options.schemes,
                        engine: options.engine,
                        rust: options.rust,
                        native: options.native,
                        span: start.to(Span::new(self.prev_end(), self.prev_end())),
                    });
                }
                None => self.recover_item(),
            }
        }
        let mut items = Vec::new();
        loop {
            self.skip_nl();
            if matches!(self.peek(), Tok::Eof) {
                break;
            }
            if self.is_kw("app") {
                let span = self.span();
                self.diags.push(Diagnostic::new(
                    "E017",
                    span,
                    "the `app` header comes first in its file, and only once in a package",
                ));
                self.bump();
                self.recover_item();
                continue;
            }
            match self.item() {
                Ok(item) => items.push(item),
                Err(Abort) => self.recover_item(),
            }
        }
        (header, items)
    }

    fn docs(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let mut prev_end = None;
        while let Tok::Doc(text) = self.peek().clone() {
            let span = self.span();
            // A blank line between two `///` lines is a paragraph break: the canonical form writes it
            // as a `///` line of its own, since a doc comment is prose.
            if let Some(end) = prev_end {
                let between = self
                    .src
                    .get(end - self.base..span.start - self.base)
                    .unwrap_or_default();
                let blank = between.matches('\n').count() > 1
                    && between
                        .chars()
                        .all(|c| matches!(c, ' ' | '\t' | '\r' | '\n'));
                if blank && !out.last().is_some_and(|line: &String| line.is_empty()) {
                    out.push(String::new());
                }
            }
            prev_end = Some(span.end);
            self.bump();
            out.push(text);
            self.skip_nl();
        }
        out
    }

    fn item(&mut self) -> PResult<Item> {
        let doc = self.docs();
        let start = self.span();
        if matches!(self.peek(), Tok::Ident(n) if n == "prefs")
            && matches!(self.peek_at(1), Tok::Ident(_))
        {
            return self.prefs_decl(doc, start).map(Item::Type);
        }
        if self.at_root_decl() || self.at_device_root_decl() {
            let device = self.at_device_root_decl();
            if device {
                self.bump();
            }
            self.bump();
            let node = self.node();
            let name = if matches!(self.peek_at(1), Tok::Colon) {
                let name = self.ident("the root's name")?;
                self.bump();
                Some(name)
            } else {
                None
            };
            let ty = self.type_expr()?;
            return Ok(Item::Root(RootDecl {
                node,
                doc,
                name,
                device,
                ty,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }));
        }
        if self.at_default_view() {
            self.bump();
            self.bump();
            let node = self.node();
            let view = self.ident("the name of the default view")?;
            self.expect_kw("for")?;
            let ty = self.type_expr()?;
            return Ok(Item::DefaultView(DefaultViewDecl {
                node,
                doc,
                view,
                ty,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }));
        }
        if self.at_row_view() {
            self.bump();
            self.bump();
            let node = self.node();
            let view = self.ident("the name of the row view")?;
            self.expect_kw("for")?;
            let ty = self.type_expr()?;
            return Ok(Item::RowView(DefaultViewDecl {
                node,
                doc,
                view,
                ty,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }));
        }
        if self.at_place_view() {
            self.bump();
            self.bump();
            let node = self.node();
            let view = self.ident("the name of the place view")?;
            self.expect_kw("for")?;
            let ty = self.type_expr()?;
            return Ok(Item::PlaceView(DefaultViewDecl {
                node,
                doc,
                view,
                ty,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }));
        }
        if self.at_views() {
            self.bump();
            let node = self.node();
            let mut views = vec![self.views_entry()?];
            while self.eat(&Tok::Comma) {
                views.push(self.views_entry()?);
            }
            self.expect_kw("for")?;
            let ty = self.type_expr()?;
            return Ok(Item::Views(ViewsDecl {
                node,
                doc,
                views,
                ty,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }));
        }
        if self.at_op() {
            return self.op_decl(doc, start).map(Item::Op);
        }
        if self.at_scenario() {
            self.bump();
            let node = self.node();
            let name_span = self.span();
            let name = self.plain_string("the scenario's name in quotes")?;
            let result = if self.eat(&Tok::Arrow) {
                Some(self.type_expr()?)
            } else {
                None
            };
            let body = self.block()?;
            return Ok(Item::Scenario(ScenarioDecl {
                node,
                doc,
                name,
                name_span,
                result,
                body,
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            }));
        }
        if self.at_template_view() {
            self.bump();
            let mut view = self.view(doc, start)?;
            view.template = true;
            return Ok(Item::View(view));
        }
        if self.at_trigger() {
            return Ok(Item::Trigger(self.trigger_decl(doc, start)?));
        }
        let mut role = None;
        while let Some(r) = self.at_action_role() {
            let span = self.bump().span;
            if role.is_some() {
                self.diags.push(Diagnostic::new(
                    "E090",
                    span,
                    "an action is `primary`, `destructive`, a `migration` or `initial`, one of them: the primary action is the one main thing to do, a destructive one never is, and a migration and an initial action are never offered. Keep one of the words",
                ));
                continue;
            }
            role = Some((r, span));
        }
        if matches!(self.peek(), Tok::Ident(n) if n == "flow") {
            let span = self.span();
            return self.fail(
                span,
                "`flow` is not a declaration: an action that runs other actions is an action. Write `action` in its place",
            );
        }
        let Tok::Kw(kw) = self.peek().clone() else {
            return self.unexpected(ITEM_EXPECTED);
        };
        match kw {
            "use" => self.use_decl(doc, start).map(Item::Use),
            "type" if matches!(self.peek_at(2), Tok::Assign) => {
                self.alias_decl(doc, start).map(Item::Alias)
            }
            "type" => self.type_decl(doc, start).map(Item::Type),
            "enum" => self.enum_decl(doc, start).map(Item::Enum),
            "action" => self.action(doc, role, start).map(Item::Action),
            "view" => self.view(doc, start).map(Item::View),
            "fn" => self.func(doc, start).map(Item::Fn),
            _ => self.unexpected(ITEM_EXPECTED),
        }
    }

    fn enum_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<EnumDecl> {
        self.expect_kw("enum")?;
        let node = self.node();
        let name = self.ident("an enum name")?;
        self.expect(&Tok::LBrace)?;
        let mut variants = Vec::new();
        loop {
            self.skip_nl();
            if self.eat(&Tok::RBrace) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                return self.unexpected("`}` to close the enum");
            }
            let vdoc = self.docs();
            let vstart = self.span();
            let vnode = self.node();
            let vname = match self.ident("a variant name") {
                Ok(n) => n,
                Err(Abort) => {
                    self.recover_stmt();
                    continue;
                }
            };
            let fields = if self.is(&Tok::LParen) && !self.at_variant_opts() {
                self.params()?
            } else {
                Vec::new()
            };
            let opts = if self.at_variant_opts() {
                self.action_opts()?
            } else {
                Vec::new()
            };
            variants.push(VariantDecl {
                node: vnode,
                doc: vdoc,
                name: vname,
                fields,
                opts,
                span: vstart.to(Span::new(self.prev_end(), self.prev_end())),
            });
            if !self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::Newline | Tok::RBrace) {
                let _: PResult<()> = self.unexpected("a new line, `,` or `}` after the variant");
                self.recover_stmt();
            }
        }
        Ok(EnumDecl {
            node,
            doc,
            name,
            variants,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    /// `(icon: .pin)` after a variant: options, told from a payload `(x: T)` by what follows the
    /// colon.
    fn at_variant_opts(&self) -> bool {
        self.is(&Tok::LParen)
            && matches!(self.peek_at(1), Tok::Ident(_))
            && matches!(self.peek_at(2), Tok::Colon)
            && !matches!(self.peek_at(3), Tok::Ident(_) | Tok::LParen)
    }

    /// One view of a `views` declaration: its name, and the options it is offered by.
    fn views_entry(&mut self) -> PResult<crate::ast::ViewsEntry> {
        let view = self.ident("the name of a view")?;
        let opts = if self.at_variant_opts() {
            self.action_opts()?
        } else {
            Vec::new()
        };
        Ok(crate::ast::ViewsEntry { view, opts })
    }

    fn use_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<UseDecl> {
        self.expect_kw("use")?;
        let node = self.node();
        let app = self.app_id()?;
        let alias = if self.eat_kw("as") {
            Some(self.ident("an alias")?)
        } else {
            None
        };
        Ok(UseDecl {
            node,
            doc,
            app,
            alias,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn alias_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<AliasDecl> {
        self.expect_kw("type")?;
        let node = self.node();
        let name = self.ident("a type name")?;
        self.expect(&Tok::Assign)?;
        let ty = self.type_expr()?;
        Ok(AliasDecl {
            node,
            doc,
            name,
            ty,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn type_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<TypeDecl> {
        self.expect_kw("type")?;
        self.record_decl(doc, start, false)
    }

    /// `prefs Preferences { ... }`: the app's preferences, a record type the settings service
    /// keeps (`settings/apps/<app>`). One per package.
    fn prefs_decl(&mut self, doc: Vec<String>, start: Span) -> PResult<TypeDecl> {
        self.bump();
        self.record_decl(doc, start, true)
    }

    fn record_decl(&mut self, doc: Vec<String>, start: Span, prefs: bool) -> PResult<TypeDecl> {
        let node = self.node();
        let name = self.ident("a type name")?;
        let mut origin = None;
        let mut title = None;
        let mut untitled = None;
        let mut label = None;
        let mut noun = None;
        let mut readers = None;
        let mut sealed = false;
        if self.eat(&Tok::LParen) {
            loop {
                self.skip_nl();
                if self.eat(&Tok::RParen) {
                    break;
                }
                let key = self.ident(
                    "`origin`, `title`, `untitled`, `label`, `noun`, `readers` or `sealed`",
                )?;
                self.expect(&Tok::Colon)?;
                match key.name.as_str() {
                    "origin" => origin = Some(self.type_origin()?),
                    "title" => {
                        let span = self.span();
                        let field = self.ident("the field that names a record of the type")?;
                        title = Some(TitleDecl { field, span });
                    }
                    "untitled" => {
                        let span = self.span();
                        let words =
                            self.plain_string("what the type is called while its title is empty")?;
                        untitled = Some(UntitledDecl { words, span });
                    }
                    "label" => {
                        label = Some(self.plain_string("the words a person reads the type as")?);
                    }
                    "noun" => {
                        noun = Some(self.plain_string("what one of the type is called")?);
                    }
                    "readers" => {
                        let span = self.span();
                        let who = self.ident(
                            "who reads the type's records: `author`, `author here`, `author and` a role, or a field naming members",
                        )?;
                        let rule = if who.name == "author" && self.eat_kw("and") {
                            // `author and moderator`: the author, and whoever holds the role.
                            let role = self.ident(
                                "the role whose members read them too: `viewer`, `commenter`, `editor`, `moderator` or `owner`",
                            )?;
                            let Some(named) = tilo_action_policy::Role::parse(&role.name) else {
                                return self.fail(
                                    role.span,
                                    format!(
                                        "`{}` is not a role; a workspace's roles are `viewer`, `commenter`, `editor`, `moderator` and `owner`",
                                        role.name
                                    ),
                                );
                            };
                            crate::meta::ReaderRule::AuthorAnd { role: named }
                        } else if who.name == "author" {
                            // `author here`: theirs on the device it was made on, and no other.
                            let here = matches!(self.peek(), Tok::Ident(w) if w == "here");
                            if here {
                                self.bump();
                            }
                            let until = if matches!(self.peek(), Tok::Ident(w) if w == "until") {
                                self.bump();
                                Some(
                                    self.ident("the `Bool` field that hands it to every member")?
                                        .name,
                                )
                            } else {
                                None
                            };
                            crate::meta::ReaderRule::Author { until, here }
                        } else {
                            crate::meta::ReaderRule::Field { field: who.name }
                        };
                        readers = Some(ReadersDecl {
                            rule,
                            span: span.to(Span::new(self.prev_end(), self.prev_end())),
                        });
                    }
                    "sealed" => {
                        sealed = self.eat_kw("true");
                        if !sealed && !self.eat_kw("false") {
                            return self.unexpected("`true` or `false` after `sealed:`");
                        }
                    }
                    other => {
                        return self.fail(
                            key.span,
                            format!(
                                "a type's options are `origin:`, `title:`, `untitled:`, `label:`, `noun:`, `readers:` and `sealed:`, not `{other}:`"
                            ),
                        );
                    }
                }
                if !self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::RParen) {
                    return self.unexpected("`,` or `)` after a type's option");
                }
            }
        }
        self.expect(&Tok::LBrace)?;
        let mut fields = Vec::new();
        let mut search: Option<SearchBlock> = None;
        let mut live: Option<LiveDecl> = None;
        let mut groups: Vec<GroupDecl> = Vec::new();
        loop {
            self.skip_nl();
            if self.eat(&Tok::RBrace) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                return self.unexpected("`}` to close the type");
            }
            // What is declared is behind the comment it is documented with, which the declaration
            // reads.
            let at = self.docs_ahead();
            if matches!(self.peek_at(at), Tok::Ident(w) if w == "search")
                && matches!(self.peek_at(at + 1), Tok::LBrace)
            {
                match self.search_block() {
                    Ok(block) => {
                        if search.is_some() {
                            let _: PResult<()> = self.fail(
                                block.span,
                                "a type has one `search` block; put every filter, sort and hide in it",
                            );
                        } else {
                            search = Some(block);
                        }
                    }
                    Err(Abort) => self.recover_stmt(),
                }
                continue;
            }
            // `live when <expr>`; a field called `live` is `live: T`, so the word after tells them
            // apart.
            if matches!(self.peek_at(at), Tok::Ident(w) if w == "live")
                && matches!(self.peek_at(at + 1), Tok::Ident(w) if w == "when")
            {
                for _ in 0..at {
                    self.bump();
                }
                let start = self.bump().span;
                self.bump();
                match self.expr() {
                    Ok(when) => {
                        let span = start.to(Span::new(self.prev_end(), self.prev_end()));
                        if live.is_some() {
                            let _: PResult<()> = self.fail(
                                span,
                                "a type says once when it is live; join the conditions with `and` or `or`",
                            );
                        } else {
                            live = Some(LiveDecl { when, span });
                        }
                        if !matches!(self.peek(), Tok::Newline | Tok::RBrace) {
                            let _: PResult<()> =
                                self.unexpected("a new line or `}` after `live when ...`");
                            self.recover_stmt();
                        }
                    }
                    Err(Abort) => self.recover_stmt(),
                }
                continue;
            }
            // `group when: start, end`; a field called `group` is `group: T`, so the name after
            // the word tells them apart.
            if matches!(self.peek_at(at), Tok::Ident(w) if w == "group")
                && matches!(self.peek_at(at + 1), Tok::Ident(_))
                && matches!(self.peek_at(at + 2), Tok::Colon)
            {
                for _ in 0..at {
                    self.bump();
                }
                match self.group_decl() {
                    Ok(group) => groups.push(group),
                    Err(Abort) => self.recover_stmt(),
                }
                continue;
            }
            if matches!(self.peek_at(at), Tok::Ident(w) if w == "derive") {
                let _: PResult<()> = self.fail(
                    self.span(),
                    "a type holds fields; a value worked out from what a collection holds is computed by a view or a function that reads the collection",
                );
                self.recover_stmt();
                continue;
            }
            match self.field() {
                Ok(f) => {
                    fields.push(f);
                    if !self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::Newline | Tok::RBrace)
                    {
                        let _: PResult<()> =
                            self.unexpected("a new line, `,` or `}` after the field");
                        self.recover_stmt();
                    }
                }
                Err(Abort) => self.recover_stmt(),
            }
        }
        Ok(TypeDecl {
            node,
            doc,
            name,
            prefs,
            origin,
            title,
            untitled,
            label,
            noun,
            readers,
            sealed,
            fields,
            groups,
            search,
            live,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    /// `group when: start, end, all_day`: the group's name, then the fields that form it.
    fn group_decl(&mut self) -> PResult<GroupDecl> {
        let start = self.bump().span;
        let name = self.ident("the name the fields read as together")?;
        self.expect(&Tok::Colon)?;
        let mut fields = vec![self.ident("a field of the group")?];
        while self.eat(&Tok::Comma) {
            fields.push(self.ident("a field of the group")?);
        }
        if !matches!(self.peek(), Tok::Newline | Tok::RBrace) {
            let _: PResult<()> = self.unexpected("a new line or `}` after the group's fields");
            self.recover_stmt();
        }
        Ok(GroupDecl {
            name,
            fields,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn type_origin(&mut self) -> PResult<Ident> {
        let first = self.ident("the origin's kind, such as `imap.message`")?;
        let mut name = first.name.clone();
        let mut span = first.span;
        while self.eat(&Tok::Dot) {
            let part = self.ident("the rest of the origin's kind")?;
            name.push('.');
            name.push_str(&part.name);
            span = span.to(part.span);
        }
        Ok(Ident {
            name,
            span,
            from_template_of: None,
        })
    }

    /// `search { ... }`: one `filter`, `sort` or `hide` per line (search.md, "What a type declares").
    fn search_block(&mut self) -> PResult<SearchBlock> {
        let start = self.bump().span;
        self.expect(&Tok::LBrace)?;
        let mut entries = Vec::new();
        loop {
            self.skip_nl();
            if self.eat(&Tok::RBrace) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                return self.unexpected("`}` to close the search block");
            }
            match self.search_entry() {
                Ok(entry) => {
                    entries.push(entry);
                    if !self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::Newline | Tok::RBrace)
                    {
                        let _: PResult<()> =
                            self.unexpected("a new line or `}` after the search line");
                        self.recover_stmt();
                    }
                }
                Err(Abort) => self.recover_stmt(),
            }
        }
        Ok(SearchBlock {
            entries,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn search_entry(&mut self) -> PResult<SearchEntry> {
        let start = self.span();
        let word = self
            .ident("`filter`, `sort`, `hide`, `conceal`, `kind`, `people`, `identity` or `key`")?;
        let kind = match word.name.as_str() {
            "filter" => {
                if matches!(self.peek(), Tok::Str(_)) {
                    let label_span = self.span();
                    let label = self.plain_string("a filter's label")?;
                    if !self.eat(&Tok::Assign) {
                        return self.unexpected(
                            "`=` and what the filter holds of: `filter \"Open\" = not done`",
                        );
                    }
                    let (expr, opts) = split_opts(self.expr()?);
                    SearchEntryKind::Named {
                        label,
                        label_span,
                        expr,
                        opts,
                    }
                } else {
                    let field = self.ident("the field a filter is on")?;
                    let label = if matches!(self.peek(), Tok::Str(_)) {
                        Some(self.plain_string("a filter's label")?)
                    } else {
                        None
                    };
                    let opts = self.action_opts()?;
                    SearchEntryKind::Field { field, label, opts }
                }
            }
            "sort" => {
                let field = self.ident("the field to sort by")?;
                let order = self.ident("`newest`, `oldest`, `a_z` or `z_a`")?;
                SearchEntryKind::Sort { field, order }
            }
            "hide" => SearchEntryKind::Hide {
                field: self.ident("the field to keep out of filters")?,
            },
            "conceal" => SearchEntryKind::Conceal {
                field: self.ident("the field to keep out of the search index")?,
            },
            "kind" => SearchEntryKind::Kind {
                kind: self.ident("`conversation`, `message`, `person` or `agent`")?,
            },
            "people" => SearchEntryKind::People {
                field: self.ident("the field naming who the resource is with")?,
            },
            "identity" => SearchEntryKind::Identity {
                field: self.ident("the Int field a resource is named by")?,
            },
            "key" => SearchEntryKind::Key {
                field: self.ident("the Text field a record is addressed by")?,
            },
            other => {
                return self.fail(
                    word.span,
                    format!(
                        "a search block holds `filter`, `sort`, `hide`, `conceal`, `kind`, `people`, `identity` and `key` lines; `{other}` is none of them"
                    ),
                );
            }
        };
        Ok(SearchEntry {
            kind,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn field(&mut self) -> PResult<FieldDecl> {
        let doc = self.docs();
        let start = self.span();
        let node = self.node();
        let name = self.ident("a field name")?;
        self.expect(&Tok::Colon)?;
        let ty = self.type_expr()?;
        let merge = if self.is_kw("merge") {
            let s = self.bump().span;
            let kind_ident = self.ident("`register`, `counter` or `text`")?;
            let kind = match kind_ident.name.as_str() {
                "register" => MergeKind::Register,
                "counter" => MergeKind::Counter,
                "text" => MergeKind::Text,
                other => {
                    return self.fail(kind_ident.span, format!("unknown merge kind `{other}`; the merge kinds are register, counter and text"));
                }
            };
            Some(MergeSpec {
                kind,
                span: s.to(kind_ident.span),
            })
        } else {
            None
        };
        let (secret, readonly, label, changed) = self.field_options()?;
        let default = if self.eat(&Tok::Assign) {
            Some(self.expr()?)
        } else {
            None
        };
        Ok(FieldDecl {
            node,
            doc,
            name,
            ty,
            merge,
            secret,
            readonly,
            label,
            changed,
            default,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    /// What a field says of itself, in parentheses after its type, separated by commas:
    /// `(secret)` when history must never show its value, `(readonly)` when only the record's
    /// actions set it, `label: "..."` for the words a person reads, and `changed: "..."` (with
    /// `changed_one:`) for what history says a change of it did.
    fn field_options(&mut self) -> PResult<(bool, bool, Option<String>, Option<ChangedWords>)> {
        const FORMS: &str = "a field is its name, its type, `(label: \"...\")` for the words a person reads, `(secret)` when history must never show its value, `(readonly)` when only the record's actions set it, `(changed: \"keeps {after} backups\", changed_one: \"keeps one backup\")` for what history says a change of it did, and its default";
        let (mut secret, mut readonly, mut label, mut words, mut one) =
            (false, false, None, None, None);
        if !self.eat(&Tok::LParen) {
            return Ok((secret, readonly, label, None));
        }
        loop {
            let option = self.ident("a field's option")?;
            match option.name.as_str() {
                "secret" => secret = true,
                "readonly" => readonly = true,
                "label" => {
                    self.expect(&Tok::Colon)?;
                    label = Some(self.plain_string("a field's label")?);
                }
                "changed" | "changed_one" => {
                    self.expect(&Tok::Colon)?;
                    let said = self.changed_words()?;
                    if option.name == "changed" {
                        words = Some(said);
                    } else {
                        one = Some(said);
                    }
                }
                _ => return self.fail(option.span, FORMS),
            }
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        let changed = match (words, one) {
            (Some(words), one) => Some(crate::meta::ChangedWords { words, one }),
            (None, Some(_)) => {
                let at = self.span();
                return self.fail(
                    at,
                    "`changed_one:` says a count of one, beside the words `changed:` gives",
                );
            }
            (None, None) => None,
        };
        Ok((secret, readonly, label, changed))
    }

    /// Words of a field's `changed:`, which read `{before}` and `{after}` and no other value.
    fn changed_words(&mut self) -> PResult<String> {
        const WHAT: &str = "`changed:` takes words in quotes, which may read the value the change found and left: `changed: \"keeps {after} hourly backups\"`";
        let Tok::Str(pieces) = self.peek().clone() else {
            return self.unexpected(WHAT);
        };
        let span = self.bump().span;
        let mut out = String::new();
        for piece in pieces {
            match piece {
                StrPiece::Lit(text) if !text.contains(['{', '}']) => out.push_str(&text),
                StrPiece::Interp { expr, .. } if matches!(expr.trim(), "before" | "after") => {
                    out.push('{');
                    out.push_str(expr.trim());
                    out.push('}');
                }
                _ => return self.fail(span, WHAT),
            }
        }
        Ok(out)
    }

    fn type_expr(&mut self) -> PResult<TypeExpr> {
        let start = self.span();
        let first = self.one_type()?;
        if !self.is(&Tok::Pipe) {
            return Ok(first);
        }
        let mut cases = vec![first];
        while self.eat(&Tok::Pipe) {
            self.skip_nl();
            cases.push(self.one_type()?);
        }
        Ok(TypeExpr {
            kind: TypeExprKind::Union(cases),
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn one_type(&mut self) -> PResult<TypeExpr> {
        let start = self.span();
        if self.eat(&Tok::LParen) {
            if self.is(&Tok::RParen) {
                let close = self.bump().span;
                return Ok(TypeExpr {
                    kind: TypeExprKind::Tuple(Vec::new()),
                    span: start.to(close),
                });
            }
            let mut items = vec![self.type_expr()?];
            while self.eat(&Tok::Comma) {
                items.push(self.type_expr()?);
            }
            self.expect(&Tok::RParen)?;
            // `(T) -> View`: a function of the items in parentheses.
            if self.eat(&Tok::Arrow) {
                let result = self.type_expr()?;
                let span = start.to(Span::new(self.prev_end(), self.prev_end()));
                return Ok(TypeExpr {
                    kind: TypeExprKind::Fn(items, Box::new(result)),
                    span,
                });
            }
            let span = start.to(Span::new(self.prev_end(), self.prev_end()));
            return Ok(TypeExpr {
                kind: TypeExprKind::Tuple(items),
                span,
            });
        }
        let first = self.ident("a type")?;
        if TYPE_ARGS.contains(&first.name.as_str()) && self.is(&Tok::Lt) {
            self.bump();
            let mut args = vec![self.type_expr()?];
            while self.eat(&Tok::Comma) {
                args.push(self.type_expr()?);
            }
            self.expect(&Tok::Gt)?;
            let span = start.to(Span::new(self.prev_end(), self.prev_end()));
            return Ok(TypeExpr {
                kind: TypeExprKind::Generic(first, args),
                span,
            });
        }
        let mut path = vec![first];
        while self.is(&Tok::Dot) && matches!(self.peek_at(1), Tok::Ident(_)) {
            self.bump();
            path.push(self.ident("a type name")?);
        }
        let span = start.to(Span::new(self.prev_end(), self.prev_end()));
        Ok(TypeExpr {
            kind: TypeExprKind::Named(path),
            span,
        })
    }

    fn params(&mut self) -> PResult<Vec<Param>> {
        self.expect(&Tok::LParen)?;
        let mut out = Vec::new();
        while !self.is(&Tok::RParen) {
            let node = self.node();
            let name = self.ident("a parameter name")?;
            self.expect(&Tok::Colon)?;
            let ty = self.type_expr()?;
            // What a parameter says of itself, written in one place: `above: Option<Task> (above)`, the
            // place the view offering the action supplies it in, which no caller gives and so takes no
            // default; `token: Text (secret)`, a value handed over once and kept nowhere; `saved: Bool
            // (label: "On the Watch later list")`, what it is called where a person gives it.
            let (place, secret, label) = if self.is(&Tok::LParen)
                && matches!(self.peek_at(2), Tok::Colon)
            {
                (None, false, Some(self.param_label()?))
            } else if self.is(&Tok::LParen) {
                self.bump();
                let role = self.ident("a part a parameter is (`above`, `secret`)")?;
                self.expect(&Tok::RParen)?;
                if role.name == "entry" {
                    return self.fail(
                        role.span,
                        "an entry fills the action's one `Text` parameter with the words nothing else takes, so the parameter is plain: `title: Text = \"\"`",
                    );
                }
                if role.name == "secret" {
                    (None, true, None)
                } else {
                    (Some(role), false, None)
                }
            } else {
                (None, false, None)
            };
            let default = if self.eat(&Tok::Assign) {
                let default = self.expr()?;
                // `above: Option<Task> = .none (above)` reads as the variant `.none` given `above`; it
                // is a place written after a default instead.
                let written_as_a_place = matches!(
                    &default.kind,
                    ExprKind::Variant { args: Some(args), .. }
                        if args.len() == 1
                            && matches!(&args[0].value.kind, ExprKind::Ident(read) if *read == name.name)
                );
                // `done: Bool = true (label: "On the done list")` reads as the literal called with
                // `label:`, which nothing can call: it is the parameter's label written after the
                // default instead.
                let written_as_a_label = matches!(
                    &default.kind,
                    ExprKind::Call { callee, args, .. }
                        if matches!(
                            callee.kind,
                            ExprKind::Int(_)
                                | ExprKind::Float(_)
                                | ExprKind::Bool(_)
                                | ExprKind::Str(_)
                                | ExprKind::Length(..)
                                | ExprKind::Duration(..)
                                | ExprKind::Calendar(_)
                        ) && matches!(&args[..], [arg] if matches!(&arg.name, Some(named) if named.name == "label"))
                );
                if self.is(&Tok::LParen) || written_as_a_place || written_as_a_label {
                    let at = Span::new(self.prev_end(), self.prev_end());
                    return self.fail(
                        at,
                        format!(
                            "a place a view supplies (`({})`) and a label (`(label: \"...\")`) come right after the parameter's type, before its default: `{}: Type ({})`, `{}: Bool (label: \"...\")`",
                            name.name, name.name, name.name, name.name
                        ),
                    );
                }
                Some(Box::new(default))
            } else {
                None
            };
            out.push(Param {
                node,
                name,
                ty,
                default,
                place,
                label,
                secret,
            });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        Ok(out)
    }

    fn param_label(&mut self) -> PResult<String> {
        self.expect(&Tok::LParen)?;
        let option = self.ident("the option a parameter takes: `label`")?;
        if option.name != "label" {
            return self.fail(
                option.span,
                format!(
                    "a declaration takes the option `label`: what it is called where a person reads it, as `saved: Bool (label: \"On the Watch later list\")`; `{}:` is not one",
                    option.name
                ),
            );
        }
        self.expect(&Tok::Colon)?;
        let words = self.plain_string("a parameter's label")?;
        if !self.is(&Tok::RParen) {
            let at = self.span();
            return self.fail(
                at,
                "a declaration takes one option, `label:`; what it holds in other words says itself where it shows",
            );
        }
        self.expect(&Tok::RParen)?;
        Ok(words)
    }

    fn action(
        &mut self,
        doc: Vec<String>,
        role: Option<(ActionRole, Span)>,
        start: Span,
    ) -> PResult<ActionDecl> {
        self.expect_kw("action")?;
        let node = self.node();
        let name = self.ident("an action name")?;
        let params = self.params()?;
        let result = if self.eat(&Tok::Arrow) {
            Some(self.type_expr()?)
        } else {
            None
        };
        let uses = self.uses()?;
        let opts = self.action_opts()?;
        let (requires, applies, body) = self.action_body()?;
        Ok(ActionDecl {
            node,
            doc,
            role,
            name,
            params,
            result,
            uses,
            opts,
            requires,
            applies,
            body,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    /// `uses web, time` after an action's parameters: what its body reads that a replay cannot
    /// compute again.
    fn uses(&mut self) -> PResult<Vec<Ident>> {
        let mut out = Vec::new();
        if !matches!(self.peek(), Tok::Ident(w) if w == "uses") {
            return Ok(out);
        }
        self.bump();
        loop {
            out.push(self.ident("an effect: `web`, `random` or `time`")?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        Ok(out)
    }

    fn action_opts(&mut self) -> PResult<Vec<ActionOpt>> {
        let mut out = Vec::new();
        if !self.eat(&Tok::LParen) {
            return Ok(out);
        }
        while !self.is(&Tok::RParen) {
            let name = self.ident("an option of the action: `icon` or `label`")?;
            self.expect(&Tok::Colon)?;
            let value = self.expr()?;
            out.push(ActionOpt { name, value });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        Ok(out)
    }

    fn func(&mut self, doc: Vec<String>, start: Span) -> PResult<FnDecl> {
        self.expect_kw("fn")?;
        let node = self.node();
        let name = self.ident("a function name")?;
        let params = self.params()?;
        self.expect(&Tok::Arrow)?;
        let result = self.type_expr()?;
        let body = self.block()?;
        Ok(FnDecl {
            node,
            doc,
            name,
            params,
            result,
            body,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn view(&mut self, doc: Vec<String>, start: Span) -> PResult<ViewDecl> {
        self.expect_kw("view")?;
        let node = self.node();
        let name = self.ident("a view name")?;
        let mut type_params = Vec::new();
        if self.eat(&Tok::Lt) {
            loop {
                type_params.push(self.ident("a type parameter, such as `T`")?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(&Tok::Gt)?;
        }
        let params = self.params()?;
        // What a screen reader calls the surface this view fills: the window it is shown in
        // (`window "Desktop shell"`), or the whole display it fills (`screen "Lock screen"`),
        // which no app-window frame wraps.
        let mut window = None;
        let mut screen = None;
        let mut surface_conflict = None;
        loop {
            let kind = match self.peek() {
                Tok::Ident(name) if name == "window" => "window",
                Tok::Ident(name) if name == "screen" => "screen",
                _ => break,
            };
            let at = self.span();
            self.bump();
            let name = self.plain_string(&format!("a {kind} name after `{kind}`"))?;
            let (slot, other) = if kind == "window" {
                (&mut window, screen.is_some())
            } else {
                (&mut screen, window.is_some())
            };
            if slot.is_some() || other {
                surface_conflict.get_or_insert(at);
            }
            *slot = Some(name);
        }
        let body_start = self.span();
        // `protect capture`, heading the body: a view-level declaration, read before the
        // statements the view's window shows.
        self.expect(&Tok::LBrace)?;
        let mut protect = Vec::new();
        loop {
            self.skip_nl();
            if !matches!(self.peek(), Tok::Ident(word) if word == "protect") {
                break;
            }
            let at = self.span();
            self.bump();
            let what = self.ident("`capture` after `protect`")?;
            protect.push(crate::ast::Protect {
                what,
                span: at.to(Span::new(self.prev_end(), self.prev_end())),
            });
        }
        let body = self.ui_block_rest()?;
        let end = Span::new(self.prev_end(), self.prev_end());
        Ok(ViewDecl {
            node,
            doc,
            name,
            template: false,
            type_params,
            params,
            window,
            screen,
            surface_conflict,
            protect,
            body,
            body_span: body_start.to(end),
            span: start.to(end),
        })
    }

    /// An action's body: the `require` lines heading it, then its statements.
    fn action_body(
        &mut self,
    ) -> PResult<(Vec<crate::ast::Require>, Vec<crate::ast::Require>, Block)> {
        let start = self.expect(&Tok::LBrace)?;
        let mut requires = Vec::new();
        let mut applies = Vec::new();
        loop {
            self.skip_nl();
            // `require` and `applies` are words of their own only where they head a line of an
            // action's body and a condition follows.
            let head = match self.peek() {
                Tok::Ident(word) if word == "require" || word == "applies" => (!matches!(
                    self.peek_at(1),
                    Tok::Assign | Tok::Dot | Tok::LParen | Tok::Newline | Tok::RBrace
                ))
                .then(|| word == "applies"),
                _ => None,
            };
            let Some(is_applies) = head else {
                break;
            };
            let at = self.span();
            self.bump();
            let cond = self.expr()?;
            let reason = self.expr()?;
            let line = crate::ast::Require {
                cond,
                span: at.to(reason.span),
                reason,
            };
            if is_applies {
                applies.push(line);
            } else {
                requires.push(line);
            }
            if !matches!(self.peek(), Tok::Newline | Tok::RBrace) {
                return self.unexpected("a new line after the requirement's reason");
            }
        }
        Ok((requires, applies, self.block_after(start)?))
    }

    fn block(&mut self) -> PResult<Block> {
        let start = self.expect(&Tok::LBrace)?;
        self.block_after(start)
    }

    fn block_after(&mut self, start: Span) -> PResult<Block> {
        let mut stmts = Vec::new();
        loop {
            self.skip_nl();
            if self.is(&Tok::RBrace) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                return self.unexpected("`}` to close the block");
            }
            match self.stmt() {
                Ok(s) => {
                    stmts.push(s);
                    if !matches!(self.peek(), Tok::Newline | Tok::RBrace) {
                        let _: PResult<()> =
                            self.unexpected("a new line or `}` after the statement");
                        self.recover_stmt();
                    }
                }
                Err(Abort) => self.recover_stmt(),
            }
        }
        let end = self.expect(&Tok::RBrace)?;
        Ok(Block {
            stmts,
            span: start.to(end),
        })
    }

    fn stmt(&mut self) -> PResult<Stmt> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Tok::Kw("let") => {
                self.bump();
                let name = self.ident("a variable name")?;
                let ty = if self.eat(&Tok::Colon) {
                    // `let n := x`, as other languages bind: the `:` starts a type here.
                    if self.is(&Tok::Assign) {
                        let at = self.span();
                        return self.fail(
                            at,
                            format!(
                                "`let` binds with `=`: `let {} = …` (a `:` starts the variable's type, `let n: Int = 0`)",
                                name.name
                            ),
                        );
                    }
                    Some(self.type_expr()?)
                } else {
                    None
                };
                self.expect(&Tok::Assign)?;
                let value = self.expr()?;
                StmtKind::Let { name, ty, value }
            }
            Tok::Kw("for") => {
                self.bump();
                let var = self.ident("a loop variable")?;
                self.expect_kw("in")?;
                let iter = self.expr()?;
                let body = self.block()?;
                StmtKind::For { var, iter, body }
            }
            Tok::Kw("return") => {
                self.bump();
                if matches!(self.peek(), Tok::Newline | Tok::RBrace | Tok::Eof) {
                    StmtKind::Return(None)
                } else {
                    StmtKind::Return(Some(self.expr()?))
                }
            }
            _ => {
                let e = self.expr()?;
                let op = match self.peek() {
                    Tok::Assign => Some(AssignOp::Set),
                    Tok::PlusAssign => Some(AssignOp::Add),
                    Tok::MinusAssign => Some(AssignOp::Sub),
                    _ => None,
                };
                match op {
                    Some(op) => {
                        self.bump();
                        let place = self.place_of(&e)?;
                        let value = self.expr()?;
                        StmtKind::Assign { place, op, value }
                    }
                    None => StmtKind::Expr(e),
                }
            }
        };
        Ok(Stmt {
            kind,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn place_of(&mut self, e: &Expr) -> PResult<Place> {
        fn walk(e: &Expr, out: &mut Vec<Ident>) -> bool {
            match &e.kind {
                ExprKind::Ident(name) => {
                    out.push(Ident {
                        name: name.clone(),
                        span: e.span,
                        from_template_of: None,
                    });
                    true
                }
                ExprKind::Field { base, name } => {
                    let ok = walk(base, out);
                    out.push(name.clone());
                    ok
                }
                _ => false,
            }
        }
        let mut segs = Vec::new();
        if walk(e, &mut segs) {
            Ok(Place { segs, span: e.span })
        } else {
            self.fail(
                e.span,
                "the left side of an assignment must be a variable or a field, such as `c.value`",
            )
        }
    }

    fn expr(&mut self) -> PResult<Expr> {
        if matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::Arrow) {
            let param = self.ident("a lambda parameter")?;
            self.bump();
            self.skip_nl();
            let body = self.expr()?;
            let span = param.span.to(body.span);
            return Ok(Expr {
                kind: ExprKind::Lambda {
                    params: vec![param],
                    body: Box::new(body),
                },
                span,
            });
        }
        // `(a, b) -> ...`: a lambda applied to several values. A parenthesised expression is never a
        // list of names, so the lookahead is exact.
        if self.is(&Tok::LParen) && self.params_arrow() {
            let start = self.bump().span;
            let mut params = vec![self.ident("a lambda parameter")?];
            while self.is(&Tok::Comma) {
                self.bump();
                self.skip_nl();
                params.push(self.ident("a lambda parameter")?);
            }
            self.expect(&Tok::RParen)?;
            self.expect(&Tok::Arrow)?;
            self.skip_nl();
            let body = self.expr()?;
            let span = start.to(body.span);
            return Ok(Expr {
                kind: ExprKind::Lambda {
                    params,
                    body: Box::new(body),
                },
                span,
            });
        }
        if self.is(&Tok::DotDot) {
            let start = self.bump().span;
            let hi = self.or_expr()?;
            let span = start.to(hi.span);
            return Ok(Expr {
                kind: ExprKind::Range {
                    lo: None,
                    hi: Some(Box::new(hi)),
                },
                span,
            });
        }
        let lo = self.or_expr()?;
        if !self.is(&Tok::DotDot) {
            return Ok(lo);
        }
        let dots = self.bump().span;
        let hi = if matches!(
            self.peek(),
            Tok::RParen | Tok::RBracket | Tok::RBrace | Tok::Comma | Tok::Newline | Tok::Eof
        ) {
            None
        } else {
            Some(Box::new(self.or_expr()?))
        };
        let span = lo.span.to(hi.as_ref().map_or(dots, |hi| hi.span));
        Ok(Expr {
            kind: ExprKind::Range {
                lo: Some(Box::new(lo)),
                hi,
            },
            span,
        })
    }

    fn or_expr(&mut self) -> PResult<Expr> {
        let mut lhs = self.and_expr()?;
        loop {
            let op = if self.eat_kw("or") {
                BinOp::Or
            } else if self.eat(&Tok::QQ) {
                BinOp::Coalesce
            } else {
                return Ok(lhs);
            };
            self.skip_nl();
            let rhs = self.and_expr()?;
            lhs = bin(op, lhs, rhs);
        }
    }

    fn and_expr(&mut self) -> PResult<Expr> {
        let mut lhs = self.not_expr()?;
        while self.eat_kw("and") {
            self.skip_nl();
            let rhs = self.not_expr()?;
            lhs = bin(BinOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn not_expr(&mut self) -> PResult<Expr> {
        if self.is_kw("not") {
            let start = self.bump().span;
            let operand = self.not_expr()?;
            let span = start.to(operand.span);
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op: UnOp::Not,
                    operand: Box::new(operand),
                },
                span,
            });
        }
        self.cmp_expr()
    }

    fn cmp_expr(&mut self) -> PResult<Expr> {
        let lhs = self.add_expr()?;
        let op = match self.peek() {
            Tok::EqEq => BinOp::Eq,
            Tok::NotEq => BinOp::Ne,
            Tok::Lt => BinOp::Lt,
            Tok::Le => BinOp::Le,
            Tok::Gt => BinOp::Gt,
            Tok::Ge => BinOp::Ge,
            _ => return Ok(lhs),
        };
        self.bump();
        self.skip_nl();
        let rhs = self.add_expr()?;
        Ok(bin(op, lhs, rhs))
    }

    fn add_expr(&mut self) -> PResult<Expr> {
        let mut lhs = self.mul_expr()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => return Ok(lhs),
            };
            self.bump();
            self.skip_nl();
            let rhs = self.mul_expr()?;
            lhs = bin(op, lhs, rhs);
        }
    }

    fn mul_expr(&mut self) -> PResult<Expr> {
        let mut lhs = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Rem,
                _ => return Ok(lhs),
            };
            self.bump();
            self.skip_nl();
            let rhs = self.unary()?;
            lhs = bin(op, lhs, rhs);
        }
    }

    fn unary(&mut self) -> PResult<Expr> {
        if self.is(&Tok::Minus) {
            let start = self.bump().span;
            let operand = self.unary()?;
            let span = start.to(operand.span);
            return Ok(Expr {
                kind: ExprKind::Unary {
                    op: UnOp::Neg,
                    operand: Box::new(operand),
                },
                span,
            });
        }
        if self.is_kw("try") || self.is_kw("suggest") {
            let suggest = self.is_kw("suggest");
            let start = self.bump().span;
            let operand = self.unary()?;
            let span = start.to(operand.span);
            return Ok(Expr {
                kind: if suggest {
                    ExprKind::Suggest(Box::new(operand))
                } else {
                    ExprKind::Try(Box::new(operand))
                },
                span,
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        let mut types: Vec<TypeExpr> = Vec::new();
        loop {
            if self.is(&Tok::Dot) {
                self.bump();
                let name = self.name_after_dot("a field or method name after `.`")?;
                let span = e.span.to(name.span);
                e = Expr {
                    kind: ExprKind::Field {
                        base: Box::new(e),
                        name,
                    },
                    span,
                };
            } else if self.is(&Tok::QDot) {
                self.bump();
                let name = self.name_after_dot("a field or method name after `?.`")?;
                let mut end = name.span;
                let args = if self.is(&Tok::LParen) {
                    self.bump();
                    let args = self.args()?;
                    end = self.expect(&Tok::RParen)?;
                    Some(args)
                } else {
                    None
                };
                let span = e.span.to(end);
                e = Expr {
                    kind: ExprKind::OptChain {
                        base: Box::new(e),
                        name,
                        args,
                    },
                    span,
                };
            } else if self.is(&Tok::Lt) && types.is_empty() && names_a_call(&e) {
                // `<Item>`: the types a call takes, when the call follows them. Otherwise the `<` is a
                // comparison.
                let (pos, diags) = (self.pos, self.diags.len());
                match self.type_args() {
                    Some(given) if self.is(&Tok::LParen) => types = given,
                    _ => {
                        self.pos = pos;
                        self.diags.truncate(diags);
                        return Ok(e);
                    }
                }
            } else if self.is(&Tok::LParen) {
                self.bump();
                let args = self.args()?;
                let close = self.expect(&Tok::RParen)?;
                let span = e.span.to(close);
                e = Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(e),
                        types: std::mem::take(&mut types),
                        args,
                    },
                    span,
                };
            } else {
                return Ok(e);
            }
        }
    }

    /// `<A, B>` after a callee: the types a call takes; `None` when what follows the `<` is no type
    /// list, so the caller reads a comparison.
    fn type_args(&mut self) -> Option<Vec<TypeExpr>> {
        if !self.eat(&Tok::Lt) {
            return None;
        }
        let mut out = Vec::new();
        loop {
            self.skip_nl();
            let at = self.pos;
            let before = self.diags.len();
            match self.type_expr() {
                Ok(ty) => out.push(ty),
                Err(Abort) => {
                    self.pos = at;
                    self.diags.truncate(before);
                    return None;
                }
            }
            self.skip_nl();
            if self.eat(&Tok::Comma) {
                continue;
            }
            return self.eat(&Tok::Gt).then_some(out);
        }
    }

    fn args(&mut self) -> PResult<Vec<Arg>> {
        let ui = std::mem::take(&mut self.ui_args);
        let mut out = Vec::new();
        while !self.is(&Tok::RParen) {
            let name = match (self.peek().clone(), self.peek_at(1)) {
                (Tok::Ident(_), Tok::Colon) => {
                    let n = self.ident("an argument name")?;
                    self.bump();
                    Some(n)
                }
                (Tok::Kw(k), Tok::Colon) => {
                    let span = self.bump().span;
                    self.bump();
                    Some(Ident {
                        name: k.to_string(),
                        span,
                        from_template_of: None,
                    })
                }
                _ => None,
            };
            // A UI call's named block is the view's part of that name, read as its block's
            // content: `std.page(x, header: { ... })` fills `header` as `{ header: { ... } }`
            // does.
            if ui
                && self.is(&Tok::LBrace)
                && let Some(name) = name
            {
                let body = self.ui_block()?;
                self.ui_parts.push((name, body));
                if !self.eat(&Tok::Comma) {
                    break;
                }
                continue;
            }
            let value = self.expr()?;
            out.push(Arg { name, value });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        Ok(out)
    }

    fn primary(&mut self) -> PResult<Expr> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Tok::Int(v) => {
                self.bump();
                ExprKind::Int(v)
            }
            Tok::Float(v) => {
                self.bump();
                ExprKind::Float(v)
            }
            Tok::Length(v, u) => {
                self.bump();
                let unit = match u {
                    "rem" => crate::types::LengthUnit::Rem,
                    "dp" => crate::types::LengthUnit::Dp,
                    _ => crate::types::LengthUnit::Fr,
                };
                ExprKind::Length(v, unit)
            }
            Tok::Duration(v, u) => {
                self.bump();
                ExprKind::Duration(v, u)
            }
            Tok::Calendar(text) => {
                self.bump();
                ExprKind::Calendar(text)
            }
            Tok::Kw("true") => {
                self.bump();
                ExprKind::Bool(true)
            }
            Tok::Kw("false") => {
                self.bump();
                ExprKind::Bool(false)
            }
            Tok::Ident(name) if name == "root" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                self.bump();
                let ty = self.type_expr()?;
                let span = start.to(ty.span);
                return Ok(Expr {
                    kind: ExprKind::Root(ty),
                    span,
                });
            }
            Tok::Ident(name) if name == "do" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                let span = self.span();
                return self.fail(
                    span,
                    "an action is invoked by calling it: write `act(args)`, without `do`",
                );
            }
            Tok::Dot if matches!(self.peek_at(1), Tok::Ident(_) | Tok::Kw(_)) => {
                self.bump();
                let name = self.variant_name()?;
                let args = if self.is(&Tok::LParen) {
                    self.bump();
                    let args = self.args()?;
                    self.expect(&Tok::RParen)?;
                    Some(args)
                } else {
                    None
                };
                ExprKind::Variant { name, args }
            }
            Tok::LBrace => {
                let block = self.block()?;
                let span = block.span;
                return Ok(Expr {
                    kind: ExprKind::Block(block),
                    span,
                });
            }
            Tok::Kw("match") => return self.match_expr(),
            Tok::Ref(r) => {
                self.bump();
                ExprKind::Ref(r)
            }
            Tok::Ident(name) => {
                self.bump();
                ExprKind::Ident(name)
            }
            Tok::Str(pieces) => {
                self.bump();
                ExprKind::Str(self.str_parts(pieces)?)
            }
            Tok::LParen => {
                self.bump();
                let first = self.expr()?;
                if self.is(&Tok::Comma) {
                    let mut items = vec![first];
                    while self.eat(&Tok::Comma) {
                        if self.is(&Tok::RParen) {
                            break;
                        }
                        items.push(self.expr()?);
                    }
                    let close = self.expect(&Tok::RParen)?;
                    return Ok(Expr {
                        kind: ExprKind::Tuple(items),
                        span: start.to(close),
                    });
                }
                self.expect(&Tok::RParen)?;
                return Ok(first);
            }
            Tok::LBracket => {
                self.bump();
                let mut items = Vec::new();
                while !self.is(&Tok::RBracket) {
                    items.push(self.expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                let close = self.expect(&Tok::RBracket)?;
                return Ok(Expr {
                    kind: ExprKind::List(items),
                    span: start.to(close),
                });
            }
            Tok::Kw("if") => return self.if_expr(),
            _ => return self.unexpected("an expression"),
        };
        Ok(Expr {
            kind,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn if_expr(&mut self) -> PResult<Expr> {
        let start = self.expect_kw("if")?;
        if self.is_kw("let") {
            let binds = self.let_binds()?;
            let then = self.block()?;
            let els = self.else_expr()?;
            return Ok(Expr {
                kind: ExprKind::IfLet { binds, then, els },
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            });
        }
        let cond = self.expr()?;
        if matches!(self.peek(), Tok::Ident(n) if n == "then") {
            let span = self.span();
            return self.fail(span, "`if` takes blocks: write `if cond { a } else { b }`");
        }
        let then = self.block()?;
        let els = if self.eat_kw("else") {
            if self.is_kw("if") {
                Some(Box::new(self.if_expr()?))
            } else {
                let b = self.block()?;
                let span = b.span;
                Some(Box::new(Expr {
                    kind: ExprKind::Block(b),
                    span,
                }))
            }
        } else {
            None
        };
        Ok(Expr {
            kind: ExprKind::If {
                cond: Box::new(cond),
                then,
                els,
            },
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn let_binds(&mut self) -> PResult<Vec<LetBind>> {
        self.expect_kw("let")?;
        let mut binds = Vec::new();
        loop {
            let name = self.ident("a name for the Option's value")?;
            if !self.is(&Tok::Assign) {
                let span = self.span();
                return self.fail(
                    span,
                    "`if let` binds a name to an Option's value: `if let m = c.messages.last() { ... }`",
                );
            }
            self.bump();
            let value = self.expr()?;
            binds.push(LetBind { name, value });
            if !self.eat(&Tok::Comma) {
                return Ok(binds);
            }
            self.eat_kw("let");
        }
    }

    fn else_expr(&mut self) -> PResult<Option<Box<Expr>>> {
        if !self.eat_kw("else") {
            return Ok(None);
        }
        if self.is_kw("if") {
            return Ok(Some(Box::new(self.if_expr()?)));
        }
        let b = self.block()?;
        let span = b.span;
        Ok(Some(Box::new(Expr {
            kind: ExprKind::Block(b),
            span,
        })))
    }

    fn pattern(&mut self) -> PResult<Pattern> {
        let start = self.span();
        if matches!(self.peek(), Tok::Ident(_)) && matches!(self.peek_at(1), Tok::Colon) {
            let variant = self.ident("a name for the value")?;
            self.bump();
            let ty = self.type_expr()?;
            return Ok(Pattern {
                variant,
                binds: Vec::new(),
                ty: Some(ty),
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            });
        }
        if !self.eat(&Tok::Dot) {
            return self.unexpected("a pattern such as `.some(x)`, `.none` or `t: TextChannel`");
        }
        let variant = self.name_after_dot("a variant name")?;
        let mut binds = Vec::new();
        if self.eat(&Tok::LParen) {
            while !self.is(&Tok::RParen) {
                binds.push(self.ident("a name for the payload field")?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(&Tok::RParen)?;
        }
        Ok(Pattern {
            variant,
            binds,
            ty: None,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn arm_end(&mut self) -> PResult<()> {
        if self.eat(&Tok::Comma) || matches!(self.peek(), Tok::Newline | Tok::RBrace) {
            return Ok(());
        }
        self.unexpected("`,`, a new line or `}` after the match arm")
    }

    fn match_expr(&mut self) -> PResult<Expr> {
        let start = self.expect_kw("match")?;
        let scrutinee = self.expr()?;
        self.expect(&Tok::LBrace)?;
        let mut arms = Vec::new();
        loop {
            self.skip_nl();
            if self.is(&Tok::RBrace) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                return self.unexpected("`}` to close the match");
            }
            let pattern = self.pattern()?;
            self.expect(&Tok::FatArrow)?;
            self.skip_nl();
            let body = self.expr()?;
            arms.push(MatchArm { pattern, body });
            self.arm_end()?;
        }
        let end = self.expect(&Tok::RBrace)?;
        Ok(Expr {
            kind: ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span: start.to(end),
        })
    }

    fn str_parts(&mut self, pieces: Vec<StrPiece>) -> PResult<Vec<StrPart>> {
        let mut out = Vec::new();
        for piece in pieces {
            match piece {
                StrPiece::Lit(s) => out.push(StrPart::Lit(s)),
                StrPiece::Interp { start, end, expr } => {
                    let (toks, mut diags) = lex_at(&expr, start);
                    self.diags.append(&mut diags);
                    let mut sub = Parser::new_at(toks, self.src, self.base);
                    sub.skip_nl();
                    let expr = sub.expr();
                    sub.skip_nl();
                    let complete = matches!(sub.peek(), Tok::Eof);
                    self.diags.append(&mut sub.diags);
                    let Ok(expr) = expr else { return Err(Abort) };
                    if !complete {
                        return self.fail(
                            Span::new(start, end),
                            "an interpolation `{ }` holds a single expression",
                        );
                    }
                    out.push(StrPart::Interp(Box::new(expr)));
                }
            }
        }
        Ok(out)
    }

    fn ui_block(&mut self) -> PResult<Vec<UiStmt>> {
        self.expect(&Tok::LBrace)?;
        self.ui_block_rest()
    }

    fn ui_block_rest(&mut self) -> PResult<Vec<UiStmt>> {
        let mut out = Vec::new();
        loop {
            self.skip_nl();
            if self.is(&Tok::RBrace) {
                break;
            }
            if matches!(self.peek(), Tok::Eof) {
                return self.unexpected("`}` to close the block");
            }
            match self.ui_stmt() {
                Ok(s) => {
                    out.push(s);
                    if !matches!(self.peek(), Tok::Newline | Tok::RBrace) {
                        let _: PResult<()> =
                            self.unexpected("a new line or `}` after the UI statement");
                        self.recover_stmt();
                    }
                }
                Err(Abort) => self.recover_stmt(),
            }
        }
        self.expect(&Tok::RBrace)?;
        Ok(out)
    }

    fn ui_stmt(&mut self) -> PResult<UiStmt> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Tok::Kw("for") => {
                self.bump();
                let var = self.ident("a loop variable")?;
                self.expect_kw("in")?;
                let iter = self.expr()?;
                let body = self.ui_block()?;
                UiKind::For { var, iter, body }
            }
            Tok::Kw("if") => return self.ui_if(),
            Tok::Kw("match") => {
                self.bump();
                let scrutinee = self.expr()?;
                self.expect(&Tok::LBrace)?;
                let mut arms = Vec::new();
                loop {
                    self.skip_nl();
                    if self.is(&Tok::RBrace) {
                        break;
                    }
                    if matches!(self.peek(), Tok::Eof) {
                        return self.unexpected("`}` to close the match");
                    }
                    let arm_start = self.span();
                    let pattern = self.pattern()?;
                    self.expect(&Tok::FatArrow)?;
                    self.skip_nl();
                    let (body, braced) = if self.is(&Tok::LBrace) {
                        (self.ui_block()?, true)
                    } else {
                        (vec![self.ui_stmt()?], false)
                    };
                    arms.push(UiArm {
                        pattern,
                        body,
                        braced,
                        span: arm_start.to(Span::new(self.prev_end(), self.prev_end())),
                    });
                    self.arm_end()?;
                }
                self.expect(&Tok::RBrace)?;
                UiKind::Match { scrutinee, arms }
            }
            Tok::Ident(word)
                if word == "state"
                    && matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::Colon) =>
            {
                self.bump();
                let node = self.node();
                let name = self.ident("a state name")?;
                self.expect(&Tok::Colon)?;
                let ty = self.type_expr()?;
                let default = if self.eat(&Tok::Assign) {
                    Some(self.expr()?)
                } else {
                    None
                };
                // `kept`: the platform keeps it in the window, never in the person's record —
                // where they are (a pointer, a selection), not what they chose.
                let kept = matches!(self.peek(), Tok::Ident(word) if word == "kept");
                if kept {
                    self.bump();
                }
                let scope = if kept && self.eat(&Tok::LParen) {
                    let key = self.ident("a Text key")?;
                    self.expect(&Tok::RParen)?;
                    Some(key)
                } else {
                    None
                };
                UiKind::State(StateDecl {
                    scope,
                    node,
                    name,
                    ty,
                    default,
                    kept,
                    span: start.to(Span::new(self.prev_end(), self.prev_end())),
                })
            }
            Tok::Kw("let") => {
                self.bump();
                let name = self.ident("a variable name")?;
                let ty = if self.eat(&Tok::Colon) {
                    Some(self.type_expr()?)
                } else {
                    None
                };
                self.expect(&Tok::Assign)?;
                let value = self.expr()?;
                UiKind::Let { name, ty, value }
            }
            // `every 1s: tick(c)`, `after 3s: shoot(c)`: the view's own clock, which the window
            // runs on its device while it shows the view: the toolkit's `ui.Timer`, its `tick`
            // handled by what follows the colon.
            Tok::Ident(word)
                if (word == "every" || word == "after")
                    && matches!(self.peek_at(1), Tok::Duration(..) | Tok::Ident(_)) =>
            {
                let clock = if word == "every" {
                    crate::ast::Clock::Every
                } else {
                    crate::ast::Clock::After
                };
                let at = self.span();
                self.bump();
                let node = self.node();
                let length = self.expr()?;
                self.expect(&Tok::Colon)?;
                let action = self.expr()?;
                let span = length.span;
                let expr = |kind| Expr { kind, span };
                let seconds = expr(ExprKind::Call {
                    callee: Box::new(expr(ExprKind::Field {
                        base: Box::new(length),
                        name: Ident::plain("seconds", span),
                    })),
                    types: Vec::new(),
                    args: Vec::new(),
                });
                let call = expr(ExprKind::Call {
                    callee: Box::new(Expr {
                        kind: ExprKind::Field {
                            base: Box::new(Expr {
                                kind: ExprKind::Ident(crate::toolkit::UI_ALIAS.to_owned()),
                                span: at,
                            }),
                            name: Ident::plain("Timer", at),
                        },
                        span: at,
                    }),
                    types: Vec::new(),
                    args: vec![Arg {
                        name: Some(Ident::plain(clock.word(), at)),
                        value: seconds,
                    }],
                });
                let tick = UiStmt {
                    kind: UiKind::On {
                        event: Ident::plain("tick", at),
                        param: None,
                        at: None,
                        action: Box::new(action),
                        binds: None,
                    },
                    span: at,
                };
                UiKind::Call(UiCall {
                    node,
                    call,
                    clock: Some(clock),
                    params: Vec::new(),
                    block: Some(vec![tick]),
                    anchor: None,
                })
            }
            // `on show week: set(place, "week")`, `on show inbox "Task inbox": ...`: a place of the
            // window a caller can open it at, by its name, labelled by its words when they differ,
            // with an action's options after them (`(key: "2", icon: .layers)`).
            Tok::Ident(word)
                if word == "on"
                    && matches!(self.peek_at(1), Tok::Ident(show) if show == "show")
                    && matches!(self.peek_at(2), Tok::Ident(_))
                    && matches!(self.peek_at(3), Tok::Colon | Tok::Str(_) | Tok::LParen) =>
            {
                self.bump();
                let event = self.ident("an event name")?;
                let name = self.ident("the place's name")?;
                let label = if matches!(self.peek(), Tok::Str(_)) {
                    Some(self.plain_string("the place's label")?.into_boxed_str())
                } else {
                    None
                };
                let opts = self.action_opts()?;
                self.expect(&Tok::Colon)?;
                let action = self.expr()?;
                UiKind::On {
                    event,
                    param: Some(crate::ast::EventParam {
                        name,
                        ty: None,
                        label,
                        opts,
                    }),
                    at: None,
                    action: Box::new(action),
                    binds: None,
                }
            }
            Tok::Ident(word)
                if word == "on"
                    && matches!(self.peek_at(1), Tok::Ident(_))
                    && matches!(self.peek_at(2), Tok::Colon | Tok::LParen) =>
            {
                self.bump();
                let event = self.ident("an event name")?;
                // `on select(x: Note): ...`: the value the event carries, named; and where it lands
                // (`on drop(moved: Task, at: Int)`).
                let (mut param, mut at) = (None, None);
                if self.eat(&Tok::LParen) {
                    param = Some(self.event_param("the name of the value the event carries")?);
                    if self.eat(&Tok::Comma) {
                        at = Some(Box::new(
                            self.event_param("the name of where the value lands")?,
                        ));
                    }
                    self.expect(&Tok::RParen)?;
                }
                self.expect(&Tok::Colon)?;
                let action = self.expr()?;
                // `binds .title`: the field of the record the began item is edited at.
                let binds = if self.is(&Tok::Ident("binds".to_owned())) {
                    self.bump();
                    self.eat(&Tok::Dot);
                    Some(self.ident("the field the made record is edited at")?)
                } else {
                    None
                };
                UiKind::On {
                    event,
                    param,
                    at,
                    action: Box::new(action),
                    binds,
                }
            }
            Tok::Ident(_)
                if matches!(self.peek_at(1), Tok::Colon)
                    && matches!(self.peek_at(2), Tok::LBrace) =>
            {
                let node = self.node();
                let name = self.ident("a part name")?;
                self.expect(&Tok::Colon)?;
                let body = self.ui_block()?;
                UiKind::Part { node, name, body }
            }
            Tok::Str(_) if matches!(self.peek_at(1), Tok::Colon) => {
                let node = self.node();
                let label = self.primary()?;
                self.expect(&Tok::Colon)?;
                let value = self.expr()?;
                UiKind::Fact { node, label, value }
            }
            Tok::Ident(word) if word == "protect" && matches!(self.peek_at(1), Tok::Ident(_)) => {
                // `protect capture` is a declaration heading a view's body, never a statement
                // among what it shows.
                return self.unexpected("a view to declare `protect capture` before what it shows");
            }
            _ => UiKind::Call(self.ui_call()?),
        };
        Ok(UiStmt {
            kind,
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn ui_if(&mut self) -> PResult<UiStmt> {
        let start = self.expect_kw("if")?;
        if self.is_kw("let") {
            let binds = self.let_binds()?;
            let then = self.ui_block()?;
            let els = self.ui_else()?;
            return Ok(UiStmt {
                kind: UiKind::IfLet { binds, then, els },
                span: start.to(Span::new(self.prev_end(), self.prev_end())),
            });
        }
        let cond = self.expr()?;
        let then = self.ui_block()?;
        let els = if self.eat_kw("else") {
            if self.is_kw("if") {
                Some(vec![self.ui_if()?])
            } else {
                Some(self.ui_block()?)
            }
        } else {
            None
        };
        Ok(UiStmt {
            kind: UiKind::If { cond, then, els },
            span: start.to(Span::new(self.prev_end(), self.prev_end())),
        })
    }

    fn ui_else(&mut self) -> PResult<Option<Vec<UiStmt>>> {
        if !self.eat_kw("else") {
            return Ok(None);
        }
        if self.is_kw("if") {
            return Ok(Some(vec![self.ui_if()?]));
        }
        Ok(Some(self.ui_block()?))
    }

    fn ui_call(&mut self) -> PResult<UiCall> {
        let node = self.node();
        let parts_from = self.ui_parts.len();
        self.ui_args = true;
        let call = self.postfix();
        self.ui_args = false;
        let call = call?;
        let mut block = None;
        let mut params = Vec::new();
        if self.is(&Tok::LBrace) {
            let arrow = (matches!(self.peek_at(1), Tok::Ident(_))
                && matches!(self.peek_at(2), Tok::Arrow))
                || self.params_arrow_at(1);
            if arrow {
                // `list(items) { x -> ... }`, or a view that takes a view of an item:
                // `std.list(shown) { (x, at) -> ... }`.
                self.bump();
                if self.is(&Tok::LParen) {
                    self.bump();
                    params.push(self.ident("the block's name")?);
                    while self.is(&Tok::Comma) {
                        self.bump();
                        params.push(self.ident("the block's name")?);
                    }
                    self.expect(&Tok::RParen)?;
                } else {
                    params.push(self.ident("the item's name")?);
                }
                self.expect(&Tok::Arrow)?;
                block = Some(self.ui_block_rest()?);
            } else {
                block = Some(self.ui_block()?);
            }
        }
        if self.is(&Tok::Hash) {
            let span = self.span();
            return self.fail(span, "an anchor is written after the call as `as name`, for example `button(\"+1\", on: increment(c)) as plus`");
        }
        let anchor = if self.eat_kw("as") {
            Some(self.ident("an anchor name after `as`")?)
        } else {
            None
        };
        // The parts the arguments gave stand with the block's, where the view reads them: the
        // call's own parts lead the block, as a block's parts are written.
        let given = self.ui_parts.split_off(parts_from);
        if !given.is_empty() {
            let mut body: Vec<UiStmt> = given
                .into_iter()
                .map(|(name, inner)| {
                    let span = name.span;
                    let node = self.node();
                    UiStmt {
                        kind: UiKind::Part {
                            node,
                            name,
                            body: inner,
                        },
                        span,
                    }
                })
                .collect();
            body.extend(block.take().unwrap_or_default());
            block = Some(body);
        }
        Ok(UiCall {
            node,
            call,
            clock: None,
            params,
            block,
            anchor,
        })
    }
}
