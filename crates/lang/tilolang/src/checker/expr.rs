//! Expressions: literals, operators, fields, strings and coercions.

use super::{Checker, Ctx, Ex, Invoked, conv, load_op, store_op};
use crate::abi::Imp;
use crate::ast::{self, BinOp, ExprKind, StrPart, UnOp};
use crate::diag::Span;
use crate::ir::{self, Conv, Ek};
use crate::types::Ty;

impl Checker<'_> {
    /// Checks `e` against an expected type and coerces the result.
    pub(super) fn expr_as(&mut self, e: &ast::Expr, want: &Ty) -> Ex {
        let ex = self.expr(e, Some(want));
        self.coerce(ex, want, e.span)
    }

    /// Wraps a value in `some` when an Option is expected, and reports a mismatch otherwise.
    pub(super) fn coerce(&mut self, ex: Ex, want: &Ty, span: Span) -> Ex {
        if ex.ty.is_error() || want.is_error() || ex.ty.same(want) {
            return ex;
        }
        // A resource of one of a union's types is a value of the union.
        if ex.ty.fits(want) {
            return Ex {
                ty: want.clone(),
                ..ex
            };
        }
        // A value where an Option of it is expected is the value it holds: `label: title` is `label:
        // .some(title)`. One level only, so an Option of an Option says which of its levels it means.
        if let Ty::Option(inner) = want
            && !matches!(**inner, Ty::Option(_))
            && ex.ty.fits(inner)
        {
            let ex = Ex {
                ty: (**inner).clone(),
                ..ex
            };
            return Self::some(ex, want);
        }
        // A collection or set read is a list of its items.
        if let (Ty::List(w), Ty::Collection(t) | Ty::Set(t)) = (want, &ex.ty)
            && t.same(w)
        {
            return Ex {
                ty: want.clone(),
                ..ex
            };
        }
        let (w, f) = (self.show(want), self.show(&ex.ty));
        let hint = match (want, &ex.ty) {
            (Ty::Float, Ty::Int) => "; convert with `.to_float()`",
            (Ty::Int, Ty::Float) => "; convert with `.to_int()`",
            (Ty::Int, Ty::Duration) => "; read the number of seconds with `.seconds()`",
            (Ty::Duration, Ty::Int) => {
                "; a length of time is written `2h`, or read from a number of seconds with `Duration(n)`"
            }
            _ => "",
        };
        self.err("E020", span, format!("expected {w}, found {f}{hint}"));
        Ex::error()
    }

    pub(super) fn some(ex: Ex, ty: &Ty) -> Ex {
        let inner = ex.ty.clone();
        let (imp, c) = store_op(&inner, Imp::SomeI, Imp::SomeF, Imp::SomeH);
        Ex::host(imp, vec![conv(c, ex, Ty::Int)], ty.clone())
    }

    pub(super) fn unwrap_opt(h: Ex, inner: &Ty) -> Ex {
        let (imp, c) = load_op(inner, Imp::UnwrapI, Imp::UnwrapF, Imp::UnwrapH);
        let raw = Ex::host(
            imp,
            vec![h],
            if c.is_some() { Ty::Int } else { inner.clone() },
        );
        conv(c, raw, inner.clone())
    }

    /// Turns a value into a host handle: scalars are boxed like an `Option`.
    pub(super) fn handle_of(ex: Ex) -> Ex {
        if ex.ty.is_scalar() {
            let t = Ty::Option(Box::new(ex.ty.clone()));
            Self::some(ex, &t)
        } else {
            ex
        }
    }

    pub(super) fn expr(&mut self, e: &ast::Expr, exp: Option<&Ty>) -> Ex {
        match &e.kind {
            ExprKind::Int(v) => Ex::int(*v),
            ExprKind::Float(v) => Ex::new(Ek::Float(*v), Ty::Float),
            ExprKind::Length(v, u) => Ex::new(Ek::Float(*v), Ty::Length(*u)),
            // A length of time, as its number of seconds: a moment or a day moves by it (`now + 10s`),
            // and what two of them are apart is one. In a filter it is the filter's.
            ExprKind::Duration(n, u) => match crate::duration::seconds(*n, u) {
                Some(secs) => Ex::new(Ek::Duration(secs), Ty::Duration),
                None => {
                    self.err("E105", e.span, "the duration is too long");
                    Ex::error()
                }
            },
            ExprKind::Range { .. } => {
                self.err("E105", e.span, "a range is the value of a filter, resolved when the query is answered: `query(T, due: today..today + 7d)`");
                Ex::error()
            }
            ExprKind::Calendar(text) => match text.len() {
                10 => Ex::str(text).typed(Ty::Date),
                20 => Ex::str(text).typed(Ty::Time),
                // A time of no zone is the person's own time of day: the instant it names is read in their
                // zone where the value is built, so seed data says 09:00 and shows 09:00 wherever it runs.
                19 => {
                    self.reads(crate::effects::Effect::Time, e.span, "a time of no zone");
                    Ex::host(crate::abi::Imp::WallClock, vec![Ex::str(text)], Ty::Time)
                }
                _ => {
                    self.err("E105", e.span, format!("a month is the value of a filter (`query(T, due: {text})`); a day is written `{text}-01`"));
                    Ex::error()
                }
            },
            ExprKind::IfLet { binds, then, els } => {
                self.if_let_value(binds, then, els.as_deref(), exp)
            }
            ExprKind::OptChain { base, name, args } => {
                self.opt_chain(base, name, args.as_deref(), e.span)
            }
            ExprKind::Bool(b) => Ex::new(Ek::Bool(*b), Ty::Bool),
            ExprKind::Str(parts) if self.shows(e.span) => self.words(parts),
            ExprKind::Str(parts) => {
                self.raw_address(parts, e.span);
                self.string(parts)
            }
            ExprKind::Ref(r) => self.ref_lit(r, e.span),
            ExprKind::Ident(name) => self.ident(name, e.span, exp),
            ExprKind::Tuple(items) => self.tuple(items, exp),
            ExprKind::List(items) => self.list(items, exp, e.span),
            ExprKind::If { cond, then, els } => self.if_value(cond, then, els.as_deref(), exp),
            ExprKind::Block(b) => self.block_value(b, exp),
            ExprKind::Match { scrutinee, arms } => self.match_value(scrutinee, arms, exp, e.span),
            ExprKind::Variant { name, args } => self.variant(name, args.as_deref(), exp, e.span),
            ExprKind::Lambda { .. } => {
                self.err("E050", e.span, "a lambda `x -> ...` can only be a direct argument of map, filter, any, all, find, count, sort_by or remove_where; it cannot be stored or passed around");
                Ex::error()
            }
            ExprKind::Unary { op, operand } => self.unary(*op, operand, e.span),
            ExprKind::Binary {
                op: BinOp::Coalesce,
                lhs,
                rhs,
            } => self.coalesce(lhs, rhs, exp, e.span),
            ExprKind::Binary { op, lhs, rhs } => self.binary(*op, lhs, rhs, e.span),
            ExprKind::Field { base, name } => {
                if matches!(&base.kind, ExprKind::Ident(n) if n == "space")
                    && self.lookup("space").is_none()
                {
                    return self.space_field(name);
                }
                if let Some(key) = self.enum_path(base) {
                    let ty = Ty::Enum(key);
                    return match super::enums::Shape::of(self, &ty) {
                        Some(shape) => self.construct_variant(&shape, &ty, name, None, e.span),
                        None => Ex::error(),
                    };
                }
                // `notes.notebook`: a named root of an imported package.
                if let Some(path) = dotted(base)
                    && self.names_import(base)
                    && let Some(import) = self
                        .env
                        .find_import_for(self.st.ns.as_deref(), &path.join("."))
                    && let Some((_, ty_id)) =
                        import.named_roots.iter().find(|(n, _)| *n == name.name)
                    && let Some(info) = self
                        .env
                        .types
                        .iter()
                        .find(|t| t.key.app == import.app && t.id == *ty_id)
                {
                    let read = Self::root_ref(&info.key.app, &info.id, &info.key);
                    // A kind the package keeps one of for each document: named alone it is
                    // none of them.
                    let each = import
                        .each_document
                        .contains(&name.name)
                        .then(|| info.key.name.clone());
                    let Some(ty) = each else {
                        return read;
                    };
                    let alias = path.join(".");
                    let (root, thing) = (&name.name, name.name.replace('_', " "));
                    self.err(
                        "E142",
                        e.span,
                        format!(
                            "`{alias}.{root}` alone names no {thing}: `{alias}` keeps one `{ty}` \
                             for each document and none for the workspace. Name the one you \
                             mean by its id, the last part of the link the tool that made or \
                             listed it answered with: write `@{alias}.{ty}:<its id>` where this \
                             says `{alias}.{root}`"
                        ),
                    );
                    return Ex::error();
                }
                // `agent.me`: the person the session acts for, where a package names it.
                if let Some(ex) = self.agent_me_field(base, &name.name) {
                    return ex;
                }
                if self.names_import(base) {
                    let alias = dotted(base).unwrap_or_default().join(".");
                    self.not_a_value_of_import(&alias, &name.name, e.span);
                    return Ex::error();
                }
                // `Task.today`: a filter the type declares, as the value a query takes; where a sort is
                // asked (`sorts: [Task.due]`), the order by a field it has.
                if let Some(Ty::Record(key)) = self.type_named(base)
                    && let Some(ex) = self.type_member(&key, name, exp, e.span)
                {
                    return ex;
                }
                let b = self.expr(base, None);
                self.field_read(b, name)
            }
            ExprKind::Call {
                callee,
                types,
                args,
                ..
            } => self.call(callee, types, args, e.span, exp),
            ExprKind::Try(inner) => self.try_expr(inner, e.span),
            ExprKind::Suggest(inner) => self.suggest_expr(inner, e.span),
            ExprKind::Root(t) => self.root_of(t, e.span),
        }
    }

    /// `try act(args)`: a `Result` of the action's result (`()` for an action without one) and the
    /// reason, as Text, when the invocation was denied, declined or failed.
    fn try_expr(&mut self, inner: &ast::Expr, span: Span) -> Ex {
        if !matches!(self.st.ctx, Ctx::Action | Ctx::Program) {
            let who = self.st.ctx.word();
            self.err(
                "E044",
                span,
                format!("`try` invokes an action and only an action may do that; {who} cannot"),
            );
            return Ex::error();
        }
        let call = inner;
        if !matches!(call.kind, ExprKind::Call { .. }) {
            self.err(
                "E044",
                span,
                "`try` must be followed by an action call, such as `try archive(m)`",
            );
            return Ex::error();
        }
        self.st.invoked = Invoked::Try;
        let ex = self.expr(call, None);
        if std::mem::replace(&mut self.st.invoked, Invoked::Plain) == Invoked::Try {
            self.err(
                "E044",
                span,
                "`try` must be followed by a call of an action, not of a fn",
            );
            return Ex::error();
        }
        ex
    }

    /// `suggest act(args)`: applies the action only once a person says yes to it: the call asks them
    /// even where it may run without, and waits as its asked record until they answer. An action
    /// asks once it has committed; a block is the call itself, and asks when the host runs it.
    fn suggest_expr(&mut self, inner: &ast::Expr, span: Span) -> Ex {
        let value = if self.st.ctx == Ctx::Block && self.st.proposes {
            true
        } else if matches!(self.st.ctx, Ctx::Action | Ctx::Program) {
            false
        } else {
            let who = self.st.ctx.word();
            self.err(
                "E044",
                span,
                format!("`suggest` asks a person to apply an action, and only an action or an agent's block may do that; {who} cannot"),
            );
            return Ex::error();
        };
        if !matches!(inner.kind, ExprKind::Call { .. }) {
            self.err(
                "E044",
                span,
                "`suggest` must be followed by an action call, such as `suggest archive(m)`",
            );
            return Ex::error();
        }
        self.st.suggested_at = Some(span);
        self.st.suggest = Some(value);
        let ex = self.expr(inner, None);
        if self.st.suggest.take().is_some() {
            self.err(
                "E044",
                span,
                "`suggest` must be followed by a call of an action, not of a fn",
            );
            return Ex::error();
        }
        ex
    }

    /// Whether `e` is a dotted path naming an imported package (and not a variable), read in the
    /// scope the code stands in: a `template view` of another package reads its own `use`s.
    pub(super) fn names_import(&self, e: &ast::Expr) -> bool {
        let Some(path) = dotted(e) else { return false };
        if path.first().is_some_and(|f| self.lookup(f).is_some()) {
            return false;
        }
        self.env
            .find_import_for(self.st.ns.as_deref(), &path.join("."))
            .is_some()
    }

    fn ident(&mut self, name: &str, span: Span, exp: Option<&Ty>) -> Ex {
        if let Some((id, ty)) = self.lookup(name) {
            return Ex::local(id, ty);
        }
        if name == "invoker" {
            // A view's `invoker` is the person it is shown to, who would invoke its actions; an
            // action's requirement also says, where the action is presented, whether they may.
            if matches!(self.st.ctx, Ctx::Action | Ctx::View)
                || self.st.invoker == super::Invoker::Viewer
            {
                return Ex::host(Imp::Invoker, vec![], Ty::Actor);
            }
            self.err(
                "E049",
                span,
                "`invoker` is who invokes an action, or the person a view is shown to; only an action or a view can read it",
            );
            return Ex::error();
        }
        // `made_from`: the resource this invocation is made from, when it names one
        // (`ask(a).made_from(m)`), which what it makes records.
        if name == "made_from" {
            if self.st.ctx == Ctx::Action {
                let ty = Ty::Option(Box::new(Ty::Record(super::resource_key())));
                return Ex::host(Imp::MadeFrom, vec![], ty);
            }
            self.err(
                "E049",
                span,
                "`made_from` is the resource this invocation is made from; only an action can read it",
            );
            return Ex::error();
        }
        if name == "now" {
            // A guard judges the action where it is offered, so it reads the clock the action
            // declares; a view of its own still has none.
            if matches!(self.st.ctx, Ctx::Action | Ctx::Program)
                || self.st.press
                || self.st.invoker == super::Invoker::Viewer
            {
                self.reads(crate::effects::Effect::Time, span, "`now`");
                return Ex::host(Imp::Now, vec![], Ty::Time);
            }
            self.err(
                "E049",
                span,
                "`now` is the time of this invocation, which only an action has; pass a Time to anything else",
            );
            return Ex::error();
        }
        // `today`: the day this invocation falls on for the person, read in their zone as the filter's
        // `today` reads it.
        if name == "today" {
            // A program reaches the refusal that says how it asks by time instead.
            if matches!(self.st.ctx, Ctx::Action | Ctx::Program)
                || self.st.press
                || self.st.invoker == super::Invoker::Viewer
            {
                self.reads(crate::effects::Effect::Time, span, "`today`");
                return Ex::host(Imp::Today, vec![], Ty::Date);
            }
            self.err(
                "E049",
                span,
                "`today` is the day of this invocation, which only an action has; pass a Date to anything else",
            );
            return Ex::error();
        }
        // `me`: the person the session acts for, the agent library's word for them, in scope as a
        // session's default import (agents.md, "What the agent knows").
        if name == crate::agent::ME && self.env.session {
            return Self::agent_me();
        }
        // A named root of this package: `notes`.
        if let Some(key) = self
            .env
            .named_roots
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, k)| k.clone())
            && let Some(info) = self.env.type_info(&key)
        {
            if self.env.device_roots.contains(&key) {
                return Self::device_root_ref(&info.key.app, &info.id, &key);
            }
            return Self::root_ref(&info.key.app, &info.id, &key);
        }
        if name == "space" {
            self.err(
                "E064",
                span,
                format!(
                    "`space` is read through its fields, in a view: {}",
                    crate::prims::SPACE_FIELDS
                ),
            );
            return Ex::error();
        }
        let variant_of_exp = exp
            .and_then(|t| super::enums::Shape::of(self, t))
            .is_some_and(|s| s.variants().iter().any(|v| v.name == name));
        if variant_of_exp {
            self.err(
                "E065",
                span,
                format!("`{name}` is a variant here; write it with a dot: `.{name}`"),
            );
            return Ex::error();
        }
        if let Some(c) = self.env.own_callable(name) {
            self.err(
                "E026",
                span,
                format!(
                    "`{name}` is {} {}, not a value; apply it: `{}`",
                    article(c.kind.word()),
                    c.kind.word(),
                    c.signature(&self.env.app)
                ),
            );
        } else if self.env.own_enum(name).is_some() {
            self.err(
                "E026",
                span,
                format!("`{name}` is an enum; write one of its values, such as `{name}.<variant>`"),
            );
        } else if self.env.own_type(name).is_some() {
            self.err(
                "E026",
                span,
                format!("`{name}` is a type; construct a value with `{name}(field: value)`"),
            );
        } else if self
            .env
            .find_import_for(self.st.ns.as_deref(), name)
            .is_some()
        {
            self.err(
                "E026",
                span,
                format!("`{name}` is an imported package; use `{name}.<name>`"),
            );
        } else if let Some(app) = self.env.missing_template_dep(self.st.ns.as_deref(), name) {
            let ns = self.st.ns.clone().unwrap_or_default();
            self.err(
                "E014",
                span,
                format!(
                    "`{name}` is `{app}` as `{ns}` names it, and this build was given no `{app}`: a `template view` reads its own package's `use`s wherever it expands, so `{app}` compiles beside `{ns}`"
                ),
            );
        } else {
            let known = self.locals_in_scope();
            let names: Vec<String> = self
                .st
                .scopes
                .iter()
                .flat_map(|s| s.keys().cloned())
                .chain(self.env.imports.iter().map(|i| i.alias.clone()))
                .collect();
            let hint = crate::diag::suggestion(name, names.iter().map(String::as_str));
            self.err(
                "E014",
                span,
                format!("unknown name `{name}`{hint}; variables in scope: {known}"),
            );
        }
        Ex::error()
    }

    /// `space.width_class`, `space.compact`, ... (layout.md, "Responding to space"): reads of the space
    /// the parent offers this view, through `space_i` and `space_f`.
    fn space_field(&mut self, name: &ast::Ident) -> Ex {
        if self.st.ctx != Ctx::View {
            let who = self.st.ctx.word();
            self.err(
                "E064",
                name.span,
                format!("`space` is the space a view is offered; {who} cannot read it"),
            );
            return Ex::error();
        }
        let read = |imp: Imp, field: &str, ty: Ty| Ex::host(imp, vec![Ex::str(field)], ty);
        let class_is = |v: i64| {
            let class = read(Imp::SpaceI, "width_class", Ty::Choice("width_class"));
            Ex::new(
                Ek::Bin(ir::BinOp::Eq, Box::new(class), Box::new(Ex::int(v))),
                Ty::Bool,
            )
        };
        match name.name.as_str() {
            "width_class" => read(Imp::SpaceI, "width_class", Ty::Choice("width_class")),
            "orientation" => read(Imp::SpaceI, "orientation", Ty::Choice("orientation")),
            "compact" => class_is(0),
            "wide" => class_is(3),
            "width" => read(Imp::SpaceF, "width", Ty::Float),
            "height" => read(Imp::SpaceF, "height", Ty::Float),
            "rem" => read(Imp::SpaceF, "rem", Ty::Float),
            other => {
                self.err(
                    "E021",
                    name.span,
                    format!(
                        "`space` has no field `{other}`; fields are: {}",
                        crate::prims::SPACE_FIELDS
                    ),
                );
                Ex::error()
            }
        }
    }

    pub(super) fn string(&mut self, parts: &[StrPart]) -> Ex {
        let mut acc: Option<Ex> = None;
        for part in parts {
            let piece = match part {
                StrPart::Lit(s) => Ex::str(s),
                StrPart::Interp(x) => {
                    let v = self.expr(x, None);
                    self.text_of(v, x.span)
                }
            };
            acc = Some(match acc {
                None => piece,
                Some(a) => Ex::host(Imp::StrConcat, vec![a, piece], Ty::Text),
            });
        }
        acc.unwrap_or_else(|| Ex::str(""))
    }

    /// A string literal holding an action's address — `<app>/<resource>#<action>`, the form
    /// `actions.call` takes as `address` — names the package it calls. A package this module
    /// neither is nor `use`s is one no call reaches: the workspace offers a program the actions
    /// of the packages it names alone, so the raw address could only fail at its call. The
    /// leading words are what is read, so an address a verb completes (`"tilo.vault/vault#{verb}"`)
    /// still names its package. Words a person reads are not addresses, and are left alone.
    /// An id this compile was given no package of is no package: a device's own provider answers
    /// its address however the app names it, so that stays as it is.
    fn raw_address(&mut self, parts: &[StrPart], span: Span) {
        let Some(StrPart::Lit(lead)) = parts.first() else {
            return;
        };
        let Some((app, rest)) = lead.split_once('/') else {
            return;
        };
        // An address names a package (its id has a dot), a resource and the action after `#`:
        // a web address, a path or a sentence is none of the three.
        if app.is_empty()
            || !app.contains('.')
            || app.contains(':')
            || app.contains(char::is_whitespace)
            || rest.is_empty()
            || !rest.contains('#')
        {
            return;
        }
        let named =
            app == self.env.app
                || self.env.imports.iter().any(|import| {
                    import.app == app || import.previously.iter().any(|was| was == app)
                });
        if named || !self.env.known_packages.contains(app) {
            return;
        }
        let alias = app.rsplit('.').next().unwrap_or(app);
        self.err(
            "E151",
            span,
            format!(
                "`{app}` is called by its address, and this package never names it: a call \
                 reaches only the packages it `use`s, so add `use {app} as {alias}`"
            ),
        );
    }

    /// `v` (a `Date` or `Time`) as a sentence that names it reads it, in the person's formats: a
    /// runtime call, because the formats and the zone are the platform's. `kind` is 0 for a day,
    /// 1 for a moment.
    ///
    /// Naming a stored day or moment in text reads no clock of its own, as a view showing one
    /// reads none: the platform names it in the person's formats, so a program holding a moment
    /// can print it and an action need not declare `uses time`.
    fn shown_in_sentence(v: Ex, kind: i32) -> Ex {
        let kind = Ex::new(Ek::I32(kind), Ty::Bool);
        let reads = Ek::Host(Imp::DateShow, vec![v, kind]);
        Ex::new(reads, Ty::Text)
    }

    pub(super) fn text_of(&mut self, v: Ex, span: Span) -> Ex {
        match &v.ty {
            Ty::Text | Ty::Error => v,
            // Its URI.
            Ty::Identifier => v.typed(Ty::Text),
            // A day or a moment as a sentence names it (`Jun 29`, `Jun 29, 2025`, `Jun 29, 6:00
            // PM`), in the person's formats; `.iso()` is the stored text a machine reads.
            Ty::Date => Self::shown_in_sentence(v, 0),
            Ty::Time => Self::shown_in_sentence(v, 1),
            Ty::Int => Ex::host(Imp::IntToStr, vec![v], Ty::Text),
            Ty::Float => Ex::host(Imp::FloatToStr, vec![v], Ty::Text),
            // Its length in the largest unit that divides it: `2h`, `90m`.
            Ty::Duration => Ex::host(Imp::DurationText, vec![v], Ty::Text),
            Ty::Bool => Ex::new(
                Ek::If(
                    Box::new(v),
                    Box::new(Ex::str("true")),
                    Box::new(Ex::str("false")),
                ),
                Ty::Text,
            ),
            // A host's value (a `Version`, an `Action`) is no resource and has no id: it is shown
            // by its fields, which the error names.
            Ty::Record(key) if crate::host::is_value(key) => {
                let fields: Vec<String> = crate::host::value_type(&key.name)
                    .map(|value| {
                        value
                            .fields
                            .iter()
                            .map(|(name, ..)| format!("`.{name}`"))
                            .collect()
                    })
                    .unwrap_or_default();
                self.err(
                    "E020",
                    span,
                    format!(
                        "a {} is no resource and has no text of its own; interpolate its fields: {}",
                        key.name,
                        fields.join(", ")
                    ),
                );
                Ex::error()
            }
            Ty::Record(_) | Ty::Union(_) => Ex::host(Imp::RefId, vec![v], Ty::Text),
            Ty::Actor => Ex::host(Imp::ActorShown, vec![v], Ty::Text),
            // Its value as that shows, or `none`: what `print` shows of an Option.
            Ty::Option(inner) => {
                let (opt, inner) = (v.ty.clone(), (**inner).clone());
                let tmp = self.fresh(opt.clone());
                let shown =
                    self.text_of(Self::unwrap_opt(Ex::local(tmp, opt.clone()), &inner), span);
                if shown.ty == Ty::Error {
                    return shown;
                }
                let test = Ex::host(Imp::IsSome, vec![Ex::local(tmp, opt)], Ty::Bool);
                let pick = Ex::new(
                    Ek::If(Box::new(test), Box::new(shown), Box::new(Ex::str("none"))),
                    Ty::Text,
                );
                Ex::new(
                    Ek::Seq(vec![ir::Stmt::Set(tmp, v)], Box::new(pick)),
                    Ty::Text,
                )
            }
            other => {
                let t = self.show(other);
                self.err("E020", span, format!("a value of type {t} cannot be shown as text; interpolate Text, Int, Float, Bool, a Duration, a Date, a Time, an Actor or a record"));
                Ex::error()
            }
        }
    }

    /// `root T`: the workspace's resource of the root type `T`, of this package or of one it uses
    /// (`root notes.Notebook`), which the host creates with the id `root-<type id>` and which reads as it
    /// starts until then.
    fn root_of(&mut self, t: &ast::TypeExpr, _span: Span) -> Ex {
        let env = self.env;
        let roots: Vec<&str> = env.roots.iter().map(|k| k.name.as_str()).collect();
        let roots = if roots.is_empty() {
            "it declares none; add `root T`".to_string()
        } else {
            format!("its roots: {}", roots.join(", "))
        };
        let info = match &t.kind {
            ast::TypeExprKind::Named(path) => match path.as_slice() {
                [name] => env
                    .own_type(&name.name)
                    .filter(|info| env.roots.contains(&info.key)),
                // `root notes.Notebook`: an imported package's root, which a scenario may fill through that
                // package's actions.
                [alias, name] => env
                    .find_import_for(self.st.ns.as_deref(), &alias.name)
                    .and_then(|import| {
                        env.types.iter().find(|info| {
                            info.key.app == import.app
                                && info.key.name == name.name
                                && import.roots.contains(&info.id)
                        })
                    }),
                _ => None,
            },
            _ => None,
        };
        let Some(info) = info else {
            self.err(
                "E094",
                t.span,
                format!(
                    "`root` takes a root type of this package or of one it uses (`root alias.T`); {roots}"
                ),
            );
            return Ex::error();
        };
        if info.key.app != env.app
            && env
                .imports
                .iter()
                .any(|import| import.app == info.key.app && import.device_roots.contains(&info.id))
        {
            // A device's root is its own app's to read: what it holds is that device's, reached
            // through the actions that app publishes, never another package's to name.
            self.err(
                "E094",
                t.span,
                format!(
                    "`{}` is a device root of `{}`, which only that app reads",
                    info.key.name, info.key.app
                ),
            );
            return Ex::error();
        }
        if env.device_roots.contains(&info.key) {
            return Self::device_root_ref(&info.key.app, &info.id, &info.key);
        }
        // The app's preferences are the settings service's record of them, not a document of
        // the app's: `root Preferences` reads `settings/apps/<app>`.
        if env.prefs.contains(&info.key) {
            return Ex::host(
                Imp::RefLit,
                vec![
                    Ex::str(&info.key.app),
                    Ex::str(&info.id),
                    Ex::str(&format!("settings/apps/{}", info.key.app)),
                ],
                Ty::Record(info.key.clone()),
            );
        }
        Self::root_ref(&info.key.app, &info.id, &info.key)
    }

    /// The resource of the root type `key` (id `ty_id`) each device keeps its own: the host
    /// answers which device this code runs on (`devices/<device>/<app>/root-<type id>`).
    fn device_root_ref(app: &str, ty_id: &str, key: &crate::types::TypeKey) -> Ex {
        Ex::host(
            Imp::DeviceRefLit,
            vec![
                Ex::str(app),
                Ex::str(ty_id),
                Ex::str(&format!("root-{ty_id}")),
            ],
            Ty::Record(key.clone()),
        )
    }

    /// The workspace's resource of the root type `key` (id `ty_id`): `root-<type id>`.
    fn root_ref(app: &str, ty_id: &str, key: &crate::types::TypeKey) -> Ex {
        Ex::host(
            Imp::RefLit,
            vec![
                Ex::str(app),
                Ex::str(ty_id),
                Ex::str(&format!("root-{ty_id}")),
            ],
            Ty::Record(key.clone()),
        )
    }

    fn ref_lit(&mut self, r: &ast::RefLit, span: Span) -> Ex {
        if r.version.is_some() {
            self.err("E070", span, "pinned references (`@kind:id@version`) are not supported in v1; write the live reference `@kind:id`");
            return Ex::error();
        }
        let env = self.env;
        if let Some(foreign) = self.foreign_ref(r) {
            return foreign;
        }
        let Some(info) = env.resolve_ref_in(self.st.ns.as_deref(), &r.app, &r.ty) else {
            let known: Vec<String> = env
                .types
                .iter()
                .map(|t| format!("{}.{}", t.key.app, t.key.name))
                .collect();
            self.err(
                "E071",
                span,
                format!(
                    "no record type matches `@{}{}{}:...`; known types: {}",
                    r.app,
                    if r.app.is_empty() { "" } else { "." },
                    r.ty,
                    known.join(", ")
                ),
            );
            return Ex::error();
        };
        Ex::host(
            Imp::RefLit,
            vec![Ex::str(&info.key.app), Ex::str(&info.id), Ex::str(&r.id)],
            Ty::Record(info.key.clone()),
        )
    }

    fn tuple(&mut self, items: &[ast::Expr], exp: Option<&Ty>) -> Ex {
        let hints: Vec<Option<Ty>> = match exp {
            Some(Ty::Tuple(ts)) if ts.len() == items.len() => {
                ts.iter().cloned().map(Some).collect()
            }
            _ => vec![None; items.len()],
        };
        let tmp = self.fresh(Ty::Error);
        let mut stmts = vec![ir::Stmt::Set(
            tmp,
            Ex::host(
                Imp::TupleNew,
                vec![Ex::new(Ek::I32(items.len() as i32), Ty::Bool)],
                Ty::Text,
            ),
        )];
        let mut tys = Vec::new();
        for (i, (item, hint)) in items.iter().zip(hints).enumerate() {
            let v = match &hint {
                Some(h) => self.expr_as(item, h),
                None => self.expr(item, None),
            };
            tys.push(v.ty.clone());
            let (imp, c) = store_op(&v.ty, Imp::TupleSetI, Imp::TupleSetF, Imp::TupleSetH);
            let idx = Ex::new(Ek::I32(i as i32), Ty::Bool);
            stmts.push(ir::Stmt::Eval(Ex::host(
                imp,
                vec![Ex::local(tmp, Ty::Text), idx, conv(c, v, Ty::Int)],
                Ty::Unit,
            )));
        }
        let ty = Ty::Tuple(tys);
        if let Some(l) = self.st.locals.get_mut(tmp as usize) {
            *l = ty.clone();
        }
        Ex::new(Ek::Seq(stmts, Box::new(Ex::local(tmp, ty.clone()))), ty)
    }

    fn list(&mut self, items: &[ast::Expr], exp: Option<&Ty>, span: Span) -> Ex {
        let hint = match exp {
            Some(Ty::List(t)) => Some((**t).clone()),
            _ => None,
        };
        let mut values: Vec<Ex> = Vec::new();
        let mut elem = hint;
        for item in items {
            let v = match &elem {
                Some(t) => self.expr_as(item, t),
                None => self.expr(item, None),
            };
            if elem.is_none() {
                elem = Some(v.ty.clone());
            }
            values.push(v);
        }
        let Some(elem) = elem else {
            self.err("E025", span, "cannot tell what an empty list holds; annotate the variable (`let xs: List<Int> = []`)");
            return Ex::error();
        };
        // A list built from record values holds values: what it gives back is one too.
        let items_are_values =
            Self::resource_ty(&elem) && values.iter().all(|v| self.ex_is_record_value(v));
        let ty = Ty::List(Box::new(elem));
        let tmp = self.fresh(ty.clone());
        if items_are_values {
            self.st.value_lists.insert(tmp);
        }
        let mut stmts = vec![ir::Stmt::Set(
            tmp,
            Ex::host(Imp::ListNew, Vec::new(), ty.clone()),
        )];
        for v in values {
            stmts.push(ir::Stmt::Eval(Self::push_item(
                Ex::local(tmp, ty.clone()),
                v,
            )));
        }
        Ex::new(Ek::Seq(stmts, Box::new(Ex::local(tmp, ty.clone()))), ty)
    }

    /// `list_push_*` of one item.
    pub(super) fn push_item(list: Ex, item: Ex) -> Ex {
        // An argument a call left out is no value of its type: it goes on the list as the hole it is, for
        // the invocation to fill.
        if matches!(item.kind, Ek::Host(Imp::MissingV, _)) {
            return Ex::host(Imp::ListPushH, vec![list, item], Ty::Unit);
        }
        let (imp, c) = store_op(&item.ty, Imp::ListPushI, Imp::ListPushF, Imp::ListPushH);
        Ex::host(imp, vec![list, conv(c, item, Ty::Int)], Ty::Unit)
    }

    fn unary(&mut self, op: UnOp, operand: &ast::Expr, span: Span) -> Ex {
        match op {
            UnOp::Not => {
                let v = self.expr_as(operand, &Ty::Bool);
                Ex::new(Ek::Not(Box::new(v)), Ty::Bool)
            }
            UnOp::Neg => {
                // `-7d`, a length of time moved backwards.
                if let ExprKind::Duration(n, u) = &operand.kind {
                    return match crate::duration::seconds(n.checked_neg().unwrap_or(*n), u) {
                        Some(secs) => Ex::new(Ek::Duration(secs), Ty::Duration),
                        None => {
                            self.err("E105", span, "the duration is too long");
                            Ex::error()
                        }
                    };
                }
                let v = self.expr(operand, None);
                match &v.ty {
                    Ty::Int | Ty::Float => {
                        let ty = v.ty.clone();
                        Ex::new(Ek::Neg(Box::new(v)), ty)
                    }
                    Ty::Error => v,
                    other => {
                        let t = self.show(other);
                        self.err(
                            "E024",
                            span,
                            format!("`-` negates an Int or a Float, not {t}"),
                        );
                        Ex::error()
                    }
                }
            }
        }
    }

    fn binary(&mut self, op: BinOp, lhs: &ast::Expr, rhs: &ast::Expr, span: Span) -> Ex {
        if matches!(op, BinOp::And | BinOp::Or) {
            let l = self.expr_as(lhs, &Ty::Bool);
            let r = self.expr_as(rhs, &Ty::Bool);
            let t = Ex::new(Ek::Bool(true), Ty::Bool);
            let f = Ex::new(Ek::Bool(false), Ty::Bool);
            let (then, els) = if op == BinOp::And { (r, f) } else { (t, r) };
            return Ex::new(Ek::If(Box::new(l), Box::new(then), Box::new(els)), Ty::Bool);
        }
        let l = self.expr(lhs, None);
        let hint = l.ty.clone();
        let r = self.expr(rhs, Some(&hint));
        if l.ty.is_error() || r.ty.is_error() {
            return Ex::error();
        }
        match op {
            BinOp::Eq | BinOp::Ne => self.equality(op == BinOp::Eq, l, r, span),
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => self.ordering(op, l, r, span),
            _ => self.arithmetic(op, l, r, span),
        }
    }

    fn equality(&mut self, eq: bool, l: Ex, r: Ex, span: Span) -> Ex {
        let r = self.coerce(r, &l.ty, span);
        let e = self.same(l, r, span);
        if eq || e.ty.is_error() {
            e
        } else {
            Ex::new(Ek::Not(Box::new(e)), Ty::Bool)
        }
    }

    /// Whether two values of one type are equal: what `==` means, for code that compares values it holds
    /// itself.
    pub(super) fn same(&mut self, l: Ex, r: Ex, span: Span) -> Ex {
        match l.ty.clone() {
            Ty::Int | Ty::Float | Ty::Bool | Ty::Choice(_) | Ty::Duration => {
                Ex::new(Ek::Bin(ir::BinOp::Eq, Box::new(l), Box::new(r)), Ty::Bool)
            }
            // Enums, options, results, tuples and lists compare by value, payloads included; sorts and the
            // options they are chosen as, by the entry they hold.
            Ty::Enum(_)
            | Ty::Option(_)
            | Ty::Result(..)
            | Ty::Tuple(_)
            | Ty::List(_)
            | Ty::Sort(_) => Ex::host(Imp::ValueEq, vec![l, r], Ty::Bool),
            // Filters compare by the query they ask: the filter `Task.inbox` and the entry `filters(Task)`
            // lists for it are the same.
            Ty::Filter(_) => Ex::host(
                Imp::StrEq,
                vec![Self::filter_query(l), Self::filter_query(r)],
                Ty::Bool,
            ),
            Ty::Text | Ty::Date | Ty::Time | Ty::Identifier => {
                Ex::host(Imp::StrEq, vec![l, r], Ty::Bool)
            }
            Ty::Actor => Ex::host(Imp::ActorEq, vec![l, r], Ty::Bool),
            Ty::Record(_) | Ty::Union(_) => Ex::host(Imp::RefEq, vec![l, r], Ty::Bool),
            Ty::Error => Ex::error(),
            other => {
                let t = self.show(&other);
                self.err("E024", span, format!("{t} values cannot be compared with `==`; compare scalars, Text, records, actors, enums, options, results, tuples or lists"));
                Ex::error()
            }
        }
    }

    fn ordering(&mut self, op: BinOp, l: Ex, r: Ex, span: Span) -> Ex {
        let bop = match op {
            BinOp::Lt => ir::BinOp::Lt,
            BinOp::Le => ir::BinOp::Le,
            BinOp::Gt => ir::BinOp::Gt,
            _ => ir::BinOp::Ge,
        };
        let r = self.coerce(r, &l.ty, span);
        match l.ty.clone() {
            Ty::Int | Ty::Float | Ty::Duration => {
                Ex::new(Ek::Bin(bop, Box::new(l), Box::new(r)), Ty::Bool)
            }
            // ISO dates and times order chronologically as text.
            Ty::Text | Ty::Date | Ty::Time => {
                let cmp = Ex::host(Imp::StrCmp, vec![l, r], Ty::Bool);
                let cmp = Ex::new(Ek::Conv(Conv::SignExt, Box::new(cmp)), Ty::Int);
                Ex::new(Ek::Bin(bop, Box::new(cmp), Box::new(Ex::int(0))), Ty::Bool)
            }
            other => {
                let t = self.show(&other);
                let hint = if matches!(other, Ty::Option(_)) {
                    "; an Option has no order until it holds a value: take it out first (`if let d = t.due { … }`, `t.due ?? fallback`), or ask by it through the type's filter (`find(Task, due: ..2026-12-31)`)"
                } else {
                    ""
                };
                self.err(
                    "E024",
                    span,
                    format!(
                        "`{}` orders Int, Float, Text, Date, Time or a Duration, not {t}{hint}",
                        op.text()
                    ),
                );
                Ex::error()
            }
        }
    }

    fn arithmetic(&mut self, op: BinOp, l: Ex, r: Ex, span: Span) -> Ex {
        let bop = match op {
            BinOp::Add => ir::BinOp::Add,
            BinOp::Sub => ir::BinOp::Sub,
            BinOp::Mul => ir::BinOp::Mul,
            BinOp::Div => ir::BinOp::Div,
            _ => ir::BinOp::Rem,
        };
        match (&l.ty, &r.ty) {
            (Ty::Int, Ty::Int) => Ex::new(Ek::Bin(bop, Box::new(l), Box::new(r)), Ty::Int),
            // Two lengths of time add and subtract as the seconds they are.
            (Ty::Duration, Ty::Duration) if matches!(op, BinOp::Add | BinOp::Sub) => {
                Ex::new(Ek::Bin(bop, Box::new(l), Box::new(r)), Ty::Duration)
            }
            (Ty::Float, Ty::Float) if op != BinOp::Rem => {
                Ex::new(Ek::Bin(bop, Box::new(l), Box::new(r)), Ty::Float)
            }
            // A length scaled by a number (`(w * zoom) * 1rem`, `24rem / 2`): a view sizes
            // what it shows by what it reads, and a length keeps its unit.
            (Ty::Length(unit), Ty::Float) if op != BinOp::Rem => {
                let unit = *unit;
                Ex::new(Ek::Bin(bop, Box::new(l), Box::new(r)), Ty::Length(unit))
            }
            (Ty::Float, Ty::Length(unit)) if op == BinOp::Mul => {
                let unit = *unit;
                Ex::new(Ek::Bin(bop, Box::new(l), Box::new(r)), Ty::Length(unit))
            }
            (Ty::Text, Ty::Text) if op == BinOp::Add => {
                Ex::host(Imp::StrConcat, vec![l, r], Ty::Text)
            }
            // Two lists of one kind joined, the first list's items in front (`path + [step]`).
            (Ty::List(one), Ty::List(other)) if op == BinOp::Add && one == other => {
                let item = (**one).clone();
                Ex::host(Imp::ListConcat, vec![l, r], Ty::List(Box::new(item)))
            }
            // A moment moved by a length of time (`now + 2h`): the moment is a handle, the seconds an `i64`,
            // and `back` an `i32`.
            (Ty::Time, Ty::Duration) if matches!(op, BinOp::Add | BinOp::Sub) => {
                let back = Ex::new(Ek::I32(i32::from(op == BinOp::Sub)), Ty::Bool);
                Ex::host(Imp::TimeShift, vec![l, r, back], Ty::Time)
            }
            (Ty::Duration, Ty::Time) if op == BinOp::Add => {
                let back = Ex::new(Ek::I32(0), Ty::Bool);
                Ex::host(Imp::TimeShift, vec![r, l, back], Ty::Time)
            }
            // A day moved by whole days (`today + 3d`, `today - 1w`).
            (Ty::Date, Ty::Duration) if matches!(op, BinOp::Add | BinOp::Sub) => {
                self.day_move(l, r, op == BinOp::Sub, span)
            }
            (Ty::Duration, Ty::Date) if op == BinOp::Add => self.day_move(r, l, false, span),
            // How far apart two days, or two moments, are.
            (Ty::Date | Ty::Time, Ty::Date | Ty::Time) if op == BinOp::Sub && l.ty == r.ty => {
                Ex::host(Imp::TimeSpan, vec![l, r], Ty::Duration)
            }
            _ => {
                let (a, b) = (self.show(&l.ty), self.show(&r.ty));
                let hint = match (&l.ty, &r.ty) {
                    (Ty::Int, Ty::Float) | (Ty::Float, Ty::Int) => {
                        "; convert the Int with `.to_float()` first"
                    }
                    (Ty::Time | Ty::Date | Ty::Duration, Ty::Int) | (Ty::Int, Ty::Duration) => {
                        "; a length of time is written `2h` or `3d`, or read from a number of seconds with `Duration(n)`"
                    }
                    // Text joined with a value that is no Text: the value goes inside the text.
                    (Ty::Text, _) | (_, Ty::Text) if op == BinOp::Add => {
                        "; put a value into text inside it: `\"{t.title} is due {t.due}\"`, and a program prints values side by side: `print(t.title, t.due)`, or a row per item: `print(tasks, fields: [.title, .due])`"
                    }
                    _ => "",
                };
                self.err("E024", span, format!("`{}` needs two Int or two Float operands (or two Text or two Lists for `+`, two Durations, or a Date or a Time moved by a Duration or by another of its kind, subtracted); found {a} and {b}{hint}", op.text()));
                Ex::error()
            }
        }
    }

    /// `day + duration`: a day moves by whole days, so a length of time that is no whole day cannot move
    /// one. A written length is told here; one code holds is told where it moves the day (`day_shift`).
    fn day_move(&mut self, day: Ex, by: Ex, back: bool, span: Span) -> Ex {
        if let Ek::Duration(secs) = &by.kind
            && secs % crate::calendar::DAY != 0
        {
            self.err("E024", span, format!("a day moves by whole days (`3d`, `1w`); {} is no whole day. Move a moment by it (`now + 2h`), or write the days it makes", crate::duration::text(*secs)));
            return Ex::error();
        }
        let back = Ex::new(Ek::I32(i32::from(back)), Ty::Bool);
        Ex::host(Imp::DayShift, vec![day, by, back], Ty::Date)
    }

    pub(super) fn field_read(&mut self, b: Ex, name: &ast::Ident) -> Ex {
        match b.ty.clone() {
            Ty::Error => Ex::error(),
            Ty::Response => {
                let (imp, ty) = match name.name.as_str() {
                    "ok" => (Imp::WebOk, Ty::Bool),
                    "status" => (Imp::WebStatus, Ty::Int),
                    "status_text" => (Imp::WebStatusText, Ty::Text),
                    "headers" => (Imp::WebHeaders, Ty::List(Box::new(Ty::Text))),
                    "body" => (Imp::WebBody, Ty::Bytes),
                    "duration_ms" => (Imp::WebDurationMs, Ty::Int),
                    other => {
                        self.err(
                            "E021",
                            name.span,
                            format!(
                                "a Response has no field `{other}`; its fields are ok, status, status_text, headers, body and duration_ms, and `.text()` reads the body as text"
                            ),
                        );
                        return Ex::error();
                    }
                };
                Ex::host(imp, vec![b], ty)
            }
            Ty::Identifier => self.identifier_part(b, name),
            // A file's parts: what it is called, what it holds, how large it is, where its bytes are
            // (`.text()` is the method that reads them).
            Ty::File => self.file_part(b, name),
            Ty::RichText => self.rich_part(b, name),
            // A filter's fields: what a query names it by, what a control shows, what it asks.
            Ty::Filter(_) => {
                let key = super::platform::host_ty("Filter");
                let Ty::Record(key) = key else {
                    return Ex::error();
                };
                self.value_field(b, &key, name).unwrap_or_else(Ex::error)
            }
            // A sort's: what its menu entry says, and the order it asks.
            Ty::Sort(_) => {
                let key = super::platform::host_ty("Sort");
                let Ty::Record(key) = key else {
                    return Ex::error();
                };
                self.value_field(b, &key, name).unwrap_or_else(Ex::error)
            }
            Ty::Record(key) => {
                if crate::host::value_type(&key.name).is_some() && key.app == crate::host::HOST_APP
                {
                    return self.value_field(b, &key, name).unwrap_or_else(Ex::error);
                }
                // `.id`: the id the resource is, which every record has and no field holds — what a map of
                // a notebook's notes is keyed by.
                if name.name == "id" {
                    return Ex::host(Imp::RefId, vec![b], Ty::Text);
                }
                // `host.Resource`: any resource at all, whose fields depend on what it is.
                if key.app == crate::host::HOST_APP && key.name == crate::host::RESOURCE_TYPE_NAME {
                    self.err(
                        "E021",
                        name.span,
                        format!(
                            "`{}` is a resource of whatever type, so its fields depend on what it is; read its own type's fields inside `if let` on the type, or pass it to a view that takes one",
                            name.name
                        ),
                    );
                    return Ex::error();
                }
                let env = self.env;
                let Some(info) = env.type_info(&key) else {
                    return Ex::error();
                };
                let Some(f) = info.field(&name.name) else {
                    let fields = info
                        .fields
                        .iter()
                        .map(|f| (f.name.as_str(), f.doc.as_str()));
                    let hint = crate::diag::suggestion_about(&name.name, fields);
                    // An agent asking when a resource changed looks for a field first: when it
                    // was made or changed is its history's, which a program reads too.
                    let history = if self.st.ctx == Ctx::Program && !crate::host::is_value(&key) {
                        format!(
                            "; when it was made or last changed, and by whom, is its history, not a \
                             field: `updated(r)` and `created(r)` read it, and `find({}, changed: \
                             -7d)` finds those changed in the last 7 days",
                            key.name
                        )
                    } else {
                        String::new()
                    };
                    self.err(
                        "E021",
                        name.span,
                        format!(
                            "`{}` has no field `{}`{hint}; fields are: {}{history}",
                            key.name,
                            name.name,
                            info.field_names()
                        ),
                    );
                    return Ex::error();
                };
                let (imp, c) = load_op(&f.ty, Imp::ResGetI, Imp::ResGetF, Imp::ResGetH);
                let raw_ty = if c.is_some() { Ty::Int } else { f.ty.clone() };
                conv(
                    c,
                    Ex::host(imp, vec![b, Ex::str(&f.id)], raw_ty),
                    f.ty.clone(),
                )
            }
            // A row of `count_by` (`.key`, `.count`) or of `group` (`.key`, `.items`).
            Ty::Tuple(cells) if cells.len() == 2 => {
                let at: usize = match (name.name.as_str(), cells.get(1)) {
                    ("key", _) => 0,
                    ("count", Some(Ty::Int)) | ("items", Some(Ty::List(_))) => 1,
                    _ => {
                        let second = if matches!(cells.get(1), Some(Ty::Int)) {
                            "count"
                        } else {
                            "items"
                        };
                        self.err(
                            "E021",
                            name.span,
                            format!(
                                "a row of `count_by` or `group` has `.key` and `.{second}`; `.{}` is neither",
                                name.name
                            ),
                        );
                        return Ex::error();
                    }
                };
                let ty = cells.get(at).cloned().unwrap_or(Ty::Error);
                let (imp, c) = load_op(&ty, Imp::TupleGetI, Imp::TupleGetF, Imp::TupleGetH);
                let raw_ty = if c.is_some() { Ty::Int } else { ty.clone() };
                let index = Ex::new(ir::Ek::I32(i32::from(at == 1)), Ty::Bool);
                conv(c, Ex::host(imp, vec![b, index], raw_ty), ty)
            }
            Ty::Union(keys) => {
                let t = self.show(&b.ty);
                let first = keys.first().map_or("T", |k| k.name.as_str());
                self.err("E021", name.span, format!("a value of {t} is one of several types, so `.{}` depends on which: take it apart by its type first, `match x {{ v: {first} => v.{}, ... }}`", name.name, name.name));
                Ex::error()
            }
            other => {
                let t = self.show(&other);
                self.err("E021", name.span, format!("`.{}` needs a record, but the value has type {t}, which has no fields; methods are called `.{}(...)`", name.name, name.name));
                Ex::error()
            }
        }
    }

    /// `alias.name` read as a value, where the package `alias` declares no value of that name: what to
    /// write instead. An action is called (`session.show_overview()`), a type's resources are values a
    /// program has, and a name the package does not declare is told apart from those it does.
    fn not_a_value_of_import(&mut self, alias: &str, name: &str, span: Span) {
        let env = self.env;
        let Some(import) = env.find_import_for(self.st.ns.as_deref(), alias) else {
            return;
        };
        let app = import.app.clone();
        if let Some(c) = env.foreign_callable(&app, name) {
            self.err(
                "E026",
                span,
                format!(
                    "`{alias}.{name}` is {} {}, not a value; call it: `{alias}.{}`",
                    article(c.kind.word()),
                    c.kind.word(),
                    c.signature(&env.app)
                ),
            );
            return;
        }
        let key = crate::types::TypeKey {
            app: app.clone(),
            name: name.to_owned(),
        };
        if env.type_info(&key).is_some() {
            self.err(
                "E026",
                span,
                format!(
                    "`{alias}.{name}` is a type, not a value; pass one of its resources by the \
                     reference an answer or a listing showed for it (`{}1`), find them with \
                     `find({alias}.{name})`, or search their text with `grep(/word/, in: {alias})`",
                    name.chars().next().map_or('r', |c| c.to_ascii_lowercase())
                ),
            );
            return;
        }
        if env.enums.iter().any(|e| e.key == key) {
            self.err(
                "E026",
                span,
                format!("`{alias}.{name}` is an enum; write one of its values, `{alias}.{name}.<variant>`"),
            );
            return;
        }
        let mut names: Vec<String> = import
            .named_roots
            .iter()
            .map(|(root, _)| root.clone())
            .chain(
                env.callables
                    .iter()
                    .filter(|c| c.app == app && !c.hidden())
                    .map(|c| c.name.clone()),
            )
            .chain(
                env.types
                    .iter()
                    .filter(|t| t.key.app == app)
                    .map(|t| t.key.name.clone()),
            )
            .collect();
        names.dedup();
        let hint = crate::diag::did_you_mean_about(name, names.iter().map(|n| (n.as_str(), "")))
            .map(|near| format!("; did you mean `{alias}.{near}`?"))
            .unwrap_or_default();
        let actions: Vec<String> = env
            .callables
            .iter()
            .filter(|c| c.app == app && !c.hidden())
            .map(|c| format!("{alias}.{}", c.signature(&env.app)))
            .take(8)
            .collect();
        self.err(
            "E014",
            span,
            format!(
                "package `{alias}` has no `{name}`{hint}; it declares {}",
                if actions.is_empty() {
                    "(none)".to_owned()
                } else {
                    actions.join(", ")
                }
            ),
        );
    }
}

