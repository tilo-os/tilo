//! Sum types: declared enums, the built-in `Option` and `Result`, and the platform's built-in enums
//! (`space` and the options of UI primitives). Variant literals, `match` (as a value, as a statement and
//! in a view body) and the tests and reads both share.

use super::expr::dotted;
use super::{Checker, Ex, conv, load_op, store_op};
use crate::abi::Imp;
use crate::ast::{self, Arg, Pattern};
use crate::diag::Span;
use crate::host::{RESULT_ERR, RESULT_ERROR, RESULT_OK, RESULT_TYPE, RESULT_VALUE};
use crate::ir::{self, Ek, LocalId, Stmt};
use crate::prims;
use crate::resolve::EnumInfo;
use crate::types::{Ty, TypeKey};

#[derive(Clone, Debug)]
pub(super) enum Shape {
    Option(Ty),
    Result(Ty, Ty),
    Enum(EnumInfo),
    Choice(&'static str),
    Json,
}

/// One variant as the lowering sees it: its name, the id the host knows it by, and its payload fields
/// (name, id, type).
pub(super) struct VariantShape {
    pub name: String,
    pub id: String,
    pub fields: Vec<(String, String, Ty)>,
    /// Each field's default, when it has one: a payload may leave such a field out.
    pub defaults: Vec<Option<serde_json::Value>>,
}

impl Shape {
    pub fn of(checker: &Checker<'_>, ty: &Ty) -> Option<Self> {
        Some(match ty {
            Ty::Option(t) => Self::Option((**t).clone()),
            Ty::Result(t, e) => Self::Result((**t).clone(), (**e).clone()),
            Ty::Enum(key) => Self::Enum(checker.env.enum_info(key)?.clone()),
            Ty::Choice(kind) => Self::Choice(kind),
            Ty::Json => Self::Json,
            _ => return None,
        })
    }

    pub fn variants(&self) -> Vec<VariantShape> {
        let plain = |name: &str| VariantShape {
            name: name.to_string(),
            id: name.to_string(),
            fields: Vec::new(),
            defaults: Vec::new(),
        };
        match self {
            Self::Option(t) => vec![
                plain("none"),
                VariantShape {
                    name: "some".into(),
                    id: "some".into(),
                    fields: vec![("value".into(), "value".into(), t.clone())],
                    defaults: vec![None],
                },
            ],
            Self::Result(t, e) => vec![
                VariantShape {
                    name: RESULT_OK.into(),
                    id: RESULT_OK.into(),
                    fields: if *t == Ty::Unit {
                        Vec::new()
                    } else {
                        vec![(RESULT_VALUE.into(), RESULT_VALUE.into(), t.clone())]
                    },
                    defaults: if *t == Ty::Unit {
                        Vec::new()
                    } else {
                        vec![None]
                    },
                },
                VariantShape {
                    name: RESULT_ERR.into(),
                    id: RESULT_ERR.into(),
                    fields: vec![(RESULT_ERROR.into(), RESULT_ERROR.into(), e.clone())],
                    defaults: vec![None],
                },
            ],
            Self::Enum(info) => info
                .variants
                .iter()
                .map(|v| VariantShape {
                    name: v.name.clone(),
                    id: v.id.clone(),
                    fields: v
                        .fields
                        .iter()
                        .map(|f| (f.name.clone(), f.id.clone(), f.ty.clone()))
                        .collect(),
                    defaults: v.fields.iter().map(|f| f.default.clone()).collect(),
                })
                .collect(),
            Self::Choice(kind) => prims::choice(kind)
                .map(|c| c.variants.iter().map(|v| plain(v)).collect())
                .unwrap_or_default(),
            // The six kinds JSON has, in the order `json.Value` answers them.
            Self::Json => vec![
                VariantShape {
                    name: "object".into(),
                    id: "object".into(),
                    fields: vec![(
                        "fields".into(),
                        "fields".into(),
                        Ty::Map(Box::new(Ty::Json)),
                    )],
                    defaults: vec![None],
                },
                VariantShape {
                    name: "array".into(),
                    id: "array".into(),
                    fields: vec![("items".into(), "items".into(), Ty::List(Box::new(Ty::Json)))],
                    defaults: vec![None],
                },
                VariantShape {
                    name: "string".into(),
                    id: "string".into(),
                    fields: vec![("text".into(), "text".into(), Ty::Text)],
                    defaults: vec![None],
                },
                VariantShape {
                    name: "number".into(),
                    id: "number".into(),
                    fields: vec![("number".into(), "number".into(), Ty::Float)],
                    defaults: vec![None],
                },
                VariantShape {
                    name: "bool".into(),
                    id: "bool".into(),
                    fields: vec![("flag".into(), "flag".into(), Ty::Bool)],
                    defaults: vec![None],
                },
                plain("null"),
            ],
        }
    }

