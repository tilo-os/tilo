//! A type's search (search.md, "What a type declares"): the filters its `search` block declares, in
//! order, its default order and the fields it keeps out of filters; or, with no block, the defaults:
//! a filter on every Bool, enum, Date, Time, number, reference, identifier and Set field, in field
//! order, and the first Time the default order, newest first.
//!
//! A named filter (`filter "Open" = not done`) is a predicate over the resource's own fields, checked
//! here to be one the index can keep: it reads only those fields and literals and calls nothing. It
//! may compare a field with the time it is asked at (`due <= today`) or with the person it is asked
//! for (`assignee == invoker`), both read when the filter is asked. Lambdas of `filter` and
//! `count` over a collection lower the same way, without the time.

use crate::ast::{self, BinOp, Expr, ExprKind, SearchBlock, SearchEntryKind, StrPart, UnOp};
use crate::diag::{Diagnostic, Span};
use crate::meta::{FilterKind, FilterMeta, SearchKind, SearchMeta, SortMeta, SortOrder};
use crate::pred::{CmpOp, Float, Lit, Operand, Pred};
use crate::resolve::{Env, FieldInfo, TypeInfo, sentence_case};
use crate::types::Ty;

/// The words of a typed search that a filter's key cannot be: `is:done`, `sort:-due`, `in:list`,
/// and `key`, which addresses a record by its key field.
pub const RESERVED_KEYS: &[&str] = &["is", "sort", "in", "text", "key"];

/// What a filter on a field of type `ty` is: its kind, whether it may hold no value (an option or a
/// set) and whether it holds several (a set). `None` for a type no filter compares.
#[must_use]
pub fn filter_kind(ty: &Ty) -> Option<(FilterKind, bool, bool)> {
    match ty {
        Ty::Option(inner) => scalar_kind(inner).map(|kind| (kind, true, false)),
        Ty::Set(inner) if **inner == Ty::Text => Some((FilterKind::Text, true, true)),
        Ty::Set(inner) => scalar_kind(inner).map(|kind| (kind, true, true)),
        other => scalar_kind(other).map(|kind| (kind, false, false)),
    }
}

fn scalar_kind(ty: &Ty) -> Option<FilterKind> {
    Some(match ty {
        Ty::Bool => FilterKind::Bool,
        Ty::Enum(_) => FilterKind::Enum,
        Ty::Date => FilterKind::Date,
        Ty::Time => FilterKind::Time,
        Ty::Int | Ty::Float => FilterKind::Number,
        Ty::Record(key) if !crate::host::is_value(key) && key.app != crate::host::HOST_APP => {
            FilterKind::Reference
        }
        Ty::Identifier => FilterKind::Identifier,
        // Whose a resource is: a person or an agent of the workspace.
        Ty::Actor => FilterKind::Person,
        _ => return None,
    })
}

/// A named filter's key: its label in snake case, `Has attachment` as `has_attachment`.
#[must_use]
pub fn key_of_label(label: &str) -> String {
    let mut out = String::new();
    for c in label.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_owned()
}

/// The type named, with its doc comment's first line, as the errors about its search say it.
fn about(info: &TypeInfo) -> String {
    match info
        .doc
        .lines()
        .next()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        Some(line) => format!("`{}` ({line})", info.key.name),
        None => format!("`{}`", info.key.name),
    }
}

fn filterable(info: &TypeInfo) -> String {
    let names: Vec<&str> = info
        .fields
        .iter()
        .filter(|f| filter_kind(&f.ty).is_some())
        .map(|f| f.name.as_str())
        .collect();
    if names.is_empty() {
        "it has none; a named filter, `filter \"Label\" = ...`, is a predicate over its fields"
            .to_owned()
    } else {
        format!("its fields a filter compares: {}", names.join(", "))
    }
}

struct Ctx<'a> {
    info: &'a TypeInfo,
    env: &'a Env,
    diags: &'a mut Vec<Diagnostic>,
}