pub(super) fn dotted(e: &ast::Expr) -> Option<Vec<String>> {
    match &e.kind {
        ExprKind::Ident(n) => Some(vec![n.clone()]),
        ExprKind::Field { base, name } => {
            let mut p = dotted(base)?;
            p.push(name.name.clone());
            Some(p)
        }
        _ => None,
    }
}

pub(super) fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

/// The names a record field goes by when it keeps who did something, rather than whom a change is
/// about: `who`, `author`, `actor`, `holder`, a `_by` (`assigned_by`, `started_by`). An action
/// writes one of these from `invoker` alone; a parameter naming a member is for the member the
/// change is about (`assignee`, `member`, `person`).
const NAMES_WHO_ACTED: &[&str] = &[
    "who", "actor", "author", "by", "reader", "sender", "creator", "writer", "maker", "holder",
];

/// Whether `name` is a field's name for who did something ([`NAMES_WHO_ACTED`]).
fn names_who_acted(name: &str) -> bool {
    NAMES_WHO_ACTED.contains(&name) || name.ends_with("_by")
}

/// Whether `ty` is an actor, or an actor that may be nobody.
fn is_actor(ty: &Ty) -> bool {
    matches!(ty, Ty::Actor) || matches!(ty, Ty::Option(inner) if **inner == Ty::Actor)
}

