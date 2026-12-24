//! Calls of the toolkit's components, the package `ui`: `ui.ListRow(title: n.title) { ... }`. Each
//! call is checked against the component's description, which the toolkit generates from the
//! widget's Rust definition, and lowers to one node of kind `ui.<Name>`.

use std::collections::{HashMap, HashSet};

use super::{Checker, Ctx, Ex};
use crate::abi::Imp;
use crate::ast::{self, ExprKind, UiCall, UiKind, UiStmt};
use crate::diag::Span;
use crate::ir::{Ek, LocalId, Stmt};
use crate::prims;
use crate::toolkit::{self, Accepts, Description, Type};
use crate::types::Ty;

fn host(imp: Imp, args: Vec<Ex>) -> Stmt {
    Stmt::Eval(Ex::host(imp, args, Ty::Unit))
}

fn shown(d: &Description) -> String {
    format!("`{}{}`", toolkit::KIND_PREFIX, d.name)
}

fn doc_of(doc: &str) -> String {
    let line = tilo_ui_graph::component::first_line(doc);
    if line.is_empty() {
        String::new()
    } else {
        format!(" ({})", line.trim_end_matches('.'))
    }
}

fn arguments(d: &Description) -> String {
    listed(
        d.props
            .iter()
            .map(|p| p.name.clone())
            .chain(d.bindings.iter().map(|b| b.name.clone()))
            .chain(d.state.iter().map(|s| s.name.clone())),
    )
}