impl Ctx<'_> {
    fn err(&mut self, code: &str, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::new(code, span, msg));
    }

    fn options(&mut self, opts: &[ast::ActionOpt]) -> Option<String> {
        let mut icon = None;
        for opt in opts {
            match (opt.name.name.as_str(), &opt.value.kind) {
                ("icon", _) if icon.is_some() => {
                    self.err("E090", opt.name.span, "`icon:` is given twice");
                }
                ("icon", ExprKind::Variant { name, args: None }) => {
                    match crate::prims::icon(&name.name) {
                        Some(kebab) => icon = Some(kebab.to_owned()),
                        None => self.err(
                            "E090",
                            name.span,
                            format!("`.{}` is not an icon of the platform's set", name.name),
                        ),
                    }
                }
                ("icon", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`icon:` takes an icon written with a dot, such as `icon: .circle`",
                ),
                (other, _) => self.err(
                    "E090",
                    opt.name.span,
                    format!("a filter takes the option `icon:`; `{other}:` is not one"),
                ),
            }
        }
        icon
    }

    fn field(&mut self, name: &ast::Ident, what: &str) -> Option<&FieldInfo> {
        if self.info.field(&name.name).is_none() {
            let msg = format!(
                "{what}: {} has no field `{}`; its fields: {}",
                about(self.info),
                name.name,
                self.info.field_names()
            );
            self.err("E100", name.span, msg);
            return None;
        }
        self.info.field(&name.name)
    }

    fn field_filter(&mut self, name: &ast::Ident, label: Option<&str>) -> Option<FilterMeta> {
        let field = self.field(name, "`filter`")?.clone();
        let Some((kind, optional, many)) = filter_kind(&field.ty) else {
            let t = field.ty.display(&self.env.app);
            let why = if matches!(field.ty, Ty::Text) {
                "text is found by searching for it, not filtered"
            } else {
                "a filter compares a Bool, an enum, a Date or Time, a number, a reference, an identifier, a person, an option of one, or a Set"
            };
            let msg = format!(
                "`{}` of {} is {t}, which no filter compares: {why}. {}",
                field.name,
                about(self.info),
                filterable(self.info)
            );
            self.err("E101", name.span, msg);
            return None;
        };
        Some(FilterMeta {
            key: field.name.clone(),
            label: label.map_or_else(|| sentence_case(&field.name), str::to_owned),
            doc: field
                .doc
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            kind,
            field: Some(field.id.clone()),
            ty: field.ty.meta_text(&self.env.app),
            pred: None,
            optional,
            many,
            icon: None,
        })
    }

    fn named_filter(&mut self, label: &str, span: Span, expr: &Expr) -> Option<FilterMeta> {
        let key = key_of_label(label);
        if !key.chars().next().is_some_and(char::is_alphabetic) {
            self.err(
                "E100",
                span,
                format!("a named filter's label starts with a letter; `{label}` does not"),
            );
            return None;
        }
        let lower = Lower {
            info: self.info,
            env: self.env,
            fields: Fields::Own,
            outer: None,
            captured: std::cell::RefCell::default(),
            inline: None,
            depth: std::cell::Cell::new(0),
        };
        match lower.pred(expr) {
            Ok(pred) => Some(FilterMeta {
                key,
                label: label.to_owned(),
                doc: String::new(),
                kind: FilterKind::Predicate,
                field: None,
                ty: String::new(),
                pred: Some(pred),
                optional: false,
                many: false,
                icon: None,
            }),
            Err((at, why)) => {
                let msg = format!(
                    "the filter \"{label}\" is not a predicate the index can keep: {why}. A named filter of {} reads only its own fields, literals, the time it is asked at and the person it is asked for (`not done`, `due != .none`, `due <= today`, `assignee == invoker`)",
                    about(self.info)
                );
                self.err("E102", at, msg);
                None
            }
        }
    }

    fn sort(&mut self, field: &ast::Ident, order: &ast::Ident) -> Option<SortMeta> {
        let info = self.field(field, "`sort`")?.clone();
        let Some(word) = SortOrder::from_word(&order.name) else {
            self.err(
                "E103",
                order.span,
                format!(
                    "`{}` is not an order; write `newest`, `oldest`, `a_z` or `z_a`",
                    order.name
                ),
            );
            return None;
        };
        let held = match &info.ty {
            Ty::Option(inner) => (**inner).clone(),
            other => other.clone(),
        };
        let fits = match held {
            Ty::Date | Ty::Time | Ty::Int | Ty::Float => {
                matches!(word, SortOrder::Newest | SortOrder::Oldest)
            }
            Ty::Text | Ty::Identifier => matches!(word, SortOrder::AZ | SortOrder::ZA),
            _ => {
                let t = info.ty.display(&self.env.app);
                let msg = format!(
                    "`{}` of {} is {t}, which has no order: sort by a Date, a Time or a number (`newest`, `oldest`), or a Text (`a_z`, `z_a`)",
                    info.name,
                    about(self.info)
                );
                self.err("E103", field.span, msg);
                return None;
            }
        };
        if !fits {
            let words = if matches!(held, Ty::Text | Ty::Identifier) {
                "`a_z` or `z_a`"
            } else {
                "`newest` or `oldest`"
            };
            let t = held.display(&self.env.app);
            self.err(
                "E103",
                order.span,
                format!(
                    "`{}` is {t}: it sorts {words}, not `{}`",
                    info.name, order.name
                ),
            );
            return None;
        }
        Some(SortMeta {
            key: info.name.clone(),
            field: info.id,
            order: word,
        })
    }
}