impl Checker<'_> {
    /// An action does not take who acted as an argument: the actor is `invoker`, read in the
    /// body, so it is the presser for a person's press and the agent for an agent's call. A
    /// record's field that keeps who did something, written from a parameter of `Actor` type,
    /// would let any caller name anyone, so it is refused there: the body reads `invoker`.
    pub(super) fn refuse_who_acted(
        &mut self,
        key: &crate::types::TypeKey,
        field: &crate::resolve::FieldInfo,
        value: &ast::Expr,
        span: Span,
    ) {
        if self.st.ctx != Ctx::Action
            || key.app != self.env.app
            || !names_who_acted(&field.name)
            || !is_actor(&field.ty)
        {
            return;
        }
        // This device's own records keep what its person set about someone (`how loud I play
        // them`), not the workspace's record of who did something.
        if !self.kept_in_the_workspace(key) {
            return;
        }
        let Some(param) = self.actor_parameter_in(value) else {
            return;
        };
        self.err(
            "E154",
            span,
            format!(
                "`{}.{}` keeps who did it, and `{param}` would name them: any caller can name anyone. Read `invoker` in the body instead, and take only the member the change is about as a parameter",
                key.name, field.name
            ),
        );
    }

    /// The first name in `e` that is one of the action's own `Actor` parameters.
    fn actor_parameter_in(&self, e: &ast::Expr) -> Option<String> {
        let each = |xs: &[ast::Expr]| xs.iter().find_map(|x| self.actor_parameter_in(x));
        match &e.kind {
            ExprKind::Ident(name) => {
                let (local, ty) = self.lookup(name)?;
                (is_actor(&ty) && self.st.params.contains(&local)).then(|| name.clone())
            }
            ExprKind::Call { callee, args, .. } => self
                .actor_parameter_in(callee)
                .or_else(|| Self::in_args(self, args)),
            ExprKind::OptChain { base, args, .. } => self
                .actor_parameter_in(base)
                .or_else(|| args.as_ref().and_then(|args| Self::in_args(self, args))),
            ExprKind::Field { base, .. } => self.actor_parameter_in(base),
            ExprKind::Unary { operand, .. }
            | ExprKind::Try(operand)
            | ExprKind::Suggest(operand) => self.actor_parameter_in(operand),
            ExprKind::Binary { lhs, rhs, .. } => self
                .actor_parameter_in(lhs)
                .or_else(|| self.actor_parameter_in(rhs)),
            ExprKind::Variant { args, .. } => {
                args.as_ref().and_then(|args| Self::in_args(self, args))
            }
            ExprKind::If { cond, then, els } => self
                .actor_parameter_in(cond)
                .or_else(|| self.actor_parameter_in_block(then))
                .or_else(|| els.as_ref().and_then(|x| self.actor_parameter_in(x))),
            ExprKind::IfLet { binds, then, els } => binds
                .iter()
                .find_map(|b| self.actor_parameter_in(&b.value))
                .or_else(|| self.actor_parameter_in_block(then))
                .or_else(|| els.as_ref().and_then(|x| self.actor_parameter_in(x))),
            ExprKind::Block(block) => self.actor_parameter_in_block(block),
            ExprKind::Match { scrutinee, arms } => self
                .actor_parameter_in(scrutinee)
                .or_else(|| arms.iter().find_map(|a| self.actor_parameter_in(&a.body))),
            ExprKind::Tuple(items) | ExprKind::List(items) => each(items),
            ExprKind::Str(parts) => parts.iter().find_map(|part| match part {
                StrPart::Interp(x) => self.actor_parameter_in(x),
                StrPart::Lit(_) => None,
            }),
            ExprKind::Range { lo, hi } => [lo, hi]
                .into_iter()
                .flatten()
                .find_map(|end| self.actor_parameter_in(end)),
            ExprKind::Lambda { body, .. } => self.actor_parameter_in(body),
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Length(..)
            | ExprKind::Duration(..)
            | ExprKind::Calendar(_)
            | ExprKind::Bool(_)
            | ExprKind::Ref(_)
            | ExprKind::Root(_) => None,
        }
    }

    fn in_args(&self, args: &[ast::Arg]) -> Option<String> {
        args.iter().find_map(|a| self.actor_parameter_in(&a.value))
    }

    fn actor_parameter_in_block(&self, b: &ast::Block) -> Option<String> {
        b.stmts.iter().find_map(|s| match &s.kind {
            ast::StmtKind::Expr(x) | ast::StmtKind::Let { value: x, .. } => {
                self.actor_parameter_in(x)
            }
            ast::StmtKind::Return(x) => x.as_ref().and_then(|x| self.actor_parameter_in(x)),
            ast::StmtKind::Assign { value, .. } => self.actor_parameter_in(value),
            ast::StmtKind::For { iter, body, .. } => self
                .actor_parameter_in(iter)
                .or_else(|| self.actor_parameter_in_block(body)),
        })
    }

    /// Whether records of `key` are the workspace's, which every member reads, rather than only
    /// this device's own (`device root hearing: Hearing`): who did something is the workspace's
    /// record of it, while what a device keeps about its person is not.
    fn kept_in_the_workspace(&self, key: &crate::types::TypeKey) -> bool {
        let mut queue: Vec<crate::types::TypeKey> = self
            .env
            .roots
            .iter()
            .filter(|root| !self.env.device_roots.contains(root))
            .cloned()
            .collect();
        let mut seen = std::collections::HashSet::new();
        while let Some(k) = queue.pop() {
            if !seen.insert(k.clone()) {
                continue;
            }
            if &k == key {
                return true;
            }
            if let Some(info) = self.env.type_info(&k) {
                for f in &info.fields {
                    Self::records_in(&f.ty, &mut queue);
                }
            }
        }
        false
    }

    /// The records `ty` holds or points at, for the walk over what a root reaches.
    fn records_in(ty: &Ty, out: &mut Vec<crate::types::TypeKey>) {
        match ty {
            Ty::Record(k) => out.push(k.clone()),
            Ty::Union(ks) => out.extend(ks.iter().cloned()),
            Ty::List(inner)
            | Ty::Set(inner)
            | Ty::Map(inner)
            | Ty::Collection(inner)
            | Ty::Option(inner) => Self::records_in(inner, out),
            Ty::Result(ok, err) => {
                Self::records_in(ok, out);
                Self::records_in(err, out);
            }
            _ => {}
        }
    }
}