    fn type_id(&self) -> String {
        match self {
            Self::Result(..) => RESULT_TYPE.to_string(),
            Self::Enum(info) => info.id.clone(),
            Self::Option(_) | Self::Choice(_) | Self::Json => String::new(),
        }
    }
}

fn names(vs: &[VariantShape]) -> String {
    vs.iter()
        .map(|v| format!(".{}", v.name))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Checker<'_> {
    /// The enum a dotted path names (`Status`, `todo.Status`), when it is one and no variable hides it.
    pub(super) fn enum_path(&self, e: &ast::Expr) -> Option<TypeKey> {
        let path = dotted(e)?;
        if path.first().is_some_and(|f| self.lookup(f).is_some()) {
            return None;
        }
        match path.as_slice() {
            [one] => self.env.own_enum(one).map(|e| e.key.clone()),
            [prefix @ .., last] => {
                let import = self
                    .env
                    .find_import_for(self.st.ns.as_deref(), &prefix.join("."))?;
                let key = TypeKey {
                    app: import.app.clone(),
                    name: last.clone(),
                };
                self.env.enum_info(&key).map(|_| key)
            }
            [] => None,
        }
    }

    /// `.name` or `.name(args)`, resolved against the type the context expects.
    pub(super) fn variant(
        &mut self,
        name: &ast::Ident,
        args: Option<&[Arg]>,
        exp: Option<&Ty>,
        span: Span,
    ) -> Ex {
        let Some(want) = exp else {
            self.err("E037", span, format!("cannot tell which enum `.{}` belongs to here; write it with its type, such as `Status.{}`, or use it where the type is known", name.name, name.name));
            self.skip_args(args);
            return Ex::error();
        };
        if want.is_error() {
            self.skip_args(args);
            return Ex::error();
        }
        // A case of the enum an Option holds is that Option's `.some`: `fill: .muted`.
        if let Ty::Option(inner) = want
            && name.name != "none"
            && name.name != "some"
            && let Some(held) = Shape::of(self, inner)
            && held.variants().iter().any(|v| v.name == name.name)
        {
            let x = self.construct_variant(&held, inner, name, args, span);
            return Self::some(x, want);
        }
        let Some(shape) = Shape::of(self, want) else {
            let w = self.show(want);
            self.err(
                "E020",
                span,
                format!("expected {w}, found the variant `.{}`", name.name),
            );
            self.skip_args(args);
            return Ex::error();
        };
        self.construct_variant(&shape, want, name, args, span)
    }

    /// A field's default as the literal that writes it: a number, a flag, `.none`, or a variant without
    /// payload.
    fn default_literal(
        &self,
        default: &serde_json::Value,
        ty: &Ty,
        span: Span,
    ) -> Option<ast::Expr> {
        use serde_json::Value as J;
        let kind = match default {
            J::Bool(b) => ast::ExprKind::Bool(*b),
            J::Number(n) if matches!(ty, Ty::Float) => ast::ExprKind::Float(n.as_f64()?),
            J::Number(n) => ast::ExprKind::Int(n.as_i64()?),
            // A field a case leaves out takes the text it names, as any other literal it names.
            J::String(text) => ast::ExprKind::Str(vec![ast::StrPart::Lit(text.clone())]),
            J::Null => ast::ExprKind::Variant {
                name: ast::Ident {
                    name: "none".into(),
                    span,
                    from_template_of: None,
                },
                args: None,
            },
            J::Object(o) => {
                let id = o.get("variant")?.as_str()?;
                let shape = Shape::of(self, ty)?;
                let name = shape.variants().into_iter().find(|v| v.id == id)?.name;
                ast::ExprKind::Variant {
                    name: ast::Ident {
                        name,
                        span,
                        from_template_of: None,
                    },
                    args: None,
                }
            }
            J::Array(_) => return None,
        };
        Some(ast::Expr { kind, span })
    }

    fn skip_args(&mut self, args: Option<&[Arg]>) {
        for a in args.unwrap_or(&[]) {
            let _ = self.expr(&a.value, None);
        }
    }

    pub(super) fn construct_variant(
        &mut self,
        shape: &Shape,
        ty: &Ty,
        name: &ast::Ident,
        args: Option<&[Arg]>,
        span: Span,
    ) -> Ex {
        let variants = shape.variants();
        let Some(index) = variants.iter().position(|v| v.name == name.name) else {
            let t = self.show(ty);
            self.err(
                "E036",
                name.span,
                format!(
                    "{t} has no variant `.{}`; its variants: {}",
                    name.name,
                    names(&variants)
                ),
            );
            self.skip_args(args);
            return Ex::error();
        };
        let v = &variants[index];
        let given = args.unwrap_or(&[]);
        if v.fields.is_empty() && args.is_some_and(|a| !a.is_empty()) {
            self.err(
                "E022",
                span,
                format!("`.{}` carries no payload; write `.{}`", v.name, v.name),
            );
            self.skip_args(args);
            return Ex::error();
        }
        let required = (0..v.fields.len())
            .filter(|at| v.defaults.get(*at).is_none_or(Option::is_none))
            .count();
        if !v.fields.is_empty() && (given.len() < required || given.len() > v.fields.len()) {
            let fields: Vec<&str> = v.fields.iter().map(|f| f.0.as_str()).collect();
            self.err(
                "E022",
                span,
                format!(
                    "`.{}` takes its payload: `.{}({})`",
                    v.name,
                    v.name,
                    fields.join(", ")
                ),
            );
            self.skip_args(args);
            return Ex::error();
        }
        let mut values: Vec<Option<Ex>> = vec![None; v.fields.len()];
        for (i, a) in given.iter().enumerate() {
            let slot = match &a.name {
                Some(n) => v.fields.iter().position(|f| f.0 == n.name),
                None => Some(i),
            };
            let Some(slot) = slot.filter(|s| *s < v.fields.len()) else {
                let fields: Vec<&str> = v.fields.iter().map(|f| f.0.as_str()).collect();
                self.err(
                    "E022",
                    a.value.span,
                    format!("`.{}` has the payload fields {}", v.name, fields.join(", ")),
                );
                let _ = self.expr(&a.value, None);
                continue;
            };
            let fty = v.fields[slot].2.clone();
            let value = self.expr_as(&a.value, &fty);
            values[slot] = Some(value);
        }
        // A field left out takes its default, written as the literal it is.
        for (slot, value) in values.iter_mut().enumerate() {
            if value.is_some() {
                continue;
            }
            let default = v.defaults.get(slot).cloned().flatten();
            let fty = v.fields[slot].2.clone();
            if let Some(literal) = default.and_then(|d| self.default_literal(&d, &fty, span)) {
                *value = Some(self.expr_as(&literal, &fty));
            } else if given.iter().all(|a| a.name.is_some()) {
                let field = &v.fields[slot].0;
                self.err("E022", span, format!("`.{}` needs its `{field}`", v.name));
            }
        }
        let values: Vec<Ex> = values
            .into_iter()
            .map(|x| x.unwrap_or_else(Ex::error))
            .collect();
        match shape {
            Shape::Choice(_) => Ex::new(Ek::Int(index as i64), ty.clone()),
            Shape::Option(_) => match values.into_iter().next() {
                None => Ex::host(Imp::NoneV, Vec::new(), ty.clone()),
                Some(x) => Self::some(x, ty),
            },
            Shape::Json => {
                self.err(
                    "E020",
                    span,
                    "a `json.Value` is what `json.parse` read; code does not make one — use `json.decode<T>(text)` to read the value it declares",
                );
                Ex::error()
            }
            Shape::Result(..) | Shape::Enum(_) => {
                let tmp = self.fresh(ty.clone());
                let mut stmts = vec![Stmt::Set(
                    tmp,
                    Ex::host(
                        Imp::EnumNew,
                        vec![Ex::str(&shape.type_id()), Ex::str(&v.id)],
                        ty.clone(),
                    ),
                )];
                for ((_, fid, fty), x) in v.fields.iter().zip(values) {
                    let (imp, c) = store_op(fty, Imp::EnumSetI, Imp::EnumSetF, Imp::EnumSetH);
                    stmts.push(Stmt::Eval(Ex::host(
                        imp,
                        vec![
                            Ex::local(tmp, ty.clone()),
                            Ex::str(fid),
                            conv(c, x, Ty::Int),
                        ],
                        Ty::Unit,
                    )));
                }
                Ex::new(
                    Ek::Seq(stmts, Box::new(Ex::local(tmp, ty.clone()))),
                    ty.clone(),
                )
            }
        }
    }

    fn variant_test(shape: &Shape, tmp: LocalId, ty: &Ty, index: usize, v: &VariantShape) -> Ex {
        let value = Ex::local(tmp, ty.clone());
        match shape {
            Shape::Option(_) => {
                let some = Ex::host(Imp::IsSome, vec![value], Ty::Bool);
                if v.name == "some" {
                    some
                } else {
                    Ex::new(Ek::Not(Box::new(some)), Ty::Bool)
                }
            }
            Shape::Choice(_) => Ex::new(
                Ek::Bin(
                    ir::BinOp::Eq,
                    Box::new(value),
                    Box::new(Ex::new(Ek::Int(index as i64), ty.clone())),
                ),
                Ty::Bool,
            ),
            Shape::Result(..) | Shape::Enum(_) | Shape::Json => {
                Ex::host(Imp::EnumIs, vec![value, Ex::str(&v.id)], Ty::Bool)
            }
        }
    }

    fn variant_field(shape: &Shape, tmp: LocalId, ty: &Ty, field: &(String, String, Ty)) -> Ex {
        let value = Ex::local(tmp, ty.clone());
        let fty = &field.2;
        match shape {
            Shape::Option(_) => Self::unwrap_opt(value, fty),
            _ => {
                let (imp, c) = load_op(fty, Imp::EnumGetI, Imp::EnumGetF, Imp::EnumGetH);
                let raw_ty = if c.is_some() { Ty::Int } else { fty.clone() };
                conv(
                    c,
                    Ex::host(imp, vec![value, Ex::str(&field.1)], raw_ty),
                    fty.clone(),
                )
            }
        }
    }

    /// Checks the patterns of a match over a value of type `ty`: each names a variant once, the binders
    /// fit its payload, and every variant is covered. Returns the shape and, per arm, the variant index.
    pub(super) fn plan_match(
        &mut self,
        ty: &Ty,
        patterns: &[&Pattern],
        span: Span,
    ) -> Option<(Shape, Vec<usize>)> {
        if ty.is_error() {
            return None;
        }
        let Some(shape) = Shape::of(self, ty) else {
            let t = self.show(ty);
            self.err(
                "E020",
                span,
                format!("`match` takes an enum value (a declared enum, an Option or a Result); this is {t}"),
            );
            return None;
        };
        let variants = shape.variants();
        let mut seen: Vec<usize> = Vec::new();
        let mut plan = Vec::new();
        let mut ok = true;
        for p in patterns {
            let Some(index) = variants.iter().position(|v| v.name == p.variant.name) else {
                let t = self.show(ty);
                self.err(
                    "E036",
                    p.variant.span,
                    format!(
                        "{t} has no variant `.{}`; its variants: {}",
                        p.variant.name,
                        names(&variants)
                    ),
                );
                ok = false;
                continue;
            };
            if seen.contains(&index) {
                self.err(
                    "E036",
                    p.span,
                    format!("`.{}` already has an arm", p.variant.name),
                );
                ok = false;
            }
            seen.push(index);
            let v = &variants[index];
            if !p.binds.is_empty() && p.binds.len() != v.fields.len() {
                let fields: Vec<&str> = v.fields.iter().map(|f| f.0.as_str()).collect();
                let msg = if v.fields.is_empty() {
                    format!("`.{}` carries no payload; write `.{}`", v.name, v.name)
                } else {
                    format!(
                        "`.{}` carries {} payload field(s) ({}); name each, `_` to skip one, or write `.{}` to skip them all",
                        v.name,
                        v.fields.len(),
                        fields.join(", "),
                        v.name
                    )
                };
                self.err("E036", p.span, msg);
                ok = false;
            }
            plan.push(index);
        }
        let missing: Vec<String> = variants
            .iter()
            .enumerate()
            .filter(|(i, _)| !seen.contains(i))
            .map(|(_, v)| format!(".{}", v.name))
            .collect();
        if !missing.is_empty() {
            self.err(
                "E035",
                span,
                format!(
                    "this match does not cover {}; add an arm for each",
                    missing.join(", ")
                ),
            );
            ok = false;
        }
        ok.then_some((shape, plan))
    }

    /// Declares the pattern's binders in the current scope, read from the value in `tmp`.
    fn bind_pattern(&mut self, shape: &Shape, tmp: LocalId, ty: &Ty, index: usize, p: &Pattern) {
        let variants = shape.variants();
        let Some(v) = variants.get(index) else { return };
        for (b, field) in p.binds.iter().zip(&v.fields) {
            if b.name == "_" {
                continue;
            }
            let read = Self::variant_field(shape, tmp, ty, field);
            let id = self.declare(&b.name, field.2.clone());
            // The payload of a value the arm matched is the value it held, not a resource.
            if self.st.values.contains(&tmp) && Self::resource_ty(&field.2) {
                self.st.values.insert(id);
            } else if self.st.value_lists.contains(&tmp)
                && let Ty::List(item) = &field.2
                && Self::resource_ty(item)
            {
                self.st.value_lists.insert(id);
            }
            self.emit(Stmt::Set(id, read));
        }
    }

    fn scrutinee(&mut self, e: &ast::Expr) -> (LocalId, Ty, Stmt) {
        let ex = self.expr(e, None);
        let ty = ex.ty.clone();
        let tmp = self.fresh(ty.clone());
        // What the arm reads of it is a record value when what the match reads is one.
        if self.ex_is_record_value(&ex) {
            self.st.values.insert(tmp);
        } else if self.ex_is_value_list(&ex) {
            self.st.value_lists.insert(tmp);
        }
        (tmp, ty, Stmt::Set(tmp, ex))
    }

    pub(super) fn match_value(
        &mut self,
        scrutinee: &ast::Expr,
        arms: &[ast::MatchArm],
        exp: Option<&Ty>,
        span: Span,
    ) -> Ex {
        if let Some(held) = self.static_option(scrutinee) {
            let patterns: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
            let Some((index, binder)) = self.static_arm(&held, &patterns, span) else {
                return Ex::error();
            };
            let saved = (self.st.macros.clone(), self.st.states.clone());
            self.push_sink();
            if let (Some(b), Some(m)) = (binder, held.given()) {
                self.bind_static(b, m);
            }
            let v = match exp {
                Some(want) => self.expr_as(&arms[index].body, want),
                None => self.expr(&arms[index].body, None),
            };
            let stmts = self.pop_sink();
            (self.st.macros, self.st.states) = saved;
            let ty = v.ty.clone();
            return Ex::new(Ek::Seq(stmts, Box::new(v)), ty);
        }
        let (tmp, ty, set) = self.scrutinee(scrutinee);
        let patterns: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
        if Self::is_union_match(&ty, &patterns) {
            let Some(plan) = self.plan_union(&ty, &patterns, span) else {
                return Ex::error();
            };
            let mut want: Option<Ty> = exp.filter(|t| !t.is_error()).cloned();
            let bodies = self.union_arms(tmp, &ty, &plan, |c, i| {
                let v = c.expr(&arms[i].body, want.as_ref());
                match &want {
                    Some(w) => c.coerce(v, w, arms[i].body.span),
                    None => {
                        if !v.ty.is_error() {
                            want = Some(v.ty.clone());
                        }
                        v
                    }
                }
            });
            let want = want.unwrap_or(Ty::Error);
            let bodies: Vec<Ex> = bodies
                .into_iter()
                .map(|(stmts, v)| {
                    let t = v.ty.clone();
                    Ex::new(Ek::Seq(stmts, Box::new(v)), t)
                })
                .collect();
            let value = Self::union_value(tmp, &ty, &plan, bodies, &want);
            return Ex::new(Ek::Seq(vec![set], Box::new(value)), want);
        }
        let Some((shape, plan)) = self.plan_match(&ty, &patterns, span) else {
            return Ex::error();
        };
        let mut want: Option<Ty> = exp.filter(|t| !t.is_error()).cloned();
        let mut bodies: Vec<Ex> = Vec::new();
        for (arm, index) in arms.iter().zip(&plan) {
            self.push_sink();
            self.bind_pattern(&shape, tmp, &ty, *index, &arm.pattern);
            let v = self.expr(&arm.body, want.as_ref());
            let v = match &want {
                Some(w) => self.coerce(v, w, arm.body.span),
                None => {
                    if !v.ty.is_error() {
                        want = Some(v.ty.clone());
                    }
                    v
                }
            };
            let stmts = self.pop_sink();
            let vty = v.ty.clone();
            bodies.push(Ex::new(Ek::Seq(stmts, Box::new(v)), vty));
        }
        let want = want.unwrap_or(Ty::Error);
        let variants = shape.variants();
        let mut acc: Option<Ex> = None;
        for (body, index) in bodies.into_iter().zip(plan).rev() {
            acc = Some(match acc {
                None => body,
                Some(rest) => {
                    let test = Self::variant_test(&shape, tmp, &ty, index, &variants[index]);
                    Ex::new(
                        Ek::If(Box::new(test), Box::new(body), Box::new(rest)),
                        want.clone(),
                    )
                }
            });
        }
        let value = acc.unwrap_or_else(Ex::error);
        Ex::new(Ek::Seq(vec![set], Box::new(value)), want)
    }

    pub(super) fn match_stmt(&mut self, scrutinee: &ast::Expr, arms: &[ast::MatchArm], span: Span) {
        if let Some(held) = self.static_option(scrutinee) {
            let patterns: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
            let Some((index, binder)) = self.static_arm(&held, &patterns, span) else {
                return;
            };
            let saved = (self.st.macros.clone(), self.st.states.clone());
            self.push_sink();
            if let (Some(b), Some(m)) = (binder, held.given()) {
                self.bind_static(b, m);
            }
            self.expr_stmt(&arms[index].body);
            let stmts = self.pop_sink();
            (self.st.macros, self.st.states) = saved;
            self.st_extend(stmts);
            return;
        }
        let (tmp, ty, set) = self.scrutinee(scrutinee);
        self.emit(set);
        let patterns: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
        if Self::is_union_match(&ty, &patterns) {
            let Some(plan) = self.plan_union(&ty, &patterns, span) else {
                return;
            };
            let bodies = self.union_arms(tmp, &ty, &plan, |c, i| c.expr_stmt(&arms[i].body));
            let bodies = bodies.into_iter().map(|(s, ())| s).collect();
            let chain = Self::union_chain(tmp, &ty, &plan, bodies);
            self.st_extend(chain);
            return;
        }
        let Some((shape, plan)) = self.plan_match(&ty, &patterns, span) else {
            return;
        };
        let mut bodies = Vec::new();
        for (arm, index) in arms.iter().zip(&plan) {
            self.push_sink();
            self.bind_pattern(&shape, tmp, &ty, *index, &arm.pattern);
            self.expr_stmt(&arm.body);
            bodies.push(self.pop_sink());
        }
        let chain = Self::chain(&shape, tmp, &ty, bodies, plan);
        self.st_extend(chain);
    }

    /// `match` in a view body: the arm taken places its UI under `parent`.
    pub(super) fn match_ui(
        &mut self,
        scrutinee: &ast::Expr,
        arms: &[ast::UiArm],
        parent: LocalId,
        span: Span,
    ) {
        if let Some(held) = self.static_option(scrutinee) {
            let patterns: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
            let Some((index, binder)) = self.static_arm(&held, &patterns, span) else {
                return;
            };
            let saved = (self.st.macros.clone(), self.st.states.clone());
            self.push_sink();
            if let (Some(b), Some(m)) = (binder, held.given()) {
                self.bind_static(b, m);
            }
            self.ui_stmts(&arms[index].body, parent);
            let stmts = self.pop_sink();
            (self.st.macros, self.st.states) = saved;
            self.st_extend(stmts);
            return;
        }
        let (tmp, ty, set) = self.scrutinee(scrutinee);
        self.emit(set);
        let patterns: Vec<&Pattern> = arms.iter().map(|a| &a.pattern).collect();
        if Self::is_union_match(&ty, &patterns) {
            let Some(plan) = self.plan_union(&ty, &patterns, span) else {
                return;
            };
            let group = self.next_branch();
            let bodies = self.union_arms(tmp, &ty, &plan, |c, i| {
                c.in_arm(group, i, &arms[i].body, parent);
            });
            let bodies = bodies.into_iter().map(|(s, ())| s).collect();
            let chain = Self::union_chain(tmp, &ty, &plan, bodies);
            self.st_extend(chain);
            return;
        }
        let Some((shape, plan)) = self.plan_match(&ty, &patterns, span) else {
            return;
        };
        let group = self.next_branch();
        let mut bodies = Vec::new();
        for (arm_at, (arm, index)) in arms.iter().zip(&plan).enumerate() {
            self.push_sink();
            self.bind_pattern(&shape, tmp, &ty, *index, &arm.pattern);
            self.in_arm(group, arm_at, &arm.body, parent);
            bodies.push(self.pop_sink());
        }
        let chain = Self::chain(&shape, tmp, &ty, bodies, plan);
        self.st_extend(chain);
    }

    /// `if test(a) { a } else if test(b) { b } else { last }`: the last arm needs no test, as the match is
    /// exhaustive.
    fn chain(
        shape: &Shape,
        tmp: LocalId,
        ty: &Ty,
        bodies: Vec<Vec<Stmt>>,
        plan: Vec<usize>,
    ) -> Vec<Stmt> {
        let variants = shape.variants();
        let mut acc: Option<Vec<Stmt>> = None;
        for (body, index) in bodies.into_iter().zip(plan).rev() {
            acc = Some(match acc {
                None => body,
                Some(rest) => {
                    let test = Self::variant_test(shape, tmp, ty, index, &variants[index]);
                    vec![Stmt::If(test, body, rest)]
                }
            });
        }
        acc.unwrap_or_default()
    }

    fn st_extend(&mut self, stmts: Vec<Stmt>) {
        for s in stmts {
            self.emit(s);
        }
    }

    /// The name of variant `index` of a platform enum, as a UI property takes it: a constant when the value
    /// is a literal, otherwise chosen at run time.
    pub(super) fn choice_text(&mut self, kind: &'static str, v: Ex) -> Ex {
        let variants = prims::choice(kind).map_or(&[][..], |c| c.variants);
        if let Ek::Int(i) = v.kind {
            let name = usize::try_from(i)
                .ok()
                .and_then(|i| variants.get(i))
                .copied()
                .unwrap_or("");
            return Ex::str(name);
        }
        let ty = Ty::Choice(kind);
        let tmp = self.fresh(ty.clone());
        let mut acc = Ex::str(variants.first().copied().unwrap_or(""));
        for (i, name) in variants.iter().enumerate().skip(1).rev() {
            let test = Ex::new(
                Ek::Bin(
                    ir::BinOp::Eq,
                    Box::new(Ex::local(tmp, ty.clone())),
                    Box::new(Ex::new(Ek::Int(i as i64), ty.clone())),
                ),
                Ty::Bool,
            );
            acc = Ex::new(
                Ek::If(Box::new(test), Box::new(Ex::str(name)), Box::new(acc)),
                Ty::Text,
            );
        }
        Ex::new(Ek::Seq(vec![Stmt::Set(tmp, v)], Box::new(acc)), Ty::Text)
    }
}