/// The search of the type `info`: its `search` block's, checked (errors go to `diags`), or the
/// defaults when it has none.
pub fn resolve(
    info: &TypeInfo,
    block: Option<&SearchBlock>,
    env: &Env,
    diags: &mut Vec<Diagnostic>,
) -> SearchMeta {
    let Some(block) = block else {
        return defaults(info, env);
    };
    // A block that says only what the resource is, who it is with and how it is named keeps the
    // default filters and order: those lines are about the resource, not about how it is filtered.
    let filters_declared = block.entries.iter().any(|entry| {
        !matches!(
            entry.kind,
            SearchEntryKind::Kind { .. }
                | SearchEntryKind::People { .. }
                | SearchEntryKind::Identity { .. }
                | SearchEntryKind::Key { .. }
        )
    });
    let mut ctx = Ctx { info, env, diags };
    let mut out = if filters_declared {
        SearchMeta {
            declared: true,
            ..SearchMeta::default()
        }
    } else {
        defaults(info, env)
    };
    for entry in &block.entries {
        match &entry.kind {
            SearchEntryKind::Kind { kind } => {
                let Some(found) = SearchKind::ALL.into_iter().find(|k| k.word() == kind.name)
                else {
                    let words: Vec<&str> = SearchKind::ALL.iter().map(|k| k.word()).collect();
                    let msg = format!(
                        "`{}` is no kind search knows; it knows {}",
                        kind.name,
                        words.join(", ")
                    );
                    ctx.err("E104", kind.span, msg);
                    continue;
                };
                if out.kind.is_some() {
                    let msg = format!("{} says its `kind` once", about(info));
                    ctx.err("E104", entry.span, msg);
                    continue;
                }
                out.kind = Some(found);
            }
            SearchEntryKind::People { field } => {
                let Some(f) = ctx.field(field, "`people`") else {
                    continue;
                };
                let (id, ty) = (f.id.clone(), f.ty.clone());
                let names_people = match &ty {
                    Ty::Actor => true,
                    Ty::Option(inner) | Ty::Set(inner) | Ty::List(inner) => **inner == Ty::Actor,
                    _ => false,
                };
                if !names_people {
                    let msg = format!(
                        "`people {}`: the field is {}, not an Actor, a set or a list of them",
                        field.name,
                        ty.display(&env.app)
                    );
                    ctx.err("E104", field.span, msg);
                    continue;
                }
                if out.people.contains(&id) {
                    let msg = format!("`{}` is among the people already", field.name);
                    ctx.err("E104", field.span, msg);
                    continue;
                }
                out.people.push(id);
            }
            SearchEntryKind::Identity { field } => {
                let Some(f) = ctx.field(field, "`identity`") else {
                    continue;
                };
                let (id, ty) = (f.id.clone(), f.ty.clone());
                if ty != Ty::Int {
                    let msg = format!(
                        "`identity {}`: the field is {}, not an Int; a resource is named by an Int, as `#12`",
                        field.name,
                        ty.display(&env.app)
                    );
                    ctx.err("E104", field.span, msg);
                    continue;
                }
                let concealed = block.entries.iter().any(|entry| {
                    matches!(
                        &entry.kind,
                        SearchEntryKind::Conceal { field: kept } if kept.name == field.name
                    )
                });
                if concealed {
                    let msg = format!(
                        "`identity {}`: search never holds a concealed field, and a number a person types must be found",
                        field.name
                    );
                    ctx.err("E104", field.span, msg);
                    continue;
                }
                if out.identity.is_some() {
                    let msg = format!("{} says its `identity` once", about(info));
                    ctx.err("E104", entry.span, msg);
                    continue;
                }
                out.identity = Some(id);
            }
            SearchEntryKind::Key { field } => {
                let Some(f) = ctx.field(field, "`key`") else {
                    continue;
                };
                let (id, ty) = (f.id.clone(), f.ty.clone());
                if ty != Ty::Text {
                    let msg = format!(
                        "`key {}`: the field is {}, not a Text; a key is a Text a record is addressed by, as a contact's `uid`",
                        field.name,
                        ty.display(&env.app)
                    );
                    ctx.err("E104", field.span, msg);
                    continue;
                }
                let concealed = block.entries.iter().any(|entry| {
                    matches!(
                        &entry.kind,
                        SearchEntryKind::Conceal { field: kept } if kept.name == field.name
                    )
                });
                if concealed {
                    let msg = format!(
                        "`key {}`: search never holds a concealed field, so nothing could look a record up by it",
                        field.name
                    );
                    ctx.err("E104", field.span, msg);
                    continue;
                }
                if out.key.is_some() {
                    let msg = format!(
                        "{} says its `key` once; a record has one field it is addressed by",
                        about(info)
                    );
                    ctx.err("E104", entry.span, msg);
                    continue;
                }
                out.key = Some(id);
            }
            _ => {}
        }
    }
    if !filters_declared {
        return out;
    }
    let mut hidden_names: Vec<(String, String, Span)> = Vec::new();
    for entry in &block.entries {
        match &entry.kind {
            SearchEntryKind::Field { field, label, opts } => {
                let icon = ctx.options(opts);
                if let Some(mut filter) = ctx.field_filter(field, label.as_deref()) {
                    filter.icon = icon;
                    push_filter(&mut ctx, &mut out, filter, entry.span);
                }
            }
            SearchEntryKind::Named {
                label,
                label_span,
                expr,
                opts,
            } => {
                let icon = ctx.options(opts);
                if let Some(mut filter) = ctx.named_filter(label, *label_span, expr) {
                    filter.icon = icon;
                    push_filter(&mut ctx, &mut out, filter, entry.span);
                }
            }
            SearchEntryKind::Sort { field, order } => {
                if out.sort.is_some() {
                    ctx.err(
                        "E104",
                        entry.span,
                        format!(
                            "{} already has a `sort`; a type has one default order",
                            about(info)
                        ),
                    );
                    continue;
                }
                out.sort = ctx.sort(field, order);
            }
            SearchEntryKind::Kind { .. }
            | SearchEntryKind::People { .. }
            | SearchEntryKind::Identity { .. }
            | SearchEntryKind::Key { .. } => {}
            SearchEntryKind::Hide { field } => {
                if let Some(f) = ctx.field(field, "`hide`") {
                    let id = f.id.clone();
                    if out.hidden.contains(&id) {
                        ctx.err(
                            "E104",
                            field.span,
                            format!("`{}` is hidden already", field.name),
                        );
                    } else {
                        hidden_names.push((field.name.clone(), id.clone(), field.span));
                        out.hidden.push(id);
                    }
                }
            }
            SearchEntryKind::Conceal { field } => {
                if let Some(f) = ctx.field(field, "`conceal`") {
                    let id = f.id.clone();
                    if out.concealed.contains(&id) {
                        ctx.err(
                            "E104",
                            field.span,
                            format!("`{}` is concealed already", field.name),
                        );
                    } else {
                        // A field search never holds is no filter either, here or by default.
                        if !out.hidden.contains(&id) {
                            out.hidden.push(id.clone());
                            hidden_names.push((field.name.clone(), id.clone(), field.span));
                        }
                        out.concealed.push(id);
                    }
                }
            }
        }
    }
    // A filter on the field itself, not a named filter whose label reads like it: "Done" over
    // the status is no filter on a `done` flag kept beside it.
    for (name, id, span) in hidden_names {
        if out
            .filters
            .iter()
            .any(|f| f.field.as_deref() == Some(id.as_str()))
        {
            ctx.err(
                "E104",
                span,
                format!(
                    "`{name}` is a filter of {} and hidden from filters; keep one",
                    about(info)
                ),
            );
        }
    }
    // A field naming who a resource belongs to is a filter whether the block lists it or not:
    // `assignee:me` reads the same in every app that has one. `hide` keeps it out, as it keeps any
    // field.
    let person: Vec<FilterMeta> = info
        .fields
        .iter()
        .filter(|f| !out.hidden.contains(&f.id))
        .filter(|f| {
            !out.filters
                .iter()
                .any(|x| x.field.as_deref() == Some(f.id.as_str()))
        })
        .filter(|f| !out.filters.iter().any(|x| x.key == f.name))
        .filter_map(|f| {
            let (kind, optional, many) = filter_kind(&f.ty)?;
            if kind != FilterKind::Person {
                return None;
            }
            // A member field is read as a filter by its name, which cannot be search's own word
            // (`defaults` leaves such a field out too).
            if RESERVED_KEYS.contains(&f.name.as_str()) {
                return None;
            }
            Some(FilterMeta {
                key: f.name.clone(),
                label: sentence_case(&f.name),
                doc: f.doc.lines().next().unwrap_or_default().trim().to_owned(),
                kind,
                field: Some(f.id.clone()),
                ty: f.ty.meta_text(&env.app),
                pred: None,
                optional,
                many,
                icon: None,
            })
        })
        .collect();
    out.filters.extend(person);
    out
}