fn listed(names: impl Iterator<Item = String>) -> String {
    let names: Vec<String> = names.collect();
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

/// The components whose actions a view places itself, and the order the host puts them in;
/// everything else goes behind its own "More".
const PLACES: [&str; 4] = ["ListItem", "TreeViewNode", "BoardCard", "NavShell"];

const ACTIONS: &str = "actions";

/// The toolkit's component a UI call names, when it names one.
pub(super) fn component_of(c: &UiCall) -> Option<(&ast::Expr, &str)> {
    let callee = match &c.call.kind {
        ExprKind::Call { callee, .. } => callee,
        _ => &c.call,
    };
    match &callee.kind {
        ExprKind::Field { base, name } => Some((base, name.name.as_str())),
        _ => None,
    }
}

impl Checker<'_> {
    pub(super) fn described(&self, base: &ast::Expr, name: &str) -> Option<&'static Description> {
        if !self.names_import(base) {
            return None;
        }
        let path = super::expr::dotted(base)?.join(".");
        self.env.component(&path, name)
    }

    pub(super) fn names_toolkit(&self, base: &ast::Expr) -> bool {
        self.names_import(base)
            && super::expr::dotted(base)
                .and_then(|path| {
                    self.env
                        .find_import_for(self.st.ns.as_deref(), &path.join("."))
                })
                .is_some_and(|import| import.app == toolkit::UI_APP)
    }

    pub(super) fn unknown_component(
        &mut self,
        name: &str,
        args: &[ast::Arg],
        span: Span,
    ) -> LocalId {
        let known = self
            .env
            .toolkit
            .map(|t| t.names().join(", "))
            .unwrap_or_default();
        self.err(
            "E060",
            span,
            format!("the toolkit has no component `{name}`; its components: {known}"),
        );
        for a in args {
            let _ = self.expr(&a.value, None);
        }
        self.dead_node()
    }

    /// A primitive that is a component of the toolkit under a shorter name (`text` is `ui.Text`): its
    /// call is that component's call.
    pub(super) fn component_prim(
        &mut self,
        component: &str,
        c: &UiCall,
        args: &[ast::Arg],
    ) -> LocalId {
        match self.env.toolkit.and_then(|toolkit| toolkit.get(component)) {
            Some(d) => self.component(d, c, args),
            None => {
                self.err(
                    "E060",
                    c.call.span,
                    format!("the toolkit describes no component `{component}`"),
                );
                for a in args {
                    let _ = self.expr(&a.value, None);
                }
                self.dead_node()
            }
        }
    }

    pub(super) fn component(
        &mut self,
        d: &'static Description,
        c: &UiCall,
        args: &[ast::Arg],
    ) -> LocalId {
        let span = c.call.span;
        let key = self.node_key(c);
        let n = self.new_node(&toolkit::kind(&d.name), key);
        self.last_shortcut = None;
        let positional: Vec<&str> = d.positional().map(|p| p.name.as_str()).collect();
        let mut given: HashSet<String> = HashSet::new();
        let mut at = 0usize;
        // The actions a view places itself (`actions:`): read once the item they stand on is
        // lowered.
        let places = PLACES.iter().any(|kind| *kind == d.name);
        let mut placement: Option<&ast::Expr> = None;
        let mut bound: Option<Ty> = None;
        for a in args {
            if a.name.is_none() && self.is_flag(None, &a.value) {
                self.flag_arg(n, &a.value);
                continue;
            }
            let name = match &a.name {
                Some(id) => id.name.clone(),
                None => {
                    let Some(name) = positional.get(at) else {
                        self.err(
                            "E022",
                            a.value.span,
                            format!(
                                "{} takes {} positional argument(s): {}; name the others (`name: value`)",
                                shown(d),
                                positional.len(),
                                listed(positional.iter().map(|p| format!("`{p}`")))
                            ),
                        );
                        let _ = self.expr(&a.value, None);
                        continue;
                    };
                    at = at.saturating_add(1);
                    (*name).to_string()
                }
            };
            if !given.insert(name.clone()) {
                self.err(
                    "E012",
                    a.value.span,
                    format!("{} is given `{name}` twice", shown(d)),
                );
                continue;
            }
            if places && name == ACTIONS {
                placement = Some(&a.value);
                continue;
            }
            if let Some(ty) = self.component_arg(n, d, &name, &a.value, &given) {
                bound = Some(ty);
            }
        }
        if let Some(Ty::Enum(enum_key)) = &bound {
            self.enum_cases(n, d, c, enum_key);
        }
        // The `key:` this control just read, matched to the action its block's press runs once
        // that is lowered.
        let shortcut = if given.contains("key") {
            self.last_shortcut.take()
        } else {
            None
        };
        if let Some(value) = placement {
            self.placement_prop(n, d, value, args);
        }
        for p in d.props.iter().filter(|p| p.required) {
            if !given.contains(&p.name) {
                self.err(
                    "E022",
                    span,
                    format!(
                        "{} needs `{}`{}: {}",
                        shown(d),
                        p.name,
                        doc_of(&p.doc),
                        d.summary()
                    ),
                );
            }
        }
        // A control that can stand dimmed says why, in the `description` ui-core shows on it: a
        // person never meets a dimmed control that does not explain itself. A component with no
        // place for the reason is never dimmed.
        let dimmed = args.iter().any(|a| {
            a.name.as_ref().is_some_and(|id| id.name == "enabled")
                && !matches!(a.value.kind, ast::ExprKind::Bool(true))
        });
        // A control whose press applies one of the app's actions is dimmed by that action's
        // `require`, which says why: dimming it by hand would say it a second time, or not at all.
        let pressed = c.block.iter().flatten().find_map(|s| match &s.kind {
            UiKind::On { event, action, .. } if event.name == "press" => {
                self.declared_action_of(action).filter(|action| action.own)
            }
            _ => None,
        });
        // What the control's key answers: its press or its choose, whichever runs an action.
        let answered = c.block.iter().flatten().find_map(|s| match &s.kind {
            UiKind::On { event, action, .. } if event.name == "press" || event.name == "choose" => {
                Some(&**action)
            }
            _ => None,
        });
        if let (true, Some(action)) = (dimmed, &pressed) {
            self.err(
                "E063",
                span,
                format!(
                    "{} is dimmed by the `require` of `{}`, which says why; remove `enabled:` and keep the condition in that `require`",
                    shown(d),
                    action.name
                ),
            );
        } else if dimmed && !given.contains("description") {
            let fix = if d.prop("description").is_some() {
                "give `description:`, why it cannot be used while it is dimmed".to_owned()
            } else {
                format!(
                    "{} has no place to say why, so it is never dimmed",
                    shown(d)
                )
            };
            self.err(
                "E022",
                span,
                format!("{} dimmed by `enabled:` says why: {fix}", shown(d)),
            );
        }
        // A rich input's `@` drawer offers who can read what a mention names; the conversation's own
        // people it offers are the view's to give.
        if d.name == "RichInput" && !given.contains("people") {
            self.drawer_props(n, span);
        }
        if d.name == "TextInput" && self.labelled == 0 {
            self.field_is_named(d, args, span);
        }
        if d.name == "Segment" && self.tab_bars > 0 {
            self.tab_reports_nothing(c, &given, span);
        }
        if let Some(block) = &c.block {
            if d.name == "Labelled" {
                self.labelled = self.labelled.saturating_add(1);
            }
            if d.name == "ViewTabs" {
                self.tab_bars = self.tab_bars.saturating_add(1);
            }
            self.component_block(n, d, block, span);
            if d.name == "Labelled" {
                self.labelled = self.labelled.saturating_sub(1);
            }
            if d.name == "ViewTabs" {
                self.tab_bars = self.tab_bars.saturating_sub(1);
            }
        }
        // The key this control declares is no conflict when its press runs the very action that
        // answers it, as a menu row for an action shows the action's own key.
        if let Some((key, at)) = shortcut {
            self.key_presses(&key, at, answered);
        }
        n
    }

    /// A tab has one way to be chosen (E155): the tabs' `on change(i)` reports the one a person
    /// picks, and their `selected:` says which shows. A tab's own `on press` or `chosen:` would be
    /// a second way, and one the tabs never run: the tab would light without its page.
    fn tab_reports_nothing(&mut self, c: &UiCall, given: &HashSet<String>, span: Span) {
        let pressed = c
            .block
            .iter()
            .flatten()
            .any(|s| matches!(&s.kind, UiKind::On { event, .. } if event.name == "press"));
        if pressed || given.contains("chosen") {
            self.err(
                "E155",
                span,
                "a tab of `ui.ViewTabs` takes no `on press` or `chosen:`: the tabs' `on change(i)` reports the tab picked, and their `selected:` says which shows".to_owned(),
            );
        }
    }

    /// A text field nobody can name is a field a screen reader and an agent cannot reach (E152):
    /// it must stand under a caption (`ui.Labelled`), bind a record's field (whose word names it),
    /// show `text:` it only reads, or say what to type (`placeholder:`). A field bound to view
    /// state alone, with none of those, has no name at all.
    fn field_is_named(&mut self, d: &Description, args: &[ast::Arg], span: Span) {
        let named = args.iter().any(|a| {
            match a.name.as_ref().map(|id| id.name.as_str()) {
                // A record's field names the control that edits it.
                Some("bind") => self.bound_place(&a.value).is_some(),
                // Words the view wrote: what to type, or text the field only reads.
                Some("placeholder" | "text") => true,
                // A document's title edits the words it shows, and the type's field names it.
                Some("title") => matches!(a.value.kind, ast::ExprKind::Bool(true)),
                _ => false,
            }
        });
        if !named {
            self.err(
                "E152",
                span,
                format!(
                    "{} is a field nobody can name: a screen reader and an agent cannot reach it. \
                     Name it with a caption — `ui.Labelled(\"Header name\") {{ {}(...) }}` — bind it \
                     to a record's field, which names it, or say what to type (`placeholder:`)",
                    shown(d),
                    crate::toolkit::kind(&d.name)
                ),
            );
        }
    }

    /// The cases a field bound to the enum `enum_key` offers: the enum's own, each as the enum
    /// declares it (its words, glyph and tone, and the id the field holds and an edit writes
    /// back). Cases the view lists itself would be a second, drifting copy of the enum, named by
    /// words the field never holds, so they are refused.
    fn enum_cases(
        &mut self,
        n: LocalId,
        d: &'static Description,
        c: &UiCall,
        enum_key: &crate::types::TypeKey,
    ) {
        const OPTION: &str = "EnumOption";
        let offers_cases = d.parts.iter().any(|part| match &part.accepts {
            Accepts::Component(name) => name == OPTION,
            Accepts::OneOf(names) => names.iter().any(|name| name == OPTION),
            Accepts::View => false,
        });
        if !offers_cases {
            return;
        }
        let listed = c.block.iter().flatten().find(|stmt| {
            matches!(&stmt.kind, UiKind::Call(call)
                if component_of(call).is_some_and(|(_, name)| name == OPTION))
        });
        if let Some(listed) = listed {
            self.err(
                "E063",
                listed.span,
                format!(
                    "{} bound to a case of `{}` offers the cases the enum declares, in its words, \
                     glyphs and tones; drop the `ui.{OPTION}`s and say each case's words in the enum",
                    shown(d),
                    enum_key.name
                ),
            );
            return;
        }
        let info = self.env.enum_info(enum_key).cloned();
        if let Some(info) = info.filter(|info| info.variants.iter().all(|v| v.fields.is_empty())) {
            let key = self.node_key(c);
            self.enum_options(&Ex::local(n, Ty::View), &key, &info);
        }
    }

    /// `actions:` on a node that places actions: the view names, in order, the actions it puts on
    /// what it shows. A name the app does not declare, or one that does not apply, is reported here,
    /// where the type is known.
    fn placement_prop(
        &mut self,
        n: LocalId,
        d: &Description,
        value: &ast::Expr,
        args: &[ast::Arg],
    ) {
        let item = self.placed_item(d, args);
        let items = match &value.kind {
            ExprKind::List(items) => items.as_slice(),
            _ => {
                self.err(
                    "E137",
                    value.span,
                    format!(
                        "{} places the actions it names, in order: `{ACTIONS}: [name, ...]`",
                        shown(d)
                    ),
                );
                return;
            }
        };
        let mut entries = Vec::new();
        for at in items {
            if let Some(entry) = self.placed_entry(at, item.as_ref()) {
                entries.push(entry);
            }
        }
        let list = self.placed_list(entries);
        let node = Ex::local(n, Ty::View);
        self.prop(node, ACTIONS, list, value.span);
    }

    /// What a node that places actions shows: the item of a row, a card or a tree node, or the
    /// resource the view is of.
    fn placed_item(&self, d: &Description, args: &[ast::Arg]) -> Option<Ty> {
        if d.name == "NavShell" {
            return self.st.target.as_ref().map(|(_, ty)| ty.clone());
        }
        let value = args
            .iter()
            .find(|a| a.name.as_ref().is_some_and(|id| id.name == "item"))
            .or_else(|| {
                args.iter()
                    .find(|a| a.name.is_none() && !self.is_flag(None, &a.value))
            })?
            .value
            .clone();
        match &value.kind {
            ExprKind::Ident(name) => self.lookup(name).map(|(_, ty)| ty),
            _ => None,
        }
    }

    /// One action a view places: the name it writes, with what it says of the action (`group: "Due"`,
    /// `primary: true`).
    fn placed_entry(
        &mut self,
        at: &ast::Expr,
        item: Option<&Ty>,
    ) -> Option<(String, Option<String>, bool)> {
        let (name, given) = match &at.kind {
            ExprKind::Ident(name) => (name, &[][..]),
            ExprKind::Call { callee, args, .. } => match &callee.kind {
                ExprKind::Ident(name) if args.iter().all(|a| a.name.is_some()) => {
                    (name, args.as_slice())
                }
                _ => {
                    self.err(
                        "E137",
                        at.span,
                        "an action a view places is named: `check`, or `schedule (group: \"Due\", \
                         primary: true)`",
                    );
                    return None;
                }
            },
            _ => {
                self.err(
                    "E137",
                    at.span,
                    "an action a view places is named: `check`, or `schedule (group: \"Due\", \
                     primary: true)`",
                );
                return None;
            }
        };
        let named = self
            .own_callable(name)
            .filter(|c| matches!(c.kind, crate::resolve::CKind::Action))
            .map(|c| (c.id.clone(), c.params.clone()));
        let Some((id, params)) = named else {
            self.err(
                "E137",
                at.span,
                format!(
                    "`{}` is not one of the app's actions{}; what it places: {}",
                    name,
                    self.near_action(name, item),
                    self.placing(item)
                ),
            );
            return None;
        };
        if let Some(item) = item
            && let Ty::Record(key) = item
            && !params
                .iter()
                .take(2)
                .any(|p| matches!(&p.ty, Ty::Record(held) if held == key))
        {
            self.err(
                "E138",
                at.span,
                format!(
                    "`{}` does not apply to a {}; what it places: {}",
                    name,
                    self.show(item),
                    self.placing(Some(item))
                ),
            );
            return None;
        }
        let mut group: Option<String> = None;
        let mut primary = false;
        for a in given {
            let Some(named) = &a.name else { continue };
            match named.name.as_str() {
                "group" => match &a.value.kind {
                    ExprKind::Str(parts) => match parts.as_slice() {
                        [ast::StrPart::Lit(text)] => group = Some(text.clone()),
                        _ => {
                            self.err("E137", a.value.span, "`group:` is text: `group: \"Due\"`");
                        }
                    },
                    _ => {
                        self.err("E137", a.value.span, "`group:` names the run of commands this one stands in, as text: `group: \"Due\"`");
                    }
                },
                "primary" => match &a.value.kind {
                    ExprKind::Bool(flag) => primary = *flag,
                    _ => {
                        self.err(
                            "E137",
                            a.value.span,
                            "`primary:` says whether it is the primary one: `primary: true`",
                        );
                    }
                },
                other => {
                    let lone = format!(
                        "an action a view places takes `group:` and `primary:`; `{other}` is neither"
                    );
                    self.err("E137", a.value.span, lone);
                }
            }
        }
        Some((id, group, primary))
    }

    fn placing(&self, item: Option<&Ty>) -> String {
        listed(self.applicable(item).map(|c| c.name.clone()))
    }

    /// The app's actions that apply to what `item` holds, in the order the app declares them.
    fn applicable<'a>(
        &'a self,
        item: Option<&'a Ty>,
    ) -> impl Iterator<Item = &'a crate::resolve::Callable> {
        self.env.callables.iter().filter(move |c| {
            c.app == self.env.app
                && matches!(c.kind, crate::resolve::CKind::Action)
                && !c.hidden()
                && item.is_none_or(|item| match item {
                    Ty::Record(key) => c
                        .params
                        .iter()
                        .take(2)
                        .any(|p| matches!(&p.ty, Ty::Record(held) if held == key)),
                    _ => true,
                })
        })
    }

    fn near_action(&self, name: &str, item: Option<&Ty>) -> String {
        crate::diag::suggestion(name, self.applicable(item).map(|c| c.name.as_str()))
    }

    /// The placement as the node holds it: each action's id, its group and whether the view makes it
    /// primary.
    fn placed_list(&mut self, entries: Vec<(String, Option<String>, bool)>) -> Ex {
        let opt = Ty::Option(Box::new(Ty::Text));
        let entry = Ty::Tuple(vec![Ty::Text, opt.clone(), Ty::Bool]);
        let list = Ty::List(Box::new(entry.clone()));
        let held = self.fresh(list.clone());
        let mut stmts = vec![Stmt::Set(
            held,
            Ex::host(Imp::ListNew, Vec::new(), list.clone()),
        )];
        for (id, group, primary) in entries {
            let one = self.fresh(entry.clone());
            stmts.push(Stmt::Set(
                one,
                Ex::host(
                    Imp::TupleNew,
                    vec![Ex::new(crate::ir::Ek::I32(3), Ty::Bool)],
                    entry.clone(),
                ),
            ));
            let group = match group {
                Some(group) => Ex::host(Imp::SomeH, vec![Ex::str(&group)], opt.clone()),
                None => Ex::host(Imp::NoneV, Vec::new(), opt.clone()),
            };
            for (field, value) in [
                Ex::str(&id),
                group,
                Ex::new(crate::ir::Ek::Bool(primary), Ty::Bool),
            ]
            .into_iter()
            .enumerate()
            {
                let (imp, c) =
                    super::store_op(&value.ty, Imp::TupleSetI, Imp::TupleSetF, Imp::TupleSetH);
                stmts.push(host(
                    imp,
                    vec![
                        Ex::local(one, entry.clone()),
                        Ex::new(
                            crate::ir::Ek::I32(i32::try_from(field).unwrap_or(0)),
                            Ty::Bool,
                        ),
                        super::conv(c, value, Ty::Int),
                    ],
                ));
            }
            stmts.push(host(
                Imp::ListPushH,
                vec![Ex::local(held, list.clone()), Ex::local(one, entry.clone())],
            ));
        }
        Ex::new(
            crate::ir::Ek::Seq(stmts, Box::new(Ex::local(held, list.clone()))),
            list,
        )
    }

    /// One argument of a component call: a prop, a value the control shows, a piece of state, or a
    /// sizing argument. The place a control edits is the `bind:` of the call: its type is returned
    /// when that is the argument given.
    fn component_arg(
        &mut self,
        n: LocalId,
        d: &'static Description,
        name: &str,
        value: &ast::Expr,
        given: &HashSet<String>,
    ) -> Option<Ty> {
        if let Some(msg) = super::ui::removed_arg(&d.name, name) {
            self.err("E096", value.span, msg);
            return None;
        }
        // `bind:` names the component's bindable value whatever it is called: its type and its merge
        // are the description's.
        if name == "bind" && d.binding(name).is_none() {
            if d.bindings.is_empty() {
                self.err(
                    "E063",
                    value.span,
                    format!(
                        "{} binds nothing; `bind:` names a component's bindable value",
                        shown(d)
                    ),
                );
            } else {
                return self.binding_prop(n, d, value, given);
            }
            return None;
        }
        if d.name == "Scroll" && name == "asks" {
            let why = "the window counts each place it is asked for; `keep:` names the section";
            self.err(
                "E063",
                value.span,
                format!("{} takes no `asks:`: {why}", shown(d)),
            );
            let _ = self.expr(value, None);
            return None;
        }
        if let Some(p) = d.prop(name) {
            // `key:` on a control: a shortcut written as text is checked as an action's is; one
            // computed where the view runs is typed as the prop below. A `key` that names the
            // element itself (a navigation place's) is its identity, never a shortcut.
            if name == "key"
                && p.data
                && !p.identity
                && matches!(&p.ty, Type::Text | Type::Option(_))
                && self.shortcut_prop(n, name, value)
            {
                return None;
            }
            // The literals a prop of words shows are the view's messages.
            if !p.data && self.st.ctx == Ctx::View && shows_words(&p.ty) {
                self.mark_shown(value);
            }
            self.typed_prop(n, d, name, &p.ty, &p.doc, value, p.identity);
        } else if let Some(b) = d.binding(name) {
            // A value the view does not hold is given, not bound: the control shows it, and a change
            // goes to the view's `on change(v)`. A place is never an argument: a control edits it
            // through `bind:`.
            if d.event("change").is_some() && !self.is_place(value) {
                self.typed_prop(n, d, name, &b.ty, &b.doc, value, false);
            } else {
                self.err(
                    "E063",
                    value.span,
                    format!(
                        "{} has no argument `{name}`: a control edits the place it binds, so \
                         write `bind: {}`",
                        shown(d),
                        crate::print::expr_source(value)
                    ),
                );
                let _ = self.expr(value, None);
            }
        } else if let Some(s) = d.state(name) {
            self.typed_prop(n, d, name, &s.ty, &s.doc, value, false);
        } else if prims::NODE_ARGS.contains(&name) {
            self.apply_arg(n, "", name, value);
        } else {
            let event = d.event(name).map(|_| {
                format!("; `{name}` is an event, written in the block: `on {name}: action(...)`")
            });
            let part = d.part(name).map(|_| {
                format!("; `{name}` is a part, written in the block: `{name}: {{ ... }}`")
            });
            self.err(
                "E063",
                value.span,
                format!(
                    "{} has no argument `{name}`; its arguments: {}{}",
                    shown(d),
                    arguments(d),
                    event.or(part).unwrap_or_default()
                ),
            );
            let _ = self.expr(value, None);
        }
        None
    }

    /// `bind:` bound to what `value` names, checked against the binding's types; the node carries the
    /// name of the one the bound place fits. The bound place's type, when it fits one.
    pub(super) fn binding_prop(
        &mut self,
        n: LocalId,
        d: &'static Description,
        value: &ast::Expr,
        given: &HashSet<String>,
    ) -> Option<Ty> {
        let bindings = &d.bindings;
        let node = Ex::local(n, Ty::View);
        let want: Vec<Ty> = bindings.iter().flat_map(|b| binding_types(&b.ty)).collect();
        let enum_case = bindings.iter().any(|b| b.ty == Type::Enum);
        // A control that declares `title` draws the resource's title when it edits it; one that shows
        // a placeholder takes it from the type when the call gives none.
        let titled = d.prop("title").is_some_and(|title| title.ty == Type::Bool);
        let placeholder = !given.contains("placeholder")
            && d.prop("placeholder").is_some_and(|p| {
                p.ty == Type::Text || matches!(&p.ty, Type::Option(inner) if **inner == Type::Text)
            });
        let ty = self.bind_typed(&node, value, &want, enum_case, titled, placeholder)?;
        let b = bindings.iter().find(|b| binds(&b.ty, &ty))?;
        self.emit(host(
            Imp::UiPropH,
            vec![node, Ex::str("bind"), Ex::str(&b.name)],
        ));
        // What the component contributes to the record field it is bound to: a document editor's
        // find and replace, published on every record that shows one.
        if !d.actions.is_empty()
            && let Some((ty, field)) = self.bound_place(value)
        {
            self.contributed.push(crate::ir::Contributed {
                view: self.st.view_id.clone(),
                ty,
                field,
                component: d.name.clone(),
                actions: d.actions.clone(),
            });
        }
        Some(ty)
    }

    /// The declared type and the field `value` names, when it binds a record's field: what a
    /// component's contributed actions are published on.
    fn bound_place(&self, value: &ast::Expr) -> Option<(String, String)> {
        let ExprKind::Field { base, name } = &value.kind else {
            return None;
        };
        let Ty::Record(key) = self.place_type(base)? else {
            return None;
        };
        let field = self.env.type_info(&key)?.field(&name.name)?;
        Some((key.name.clone(), field.id.clone()))
    }

    /// What the place `e` holds, read from the locals and the types they name, without running it.
    fn place_type(&self, e: &ast::Expr) -> Option<Ty> {
        match &e.kind {
            ExprKind::Ident(name) => self.lookup(name).map(|(_, ty)| ty),
            ExprKind::Field { base, name } => {
                let Ty::Record(key) = self.place_type(base)? else {
                    return None;
                };
                Some(self.env.type_info(&key)?.field(&name.name)?.ty.clone())
            }
            _ => None,
        }
    }

    /// Whether `value` names somewhere a control can be bound to: a field, or a piece of the view's
    /// state.
    fn is_place(&self, value: &ast::Expr) -> bool {
        match &value.kind {
            ExprKind::Ident(name) => self.state_named(name).is_some(),
            ExprKind::Field { .. } => true,
            _ => false,
        }
    }

    fn typed_prop(
        &mut self,
        n: LocalId,
        d: &Description,
        name: &str,
        ty: &Type,
        doc: &str,
        value: &ast::Expr,
        identity: bool,
    ) {
        let node = Ex::local(n, Ty::View);
        // A filter names the item it is: the host compares the prop's text with its siblings' keys.
        let keyed =
            matches!(ty, Type::Text) || matches!(ty, Type::Option(inner) if **inner == Type::Text);
        if identity
            && keyed
            && let Some(filter) = self.filter_shaped(value)
        {
            let text = Self::filter_query(filter);
            self.prop(node, name, text, value.span);
            return;
        }
        let mismatch = |this: &mut Self, found: &Ty| {
            let t = this.show(found);
            this.err(
                "E020",
                value.span,
                format!(
                    "{}'s `{name}` is {}{}; found {t}",
                    shown(d),
                    ty.show(),
                    doc_of(doc)
                ),
            );
        };
        match ty {
            Type::Icon => self.icon_value(n, name, value),
            Type::Picture => self.picture_value(n, name, value),
            Type::Choice {
                cases,
                name: choice,
            } => {
                self.case_value(n, name, value, cases, choice);
            }
            Type::Option(inner)
                if matches!(**inner, Type::Icon | Type::Choice { .. } | Type::Picture) =>
            {
                self.typed_prop(n, d, name, inner, doc, value, identity);
            }
            Type::Option(inner) if **inner == Type::Action => {
                self.action_prop(n, name, value, &mismatch);
            }
            Type::Option(inner) => {
                let held = lang_type(inner);
                let want = (!held.is_error()).then(|| Ty::Option(Box::new(held)));
                let v = self.expr(value, want.as_ref());
                match &v.ty {
                    Ty::Error => {}
                    Ty::Option(held) if fits(inner, held) => {
                        let held = (**held).clone();
                        self.set_when_some(&node, name, v, &held, value.span);
                    }
                    found if fits(inner, found) => self.prop(node, name, v, value.span),
                    found => {
                        let found = found.clone();
                        mismatch(self, &found);
                    }
                }
            }
            Type::Float => {
                let v = self.expr(value, None);
                match &v.ty {
                    Ty::Float | Ty::Error => self.prop(node, name, v, value.span),
                    Ty::Int => {
                        let v = Ex::new(
                            crate::ir::Ek::Conv(crate::ir::Conv::IntToFloat, Box::new(v)),
                            Ty::Float,
                        );
                        self.prop(node, name, v, value.span);
                    }
                    found => {
                        let found = found.clone();
                        mismatch(self, &found);
                    }
                }
            }
            Type::List(_) | Type::Set(_) | Type::Map { .. } => {
                let want = names_cases(ty).then(|| lang_type(ty));
                let v = self.expr(value, want.as_ref());
                if v.ty.is_error() {
                    return;
                }
                // A list of records the view names is handed the collection itself; every other list is
                // a value of its own.
                if let Ty::Collection(item) = &v.ty
                    && let Type::List(listed) | Type::Set(listed) = ty
                    && fits(listed, item)
                {
                    let item = (**item).clone();
                    let list = self.list_from(v, item);
                    self.arg_prop(node, name, list);
                    return;
                }
                if matches!(v.ty, Ty::Collection(_)) {
                    let t = self.show(&v.ty);
                    self.err(
                        "E020",
                        value.span,
                        format!(
                            "{}'s `{name}` is {}; found {t}, a collection, which a component's prop does not take: hand it to a view's `Collection<T>` parameter, which gets it live, or loop over it in a part",
                            shown(d),
                            ty.show()
                        ),
                    );
                } else if !fits(ty, &v.ty) {
                    mismatch(self, &v.ty);
                } else if offers_actions(ty) {
                    self.emit(host(Imp::UiActions, vec![node, Ex::str(name), v]));
                } else {
                    self.arg_prop(node, name, v);
                }
            }
            Type::Action => self.action_prop(n, name, value, &mismatch),
            _ => {
                let v = self.expr(value, Some(&lang_type(ty)));
                if v.ty.is_error() {
                    return;
                }
                if fits(ty, &v.ty) {
                    if name == "title" && d.prop("edits").is_some() {
                        self.title_edits(&node, &v, value.span);
                    }
                    self.prop(node, name, v, value.span);
                } else {
                    mismatch(self, &v.ty);
                }
            }
        }
    }

    /// The collection `v`'s items as one list, built item by item so a collection is never copied
    /// where it stands.
    fn list_from(&mut self, v: Ex, item: Ty) -> Ex {
        let ty = Ty::List(Box::new(item.clone()));
        let out = self.fresh(ty.clone());
        let mut run = self.new_for(v, &item);
        run.body.push(Stmt::Eval(Ex::host(
            Imp::ListPushH,
            vec![Ex::local(out, ty.clone()), Ex::local(run.item_local, item)],
            Ty::Unit,
        )));
        Ex::new(
            Ek::Seq(
                vec![
                    Stmt::Set(out, Ex::host(Imp::ListNew, Vec::new(), ty.clone())),
                    Stmt::ForList(Box::new(run)),
                ],
                Box::new(Ex::local(out, ty.clone())),
            ),
            ty,
        )
    }

    /// The value of an identity prop, when it is a filter (`selected: place`). A value that is not one
    /// takes the prop's own path, unchanged.
    fn filter_shaped(&mut self, value: &ast::Expr) -> Option<Ex> {
        let named = |this: &Self, base: &ast::Expr, name: &ast::Ident| {
            let Some(Ty::Record(key)) = this.type_named(base) else {
                return false;
            };
            this.env
                .type_info(&key)
                .is_some_and(|info| info.search.filter(&name.name).is_some())
        };
        let filters = match &value.kind {
            ExprKind::Field { base, name } => named(self, base, name),
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Field { base, name } => named(self, base, name),
                _ => false,
            },
            ExprKind::Ident(name) => self
                .lookup(name)
                .and_then(|(local, _)| self.st.locals.get(local as usize))
                .is_some_and(|ty| matches!(ty, Ty::Filter(_))),
            _ => false,
        };
        filters.then(|| self.expr(value, None))
    }

    /// A prop that is one action offered to the person (`ui.NavSection(add: g.add)`): the node's event
    /// `name` runs it.
    fn action_prop(
        &mut self,
        node: LocalId,
        name: &str,
        value: &ast::Expr,
        mismatch: &impl Fn(&mut Self, &Ty),
    ) {
        fn offered(ty: &Ty) -> bool {
            match ty {
                Ty::Action => true,
                Ty::Option(inner) => offered(inner),
                Ty::Record(key) => key.app == crate::host::HOST_APP && key.name == "Action",
                _ => false,
            }
        }
        let v = self.expr(value, None);
        if v.ty.is_error() {
            return;
        }
        if !offered(&v.ty) {
            mismatch(self, &v.ty);
            return;
        }
        let n = Ex::local(node, Ty::View);
        self.emit(host(Imp::UiAction, vec![n, Ex::str(name), v]));
    }

    /// `image: "tilo-blob://<hash>"`: a picture by where its bytes are.
    fn picture_value(&mut self, n: LocalId, prop: &str, e: &ast::Expr) {
        let v = self.expr_as(e, &Ty::Text);
        if v.ty.is_error() {
            return;
        }
        self.emit(host(
            Imp::UiPropPic,
            vec![Ex::local(n, Ty::View), Ex::str(prop), v],
        ));
    }

    /// Set the prop `name` to what the Option `v` holds, and leave it unset while it holds nothing.
    pub(super) fn set_when_some(&mut self, node: &Ex, name: &str, v: Ex, held: &Ty, span: Span) {
        let ty = v.ty.clone();
        let tmp = self.fresh(ty.clone());
        self.emit(Stmt::Set(tmp, v));
        let opt = Ex::local(tmp, ty);
        let test = Ex::host(Imp::IsSome, vec![opt.clone()], Ty::Bool);
        self.push_sink();
        let inner = Self::unwrap_opt(opt, held);
        self.prop(node.clone(), name, inner, span);
        let then = self.pop_sink();
        self.emit(Stmt::If(test, then, Vec::new()));
    }

    /// `role: .title` or `role: if c { .title } else { .body }`: one of `cases`, held by the prop as
    /// its name.
    pub(super) fn case_value(
        &mut self,
        n: LocalId,
        prop: &str,
        e: &ast::Expr,
        cases: &[String],
        choice: &str,
    ) {
        let all = || {
            cases
                .iter()
                .map(|c| format!(".{c}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match &e.kind {
            ExprKind::Variant { name, args: None } => {
                if cases.contains(&name.name) {
                    self.emit(host(
                        Imp::UiPropH,
                        vec![Ex::local(n, Ty::View), Ex::str(prop), Ex::str(&name.name)],
                    ));
                } else {
                    self.err(
                        "E065",
                        name.span,
                        format!(
                            "{choice} has no case `.{}`; it is one of {}",
                            name.name,
                            all()
                        ),
                    );
                }
            }
            ExprKind::If { cond, then, els } => {
                let c = self.expr_as(cond, &Ty::Bool);
                self.push_sink();
                if let [
                    ast::Stmt {
                        kind: ast::StmtKind::Expr(x),
                        ..
                    },
                ] = then.stmts.as_slice()
                {
                    self.case_value(n, prop, x, cases, choice);
                }
                let t = self.pop_sink();
                self.push_sink();
                if let Some(els) = els {
                    self.case_value(n, prop, els, cases, choice);
                }
                let f = self.pop_sink();
                self.emit(Stmt::If(c, t, f));
            }
            ExprKind::Block(b) => {
                if let [
                    ast::Stmt {
                        kind: ast::StmtKind::Expr(x),
                        ..
                    },
                ] = b.stmts.as_slice()
                {
                    self.case_value(n, prop, x, cases, choice);
                }
            }
            _ => {
                let given = self.expr(e, None);
                if choice == "Tone"
                    && matches!(e.kind, ExprKind::Ident(_) | ExprKind::Field { .. })
                    && self.enum_tone(&Ex::local(n, Ty::View), prop, given, e.span)
                {
                    return;
                }
                self.err(
                    "E065",
                    e.span,
                    format!(
                        "`{prop}:` is one of {}; write it with a dot, such as `{prop}: .{}`",
                        all(),
                        cases.first().map_or("", String::as_str)
                    ),
                );
            }
        }
    }

    /// The block of a component call: its named parts, its events, and the content of its default part.
    fn component_block(
        &mut self,
        n: LocalId,
        d: &'static Description,
        block: &[UiStmt],
        span: Span,
    ) {
        let mut content: Vec<UiStmt> = Vec::new();
        let mut opens = false;
        for s in block {
            match &s.kind {
                UiKind::Part { node, name, body } => {
                    opens |= self.part_content(n, d, *node, name, body);
                }
                UiKind::On {
                    event,
                    param,
                    at,
                    action,
                    binds,
                } => self.component_event(
                    n,
                    d,
                    event,
                    (param.as_ref(), at.as_deref()),
                    action,
                    binds.as_ref(),
                ),
                _ => content.push(s.clone()),
            }
        }
        if content.is_empty() {
            return;
        }
        let Some(part) = d.default_part() else {
            self.err(
                "E063",
                span,
                format!(
                    "{} holds no content of its own; its parts: {}",
                    shown(d),
                    listed(d.parts.iter().map(|s| format!("`{}: {{ }}`", s.name)))
                ),
            );
            return;
        };
        self.part_accepts(d, part, &content);
        // A component whose block gives a part that only shows while the row stands open says so where
        // it stands.
        if opens {
            self.emit(host(
                Imp::UiPropB,
                vec![
                    Ex::local(n, Ty::View),
                    Ex::str(crate::toolkit::OPENS_PROP),
                    Ex::new(crate::ir::Ek::Bool(true), Ty::Bool),
                ],
            ));
        }
        let outer = self.st.ui.in_card;
        self.st.ui.in_card |= d.name == "Card";
        self.check_part(n, part);
        self.child_block("part", &content, n);
        let check = self.uncheck_part();
        self.part_accepts_children(d, part, check);
        self.st.ui.in_card = outer;
    }

    /// `on <event>: <action>` in the block of the component `d`: the action runs when the event fires.
    /// A shorter name that is a component shares one contract with `ui.*`.
    pub(super) fn component_event(
        &mut self,
        n: LocalId,
        d: &'static Description,
        event: &ast::Ident,
        params: (Option<&ast::EventParam>, Option<&ast::EventParam>),
        action: &ast::Expr,
        binds: Option<&ast::Ident>,
    ) {
        let Some(e) = d.event(&event.name) else {
            self.err(
                "E063",
                event.span,
                format!(
                    "{} has no event `{}`; its events: {}",
                    shown(d),
                    event.name,
                    listed(
                        d.events
                            .iter()
                            .map(|e| format!("`{}`{}", e.name, doc_of(&e.doc)))
                    )
                ),
            );
            let _ = self.expr(action, None);
            return;
        };
        // A component that frames the window's lists contributes the window's search to the
        // record the view shows: its app answers `find` where the record is, narrowing the list
        // it frames, so the search is the app's own and every window of the record offers it.
        if event.name == "search"
            && !d.actions.is_empty()
            && let Some((_, Ty::Record(key))) = &self.st.target
        {
            self.contributed.push(crate::ir::Contributed {
                view: self.st.view_id.clone(),
                ty: key.name.clone(),
                field: String::new(),
                component: d.name.clone(),
                actions: d.actions.clone(),
            });
        }
        let act = self.event_action(d, e, params, action);
        if !act.ty.is_error() {
            self.bind_begun(n, event, action, binds);
            self.emit(host(
                Imp::UiOn,
                vec![Ex::local(n, Ty::View), Ex::str(&event.name), act],
            ));
        }
    }

    /// A `begin` handler says which field of the record its action makes the field edits from then
    /// on (`binds .title`): refused without one, and refused for a field the returned type does not
    /// hold as text.
    fn bind_begun(
        &mut self,
        n: LocalId,
        event: &ast::Ident,
        action: &ast::Expr,
        binds: Option<&ast::Ident>,
    ) {
        if event.name != "begin" {
            if let Some(field) = binds {
                self.err(
                    "E063",
                    field.span,
                    format!(
                        "`binds` says the field a `begin` handler makes the fields edit; `on {}` makes nothing",
                        event.name
                    ),
                );
            }
            return;
        }
        let Some(field) = binds else {
            self.err(
                "E063",
                event.span,
                "an `on begin` handler says the field the record it makes is edited at: `on begin(text: Text): add(...) binds .title`",
            );
            return;
        };
        let Some(result) = self.declared_result_of(action) else {
            self.err(
                "E063",
                action.span,
                "an `on begin` handler runs an action whose record it makes, as `add_subtask(t, text)`",
            );
            return;
        };
        match result {
            Ty::Record(key) => {
                let Some(info) = self.env.type_info(&key) else {
                    return;
                };
                match info.field(&field.name) {
                    Some(held) if held.ty == Ty::Text => {}
                    Some(_) => self.err(
                        "E063",
                        field.span,
                        format!(
                            "`binds .{}` is not text on `{}`: the field a `begin` binds is a `Text` field",
                            field.name, info.key.name
                        ),
                    ),
                    None => {
                        let texts: Vec<String> = info
                            .fields
                            .iter()
                            .filter(|f| f.ty == Ty::Text)
                            .map(|f| format!("`{}`", f.name))
                            .collect();
                        self.err(
                            "E063",
                            field.span,
                            format!(
                                "`{}` has no field `{}`; its text fields: {}",
                                info.key.name,
                                field.name,
                                texts.join(", ")
                            ),
                        );
                    }
                }
                if !field.name.is_empty() {
                    self.emit(host(
                        Imp::UiBindBegin,
                        vec![Ex::local(n, Ty::View), Ex::str(&field.name)],
                    ));
                }
            }
            other if !other.is_error() => {
                let what = self.show(&other);
                self.err(
                    "E063",
                    action.span,
                    format!(
                        "an `on begin` handler's action makes a record, which the field then edits; this one answers a {what}"
                    ),
                );
            }
            _ => {}
        }
    }

    /// The declared type an action expression answers, when it is a call of a declared action.
    fn declared_result_of(&self, action: &ast::Expr) -> Option<Ty> {
        let ast::ExprKind::Call { callee, .. } = &action.kind else {
            return None;
        };
        let ast::ExprKind::Ident(name) = &callee.kind else {
            return None;
        };
        self.env
            .callables
            .iter()
            .find(|c| c.name == *name && c.kind == crate::resolve::CKind::Action)
            .map(|c| c.result.clone())
    }

    /// What an event does: an action reference, which holds the value's place until the host puts it
    /// there. An event that says where the value lands names that second. It is data, never a closure.
    fn event_action(
        &mut self,
        d: &Description,
        e: &tilo_ui_graph::component::Event,
        (param, at): (Option<&ast::EventParam>, Option<&ast::EventParam>),
        action: &ast::Expr,
    ) -> Ex {
        let Some(param) = param else {
            return self.handler(action);
        };
        let Some(carried) = &e.value else {
            self.err(
                "E063",
                param.name.span,
                format!(
                    "{}'s `{}` carries no value; write `on {}: action(...)`",
                    shown(d),
                    e.name,
                    e.name
                ),
            );
            return Ex::error();
        };
        if let Some(at) = at
            && e.at.is_none()
        {
            self.err(
                "E063",
                at.name.span,
                format!(
                    "{}'s `{}` carries one value and says nothing of where it lands; write `on {}({}): ...`",
                    shown(d),
                    e.name,
                    e.name,
                    param.name.name
                ),
            );
            return Ex::error();
        }
        // An event that says where its value lands carries `[value, at]`; one that does not carries the
        // value alone.
        let mut named = vec![(param, carried)];
        if let (Some(at), Some(where_)) = (at, &e.at) {
            named.push((at, where_));
        }
        let parts = e.at.is_some();
        self.push_sink();
        for (i, (p, carried)) in named.into_iter().enumerate() {
            // A press whose action takes a `host.Press` there gets the index with the keys held
            // with it: the runtime fills the parameter by its type.
            let press = p.ty.is_none()
                && matches!(carried, Type::Int)
                && self.passes_to_press(action, &p.name.name);
            let ty = if press {
                Some(press_ty())
            } else {
                self.event_param_ty(d, e, p, carried)
            };
            let Some(ty) = ty else {
                self.pop_sink();
                return Ex::error();
            };
            if !self.takes_event_value(action, &p.name.name) {
                let x = &p.name.name;
                self.err(
                    "E063",
                    action.span,
                    format!(
                        "the value `{}` carries is passed to an action as it is, as one of its arguments (`action(..., {x})`), or computed into this view's own state (`set(state, f({x}))`)",
                        e.name
                    ),
                );
                self.pop_sink();
                return Ex::error();
            }
            // A scalar is boxed until the event puts it in place, as view state read at the event is
            // ([`Self::arg_at_press`]).
            let scalar = ty.is_scalar();
            let ty = if scalar { Ty::Option(Box::new(ty)) } else { ty };
            let local = self.declare(&p.name.name, ty.clone());
            if scalar {
                self.st.event_scalars.insert(local);
            }
            self.st.event_values.insert(local);
            let placeholder = if ty == press_ty() {
                Ex::host(Imp::EventPress, Vec::new(), ty.clone())
            } else if parts {
                let part = i32::try_from(i).unwrap_or(0);
                Ex::host(
                    Imp::EventPart,
                    vec![Ex::new(crate::ir::Ek::I32(part), Ty::Bool)],
                    ty.clone(),
                )
            } else {
                Ex::host(Imp::EventValue, Vec::new(), ty.clone())
            };
            let value = if scalar {
                Ex::host(Imp::SomeH, vec![placeholder], ty)
            } else {
                placeholder
            };
            self.emit(Stmt::Set(local, value));
        }
        let act = self.handler(action);
        let stmts = self.pop_sink();
        Ex::new(crate::ir::Ek::Seq(stmts, Box::new(act)), Ty::Action)
    }

    /// Whether the action `e` takes the value `name` of an event in a way that keeps it data the
    /// host fills: passed to an action as it is ([`passed_as_is`]), or the new value of this view's
    /// own state computed from it (`set(expr, x.expr)`), which the runtime computes when the event
    /// fires. View state is the person's presentation, so only a `set` of it may compute: an action
    /// on a resource takes the value as it is, so what it is called with is what was chosen.
    fn takes_event_value(&self, e: &ast::Expr, name: &str) -> bool {
        let names = [name];
        // A handler's steps take it in any of the ways below, one step at a time.
        if let ExprKind::Block(b) = &e.kind {
            let mut taken = false;
            for value in block_values(b) {
                if super::native::mentions(value, &names).is_none() {
                    continue;
                }
                if !self.takes_event_value(value, name) {
                    return false;
                }
                taken = true;
            }
            return taken;
        }
        let ExprKind::Call { callee, args, .. } = &e.kind else {
            return false;
        };
        if let ExprKind::Field { base, name: then } = &callee.kind
            && then.name == "then"
            && let [next] = args.as_slice()
        {
            let step = |e: &ast::Expr| -> Option<bool> {
                if self.takes_event_value(e, name) {
                    Some(true)
                } else if super::native::mentions(e, &names).is_none() {
                    Some(false)
                } else {
                    None
                }
            };
            return match (step(base), step(&next.value)) {
                (Some(a), Some(b)) => a || b,
                _ => false,
            };
        }
        if passed_as_is(e, name) {
            return true;
        }
        // `set(state, value)` of a state this view declares, the value alone reading the event's.
        matches!(&callee.kind, ExprKind::Ident(f) if f == "set")
            && self.st.ctx == Ctx::View
            && matches!(
                args.as_slice(),
                [target, value]
                    if target.name.is_none()
                        && value.name.is_none()
                        && matches!(&target.value.kind, ExprKind::Ident(s) if s != name && self.state_named(s).is_some())
                        && super::native::mentions(&value.value, &names).is_some()
            )
    }

    /// Whether `e` passes the event's value `name` as it is to a parameter that takes a `host.Press`
    /// of a declared action or function it calls, anywhere in it: `select(c, i)`, `i` in
    /// `set(selected, picked(i, selected))`, a step of `then`.
    fn passes_to_press(&self, e: &ast::Expr, name: &str) -> bool {
        let ExprKind::Call { callee, args, .. } = &e.kind else {
            return false;
        };
        if let ExprKind::Field { base, .. } = &callee.kind
            && self.passes_to_press(base, name)
        {
            return true;
        }
        let press = press_ty();
        let callable = match &callee.kind {
            ExprKind::Ident(called) => self.env.callables.iter().find(|c| c.name == *called),
            _ => None,
        };
        args.iter().enumerate().any(|(at, a)| {
            let here = matches!(&a.value.kind, ExprKind::Ident(n) if n == name)
                && callable.is_some_and(|c| {
                    match &a.name {
                        Some(named) => c.params.iter().find(|p| p.name == named.name),
                        None => c.params.get(at),
                    }
                    .is_some_and(|p| p.ty == press)
                });
            here || self.passes_to_press(&a.value, name)
        })
    }

    fn event_param_ty(
        &mut self,
        d: &Description,
        e: &tilo_ui_graph::component::Event,
        p: &ast::EventParam,
        carried: &Type,
    ) -> Option<Ty> {
        let ty = match &p.ty {
            Some(te) => {
                let types = self.st.types.clone();
                self.type_in(te, &types)
            }
            None => lang_type(carried),
        };
        if ty.is_error() && p.ty.is_none() {
            self.err(
                "E063",
                p.name.span,
                format!(
                    "{}'s `{}` carries {}; name its type: `on {}({}: T): ...`",
                    shown(d),
                    e.name,
                    carried.show(),
                    e.name,
                    p.name.name
                ),
            );
            return None;
        }
        let press = ty == press_ty() && matches!(carried, Type::Int);
        if !fits(carried, &ty) && !ty.is_error() && !press {
            let t = self.show(&ty);
            self.err(
                "E020",
                p.name.span,
                format!(
                    "{}'s `{}` carries {}, not {t}",
                    shown(d),
                    e.name,
                    carried.show()
                ),
            );
            return None;
        }
        Some(ty)
    }

    /// `name: { ... }`: a named `part` node of `n` holding the content; the document a row opens into
    /// is rendered only while that row does.
    fn part_content(
        &mut self,
        n: LocalId,
        d: &'static Description,
        node: ast::NodeId,
        name: &ast::Ident,
        body: &[UiStmt],
    ) -> bool {
        let Some(part) = d.part(&name.name) else {
            self.err(
                "E063",
                name.span,
                format!(
                    "{} has no part `{}`; its parts: {}",
                    shown(d),
                    name.name,
                    listed(
                        d.parts
                            .iter()
                            .map(|s| format!("`{}`{}", s.name, doc_of(&s.doc)))
                    )
                ),
            );
            return false;
        };
        self.part_accepts(d, part, body);
        let key = self.stmt_key(node);
        let s = self.new_node("part", key);
        self.st
            .node_places
            .insert(s, format!("{}'s `{}`", shown(d), part.name));
        let s_ex = Ex::local(s, Ty::View);
        self.emit(host(
            Imp::UiPropH,
            vec![s_ex.clone(), Ex::str("name"), Ex::str(&part.name)],
        ));
        self.check_part(s, part);
        if part.when_open {
            // The document a row opens into is the row's only while it stands open: a list of rows costs
            // the rows, not a page each.
            self.push_sink();
            self.child_block_of("part", body, s, true);
            let document = self.pop_sink();
            self.emit(Stmt::If(
                Ex::host(Imp::RowOpen, Vec::new(), Ty::Bool),
                document,
                Vec::new(),
            ));
        } else {
            self.child_block_of("part", body, s, true);
        }
        let check = self.uncheck_part();
        self.part_accepts_children(d, part, check);
        self.emit(host(Imp::UiChild, vec![Ex::local(n, Ty::View), s_ex]));
        part.when_open
    }

    /// Record what `node`'s children lower to: a typed part takes the components written directly
    /// under it, templates expanded, so its check runs once they are lowered.
    fn check_part(&mut self, node: LocalId, part: &tilo_ui_graph::component::Part) {
        self.st.part_checks.push(super::PartCheck {
            reads: part.accepts.reads_components(),
            ..super::PartCheck::new(node)
        });
    }

    /// Refuses `made`, built under `parent` (as all the app's view `view` draws, when one makes
    /// it), when it is an item of another component and lands anywhere but a part that reads it:
    /// the window builds no widget from an item alone, so it would show nothing there. The
    /// message names the place it lands in.
    pub(super) fn item_stands_in_its_part(
        &mut self,
        made: &str,
        view: Option<&str>,
        parent: Option<LocalId>,
        span: Span,
    ) {
        let Some(toolkit) = self.env.toolkit else {
            return;
        };
        if !toolkit.get(made).is_some_and(|d| d.semantics.item) {
            return;
        }
        let Some(place) = self.item_misplaced_in(parent) else {
            return;
        };
        let takers: Vec<String> = toolkit
            .takers(made)
            .map(|owner| format!("`ui.{owner}`"))
            .collect();
        let takers = match takers.split_last() {
            Some((last, first)) if !first.is_empty() => format!("{} or {last}", first.join(", ")),
            _ => takers.concat(),
        };
        let drawn = view
            .map(|view| format!(" (all `{view}` draws)"))
            .unwrap_or_default();
        self.err(
            "E063",
            span,
            format!(
                "`ui.{made}`{drawn} stands only inside {takers}, and here it stands in {place}: place it in one, as the window shows nothing of it anywhere else"
            ),
        );
    }

    /// Where an item under `parent` (`None` at the view's top) lands when that is no part that
    /// reads it; `None` when it may stand there. A view's top lands where the view is placed,
    /// which is checked there, unless the view is a loop's row whose loop stands elsewhere.
    pub(super) fn item_misplaced_in(&self, parent: Option<LocalId>) -> Option<String> {
        if let Some(p) = parent
            && self
                .st
                .part_checks
                .last()
                .is_some_and(|check| check.node == p && check.reads)
        {
            return None;
        }
        match parent {
            Some(p) if !self.st.view_tops.contains(&p) => Some(
                self.st
                    .node_places
                    .get(&p)
                    .cloned()
                    .unwrap_or_else(|| "a node of its own".to_owned()),
            ),
            _ => self.st.top_stands_in.clone(),
        }
    }

    /// The part `node`'s children were lowered for.
    fn uncheck_part(&mut self) -> super::PartCheck {
        self.st.part_checks.pop().unwrap_or_default()
    }

    /// Checks that `body` fits the part: only the component it accepts, and one at most. A template
    /// call is no component of its own: [`Self::part_accepts_children`] checks the children it
    /// expands to once they are lowered.
    fn part_accepts(
        &mut self,
        d: &Description,
        part: &tilo_ui_graph::component::Part,
        body: &[UiStmt],
    ) {
        let mut calls = 0usize;
        self.part_calls(d, part, body, &mut calls);
        if !part.many
            && calls > 1
            && let Some(second) = body.get(1)
        {
            self.err(
                "E063",
                second.span,
                format!(
                    "{}'s `{}` holds one view{}",
                    shown(d),
                    part.name,
                    doc_of(&part.doc)
                ),
            );
        }
    }

    fn part_calls(
        &mut self,
        d: &Description,
        part: &tilo_ui_graph::component::Part,
        body: &[UiStmt],
        calls: &mut usize,
    ) {
        for s in body {
            match &s.kind {
                UiKind::Call(c) => {
                    *calls = calls.saturating_add(1);
                    if !part.accepts.reads_components() {
                        continue;
                    }
                    // A bare name (`content`) is a call of its own, as `content()` is.
                    let callee = match &c.call.kind {
                        ExprKind::Call { callee, .. } => &**callee,
                        _ => &c.call,
                    };
                    let (own_view, from_caller, template) = match &callee.kind {
                        ExprKind::Ident(v) => {
                            let own_view = self
                                .env
                                .view_makes
                                .get(v)
                                .is_some_and(|made| part.accepts.takes(made));
                            let from_caller = self.macro_part(d, part, v, calls);
                            let template = self.lookup(v).is_none()
                                && prims::prim(v).is_none()
                                && self.template_named(v).is_some();
                            (own_view, from_caller, template)
                        }
                        ExprKind::Field { base, name } => {
                            let template = self.template_at(base, &name.name).is_some();
                            (false, false, template)
                        }
                        _ => (false, false, false),
                    };
                    if template {
                        continue;
                    }
                    let fits = own_view
                        || from_caller
                        || component_of(c).is_some_and(|(base, name)| {
                            part.accepts.takes(name) && self.names_toolkit(base)
                        });
                    if !fits {
                        self.err(
                            "E063",
                            s.span,
                            format!(
                                "{}'s `{}` holds {} only{}",
                                shown(d),
                                part.name,
                                part.accepts.show(),
                                doc_of(&part.doc)
                            ),
                        );
                    }
                }
                UiKind::For { body, .. } => self.part_calls(d, part, body, calls),
                UiKind::If { then, els, .. } | UiKind::IfLet { then, els, .. } => {
                    self.part_calls(d, part, then, calls);
                    if let Some(els) = els {
                        self.part_calls(d, part, els, calls);
                    }
                }
                UiKind::Match { arms, .. } => {
                    for arm in arms {
                        self.part_calls(d, part, &arm.body, calls);
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether `name`, a parameter of the template being expanded, fills `part`: its block is checked
    /// against the part as if it stood there.
    fn macro_part(
        &mut self,
        d: &Description,
        part: &tilo_ui_graph::component::Part,
        name: &str,
        calls: &mut usize,
    ) -> bool {
        match self.st.macros.get(name).cloned() {
            Some(super::template::Macro::Some(inner)) => match &*inner {
                super::template::Macro::View(v) => self
                    .env
                    .view_makes
                    .get(&v.name)
                    .is_some_and(|made| part.accepts.takes(made)),
                super::template::Macro::Block(block) => self.part_block(d, part, block, calls),
                _ => false,
            },
            Some(super::template::Macro::View(v)) => self
                .env
                .view_makes
                .get(&v.name)
                .is_some_and(|made| part.accepts.takes(made)),
            Some(super::template::Macro::Block(block)) => self.part_block(d, part, &block, calls),
            _ => false,
        }
    }

    /// Whether the caller's block fills `part`: its body is written in the caller's scope, so it is
    /// read there.
    fn part_block(
        &mut self,
        d: &Description,
        part: &tilo_ui_graph::component::Part,
        block: &super::template::UiClosure,
        calls: &mut usize,
    ) -> bool {
        let saved = self.enter(&block.scope, HashMap::new());
        self.part_calls(d, part, &block.body, calls);
        self.leave(saved);
        true
    }

    /// Checks that what `body` lowered to fits the part: a component it accepts, and one at most.
    /// The error stands where the component is written, inside the template when one expanded to it.
    fn part_accepts_children(
        &mut self,
        d: &Description,
        part: &tilo_ui_graph::component::Part,
        check: super::PartCheck,
    ) {
        // What a template call expanded to: the calls written in the part itself were told before
        // they were lowered. A part of views takes any number of them, which the window stacks; a
        // part of components takes one, unless it says many.
        let expanded: Vec<super::PartChildAt> = check
            .children
            .into_iter()
            .filter(|child| child.origin.is_some())
            .collect();
        if !part.accepts.reads_components() {
            return;
        }
        if !part.many
            && expanded.len() > 1
            && let Some(second) = expanded.get(1)
        {
            let mut message = format!(
                "{}'s `{}` holds one view{}",
                shown(d),
                part.name,
                doc_of(&part.doc)
            );
            if let Some(origin) = &second.origin {
                message.push_str(&format!(
                    "; `{origin}` expands to {} children",
                    expanded.len()
                ));
            }
            self.err("E063", second.span, message);
        }
        for child in &expanded {
            let fits = match &child.child {
                super::PartChild::Component(name) => part.accepts.takes(name),
                super::PartChild::View(name) => self
                    .env
                    .view_makes
                    .get(name)
                    .is_some_and(|made| part.accepts.takes(made)),
                super::PartChild::Unknown => false,
            };
            if fits {
                continue;
            }
            let mut message = format!(
                "{}'s `{}` holds {} only{}",
                shown(d),
                part.name,
                part.accepts.show(),
                doc_of(&part.doc)
            );
            if let Some(origin) = &child.origin {
                message.push_str(&format!("; `{origin}` expands to this"));
            }
            self.err("E063", child.span, message);
        }
    }
}

/// Whether the action `e` takes `name` only as one of its arguments, as it is: `open(x)`,
/// `check(item, x)`, `set(filter, x)`.
pub(super) fn passed_as_is(e: &ast::Expr, name: &str) -> bool {
    let ExprKind::Call { callee, args, .. } = &e.kind else {
        return false;
    };
    let names = [name];
    // `open(x).then(read(x))`: each step passes the value as it is, or does not use it, and one of
    // them passes it.
    if let ExprKind::Field { base, name: then } = &callee.kind
        && then.name == "then"
        && let [next] = args.as_slice()
    {
        let step = |e: &ast::Expr| -> Option<bool> {
            if passed_as_is(e, name) {
                Some(true)
            } else if super::native::mentions(e, &names).is_none() {
                Some(false)
            } else {
                None
            }
        };
        return match (step(base), step(&next.value)) {
            (Some(a), Some(b)) => a || b,
            _ => false,
        };
    }
    if super::native::mentions(callee, &names).is_some() {
        return false;
    }
    let mut passed = false;
    for a in args {
        match &a.value.kind {
            ExprKind::Ident(n) if n == name => passed = true,
            _ if super::native::mentions(&a.value, &names).is_some() => return false,
            _ => {}
        }
    }
    passed
}

/// The host's `Press`: a press's index with the modifier keys held with it.
fn press_ty() -> Ty {
    Ty::Record(crate::types::TypeKey {
        app: crate::host::HOST_APP.to_string(),
        name: crate::host::PRESS_TYPE.to_string(),
    })
}

/// The expressions a block's statements carry: each `let`'s value, each statement's expression, an
/// assignment's value, a loop's list and body, and a return's value. A handler written as a block
/// takes what its event carries in one of them.
fn block_values(b: &ast::Block) -> Vec<&ast::Expr> {
    let mut out = Vec::new();
    for s in &b.stmts {
        match &s.kind {
            ast::StmtKind::Let { value, .. }
            | ast::StmtKind::Expr(value)
            | ast::StmtKind::Assign { value, .. } => out.push(value),
            ast::StmtKind::For { iter, body, .. } => {
                out.push(iter);
                out.extend(block_values(body));
            }
            ast::StmtKind::Return(value) => out.extend(value.iter()),
        }
    }
    out
}

/// Whether values of `ty` hold actions offered to the person (`List<Action>`).
fn offers_actions(ty: &Type) -> bool {
    match ty {
        Type::Action => true,
        Type::Option(inner) | Type::List(inner) | Type::Set(inner) => offers_actions(inner),
        Type::Map { value, .. } => offers_actions(value),
        _ => false,
    }
}

pub(super) fn shows_text(ty: &Ty) -> bool {
    match ty {
        Ty::Text => true,
        Ty::Option(inner) | Ty::List(inner) => shows_text(inner),
        _ => false,
    }
}

/// Whether a view's text parameter named `name` names an icon (`icon: "package"`) rather than
/// holding words it shows: the glyph's name is the same in every language, so no catalogue has it.
pub(super) fn names_icon(name: &str) -> bool {
    name == "icon"
}

pub(super) fn shows_words(ty: &Type) -> bool {
    match ty {
        Type::Text => true,
        Type::Option(inner) | Type::List(inner) => shows_words(inner),
        _ => false,
    }
}

/// Whether `ty` holds one of the toolkit's closed sets with fields.
fn names_cases(ty: &Type) -> bool {
    match ty {
        Type::Cases { .. } => true,
        Type::Option(inner) | Type::List(inner) | Type::Set(inner) => names_cases(inner),
        Type::Map { value, .. } => names_cases(value),
        _ => false,
    }
}

/// The language's types a binding of the description's `ty` takes: a moment is a Date, a Time, or one
/// that may be none.
pub(super) fn binding_types(ty: &Type) -> Vec<Ty> {
    match ty {
        // A control that edits text edits a field that may hold none, an empty text being none.
        Type::Text => vec![Ty::Text, Ty::Option(Box::new(Ty::Text))],
        Type::Bool => vec![Ty::Bool, Ty::Option(Box::new(Ty::Bool))],
        Type::Int => vec![Ty::Int, Ty::Option(Box::new(Ty::Int))],
        // A number control shows a whole number too: a size, a count, a number of minutes.
        Type::Float => vec![
            Ty::Float,
            Ty::Int,
            Ty::Option(Box::new(Ty::Float)),
            Ty::Option(Box::new(Ty::Int)),
        ],
        Type::Time => vec![
            Ty::Date,
            Ty::Time,
            Ty::Option(Box::new(Ty::Date)),
            Ty::Option(Box::new(Ty::Time)),
        ],
        Type::RichText => vec![Ty::RichText],
        // A person, or nobody: the field holds the identity, and may be cleared.
        Type::Actor => vec![Ty::Actor, Ty::Option(Box::new(Ty::Actor))],
        _ => Vec::new(),
    }
}

/// Whether a binding described as `ty` takes a field of the language type `field`: a case binding
/// takes a field of whichever enum the app declares.
fn binds(ty: &Type, field: &Ty) -> bool {
    match ty {
        Type::Enum => {
            matches!(field, Ty::Enum(_))
                || matches!(field, Ty::Option(inner) if matches!(**inner, Ty::Enum(_)))
        }
        other => binding_types(other).contains(field),
    }
}

/// The language's type of a description's scalar type.
fn lang_type(ty: &Type) -> Ty {
    match ty {
        // A picture is named by where its bytes are, which is text.
        Type::Text | Type::Picture => Ty::Text,
        Type::File => Ty::File,
        Type::Int => Ty::Int,
        Type::Float => Ty::Float,
        Type::Bool => Ty::Bool,
        Type::Actor => Ty::Actor,
        Type::Time => Ty::Time,
        Type::RichText => Ty::RichText,
        Type::Option(inner) => Ty::Option(Box::new(lang_type(inner))),
        Type::List(inner) | Type::Set(inner) => Ty::List(Box::new(lang_type(inner))),
        Type::Map { value, .. } => Ty::Map(Box::new(lang_type(value))),
        Type::Action => super::platform::host_ty("Action"),
        // A `Cases` set is the `ui` package's enum of that name.
        Type::Cases { name } => Ty::Enum(toolkit::key(name)),
        // A case is whichever enum the bound field declares; a record is any of the app's types.
        Type::Resource | Type::Link | Type::Icon | Type::Choice { .. } | Type::Enum => Ty::Error,
    }
}

/// Whether a value of the language's type `found` fits a description's `ty`. Text takes a Date or a
/// Time too, which the host shows the person's way.
fn fits(ty: &Type, found: &Ty) -> bool {
    match (ty, found) {
        // An option prop takes an optional value of its own too: the item a window holds open.
        (Type::Option(inner), Ty::Option(held)) => fits(inner, held),
        (Type::Option(inner), found) => fits(inner, found),
        // Icon names carried by a list (for example, the icons of a
        // group of enum cases) are text. A single icon uses icon_value.
        (Type::List(inner), Ty::List(item)) if **inner == Type::Icon && **item == Ty::Text => true,
        // A list or a set takes either of the language's.
        (Type::List(inner) | Type::Set(inner), Ty::List(item) | Ty::Set(item)) => fits(inner, item),
        // The language's maps are keyed by text.
        (Type::Map { key, value }, Ty::Map(held)) => **key == Type::Text && fits(value, held),
        (Type::Action, Ty::Record(key)) => key.app == crate::host::HOST_APP && key.name == "Action",
        (Type::Cases { name }, Ty::Enum(key)) => *key == toolkit::key(name),
        _ => matches!(
            (ty, found),
            (_, Ty::Error)
                | (Type::Text, Ty::Text | Ty::Date | Ty::Time)
                | (Type::Int, Ty::Int)
                | (Type::Bool, Ty::Bool)
                | (Type::Actor, Ty::Actor)
                | (Type::Time, Ty::Time)
                | (Type::RichText, Ty::RichText)
                | (Type::Float, Ty::Float | Ty::Int)
                | (Type::Picture, Ty::Text)
                | (Type::File, Ty::File)
                | (Type::Resource | Type::Link, Ty::Record(_))
        ),
    }
}