fn push_filter(ctx: &mut Ctx<'_>, out: &mut SearchMeta, filter: FilterMeta, span: Span) {
    if RESERVED_KEYS.contains(&filter.key.as_str()) {
        let msg = format!(
            "a filter named `{}` reads as search's own word (`is:`, `sort:`, `in:`, `text:`); label it otherwise",
            filter.key
        );
        ctx.err("E104", span, msg);
        return;
    }
    if out.filters.iter().any(|f| f.key == filter.key) {
        let msg = format!(
            "{} has a filter `{}` already; each filter is declared once",
            about(ctx.info),
            filter.key
        );
        ctx.err("E104", span, msg);
        return;
    }
    out.filters.push(filter);
}

#[must_use]
pub fn defaults(info: &TypeInfo, env: &Env) -> SearchMeta {
    let mut out = SearchMeta::default();
    for field in &info.fields {
        if RESERVED_KEYS.contains(&field.name.as_str()) {
            continue;
        }
        let Some((kind, optional, many)) = filter_kind(&field.ty) else {
            continue;
        };
        out.filters.push(FilterMeta {
            key: field.name.clone(),
            label: sentence_case(&field.name),
            doc: field
                .doc
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned(),
            kind,
            field: Some(field.id.clone()),
            ty: field.ty.meta_text(&env.app),
            pred: None,
            optional,
            many,
            icon: None,
        });
    }
    out.sort = info
        .fields
        .iter()
        .find(|f| matches!(&f.ty, Ty::Time) || matches!(&f.ty, Ty::Option(t) if **t == Ty::Time))
        .map(|f| SortMeta {
            key: f.name.clone(),
            field: f.id.clone(),
            order: SortOrder::Newest,
        });
    out
}

/// Give every type of `meta` that declares no search of its own the defaults ([`defaults`]): what
/// the records of an app that publishes a description rather than compiled code (an invocation of
/// the workspace) are filtered by, so a query of them is typed and answered as one of a
/// tilolang type is.
pub fn describe_defaults(meta: &mut crate::meta::PackageMeta) {
    let mut env = Env {
        app: meta.app.clone(),
        ..Env::default()
    };
    let alias = meta.app.rsplit('.').next().unwrap_or(&meta.app).to_owned();
    env.add_import(&alias, meta);
    for declared in &mut meta.types {
        if declared.search.declared || !declared.search.filters.is_empty() {
            continue;
        }
        if let Some(info) = env.types.iter().find(|info| info.id == declared.id) {
            declared.search = defaults(info, &env);
        }
    }
}

/// How the fields of the resource a predicate is over are written.
#[derive(Clone, Copy)]
enum Fields<'a> {
    Own,
    /// Through a lambda's parameter: `t -> not t.done`.
    Param(&'a str),
}

struct Lower<'a> {
    info: &'a TypeInfo,
    env: &'a Env,
    fields: Fields<'a>,
    /// The type of a name the asking code holds (a local, a parameter), which a lambda's predicate may
    /// compare a field with: `None` for none.
    outer: Option<&'a Outer<'a>>,
    /// The names it compares, in the order of their [`Operand::Arg`]s.
    captured: std::cell::RefCell<Vec<String>>,
    /// The functions of the package a lambda's predicate may call, read in place of the call.
    inline: Option<&'a Inline<'a>>,
    /// How many calls deep the predicate being lowered is read through: a function that calls
    /// itself is a loop the store cannot answer.
    depth: std::cell::Cell<u8>,
}

type Lowered<T> = Result<T, (Span, String)>;

type Outer<'a> = dyn Fn(&str) -> Option<Ty> + 'a;

/// A function of the package by its name, as a predicate reads a call to it: its parameters'
/// names and the one expression its body answers. `None` for a name that is no such function,
/// or one whose body is more than an expression.
pub type Inline<'a> = dyn Fn(&str) -> Option<(Vec<String>, Expr)> + 'a;

/// How many calls deep a predicate reads through the functions it calls.
const INLINE_DEPTH: u8 = 8;

/// `body` with each name of `params` standing for the expression `args` gives it: a function's
/// answer, as the call that hands it those arguments reads it. `None` where the body reads any
/// other name, which the caller may hold under the same name, or an expression a predicate never
/// reads (a lambda, a block, a string with words put in it), whose names it does not follow.
fn substituted(body: &Expr, params: &[(String, Expr)]) -> Option<Expr> {
    let each = |e: &Expr| substituted(e, params);
    let kind = match &body.kind {
        ExprKind::Ident(name) => {
            return params
                .iter()
                .find(|(param, _)| param == name)
                .map(|(_, arg)| arg.clone());
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Length(..)
        | ExprKind::Duration(..)
        | ExprKind::Calendar(_) => body.kind.clone(),
        ExprKind::Str(parts) if parts.iter().all(|part| matches!(part, StrPart::Lit(_))) => {
            body.kind.clone()
        }
        ExprKind::Variant { name, args } => ExprKind::Variant {
            name: name.clone(),
            args: match args {
                Some(args) => Some(substituted_args(args, params)?),
                None => None,
            },
        },
        ExprKind::Unary { op, operand } => ExprKind::Unary {
            op: *op,
            operand: Box::new(each(operand)?),
        },
        ExprKind::Binary { op, lhs, rhs } => ExprKind::Binary {
            op: *op,
            lhs: Box::new(each(lhs)?),
            rhs: Box::new(each(rhs)?),
        },
        ExprKind::Field { base, name } => ExprKind::Field {
            base: Box::new(each(base)?),
            name: name.clone(),
        },
        ExprKind::Call {
            callee,
            types,
            args,
        } => ExprKind::Call {
            // A function the body calls by its name is the package's, read again where the
            // predicate lowers the call; a method is called on what its base reads.
            callee: match &callee.kind {
                ExprKind::Ident(name) if !params.iter().any(|(param, _)| param == name) => {
                    callee.clone()
                }
                _ => Box::new(each(callee)?),
            },
            types: types.clone(),
            args: substituted_args(args, params)?,
        },
        _ => return None,
    };
    Some(Expr {
        kind,
        span: body.span,
    })
}

fn substituted_args(args: &[ast::Arg], params: &[(String, Expr)]) -> Option<Vec<ast::Arg>> {
    args.iter()
        .map(|arg| {
            Some(ast::Arg {
                name: arg.name.clone(),
                value: substituted(&arg.value, params)?,
            })
        })
        .collect()
}

/// `live when <expr>` of the type `info`: the predicate over its own fields the resource index keeps
/// to list its live instances, or `None` with the reason in `diags`. It reads as a named filter
/// does, but neither the clock nor the person asking: an instance is live or not for everyone, and
/// it changes only when the resource does.
pub fn live_pred(
    info: &TypeInfo,
    when: &Expr,
    env: &Env,
    diags: &mut Vec<Diagnostic>,
) -> Option<Pred<String>> {
    let lower = Lower {
        info,
        env,
        fields: Fields::Own,
        outer: None,
        captured: std::cell::RefCell::default(),
        inline: None,
        depth: std::cell::Cell::new(0),
    };
    let why = match lower.pred(when) {
        Ok(pred) if pred.reads_clock() => (
            when.span,
            "it reads the clock, and an instance stays live or not until the resource changes"
                .to_owned(),
        ),
        Ok(pred) if pred.reads_viewer() => (
            when.span,
            "it names the person asking, and an instance is live for everyone who can read it"
                .to_owned(),
        ),
        Ok(pred) => match unkept(&pred) {
            None => return Some(pred),
            Some(what) => (when.span, what.to_owned()),
        },
        Err(why) => why,
    };
    let msg = format!(
        "`live when` of {} is not a condition the resource index can keep: {}. It reads only the type's own fields and literals (`live when state == .playing`, `live when running`)",
        about(info),
        why.1
    );
    diags.push(Diagnostic::new("E107", why.0, msg));
    None
}

/// What of `pred` the index's filters cannot say, which a live condition then may not hold: a
/// field compared with another field or with a count, or a case of an enum ordered.
fn unkept(pred: &Pred<String>) -> Option<&'static str> {
    match pred {
        Pred::Const(_) | Pred::Has(..) | Pred::Like(..) | Pred::Text(..) | Pred::Present(_) => None,
        Pred::Not(inner) => unkept(inner),
        Pred::And(all) | Pred::Or(all) => all.iter().find_map(unkept),
        Pred::Cmp(op, Operand::Field(_), Operand::Lit(lit)) => (matches!(lit, Lit::Variant(_))
            && !matches!(op, CmpOp::Eq | CmpOp::Ne))
        .then_some("it orders the cases of an enum; compare a case with `==` or `!=`"),
        Pred::Cmp(_, Operand::Lit(_), Operand::Field(_)) => {
            Some("it names the value first; write the field first, as in `state == .playing`")
        }
        Pred::Cmp(..) => {
            Some("it compares a field with another field or a count; compare a field with a value")
        }
    }
}

/// `param -> body` as a predicate over the fields of `info`, when it is one the store can answer: it
/// reads only the item's fields and literals.
#[must_use]
pub fn lambda_pred(info: &TypeInfo, env: &Env, param: &str, body: &Expr) -> Option<Pred<String>> {
    Lower {
        info,
        env,
        fields: Fields::Param(param),
        outer: None,
        captured: std::cell::RefCell::default(),
        inline: None,
        depth: std::cell::Cell::new(0),
    }
    .pred(body)
    .ok()
}

/// As [`lambda_pred`], the predicate also comparing fields with names the asking code holds
/// (`c -> c.column == col`), each of the type `outer` gives: the predicate and the names, in the order
/// of its [`Operand::Arg`]s, whose values are bound when it is asked. A call to a function of the
/// package that `inline` reads (`x -> not closed(x.status)`) is read as the function's answer over
/// the arguments it is handed, so a condition written once as a function is answered by the store
/// wherever a lambda asks it.
#[must_use]
pub fn lambda_pred_with(
    info: &TypeInfo,
    env: &Env,
    param: &str,
    body: &Expr,
    outer: &dyn Fn(&str) -> Option<Ty>,
    inline: &Inline<'_>,
) -> Option<(Pred<String>, Vec<String>)> {
    let lower = Lower {
        info,
        env,
        fields: Fields::Param(param),
        outer: Some(outer),
        captured: std::cell::RefCell::default(),
        inline: Some(inline),
        depth: std::cell::Cell::new(0),
    };
    let pred = lower.pred(body).ok()?;
    Some((pred, lower.captured.into_inner()))
}

impl Lower<'_> {
    /// A call of the package's function `callee` with `args`, as the expression it answers over
    /// them: positional arguments in the order of its parameters, named ones by their names, each
    /// parameter given once.
    fn inlined(&self, callee: &Expr, args: &[ast::Arg]) -> Option<Expr> {
        let ExprKind::Ident(name) = &callee.kind else {
            return None;
        };
        if self.depth.get() >= INLINE_DEPTH {
            return None;
        }
        let (params, body) = (self.inline?)(name)?;
        let mut given: Vec<Option<Expr>> = vec![None; params.len()];
        let mut next = 0;
        for arg in args {
            let at = match &arg.name {
                Some(named) => params.iter().position(|param| *param == named.name)?,
                None => {
                    let at = next;
                    next += 1;
                    at
                }
            };
            let slot = given.get_mut(at)?;
            if slot.is_some() {
                return None;
            }
            *slot = Some(arg.value.clone());
        }
        let bound: Vec<(String, Expr)> = params
            .into_iter()
            .zip(given)
            .map(|(param, arg)| Some((param, arg?)))
            .collect::<Option<_>>()?;
        substituted(&body, &bound)
    }

    fn own_field(&self, e: &Expr) -> Option<&FieldInfo> {
        match (&e.kind, self.fields) {
            (ExprKind::Ident(name), Fields::Own) => self.info.field(name),
            (ExprKind::Field { base, name }, Fields::Param(param)) if matches!(&base.kind, ExprKind::Ident(p) if p == param) => {
                self.info.field(&name.name)
            }
            _ => None,
        }
    }

    fn not_own(&self, e: &Expr) -> (Span, String) {
        let text = crate::print::expr_source(e);
        let why = match (&e.kind, self.fields) {
            (ExprKind::Ident(name), Fields::Own) => format!(
                "`{name}` is not a field of `{}`; its fields: {}",
                self.info.key.name,
                self.info.field_names()
            ),
            (ExprKind::Field { base, .. }, Fields::Own) if self.own_field(base).is_some() => {
                format!("`{text}` reads another resource through a reference")
            }
            (ExprKind::Call { .. }, _) => format!(
                "`{text}` calls something; a filter reads fields, and of them only `len()`, `is_empty()` and a set's `contains(value)`"
            ),
            _ => format!("`{text}` is not a field or a literal"),
        };
        (e.span, why)
    }

    fn pred(&self, e: &Expr) -> Lowered<Pred<String>> {
        match &e.kind {
            ExprKind::Bool(b) => Ok(Pred::Const(*b)),
            ExprKind::Unary {
                op: UnOp::Not,
                operand,
            } => Ok(Pred::Not(Box::new(self.pred(operand)?))),
            ExprKind::Binary {
                op: op @ (BinOp::And | BinOp::Or),
                lhs,
                rhs,
            } => {
                let both = vec![self.pred(lhs)?, self.pred(rhs)?];
                Ok(if *op == BinOp::And {
                    Pred::And(both)
                } else {
                    Pred::Or(both)
                })
            }
            ExprKind::Binary { op, lhs, rhs } => self.comparison(*op, lhs, rhs, e.span),
            ExprKind::Call { callee, args, .. } if matches!(callee.kind, ExprKind::Ident(_)) => {
                let read = self.inlined(callee, args).ok_or_else(|| self.not_own(e))?;
                self.depth.set(self.depth.get().saturating_add(1));
                let pred = self.pred(&read);
                self.depth.set(self.depth.get().saturating_sub(1));
                pred
            }
            ExprKind::Call { callee, args, .. } => {
                let ExprKind::Field { base, name } = &callee.kind else {
                    return Err(self.not_own(e));
                };
                let Some(field) = self.own_field(base) else {
                    return Err(self.not_own(e));
                };
                match (name.name.as_str(), args.as_slice(), &field.ty) {
                    ("is_empty", [], Ty::Set(_) | Ty::Collection(_) | Ty::Text) => Ok(Pred::Cmp(
                        CmpOp::Eq,
                        Operand::Len(field.id.clone()),
                        Operand::Lit(Lit::Int(0)),
                    )),
                    // A set holding a value: the run of that value in the set's column.
                    ("contains", [arg], Ty::Set(item)) => {
                        let (lit, _) = self.literal(&arg.value, Some(item))?;
                        Ok(Pred::Has(field.id.clone(), lit))
                    }
                    _ => Err(self.not_own(e)),
                }
            }
            _ => match self.own_field(e) {
                Some(field) if field.ty == Ty::Bool => Ok(Pred::Cmp(
                    CmpOp::Eq,
                    Operand::Field(field.id.clone()),
                    Operand::Lit(Lit::Bool(true)),
                )),
                Some(field) => {
                    let t = field.ty.display(&self.env.app);
                    Err((
                        e.span,
                        format!("`{}` is {t}, not a Bool; compare it", field.name),
                    ))
                }
                None => Err(self.not_own(e)),
            },
        }
    }

    fn comparison(&self, op: BinOp, lhs: &Expr, rhs: &Expr, span: Span) -> Lowered<Pred<String>> {
        let cmp = match op {
            BinOp::Eq => CmpOp::Eq,
            BinOp::Ne => CmpOp::Ne,
            BinOp::Lt => CmpOp::Lt,
            BinOp::Le => CmpOp::Le,
            BinOp::Gt => CmpOp::Gt,
            BinOp::Ge => CmpOp::Ge,
            _ => {
                return Err((
                    span,
                    format!("`{}` is arithmetic, not a comparison", op.text()),
                ));
            }
        };
        // A literal that needs a type to read (`.open`, `.none`) takes the other side's.
        let lhs_first = !is_contextual(lhs) || is_contextual(rhs);
        let ((a, ta), (b, tb)) = if lhs_first {
            let left = self.operand(lhs, None)?;
            let right = self.operand(rhs, Some(&left.1))?;
            (left, right)
        } else {
            let right = self.operand(rhs, None)?;
            let left = self.operand(lhs, Some(&right.1))?;
            (left, right)
        };
        // `due == .none`, `due != .none`: whether an option holds a value.
        for (field, other) in [(&a, &b), (&b, &a)] {
            if let (Operand::Field(f), Operand::Lit(Lit::Absent)) = (field, other) {
                let present = Pred::Present(f.clone());
                return match cmp {
                    CmpOp::Eq => Ok(Pred::Not(Box::new(present))),
                    CmpOp::Ne => Ok(present),
                    _ => Err((
                        span,
                        "`.none` has no order; compare it with `==` or `!=`".into(),
                    )),
                };
            }
        }
        let (ha, hb) = (held(&ta), held(&tb));
        if !compatible(&ha, &hb) {
            let (x, y) = (ta.display(&self.env.app), tb.display(&self.env.app));
            return Err((span, format!("{x} and {y} do not compare")));
        }
        let ordered = !matches!(cmp, CmpOp::Eq | CmpOp::Ne);
        if ordered && !matches!(ha, Ty::Int | Ty::Float | Ty::Date | Ty::Time) {
            let x = ha.display(&self.env.app);
            return Err((
                span,
                format!(
                    "{x} has no order; `{}` compares numbers, dates and times",
                    op.text()
                ),
            ));
        }
        Ok(Pred::Cmp(cmp, a, b))
    }

    /// One side of a comparison: a field of the resource, how many one holds, or a literal.
    fn operand(&self, e: &Expr, want: Option<&Ty>) -> Lowered<(Operand<String>, Ty)> {
        if let Some(field) = self.own_field(e) {
            if matches!(
                field.ty,
                Ty::Set(_) | Ty::Map(_) | Ty::Collection(_) | Ty::List(_)
            ) {
                let t = field.ty.display(&self.env.app);
                return Err((
                    e.span,
                    format!(
                        "`{}` is {t}: ask `{}.is_empty()` or compare `{}.len()`",
                        field.name, field.name, field.name
                    ),
                ));
            }
            return Ok((Operand::Field(field.id.clone()), field.ty.clone()));
        }
        if let ExprKind::Call { callee, args, .. } = &e.kind
            && let ExprKind::Field { base, name } = &callee.kind
            && name.name == "len"
            && args.is_empty()
            && let Some(field) = self.own_field(base)
            && matches!(field.ty, Ty::Set(_) | Ty::Collection(_) | Ty::Text)
        {
            return Ok((Operand::Len(field.id.clone()), Ty::Int));
        }
        // `.some(v)`: an option holding a value compares as the value it holds, so `x.parent == .some(t)`
        // keeps the items whose parent is `t`, and the field's column answers it like `x.parent == t`.
        if let ExprKind::Variant { name, args } = &e.kind
            && name.name == "some"
            && let Some([arg]) = args.as_deref()
        {
            let inner = want.map(held);
            return self.operand(&arg.value, inner.as_ref());
        }
        // A value the asking code holds, compared as it is when the predicate is asked.
        if let (ExprKind::Ident(name), Fields::Param(param), Some(outer)) =
            (&e.kind, self.fields, self.outer)
            && name != param
            && let Some(ty) = outer(name)
            && matches!(
                held(&ty),
                Ty::Int
                    | Ty::Float
                    | Ty::Bool
                    | Ty::Text
                    | Ty::Date
                    | Ty::Time
                    | Ty::Identifier
                    | Ty::Record(_)
                    | Ty::Enum(_)
            )
        {
            let mut captured = self.captured.borrow_mut();
            let at = match captured.iter().position(|held| held == name) {
                Some(at) => at,
                None => {
                    captured.push(name.clone());
                    captured.len().saturating_sub(1)
                }
            };
            return Ok((Operand::Arg(u32::try_from(at).unwrap_or(u32::MAX)), ty));
        }
        if let Some(viewer) = self.viewer(e) {
            return Ok(viewer);
        }
        if let Some(clock) = self.clock(e) {
            return clock;
        }
        let (lit, ty) = self.literal(e, want)?;
        Ok((Operand::Lit(lit), ty))
    }

    /// `invoker`, in a named filter: the person the filter is asked for ([`Operand::Viewer`]). A
    /// lambda's predicate is answered where it is written, so there it stays the view's own value.
    fn viewer(&self, e: &Expr) -> Option<(Operand<String>, Ty)> {
        if !matches!(self.fields, Fields::Own) {
            return None;
        }
        matches!(&e.kind, ExprKind::Ident(word) if word == "invoker")
            .then_some((Operand::Viewer, Ty::Actor))
    }

    /// `today`, `now`, either plus or minus a duration (`today + 1d`), in a named filter: the time the
    /// filter is asked at ([`Operand::Clock`]). A lambda's predicate is answered where it is written, so
    /// there they stay a query's.
    fn clock(&self, e: &Expr) -> Option<Lowered<(Operand<String>, Ty)>> {
        if !matches!(self.fields, Fields::Own) {
            return None;
        }
        let anchor = |e: &Expr| -> Option<bool> {
            let word = match &e.kind {
                ExprKind::Ident(w) => w.as_str(),
                ExprKind::Call { callee, args, .. } if args.is_empty() => match &callee.kind {
                    ExprKind::Ident(w) => w.as_str(),
                    _ => return None,
                },
                _ => return None,
            };
            match word {
                "today" => Some(true),
                "now" => Some(false),
                _ => None,
            }
        };
        let (day, offset) = match &e.kind {
            ExprKind::Binary { op, lhs, rhs } if matches!(op, BinOp::Add | BinOp::Sub) => {
                let day = anchor(lhs)?;
                let ExprKind::Duration(n, unit) = &rhs.kind else {
                    return Some(Err((
                        rhs.span,
                        "a time a filter is asked at moves by a duration: `today + 1d`".into(),
                    )));
                };
                let Some(secs) = crate::duration::seconds(*n, unit) else {
                    return Some(Err((rhs.span, "the duration is too long".into())));
                };
                if day && secs.rem_euclid(crate::calendar::DAY) != 0 {
                    return Some(Err((
                        rhs.span,
                        "`today` moves by whole days or weeks (`today + 1d`); `now` by any duration"
                            .into(),
                    )));
                }
                (
                    day,
                    if matches!(op, BinOp::Sub) {
                        -secs
                    } else {
                        secs
                    },
                )
            }
            _ => (anchor(e)?, 0),
        };
        Some(Ok((
            Operand::Clock { day, offset },
            if day { Ty::Date } else { Ty::Time },
        )))
    }

    /// A literal, of the type `want` where it needs one to read (`.open`, `.none`).
    fn literal(&self, e: &Expr, want: Option<&Ty>) -> Lowered<(Lit, Ty)> {
        match &e.kind {
            ExprKind::Int(i) => Ok((Lit::Int(*i), Ty::Int)),
            ExprKind::Float(f) => Ok((Lit::Float(Float(*f)), Ty::Float)),
            ExprKind::Bool(b) => Ok((Lit::Bool(*b), Ty::Bool)),
            ExprKind::Unary {
                op: UnOp::Neg,
                operand,
            } => match &operand.kind {
                ExprKind::Int(i) => Ok((Lit::Int(i.checked_neg().unwrap_or(i64::MAX)), Ty::Int)),
                ExprKind::Float(f) => Ok((Lit::Float(Float(-*f)), Ty::Float)),
                _ => Err(self.not_own(e)),
            },
            ExprKind::Str(parts) => {
                let mut text = String::new();
                for part in parts {
                    match part {
                        StrPart::Lit(s) => text.push_str(s),
                        StrPart::Interp(_) => {
                            return Err((
                                e.span,
                                "interpolated text changes; a filter compares a literal".into(),
                            ));
                        }
                    }
                }
                Ok((Lit::Text(text), Ty::Text))
            }
            ExprKind::Call { callee, args, .. } => {
                if let ExprKind::Ident(kind) = &callee.kind
                    && matches!(kind.as_str(), "Date" | "Time")
                    && self.env.own_type(kind).is_none()
                {
                    let (ty, text) =
                        crate::resolve::date_value(kind, args).map_err(|why| (e.span, why))?;
                    let lit = if ty == Ty::Date {
                        Lit::Date(text)
                    } else {
                        Lit::Time(text)
                    };
                    return Ok((lit, ty));
                }
                if let Some(args) = crate::resolve::std_identifier_call(e) {
                    let text =
                        crate::resolve::std_identifier_value(args).map_err(|why| (e.span, why))?;
                    return Ok((Lit::Ident(text), Ty::Identifier));
                }
                if let ExprKind::Ident(name) = &callee.kind
                    && matches!(name.as_str(), "now" | "today")
                {
                    return Err((
                        e.span,
                        format!(
                            "`{name}()` changes with time, so the index cannot keep a filter on it; a query asks it (`query(T, due: today()..)`)"
                        ),
                    ));
                }
                Err(self.not_own(e))
            }
            ExprKind::Variant { name, args: None } => {
                let optional = want.is_none_or(|t| matches!(t, Ty::Option(_)));
                match (name.name.as_str(), want.map(held)) {
                    ("none", _) if optional => Ok((Lit::Absent, Ty::Option(Box::new(Ty::Error)))),
                    (_, Some(Ty::Enum(key))) => {
                        let info = self
                            .env
                            .enum_info(&key)
                            .ok_or_else(|| (e.span, "an unknown enum".to_owned()))?;
                        let variant = info.variant(&name.name).ok_or_else(|| {
                            (
                                name.span,
                                format!(
                                    "{} has no case `.{}`; its cases: {}",
                                    key.name,
                                    name.name,
                                    info.variant_names()
                                ),
                            )
                        })?;
                        if !variant.fields.is_empty() {
                            return Err((
                                name.span,
                                format!(
                                    "`.{}` carries a payload; a filter compares a case by itself",
                                    name.name
                                ),
                            ));
                        }
                        Ok((Lit::Variant(variant.id.clone()), Ty::Enum(key)))
                    }
                    _ => Err((
                        e.span,
                        format!("`.{}` needs a field of an enum to compare with", name.name),
                    )),
                }
            }
            _ => Err(self.not_own(e)),
        }
    }
}

/// Whether `e` is a literal that reads only against another type: `.open`, `.none`.
fn is_contextual(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Variant { .. })
}

/// The type a value of `ty` compares as: an option's inner type.
fn held(ty: &Ty) -> Ty {
    match ty {
        Ty::Option(inner) => (**inner).clone(),
        other => other.clone(),
    }
}

fn compatible(a: &Ty, b: &Ty) -> bool {
    // A time compares with a day by the day, an identifier with its text.
    match (a, b) {
        (Ty::Error, _)
        | (_, Ty::Error)
        | (Ty::Int | Ty::Float, Ty::Int | Ty::Float)
        | (Ty::Date | Ty::Time, Ty::Date | Ty::Time)
        | (Ty::Identifier | Ty::Text, Ty::Identifier)
        | (Ty::Identifier, Ty::Text) => true,
        (x, y) => x.same(y),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_label_is_a_key_in_snake_case() {
        assert_eq!(super::key_of_label("Has attachment"), "has_attachment");
        assert_eq!(super::key_of_label("  Due (soon)! "), "due_soon");
        assert_eq!(super::key_of_label("Open"), "open");
    }
}
