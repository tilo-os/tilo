//! View bodies: UI statements lowered to `ui_*` host calls ([`crate::abi`]).

use std::collections::BTreeSet;

use super::expr::dotted;
use super::{Checker, Ctx, Ex, StateRef, conv, store_op};
use crate::abi::Imp;
use crate::ast::{self, ExprKind, UiCall, UiKind, UiStmt};
use crate::diag::{Diagnostic, Span};
use crate::ir::{self, Ek, LocalId, Stmt};
use crate::prims::{self, Prim};
use crate::resolve::{CKind, Callable, TypeInfo};
use crate::types::Ty;

impl StateRef {
    pub(super) fn slot(id: &str, scope: Option<LocalId>) -> Ex {
        match scope {
            None => Ex::str(id),
            Some(key) => Ex::host(
                Imp::StrConcat,
                vec![
                    Ex::str(&format!("{id}{}", crate::abi::KEPT_SCOPE)),
                    Ex::local(key, Ty::Text),
                ],
                Ty::Text,
            ),
        }
    }

    pub(super) fn slot_id(&self) -> Ex {
        Self::slot(&self.id, self.scope)
    }
}

impl Checker<'_> {
    pub(super) fn state_scope(&mut self, d: &ast::StateDecl) -> Option<LocalId> {
        let key = d.scope.as_ref()?;
        match self.lookup(&key.name) {
            Some((local, Ty::Text)) => Some(local),
            _ => {
                self.err("E062", key.span, "a kept state needs a Text key in scope");
                None
            }
        }
    }

    /// Lowers the `state` declarations at the top of a view body: each reads its part, or its default
    /// while the part is empty, into a local of its name. Returns the rest of the body.
    pub(super) fn view_state(&mut self, view: &str, body: &[UiStmt]) -> Vec<UiStmt> {
        self.state_parts(view, body, None)
    }

    /// [`Self::view_state`], in a frame that runs over a live view — an `on show` handler reads the state
    /// the view holds. Such a frame has no view around it, so `live` names the view's parameters: a
    /// default that reads one is the render's to compute, and the frame starts the state at a value of its
    /// type instead.
    fn state_parts(
        &mut self,
        view: &str,
        body: &[UiStmt],
        live: Option<&BTreeSet<String>>,
    ) -> Vec<UiStmt> {
        let mut rest = Vec::new();
        for s in body {
            let UiKind::State(d) = &s.kind else {
                rest.push(s.clone());
                continue;
            };
            let Some(info) = self
                .env
                .states
                .iter()
                .find(|x| x.view == view && x.name == d.name.name)
                .cloned()
            else {
                continue;
            };
            let fallback = match (&d.default, live) {
                (Some(e), Some(params)) if names_any(e, params) => {
                    self.zero_of(&info.ty, d.name.span)
                }
                (Some(e), _) => self.expr_as(e, &info.ty),
                (None, _) => self.zero_of(&info.ty, d.name.span),
            };
            // The part's value, or the default while it is empty; scalars travel boxed. A kept
            // state is the window's, never the person's record.
            let read = if d.kept { Imp::KeptGet } else { Imp::StateGet };
            let scope = self.state_scope(d);
            let args = vec![StateRef::slot(&info.id, scope), Self::handle_of(fallback)];
            let value = if info.ty.is_scalar() {
                let boxed = Ty::Option(Box::new(info.ty.clone()));
                Self::unwrap_opt(Ex::host(read, args, boxed), &info.ty)
            } else {
                Ex::host(read, args, info.ty.clone())
            };
            let local = self.declare(&info.name, info.ty.clone());
            self.emit(Stmt::Set(local, value));
            self.st.states.insert(
                info.name.clone(),
                StateRef {
                    id: info.id.clone(),
                    ty: info.ty.clone(),
                    local,
                    kept: d.kept,
                    scope,
                },
            );
        }
        rest
    }

    pub(super) fn zero_of(&mut self, ty: &Ty, span: Span) -> Ex {
        match ty {
            Ty::Int => Ex::int(0),
            Ty::Float => Ex::new(Ek::Float(0.0), Ty::Float),
            Ty::Bool => Ex::new(Ek::Bool(false), Ty::Bool),
            Ty::Text => Ex::str(""),
            Ty::Option(_) => Ex::host(Imp::NoneV, Vec::new(), ty.clone()),
            Ty::List(_) => Ex::host(Imp::ListNew, Vec::new(), ty.clone()),
            Ty::Choice(_) => Ex::new(Ek::Int(0), ty.clone()),
            Ty::Error => Ex::error(),
            Ty::Enum(_) => {
                let shape = super::enums::Shape::of(self, ty);
                let first = shape
                    .as_ref()
                    .and_then(|s| s.variants().into_iter().next())
                    .filter(|v| v.fields.is_empty());
                match (shape, first) {
                    (Some(shape), Some(v)) => {
                        let name = ast::Ident {
                            name: v.name,
                            span,
                            from_template_of: None,
                        };
                        self.construct_variant(&shape, ty, &name, None, span)
                    }
                    _ => {
                        let t = self.show(ty);
                        self.err("E066", span, format!("this view state needs a default: the first variant of {t} carries a payload; write `= .<variant>(...)`"));
                        Ex::error()
                    }
                }
            }
            other => {
                let t = self.show(other);
                self.err(
                    "E066",
                    span,
                    format!("view state of type {t} needs a default: write `= <value>`"),
                );
                Ex::error()
            }
        }
    }

    pub(super) fn state_named(&self, name: &str) -> Option<StateRef> {
        let state = self.st.states.get(name)?;
        let (local, _) = self.lookup(name)?;
        (local == state.local).then(|| state.clone())
    }

    /// The `on show(x: T): ...` statements of a view's body, and its body without them: what the view
    /// answers when the window is asked to show an item of `T`. Everything else stays where it is.
    pub(super) fn view_shows(body: &[UiStmt]) -> (Vec<UiStmt>, Vec<UiStmt>) {
        let mut shows = Vec::new();
        let mut rest = Vec::new();
        for s in body {
            match &s.kind {
                UiKind::On { event, .. } if event.name == "show" => shows.push(s.clone()),
                _ => rest.push(s.clone()),
            }
        }
        (shows, rest)
    }

    /// The function a view answers `on show(x: T): action` with: run with the item, in the view's own
    /// state, and what it returns is applied there. `id` is the view's, and `name` what it is called.
    pub(super) fn run_show(
        &mut self,
        id: &str,
        name: &str,
        show: &UiStmt,
        body: &[UiStmt],
        params: &BTreeSet<String>,
    ) {
        let UiKind::On {
            event,
            param,
            at,
            action,
            binds: _,
        } = &show.kind
        else {
            return;
        };
        if at.as_ref().is_some() {
            self.err(
                "E063",
                event.span,
                "`on show` carries one value: the item to show, as `on show(x: Task): ...`",
            );
            return;
        }
        let Some(param) = param else {
            self.err(
                "E063",
                event.span,
                "`on show` names the item it is given and its type: `on show(x: Task): ...`",
            );
            return;
        };
        let Some(written) = &param.ty else {
            self.err(
                "E063",
                param.name.span,
                "`on show` names the type of the item it is given: `on show(x: Task): ...`",
            );
            return;
        };
        let types = self.st.types.clone();
        let ty = self.type_in(written, &types);
        // The item's type as the runtime knows a resource's: the declaration's id, which is what a
        // resource reference carries.
        let shown = match &ty {
            Ty::Record(key) => self.env.type_info(key).map(|info| info.id.clone()),
            _ => None,
        };
        if shown.is_none() && !ty.is_error() {
            let what = self.show(&ty);
            self.err(
                "E063",
                written.span,
                format!("`on show` takes an item of a declared type, not a {what}"),
            );
            return;
        }
        let item = crate::resolve::ParamInfo {
            name: param.name.name.clone(),
            ty: ty.clone(),
            default: None,
            place: false,
            label: None,
            entry: false,
            secret: false,
        };
        // The handler runs in a frame of its own, as an argument computed from view state does: it reads
        // the view's state, and what it applies changes it.
        let outer = std::mem::take(&mut self.st);
        self.begin(Ctx::View, std::slice::from_ref(&item), Ty::Action, id);
        self.st.ns.clone_from(&outer.ns);
        self.st.types.clone_from(&outer.types);
        self.at = self.outer_at;
        // The state the view declares, read from its parts: this frame has the item and no view around it,
        // so a default that reads one of the view's parameters is not its to compute.
        self.state_parts(name, body, Some(params));
        if !ty.is_error() {
            let act = self.expr_as(action, &Ty::Action);
            self.emit(Stmt::Return(Some(act)));
        }
        let export = ir::show_export(id, shown.as_deref().unwrap_or("error"));
        let mut f = self.end(ir::FuncKind::Fn, &format!("{name} shown an item"), &export);
        f.nparams = 1;
        self.st = outer;
        let Some(ty) = shown else {
            return;
        };
        self.shows.push((
            f,
            ir::ViewShow {
                view: id.to_owned(),
                ty,
                export,
                param: item,
                func: 0,
            },
        ));
    }

    /// The function a view's window is taken to a place with (`on show week: set(place, "week")`):
    /// run over the view's own parameters — what the window shows — in the view's own state, and
    /// what it returns is applied there, as an item's `on show` is. `view` is the view's callable.
    pub(super) fn run_place(
        &mut self,
        view: &crate::resolve::Callable,
        place: &ast::EventParam,
        show: &UiStmt,
        body: &[UiStmt],
        params: &BTreeSet<String>,
    ) {
        let UiKind::On { action, .. } = &show.kind else {
            return;
        };
        let (id, name) = (view.id.as_str(), view.name.as_str());
        let key = crate::ids::place_key(name, &place.name.name);
        let Some(place_id) = self.env.places.get(&key).cloned() else {
            // Declared twice: the resolver said so.
            return;
        };
        let outer = std::mem::take(&mut self.st);
        self.begin(Ctx::View, &view.params, Ty::Action, id);
        self.st.ns.clone_from(&outer.ns);
        self.st.types.clone_from(&outer.types);
        self.at = self.outer_at;
        self.state_parts(name, body, Some(params));
        let act = self.expr_as(action, &Ty::Action);
        self.emit(Stmt::Return(Some(act)));
        let export = ir::place_export(&place_id);
        let mut f = self.end(
            ir::FuncKind::Fn,
            &format!("{name} at {}", place.name.name),
            &export,
        );
        f.nparams = view.params.len();
        self.st = outer;
        let label = place
            .label
            .as_deref()
            .map_or_else(|| crate::messages::label(&place.name.name), str::to_owned);
        let opts = self.env.place_opts.get(&key).cloned().unwrap_or_default();
        self.places.push((
            f,
            ir::ViewPlace {
                view: id.to_owned(),
                name: place.name.name.clone(),
                id: place_id,
                label,
                key: opts.key,
                icon: opts.icon,
                export,
                func: 0,
            },
        ));
    }

    pub(super) fn state_names(&self) -> String {
        let mut names: Vec<&str> = self.st.states.keys().map(String::as_str).collect();
        names.sort_unstable();
        if names.is_empty() {
            "nothing".to_string()
        } else {
            names.join(", ")
        }
    }

    /// Lowers a whole view body and returns its root node. A body of `let`s and one call has that call as
    /// its root.
    pub(super) fn view_body(&mut self, body: &[UiStmt]) {
        let lets_then_call = match body.split_last() {
            Some((
                UiStmt {
                    kind: UiKind::Call(c),
                    ..
                },
                lets,
            )) if lets.iter().all(|s| matches!(s.kind, UiKind::Let { .. })) => Some((lets, c)),
            _ => None,
        };
        let root = match lets_then_call {
            Some((lets, c)) => {
                let dead = self.fresh(Ty::Error);
                self.ui_stmts(lets, dead);
                self.ui_call(c, None)
            }
            None => {
                let root = self.fresh(Ty::View);
                let key = Ex::str(&self.st.view_id.clone());
                self.emit(Stmt::Set(
                    root,
                    Ex::host(Imp::UiNode, vec![Ex::str("fragment"), key], Ty::View),
                ));
                self.st.view_tops.push(root);
                self.ui_stmts(body, root);
                root
            }
        };
        self.emit(Stmt::Return(Some(Ex::local(root, Ty::View))));
    }

    /// A branch group of its own: the arms of one `if`, `if let` or `match`, whose keys are not
    /// drawn together.
    pub(super) fn next_branch(&mut self) -> u32 {
        let group = self.st.branches;
        self.st.branches = self.st.branches.saturating_add(1);
        group
    }

    /// Lowers `stmts` as arm `arm` of the branch group `group`.
    pub(super) fn in_arm(&mut self, group: u32, arm: usize, stmts: &[UiStmt], parent: LocalId) {
        self.st.arms.push((group, arm));
        self.ui_stmts(stmts, parent);
        self.st.arms.pop();
    }

    pub(super) fn ui_stmts(&mut self, stmts: &[UiStmt], parent: LocalId) {
        for s in stmts {
            match &s.kind {
                UiKind::Call(c) => {
                    self.ui_call(c, Some(parent));
                }
                UiKind::Let { name, ty, value } => {
                    let v = match ty {
                        Some(written) => {
                            let types = self.st.types.clone();
                            let want = self.type_in(written, &types);
                            // A named handler can be shared by a field's submit
                            // event and a button. Bind action results exactly as
                            // in a block written directly on the event.
                            if want == Ty::Action && matches!(value.kind, ExprKind::Block(_)) {
                                self.handler(value)
                            } else {
                                self.expr_as(value, &want)
                            }
                        }
                        None => self.expr(value, None),
                    };
                    let bound = v.ty.clone();
                    self.bind_let(&name.name, bound, v, value);
                }
                UiKind::If { cond, then, els } => {
                    let c = self.expr_as(cond, &Ty::Bool);
                    let group = self.next_branch();
                    self.push_sink();
                    self.in_arm(group, 0, then, parent);
                    let t = self.pop_sink();
                    self.push_sink();
                    if let Some(e) = els {
                        self.in_arm(group, 1, e, parent);
                    }
                    let f = self.pop_sink();
                    self.emit(Stmt::If(c, t, f));
                }
                UiKind::IfLet { binds, then, els } => {
                    let group = self.next_branch();
                    let out = self.if_let(
                        binds,
                        |c| {
                            c.push_sink();
                            c.in_arm(group, 0, then, parent);
                            c.pop_sink()
                        },
                        |c| {
                            c.push_sink();
                            if let Some(e) = els {
                                c.in_arm(group, 1, e, parent);
                            }
                            c.pop_sink()
                        },
                    );
                    for st in out.prelude {
                        self.emit(st);
                    }
                    self.emit(Stmt::If(out.cond, out.then.unwrap_or_default(), out.els));
                }
                UiKind::For { var, iter, body } => {
                    if !self.unrolled_for(&var.name, iter, body, parent) {
                        self.ui_for(&var.name, iter, body, parent);
                    }
                }
                UiKind::Match { scrutinee, arms } => {
                    self.match_ui(scrutinee, arms, parent, s.span);
                }
                UiKind::Fact { label, value, .. } => {
                    self.err("E098", s.span, FACT_ERROR);
                    let _ = self.expr(label, None);
                    let _ = self.expr(value, None);
                }
                UiKind::Part { name, .. } => {
                    self.err(
                        "E063",
                        name.span,
                        format!(
                            "a part `{}: {{ }}` stands in the block of a `ui.*` component",
                            name.name
                        ),
                    );
                }
                UiKind::On { event, .. } => {
                    self.err(
                        "E063",
                        event.span,
                        format!(
                            "an event `on {}: ...` stands in the block of a `ui.*` component",
                            event.name
                        ),
                    );
                }
                UiKind::State(d) => {
                    self.err(
                        "E066",
                        d.span,
                        format!(
                            "declare `state {}` at the top of the view's body, not inside a block",
                            d.name.name
                        ),
                    );
                }
            }
        }
    }

    /// A loop whose items get keys built from the item's identity (a record's reference id, or the index
    /// for plain values).
    fn ui_for(&mut self, var: &str, iter: &ast::Expr, body: &[UiStmt], parent: LocalId) {
        if let Some((lo, hi)) = self.int_range(iter) {
            let counted = super::boundary::Rows::Counted(lo, hi);
            if let Some(super::boundary::Rows::Counted(lo, hi)) =
                self.rows_of(var, counted, &Ty::Int, body, parent)
            {
                self.ui_for_range(var, lo, hi, body, parent);
            }
            return;
        }
        // A transient list may have durable identities even without resource
        // references. Evaluate its explicit key in the enclosing view, before
        // building any children. Lazy positional rows cannot supply that key.
        let (source, key) = match &iter.kind {
            ExprKind::Call {
                callee,
                types,
                args,
                ..
            } if types.is_empty()
                && let ExprKind::Field { base, name } = &callee.kind
                && name.name == "keyed_by"
                && let [arg] = args.as_slice()
                && arg.name.is_none()
                && let Some(key) = super::optional::lambda_of(&arg.value) =>
            {
                (base.as_ref(), Some(key))
            }
            _ => (iter, None),
        };
        let list = self.expr(source, None);
        let Some(elem) = self.element_of(&list.ty, source.span) else {
            return;
        };
        let list = if key.is_some() {
            list
        } else {
            let Some(super::boundary::Rows::Of(list)) =
                self.rows_of(var, super::boundary::Rows::Of(list), &elem, body, parent)
            else {
                return;
            };
            list
        };
        let mut fl = self.new_for(list, &elem);
        self.push_sink();
        let part = if let Some((param, body)) = key {
            self.st.scopes.push(std::collections::HashMap::new());
            self.bind_local(&param.name, fl.item_local);
            let value = self.expr_as(&body, &Ty::Text);
            self.st.scopes.pop();
            // A key containing '/' must stay one segment in nested loops.
            Ex::host(Imp::StrUrlEncode, vec![value], Ty::Text)
        } else if matches!(&elem, Ty::Record(key) if !crate::host::is_value(key)) {
            Ex::host(
                Imp::RowKey,
                vec![
                    Ex::local(fl.item_local, elem.clone()),
                    Ex::local(fl.idx_local, Ty::Int),
                ],
                Ty::Text,
            )
        } else {
            Ex::host(
                Imp::IntToStr,
                vec![Ex::local(fl.idx_local, Ty::Int)],
                Ty::Text,
            )
        };
        let sep = Ex::host(Imp::StrConcat, vec![Ex::str("/"), part], Ty::Text);
        let suffix = match self.st.keys.last() {
            Some(k) => Ex::host(Imp::StrConcat, vec![Ex::local(*k, Ty::Text), sep], Ty::Text),
            None => sep,
        };
        let key_local = self.fresh(Ty::Text);
        self.bind_local(var, fl.item_local);
        self.emit(Stmt::Set(key_local, suffix));
        self.st.keys.push(key_local);
        self.ui_stmts(body, parent);
        self.st.keys.pop();
        fl.body = self.pop_sink();
        self.emit(Stmt::ForList(Box::new(fl)));
    }

    /// A loop over a range lowered in place: each row keyed by its number.
    fn ui_for_range(&mut self, var: &str, lo: Ex, hi: Ex, body: &[UiStmt], parent: LocalId) {
        let mut fr = self.new_for_range(lo, hi);
        let part = Ex::host(
            Imp::IntToStr,
            vec![Ex::local(fr.item_local, Ty::Int)],
            Ty::Text,
        );
        let sep = Ex::host(Imp::StrConcat, vec![Ex::str("/"), part], Ty::Text);
        let suffix = match self.st.keys.last() {
            Some(k) => Ex::host(Imp::StrConcat, vec![Ex::local(*k, Ty::Text), sep], Ty::Text),
            None => sep,
        };
        let key_local = self.fresh(Ty::Text);
        self.push_sink();
        self.bind_local(var, fr.item_local);
        self.emit(Stmt::Set(key_local, suffix));
        self.st.keys.push(key_local);
        self.ui_stmts(body, parent);
        self.st.keys.pop();
        fr.body = self.pop_sink();
        self.emit(Stmt::ForRange(Box::new(fr)));
    }

    /// The key of a node: its call id, combined with the identity of the enclosing items.
    pub(super) fn node_key(&self, c: &UiCall) -> Ex {
        let base = match &c.anchor {
            Some(a) => {
                let id = self
                    .env
                    .anchors
                    .get(&format!("{}#{}", self.anchor_view(), a.name))
                    .cloned()
                    .unwrap_or_default();
                if id.is_empty() {
                    format!("{}.{}{}", self.st.view_id, self.st.prefix, c.node)
                } else {
                    id
                }
            }
            None => format!("{}.{}{}", self.st.view_id, self.st.prefix, c.node),
        };
        self.keyed(&base)
    }

    /// The key of the statement `node` that is not a call (a fact).
    pub(super) fn stmt_key(&self, node: ast::NodeId) -> Ex {
        self.keyed(&format!("{}.{}{}", self.st.view_id, self.st.prefix, node))
    }

    /// `base` combined with the identity of the enclosing items.
    pub(super) fn keyed(&self, base: &str) -> Ex {
        match self.st.keys.last() {
            Some(k) => Ex::host(
                Imp::StrConcat,
                vec![Ex::str(base), Ex::local(*k, Ty::Text)],
                Ty::Text,
            ),
            None => Ex::str(base),
        }
    }

    pub(super) fn view_name(&self) -> String {
        if let Some(owner) = &self.st.owner_view {
            return owner.clone();
        }
        self.env
            .callables
            .iter()
            .find(|c| c.own && c.id == self.st.view_id)
            .map(|c| c.name.clone())
            .unwrap_or_default()
    }

    /// The view whose anchors the UI statements name: the template being expanded when this
    /// package declares it, whose anchors its callers show, else the view being checked.
    pub(super) fn anchor_view(&self) -> String {
        match self.st.expanding.last() {
            Some(expanding) if expanding.ns.is_none() => expanding.name.clone(),
            _ => self.view_name(),
        }
    }

    /// The id of the view whose frame the code builds: the innermost template being expanded among
    /// those this package declares, else the view being checked.
    pub(super) fn owner_id(&self) -> String {
        self.st
            .expanding
            .iter()
            .rev()
            .find_map(|expanding| expanding.id.clone())
            .unwrap_or_else(|| self.st.view_id.clone())
    }

    pub(super) fn ui_call(&mut self, c: &UiCall, parent: Option<LocalId>) -> LocalId {
        let env = self.env;
        let (callee, args): (&ast::Expr, &[ast::Arg]) = match &c.call.kind {
            ExprKind::Call { callee, args, .. } => (callee, args),
            _ => (&c.call, &[]),
        };
        let span = c.call.span;
        // A template's parameter that is a view, or a template: they place their nodes themselves.
        if let ExprKind::Ident(name) = &callee.kind
            && let Some(m) = self.st.macros.get(name).cloned()
            && !matches!(m, super::template::Macro::State(_))
        {
            return self.apply_ui(name, &m, c, args, parent);
        }
        let template = match &callee.kind {
            // A primitive's name is the primitive's, in the library too (`page` in `std.page`).
            ExprKind::Ident(name) if self.lookup(name).is_none() && prims::prim(name).is_none() => {
                self.template_named(name).cloned()
            }
            ExprKind::Field { base, name } => self.template_at(base, &name.name).cloned(),
            _ => None,
        };
        if let Some(t) = template {
            if self.st.ctx != super::Ctx::View {
                self.err(
                    "E061",
                    span,
                    format!("`{}` builds UI where a view calls it", t.decl.name.name),
                );
                return self.dead_node();
            }
            // A template's body is written under the call, so a typed part sees its children: the
            // check names the call they were lowered from.
            let direct = self
                .st
                .part_checks
                .last()
                .is_some_and(|check| Some(check.node) == parent && check.origin.is_none());
            if direct && let Some(check) = self.st.part_checks.last_mut() {
                check.origin = Some(t.decl.name.name.clone());
            }
            let node = self.expand(&t, c, args, parent);
            if direct && let Some(check) = self.st.part_checks.last_mut() {
                check.origin = None;
            }
            return node;
        }
        // `presence(r, x, y, wide, tall)` in a view: where the person looking works in the
        // document of `r`, in its own units, which the platform says to the workspace and draws
        // everyone else's place from. It builds no node where it is written.
        if let ExprKind::Ident(name) = &callee.kind
            && name == "presence"
            && self.lookup(name).is_none()
            && prims::prim(name).is_none()
            && self.own_callable(name).is_none()
        {
            return self.presence_statement(args, span);
        }
        // The toolkit's component the call builds, written or as the root of a view of the app's.
        let made = match &callee.kind {
            ExprKind::Field { base, name } if self.names_toolkit(base) => {
                Some((name.name.as_str(), None))
            }
            ExprKind::Ident(name)
                if self.lookup(name).is_none() && self.own_callable(name).is_some() =>
            {
                env.view_makes
                    .get(name)
                    .map(|made| (made.as_str(), Some(name.as_str())))
            }
            _ => None,
        };
        let node = match &callee.kind {
            ExprKind::Ident(name) => {
                if let Some((id, ty)) = self.lookup(name) {
                    if ty == Ty::View && args.is_empty() && c.block.is_none() {
                        if let Some(p) = parent {
                            self.emit(Stmt::Eval(Ex::host(
                                Imp::UiChild,
                                vec![Ex::local(p, Ty::View), Ex::local(id, Ty::View)],
                                Ty::Unit,
                            )));
                        }
                        return id;
                    }
                    self.err("E060", span, format!("`{name}` is a variable of type {}; only a View variable can be placed in a view", self.show(&ty)));
                    return self.dead_node();
                }
                if let Some(msg) = removed_prim(name) {
                    self.err("E096", span, msg);
                    for a in args {
                        let _ = self.expr(&a.value, None);
                    }
                    return self.dead_node();
                }
                if let Some(p) = prims::prim(name) {
                    if let Some(component) = p.component {
                        self.component_prim(component, c, args)
                    } else {
                        match self.native(p, c, args) {
                            Some(n) => n,
                            None => self.primitive(p, c, args),
                        }
                    }
                } else if let Some(v) = self.own_callable(name).cloned() {
                    self.view_call(&v, c, args, span)
                } else if name == "notice" {
                    // A notice is the window's, said by code that runs: a view shows what it
                    // reads, and says nothing of its own.
                    self.err(
                        "E066",
                        span,
                        "`notice` says something in the window an action runs from; a view shows what it reads",
                    );
                    for a in args {
                        let _ = self.expr(&a.value, None);
                    }
                    self.dead_node()
                } else {
                    let mut views: Vec<&str> = env
                        .callables
                        .iter()
                        .filter(|x| x.kind == CKind::View && !x.hidden())
                        .map(|x| x.name.as_str())
                        .collect();
                    views.sort_unstable();
                    self.err(
                        "E060",
                        span,
                        format!(
                            "unknown UI primitive or view `{name}`; primitives: {}; views: {}",
                            prims::prim_names(),
                            views.join(", ")
                        ),
                    );
                    return self.dead_node();
                }
            }
            ExprKind::Field { base, name }
                if name.name == "view"
                    && matches!(&base.kind, ExprKind::Ident(ns) if ns == "engine")
                    && self.lookup("engine").is_none() =>
            {
                self.engine_view(args, span)
            }
            ExprKind::Field { base, name } if self.names_toolkit(base) => {
                match self.described(base, &name.name) {
                    Some(d) => self.component(d, c, args),
                    None => return self.unknown_component(&name.name, args, span),
                }
            }
            ExprKind::Field { base, name } if self.names_import(base) => {
                let path = dotted(base).unwrap_or_default().join(".");
                let found = env
                    .find_import_for(self.st.ns.as_deref(), &path)
                    .and_then(|i| {
                        env.foreign_callable_marked(
                            &i.app,
                            &name.name,
                            name.from_template_of.as_deref(),
                        )
                    })
                    .cloned();
                match found {
                    Some(v) => self.view_call(&v, c, args, span),
                    None => {
                        self.err(
                            "E060",
                            span,
                            format!("`{path}` declares no view `{}`", name.name),
                        );
                        return self.dead_node();
                    }
                }
            }
            // A view a value holds, read where it stands: `c.before` of a `host.Change`.
            ExprKind::Field { .. } if args.is_empty() && c.block.is_none() => {
                let v = self.expr(callee, None);
                match v.ty {
                    Ty::View => {
                        let n = self.fresh(Ty::View);
                        self.emit(Stmt::Set(n, v));
                        n
                    }
                    Ty::Error => return self.dead_node(),
                    other => {
                        let t = self.show(&other);
                        self.err(
                            "E060",
                            span,
                            format!("a UI statement is a primitive, a view call or a view a value holds; this is {t}"),
                        );
                        return self.dead_node();
                    }
                }
            }
            _ => {
                self.err(
                    "E060",
                    span,
                    "a UI statement is a primitive such as `text(...)` or a view call",
                );
                return self.dead_node();
            }
        };
        if let Some(a) = &c.anchor {
            let key = format!("{}#{}", self.anchor_view(), a.name);
            let id = env.anchors.get(&key).cloned().unwrap_or_default();
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiAnchor,
                vec![Ex::local(node, Ty::View), Ex::str(&id)],
                Ty::Unit,
            )));
        }
        if let Some((made, view)) = made {
            self.item_stands_in_its_part(made, view, parent, span);
        }
        if let Some(p) = parent {
            self.part_child(p, node, span);
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiChild,
                vec![Ex::local(p, Ty::View), Ex::local(node, Ty::View)],
                Ty::Unit,
            )));
        }
        node
    }

    /// Record `node`, written under `parent`, as a child of the typed part lowered there, when one
    /// is: the check runs once its children are lowered, templates expanded.
    pub(super) fn part_child(&mut self, parent: LocalId, node: LocalId, span: Span) {
        if let Some(check) = self.st.part_checks.last_mut()
            && check.node == parent
        {
            let child = check
                .kinds
                .get(&node)
                .cloned()
                .unwrap_or(super::PartChild::Unknown);
            let origin = check.origin.clone();
            check.children.push(super::PartChildAt {
                child,
                span,
                origin,
            });
        }
    }

    pub(super) fn dead_node(&mut self) -> LocalId {
        self.fresh(Ty::Error)
    }

    pub(super) fn new_node(&mut self, kind: &str, key: Ex) -> LocalId {
        let n = self.fresh(Ty::View);
        self.st.node_places.insert(n, format!("`{kind}`"));
        // What a typed part's child is, for the check once its children are lowered: the toolkit
        // component it builds, or a node of its own the part cannot take.
        if let Some(check) = self.st.part_checks.last_mut() {
            let child = kind
                .strip_prefix(crate::toolkit::KIND_PREFIX)
                .map_or(super::PartChild::Unknown, |name| {
                    super::PartChild::Component(name.to_owned())
                });
            check.kinds.insert(n, child);
        }
        self.emit(Stmt::Set(
            n,
            Ex::host(Imp::UiNode, vec![Ex::str(kind), key], Ty::View),
        ));
        n
    }

    pub(super) fn primitive(&mut self, p: &Prim, c: &UiCall, args: &[ast::Arg]) -> LocalId {
        let key = self.node_key(c);
        let kind = p
            .builds
            .map_or_else(|| p.name.to_string(), crate::toolkit::kind);
        let n = self.new_node(&kind, key);
        self.last_shortcut = None;
        let mut pos = 0usize;
        for a in args {
            if a.name.is_none() && self.is_flag(Some(p), &a.value) {
                self.flag_arg(n, &a.value);
                continue;
            }
            self.prim_arg(p, n, pos, a);
            if a.name.is_none() {
                pos += 1;
            }
        }
        if p.name == "embed" {
            self.embed_complete(c, args);
        }
        if p.name == "show" && args.is_empty() {
            self.err(
                "E022",
                c.call.span,
                "`show` takes the resource to draw: `show(r)`",
            );
        }
        // The `key:` this control just read, matched to the action its block's press runs once
        // that is lowered.
        let shortcut = if p.named.contains(&"key") {
            self.last_shortcut.take()
        } else {
            None
        };
        if let Some(block) = &c.block {
            self.child_block(p.name, block, n);
            // The key this control declares is no conflict when its press runs the very action
            // that answers it.
            if let Some((key, span)) = shortcut {
                let pressed = block.iter().find_map(|s| match &s.kind {
                    ast::UiKind::On { event, action, .. }
                        if event.name == "press" || event.name == "choose" =>
                    {
                        Some(&**action)
                    }
                    _ => None,
                });
                self.key_presses(&key, span, pressed);
            }
        }
        n
    }

    /// `presence(r, x, y, sx, sy, wide, tall)`, a view's declaration of where its person works
    /// in the document of `r`: the point they are at and the rectangle they selected, in the
    /// document's own units. The platform says it to the workspace; the view builds no node
    /// where it is written.
    fn presence_statement(&mut self, args: &[ast::Arg], span: Span) -> LocalId {
        let [resource, x, y, sx, sy, wide, tall] = args else {
            self.err(
                "E022",
                span,
                "`presence` takes the document, the place in it and what is selected there: \
                 `presence(r, x, y, sx, sy, wide, tall)`",
            );
            for a in args {
                let _ = self.expr(&a.value, None);
            }
            return self.dead_node();
        };
        let Some(r) = self.resource_arg("presence", std::slice::from_ref(resource), span) else {
            return self.dead_node();
        };
        for arg in [x, y, sx, sy, wide, tall] {
            if arg.name.is_some() {
                self.err(
                    "E022",
                    arg.value.span,
                    "`presence` takes its place by position: \
                     `presence(r, x, y, sx, sy, wide, tall)`",
                );
            }
        }
        let mut at = vec![r];
        at.extend(
            [x, y, sx, sy, wide, tall]
                .iter()
                .map(|arg| self.expr_as(&arg.value, &Ty::Float)),
        );
        self.emit(Stmt::Eval(Ex::host(Imp::Presence, at, Ty::Unit)));
        self.dead_node()
    }

    /// The people a rich input's `@` drawer offers after the conversation's own, which no view declares:
    /// the system gives every rich input its `people`.
    pub(super) fn drawer_props(&mut self, n: LocalId, span: crate::diag::Span) {
        let target = self
            .st
            .target
            .clone()
            .map(|(local, ty)| Ex::local(local, ty));
        let people = self.drawer_people(target, span);
        self.emit(Stmt::Eval(Ex::host(
            Imp::UiPropH,
            vec![Ex::local(n, Ty::View), Ex::str("people"), people],
            Ty::Unit,
        )));
    }

    pub(super) fn child_block(&mut self, prim: &'static str, block: &[UiStmt], n: LocalId) {
        self.child_block_of(prim, block, n, false);
    }

    /// The statements of a block, as children of `n`; `parts` when they are parts of the component `n` is
    /// (a named part's).
    pub(super) fn child_block_of(
        &mut self,
        prim: &'static str,
        block: &[UiStmt],
        n: LocalId,
        parts: bool,
    ) {
        let saved = self.st.ui;
        self.st.ui.parent = prim;
        self.st.ui.list_row_ok = false;
        self.st.ui.in_card |= prim == "card";
        self.st.ui.parts = parts;
        self.ui_stmts(block, n);
        self.st.ui = saved;
    }

    /// `embed` renders a block with its author as the code author, so both are required.
    fn embed_complete(&mut self, c: &UiCall, args: &[ast::Arg]) {
        let named = |want: &str| {
            args.iter()
                .any(|a| a.name.as_ref().is_some_and(|n| n.name == want))
        };
        let unnamed = args.iter().filter(|a| a.name.is_none()).count();
        if !named("source") && unnamed == 0 {
            self.err(
                "E022",
                c.call.span,
                "`embed` needs the block's source: `embed(source, author: who)`",
            );
        }
        if !named("author") {
            self.err(
                "E022",
                c.call.span,
                "`embed` needs the code author of the block, an Actor: `embed(source, author: who)`",
            );
        }
    }

    /// Whether an unnamed argument is a bare flag: `truncate`, `fill`, `fill(2)`, or one of the primitive's
    /// own (`page(full)`).
    pub(super) fn is_flag(&self, p: Option<&Prim>, e: &ast::Expr) -> bool {
        let name = match &e.kind {
            ExprKind::Ident(n) => n,
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Ident(n) if n == "fill" => n,
                _ => return false,
            },
            _ => return false,
        };
        if self.lookup(name).is_some() {
            return false;
        }
        prims::NODE_FLAGS.contains(&name.as_str())
            || p.is_some_and(|p| p.flags.contains(&name.as_str()))
    }

    pub(super) fn flag_arg(&mut self, n: LocalId, e: &ast::Expr) {
        let node = Ex::local(n, Ty::View);
        match &e.kind {
            ExprKind::Ident(name) if name == "fill" => {
                let one = Ex::new(Ek::Float(1.0), Ty::Float);
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiPropF,
                    vec![node, Ex::str("fill"), one],
                    Ty::Unit,
                )));
            }
            ExprKind::Ident(name) => {
                let on = Ex::new(Ek::Bool(true), Ty::Bool);
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiPropB,
                    vec![node, Ex::str(name), on],
                    Ty::Unit,
                )));
            }
            ExprKind::Call { args, .. } => {
                let [a] = args.as_slice() else {
                    self.err(
                        "E022",
                        e.span,
                        "`fill(n)` takes one weight, such as `fill(2)`",
                    );
                    return;
                };
                let w = self.float_value(&a.value);
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiPropF,
                    vec![node, Ex::str("fill"), w],
                    Ty::Unit,
                )));
            }
            _ => {}
        }
    }

    /// A number as a Float: an Int is converted, and `16/9` of two Int literals is the ratio.
    fn float_value(&mut self, e: &ast::Expr) -> Ex {
        if let ExprKind::Binary {
            op: ast::BinOp::Div,
            lhs,
            rhs,
        } = &e.kind
            && let (ExprKind::Int(a), ExprKind::Int(b)) = (&lhs.kind, &rhs.kind)
            && *b != 0
        {
            return Ex::new(Ek::Float(*a as f64 / *b as f64), Ty::Float);
        }
        let v = self.expr(e, None);
        match &v.ty {
            Ty::Float | Ty::Error => v,
            Ty::Int => Ex::new(
                Ek::Conv(crate::ir::Conv::IntToFloat, Box::new(v)),
                Ty::Float,
            ),
            other => {
                let t = self.show(other);
                self.err("E020", e.span, format!("expected a number, found {t}"));
                Ex::error()
            }
        }
    }

    fn prim_arg(&mut self, p: &Prim, n: LocalId, index: usize, a: &ast::Arg) {
        let name = match &a.name {
            Some(id) => id.name.clone(),
            None => match p.positional.get(index) {
                Some(n) => (*n).to_string(),
                None => {
                    self.err("E022", a.value.span, format!("`{}` takes {} positional argument(s): {}; name the others (`name: value`)", p.name, p.positional.len(), p.positional.join(", ")));
                    let _ = self.expr(&a.value, None);
                    return;
                }
            },
        };
        let allowed = p.positional.contains(&name.as_str())
            || p.named.contains(&name.as_str())
            || prims::NODE_ARGS.contains(&name.as_str());
        if let Some(msg) = removed_arg(p.name, &name) {
            self.err("E096", a.value.span, msg);
            return;
        }
        if !allowed {
            let props: Vec<&str> = p
                .positional
                .iter()
                .chain(p.named.iter())
                .chain(prims::NODE_ARGS.iter())
                .copied()
                .collect();
            self.err(
                "E063",
                a.value.span,
                format!(
                    "`{}` has no argument `{name}`; arguments: {}; flags: {}",
                    p.name,
                    props.join(", "),
                    prims::NODE_FLAGS
                        .iter()
                        .chain(p.flags.iter())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
            let _ = self.expr(&a.value, None);
            return;
        }
        if p.name == "show" && name == "view" {
            let v = self.expr_as(&a.value, &Ty::Text);
            self.prop(Ex::local(n, Ty::View), "view", v, a.value.span);
            return;
        }
        if p.name == "show" && name == "row" {
            let v = self.expr_as(&a.value, &Ty::Bool);
            self.prop(Ex::local(n, Ty::View), "row", v, a.value.span);
            return;
        }
        if p.name == "show" && name == "of" {
            let v = self.expr(&a.value, None);
            // A union's value draws through the view its own type has: a row view when the `show` asks for
            // one (`show(x, row: true)`).
            let drawn = match &v.ty {
                Ty::Record(_) | Ty::Error => true,
                Ty::Union(keys) => keys.iter().all(|key| self.env.row_view(key).is_some()),
                _ => false,
            };
            if !drawn {
                let t = self.show(&v.ty);
                self.err(
                    "E020",
                    a.value.span,
                    format!("`show` draws a resource: `show(r)`; this is {t}"),
                );
                return;
            }
            self.prop(Ex::local(n, Ty::View), "of", v, a.value.span);
            return;
        }
        if p.name == "embed" && matches!(name.as_str(), "source" | "author" | "invocation") {
            let want = match name.as_str() {
                "source" => Ty::Text,
                "author" => Ty::Actor,
                _ => Ty::Option(Box::new(Ty::Record(crate::types::TypeKey {
                    app: crate::host::HOST_APP.to_string(),
                    name: "Invocation".to_string(),
                }))),
            };
            let v = self.expr_as(&a.value, &want);
            self.prop(Ex::local(n, Ty::View), &name, v, a.value.span);
            return;
        }
        if (p.name == "field" && matches!(name.as_str(), "label" | "help" | "error"))
            || (p.name == "button" && matches!(name.as_str(), "label" | "description"))
        {
            // A field's label, its help line and what is wrong with its value are words the
            // window shows, and so are a plain button's label and the line that describes it: the
            // view's message, in the person's language.
            if self.st.ctx == Ctx::View {
                self.mark_shown(&a.value);
            }
            let v = self.expr_as(&a.value, &Ty::Text);
            self.prop(Ex::local(n, Ty::View), &name, v, a.value.span);
            return;
        }
        self.apply_arg(n, p.name, &name, &a.value);
    }

    pub(super) fn apply_arg(&mut self, n: LocalId, prim: &str, name: &str, value: &ast::Expr) {
        let node = Ex::local(n, Ty::View);
        if let Some(kind) = prims::arg_choice(prim, name) {
            self.choice_arg(node, kind, name, value);
        } else if name == "on" || name.starts_with("on_") {
            let act = self.handler(value);
            let event = if name == "on" {
                "press"
            } else {
                name.trim_start_matches("on_")
            };
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiOn,
                vec![node, Ex::str(event), act],
                Ty::Unit,
            )));
        } else if name == "aspect" {
            let v = self.float_value(value);
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiPropF,
                vec![node, Ex::str(name), v],
                Ty::Unit,
            )));
        } else if name == "key" && crate::prims::shortcut_key(prim) {
            if !self.shortcut_prop(n, name, value) {
                // A key the control computes where the view runs: an `Option<Text>` shows only
                // when it holds one.
                let v = self.expr(value, Some(&Ty::Option(Box::new(Ty::Text))));
                match &v.ty {
                    Ty::Option(held) if **held == Ty::Text => {
                        self.set_when_some(&node, name, v, &Ty::Text, value.span);
                    }
                    Ty::Error | Ty::Text => self.prop(node, name, v, value.span),
                    found => {
                        let t = self.show(found);
                        self.err(
                            "E020",
                            value.span,
                            format!("`key:` is a shortcut: Text, or an Option of one; found {t}"),
                        );
                    }
                }
            }
        } else {
            let v = self.expr(value, None);
            if matches!(name, "min" | "max") && !matches!(v.ty, Ty::Length(_) | Ty::Error) {
                self.err(
                    "E063",
                    value.span,
                    format!(
                        "`{name}` is a length with a unit: write `{name}: 11rem` or `{name}: 4dp`"
                    ),
                );
                return;
            }
            self.prop(node, name, v, value.span);
        }
    }

    /// An option of a UI call that takes a built-in enum (`gap: .section`): the property holds the
    /// variant's name.
    fn choice_arg(&mut self, node: Ex, kind: &'static str, name: &str, value: &ast::Expr) {
        if let ExprKind::Ident(word) = &value.kind
            && self.lookup(word).is_none()
        {
            let c = prims::choice(kind);
            let variants = c.map_or(&[][..], |c| c.variants);
            let msg = if variants.contains(&word.as_str()) {
                format!("options are written with a dot: `{name}: .{word}`")
            } else {
                format!(
                    "`{name}` is one of {}; write it with a dot, such as `{name}: .{}`",
                    variants
                        .iter()
                        .map(|v| format!(".{v}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    variants.first().copied().unwrap_or("")
                )
            };
            self.err("E065", value.span, msg);
            return;
        }
        let v = self.expr_as(value, &Ty::Choice(kind));
        if v.ty.is_error() {
            return;
        }
        let text = self.choice_text(kind, v);
        self.emit(Stmt::Eval(Ex::host(
            Imp::UiPropH,
            vec![node, Ex::str(name), text],
            Ty::Unit,
        )));
    }

    /// A Date or a Time, or an Option of one, as the ISO text a UI prop holds (empty for `.none`), and
    /// `"date"` or `"time"`; `None` for any other value.
    pub(super) fn dated(&mut self, v: Ex) -> Result<(Ex, &'static str), Ex> {
        let kind = |t: &Ty| match t {
            Ty::Date => Some("date"),
            Ty::Time => Some("time"),
            _ => None,
        };
        if let Some(k) = kind(&v.ty) {
            return Ok((v.typed(Ty::Text), k));
        }
        let Ty::Option(inner) = &v.ty else {
            return Err(v);
        };
        let Some(k) = kind(inner) else {
            return Err(v);
        };
        Ok((self.text_or_empty(v), k))
    }

    /// An `Option<Text>` (or of a Date or Time) as its text, or the empty text for `.none`.
    pub(super) fn text_or_empty(&mut self, v: Ex) -> Ex {
        let tmp = self.fresh(v.ty.clone());
        let opt = Ex::local(tmp, v.ty.clone());
        let test = Ex::host(Imp::IsSome, vec![opt.clone()], Ty::Bool);
        let value = Ex::host(Imp::UnwrapH, vec![opt], Ty::Text);
        let pick = Ex::new(
            Ek::If(Box::new(test), Box::new(value), Box::new(Ex::str(""))),
            Ty::Text,
        );
        Ex::new(Ek::Seq(vec![Stmt::Set(tmp, v)], Box::new(pick)), Ty::Text)
    }

    /// Sets the prop `name`. A Date or a Time is its ISO text, and the sibling prop `<name>:as` says which
    /// (`"date"` or `"time"`), for the host to format it.
    pub(super) fn prop(&mut self, node: Ex, name: &str, v: Ex, span: Span) {
        let v = match self.dated(v) {
            Ok((text, kind)) => {
                self.prop_text(node.clone(), name, text);
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiPropH,
                    vec![node, Ex::str(&format!("{name}:as")), Ex::str(kind)],
                    Ty::Unit,
                )));
                return;
            }
            Err(v) => v,
        };
        match &v.ty {
            Ty::Error => {}
            // A flag reaches the window as a flag, so a prop that is one reads as `true`, not as
            // the 1 it is in wasm.
            Ty::Bool => {
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiPropB,
                    vec![node, Ex::str(name), v],
                    Ty::Unit,
                )));
            }
            Ty::Length(u) => {
                let prop = format!("{name}.{}", u.text());
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiPropF,
                    vec![node, Ex::str(&prop), v],
                    Ty::Unit,
                )));
            }
            Ty::Action | Ty::View | Ty::Unit | Ty::Choice(_) | Ty::Enum(_) | Ty::Result(..) => {
                let t = self.show(&v.ty);
                self.err("E063", span, format!("the property `{name}` cannot hold {t}; events are written `on: action(...)`"));
            }
            ty => {
                let (imp, c) = store_op(ty, Imp::UiPropI, Imp::UiPropF, Imp::UiPropH);
                let val = conv(c, v, Ty::Int);
                self.emit(Stmt::Eval(Ex::host(
                    imp,
                    vec![node, Ex::str(name), val],
                    Ty::Unit,
                )));
            }
        }
    }

    /// Sets the prop `name` to the text `text`, and nothing of what the text is: a companion of a prop
    /// (`meta:time`) is read beside the prop it completes, never formatted on its own.
    pub(super) fn prop_text(&mut self, node: Ex, name: &str, text: Ex) {
        self.emit(Stmt::Eval(Ex::host(
            Imp::UiPropH,
            vec![node, Ex::str(name), text],
            Ty::Unit,
        )));
    }

    /// `bind:` to a field or view state whose type is one of `allowed`, or — with `enum_case` — of
    /// whichever enum the field declares.
    pub(super) fn bind_typed(
        &mut self,
        node: &Ex,
        value: &ast::Expr,
        allowed: &[Ty],
        enum_case: bool,
        titled: bool,
        placeholder: bool,
    ) -> Option<Ty> {
        let takes = |ty: &Ty| {
            let case = matches!(ty, Ty::Enum(_))
                || matches!(ty, Ty::Option(inner) if matches!(**inner, Ty::Enum(_)));
            allowed.contains(ty) || (enum_case && case)
        };
        let names = {
            let mut names = allowed
                .iter()
                .map(|t| self.show(t))
                .collect::<Vec<_>>()
                .join(", ");
            if enum_case {
                if !names.is_empty() {
                    names.push_str(", ");
                }
                names.push_str("a case of an enum");
            }
            names
        };
        // `bind: typed.at(i)`: the place `i` of a list of texts the view holds, so each row of a
        // form a view builds from a list types into its own place.
        if let ExprKind::Call { callee, args, .. } = &value.kind
            && let ExprKind::Field { base, name } = &callee.kind
            && name.name == "at"
            && let ExprKind::Ident(n) = &base.kind
            && let Some(state) = self.state_named(n)
        {
            if state.ty != Ty::List(Box::new(Ty::Text)) || !takes(&Ty::Text) {
                let t = self.show(&state.ty);
                self.err(
                    "E062",
                    value.span,
                    format!("`bind: {n}.at(i)` binds a place of view state of type List<Text> to a control that takes Text; `{n}` is {t}"),
                );
                return None;
            }
            let [
                ast::Arg {
                    name: None,
                    value: at,
                },
            ] = args.as_slice()
            else {
                self.err(
                    "E062",
                    value.span,
                    format!("`bind: {n}.at(i)` takes one place in the list, as `{n}.at(i)`"),
                );
                return None;
            };
            let at = self.expr(at, Some(&Ty::Int));
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiBindStateAt,
                vec![node.clone(), state.slot_id(), at],
                Ty::Unit,
            )));
            return Some(Ty::Text);
        }
        if let ExprKind::Ident(n) = &value.kind
            && let Some(state) = self.state_named(n)
        {
            if !takes(&state.ty) {
                let t = self.show(&state.ty);
                self.err("E062", value.span, format!("this binds view state of type {names}; `{n}` is {t}; change it with `on: set({n}, value)`"));
                return None;
            }
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiBindState,
                vec![node.clone(), state.slot_id()],
                Ty::Unit,
            )));
            return Some(state.ty);
        }
        let ExprKind::Field { base, name } = &value.kind else {
            self.err(
                "E062",
                value.span,
                "`bind:` takes a field of a resource, such as `bind: item.done`, or a `state` declaration of the view",
            );
            let _ = self.expr(value, None);
            return None;
        };
        let b = self.expr(base, None);
        let Ty::Record(key) = b.ty.clone() else {
            if !b.ty.is_error() {
                self.err(
                    "E062",
                    value.span,
                    "`bind:` takes a field of a resource, such as `bind: item.done`",
                );
            }
            return None;
        };
        let env = self.env;
        // A composer's text is one person's until they send it. A field of a record read by its
        // author alone is theirs, so it may be bound; a field everyone looking shares would have
        // two people typing into it overwrite each other.
        if self.st.ui.composer
            && !env
                .type_info(&key)
                .and_then(|t| t.readers.as_ref())
                .is_some_and(|readers| matches!(readers, crate::meta::ReaderRule::Author { .. }))
        {
            self.err(
                "E108",
                value.span,
                format!(
                    "a composer's text is one person's until they send it, and `{}` is shared by everyone looking, so two people typing here overwrite each other; bind a record its author alone reads (`readers: author`), or declare `state {}: Text` in the view and pass it to the action: `send(c, {})`",
                    crate::print::expr_source(value),
                    name.name,
                    name.name
                ),
            );
            return None;
        }
        let Some(f) = env.type_info(&key).and_then(|t| t.field(&name.name)) else {
            let names = env
                .type_info(&key)
                .map(TypeInfo::field_names)
                .unwrap_or_default();
            self.err(
                "E021",
                name.span,
                format!(
                    "`{}` has no field `{}`; fields are: {names}",
                    key.name, name.name
                ),
            );
            return None;
        };
        if f.ty.is_container() || !takes(&f.ty) {
            let t = self.show(&f.ty);
            self.err(
                "E062",
                value.span,
                format!("this binds a field of type {names}; `{}` is {t}", f.name),
            );
            return None;
        }
        // A read-only field is its record's actions' alone: a control binds it only where an
        // action settles it, which runs with the value chosen.
        let settled = |c: &Callable| {
            c.kind == CKind::Action && c.present.settles.as_deref() == Some(f.id.as_str())
        };
        if f.readonly && !env.callables.iter().any(settled) {
            self.err("E062", value.span, format!("`{}` is changed only by the record's actions, and no action settles it, so no control binds it; show it as text instead", f.name));
            return None;
        }
        self.emit(Stmt::Eval(Ex::host(
            Imp::UiBind,
            vec![node.clone(), b, Ex::str(&f.id)],
            Ty::Unit,
        )));
        // A control the description declares `title` on draws the resource's title when it binds the field
        // the type is named by. A control with a placeholder takes it from the type, which says once what
        // one of its records is called while its title is empty.
        let named = self
            .env
            .type_info(&key)
            .and_then(TypeInfo::name_field)
            .is_some_and(|named| named.id == f.id);
        if titled && named && f.ty == Ty::Text {
            self.emit(Stmt::Eval(Ex::host(
                Imp::UiPropB,
                vec![
                    node.clone(),
                    Ex::str("title"),
                    Ex::new(Ek::Bool(true), Ty::Bool),
                ],
                Ty::Unit,
            )));
        }
        if placeholder
            && named
            && matches!(f.ty, Ty::Text | Ty::RichText)
            && let Some((id, untitled)) = self.env.type_info(&key).and_then(|info| {
                info.untitled
                    .as_ref()
                    .map(|untitled| (info.id.clone(), untitled.clone()))
            })
        {
            let key = format!("{}.untitled", crate::messages::key_of(&id));
            let args = self.text_pairs(Vec::new());
            let words = Ex::host(
                Imp::Word,
                vec![Ex::str(&key), args, Ex::str(&untitled)],
                Ty::Text,
            );
            self.prop_text(node.clone(), "placeholder", words);
        }
        Some(f.ty.clone())
    }

    /// A call of a view: the caller wraps the result in a node keyed by the call site, so two calls of the
    /// same view never share keys.
    fn view_call(&mut self, v: &Callable, c: &UiCall, args: &[ast::Arg], span: Span) -> LocalId {
        if v.kind != CKind::View {
            self.err("E061", span, format!("`{}` is {} {}, not a view or a UI primitive; an action goes in an event: `on: {}(...)`", v.name, super::expr::article(v.kind.word()), v.kind.word(), v.name));
            return self.dead_node();
        }
        // A view showing a view a capture leaves out is part of a frame a capture leaves out.
        self.view_edges.push((self.owner_id(), v.id.clone()));
        if v.capture_protected {
            self.protected.insert(v.id.clone());
        }
        if c.block.is_some() {
            self.err(
                "E063",
                span,
                format!(
                    "`{}` takes no block: a view takes one when it declares a `View` parameter for it to fill, as `view {}(..., content: View)`",
                    v.name, v.name
                ),
            );
        }
        let sig = v.signature(&self.env.app);
        // Sizing and placement arguments (`fill`, `min:`, `at:`, ...) belong to the node the call is wrapped
        // in; the rest are the view's parameters.
        let is_node_arg = |this: &Self, a: &ast::Arg| match &a.name {
            Some(n) => {
                prims::NODE_ARGS.contains(&n.name.as_str())
                    && !v.params.iter().any(|p| p.name == n.name)
            }
            None => this.is_flag(None, &a.value),
        };
        let (node_args, param_args): (Vec<&ast::Arg>, Vec<&ast::Arg>) =
            args.iter().partition(|a| is_node_arg(self, a));
        let param_args: Vec<ast::Arg> = param_args.into_iter().cloned().collect();
        // The literals a view's text parameters show are the caller's messages (i18n.md §2), as a
        // component's are; a parameter named `icon` names a glyph instead.
        let mut positional = 0usize;
        for a in &param_args {
            let param = match &a.name {
                Some(n) => v.params.iter().find(|p| p.name == n.name),
                None => {
                    let found = v.params.get(positional);
                    positional += 1;
                    found
                }
            };
            if let Some(p) = param
                && self.st.ctx == Ctx::View
                && super::component::shows_text(&p.ty)
                && !super::component::names_icon(&p.name)
            {
                self.mark_shown(&a.value);
            }
        }
        let bound = self.bind_args(&v.name, &v.params, &param_args, span, &sig);
        let key = self.node_key(c);
        let node = self.view_node(v, bound, key, span);
        for a in node_args {
            match &a.name {
                Some(n) => self.apply_arg(node, "", &n.name, &a.value),
                None => self.flag_arg(node, &a.value),
            }
        }
        node
    }

    /// A view call is its own boundary: a node of kind `view:<app>:<view id>` whose arguments are
    /// properties named `arg.<name>`, which the host renders by calling the view, and renders again only
    /// when what that view read changed or its arguments did. A view that takes a `View` is inlined
    /// instead: a node handle does not outlive the caller's run.
    pub(super) fn view_node(
        &mut self,
        v: &Callable,
        bound: Vec<Ex>,
        key: Ex,
        _span: Span,
    ) -> LocalId {
        let takes_content = v.params.iter().any(|p| matches!(p.ty, Ty::View));
        if let (true, Some(f)) = (v.own, v.func) {
            self.st.facts.views.insert(f);
            if takes_content {
                let wrapper = self.new_node("fragment", key);
                let inner = Ex::new(Ek::Call(f, bound), Ty::View);
                self.emit(Stmt::Eval(Ex::host(
                    Imp::UiChild,
                    vec![Ex::local(wrapper, Ty::View), inner],
                    Ty::Unit,
                )));
                self.part_view(wrapper, v);
                return wrapper;
            }
        }
        let n = self.new_node(&format!("view:{}:{}", v.app, v.id), key);
        for (p, val) in v.params.iter().zip(bound) {
            let prop = format!("arg.{}", p.name);
            self.arg_prop(Ex::local(n, Ty::View), &prop, val);
        }
        self.part_view(n, v);
        n
    }

    /// A typed part takes the view `v` by the component its root makes, which `view_makes` names.
    fn part_view(&mut self, node: LocalId, v: &Callable) {
        if let Some(check) = self.st.part_checks.last_mut() {
            check
                .kinds
                .insert(node, super::PartChild::View(v.name.clone()));
        }
    }

    /// An argument of a view call, as a property of its node: any value a parameter takes.
    pub(super) fn arg_prop(&mut self, node: Ex, name: &str, v: Ex) {
        let imp = match v.ty.abi_repr() {
            None => return,
            Some(crate::types::Repr::I64) => Imp::UiPropI,
            Some(crate::types::Repr::Bool) => Imp::UiPropB,
            Some(crate::types::Repr::F64) => Imp::UiPropF,
            Some(crate::types::Repr::Handle) => Imp::UiPropH,
        };
        self.emit(Stmt::Eval(Ex::host(
            imp,
            vec![node, Ex::str(name), v],
            Ty::Unit,
        )));
    }

    /// Walk parsed UI statements without type-checking to catch removed UI primitives (`E096`),
    /// removed named arguments (`E096`), and labelled facts (`E098`).
    pub(crate) fn check_ui_syntax(stmts: &[UiStmt], diags: &mut Vec<Diagnostic>) {
        for stmt in stmts {
            match &stmt.kind {
                UiKind::Call(call) => {
                    let (callee, args) = match &call.call.kind {
                        ExprKind::Call { callee, args, .. } => (callee.as_ref(), args.as_slice()),
                        _ => (&call.call, &[][..]),
                    };
                    match &callee.kind {
                        ExprKind::Ident(name) => {
                            if let Some(msg) = removed_prim(name) {
                                diags.push(Diagnostic::new("E096", callee.span, msg));
                            } else {
                                check_removed_args(name, args, diags);
                            }
                        }
                        ExprKind::Field { base, name } if matches!(&base.kind, ExprKind::Ident(pkg) if pkg == "ui") =>
                        {
                            check_removed_args(&name.name, args, diags);
                        }
                        _ => {}
                    }
                    if let Some(block) = &call.block {
                        Self::check_ui_syntax(block, diags);
                    }
                }
                UiKind::For { body, .. } | UiKind::Part { body, .. } => {
                    Self::check_ui_syntax(body, diags);
                }
                UiKind::If { then, els, .. } | UiKind::IfLet { then, els, .. } => {
                    Self::check_ui_syntax(then, diags);
                    if let Some(branch) = els {
                        Self::check_ui_syntax(branch, diags);
                    }
                }
                UiKind::Match { arms, .. } => {
                    for arm in arms {
                        Self::check_ui_syntax(&arm.body, diags);
                    }
                }
                UiKind::Fact { .. } => {
                    diags.push(Diagnostic::new("E098", stmt.span, FACT_ERROR));
                }
                UiKind::Let { .. } | UiKind::State(_) | UiKind::On { .. } => {}
            }
        }
    }
}

const FACT_ERROR: &str = "a fact is a chip derived from the field it shows: `facts(t) { ... }` holds the chips only the view can offer, never a `\"Label\": value`";

fn check_removed_args(prim: &str, args: &[ast::Arg], diags: &mut Vec<Diagnostic>) {
    for arg in args {
        if let Some(name) = &arg.name
            && let Some(msg) = removed_arg(prim, &name.name)
        {
            diags.push(Diagnostic::new("E096", name.span, msg));
        }
    }
}

fn removed_prim(name: &str) -> Option<&'static str> {
    Some(match name {
        "heading" => {
            "`heading` is gone: the window's title is the root resource's first text field, and the platform draws it in the header. Group content with `section(\"Title\") { }`, or write `text(x, role: .title)`"
        }
        "list_row" => {
            "`list_row` is now `row`, inside a list's item block (`list(xs) { x -> row(x.title) }`), as a `row view`, or as the body of a view of the item it draws"
        }
        "column" => "`column` is `stack`: a column of content",
        "card" => {
            "`card(x)` is `ui.Card(item: x, title: meta(x).title)`: a card is the toolkit's component"
        }
        "date" => {
            "`date(bind: x)` is `ui.DateField(bind: x)`, or `ui.DatePicker` for a calendar; a date field is the toolkit's component"
        }
        _ => return None,
    })
}

pub(super) fn removed_arg(prim: &str, arg: &str) -> Option<&'static str> {
    Some(match (prim, arg) {
        ("text" | "Text", "style") => {
            "`text` is `ui.Text`: give it a `role:` (`.body`, `.title`, `.caption`, ...), `numeric: true` for figures, and `secondary: true` for quiet text; there is no `style:`"
        }
        ("button", "style" | "size") => {
            "a button for an action takes its look from the action: mark the action `primary action` or `destructive action` and write `button(act(x))`; a button of its own writes `ui.Button(label, role: .primary, on: ...)`"
        }
        ("image" | "Image", "width" | "height") => {
            "an image takes its size from the layout, never in pixels: `fill`, `min:`/`max:` or `aspect: 16/9`"
        }
        ("list", "sort") => {
            "`list` in a view's content takes no `sort:`; a window that lists resources is `std.list(of, items, sort: ...)`"
        }
        ("list", "filter") => {
            "`list` in a view's content takes no `filter:`; a window that lists resources is `std.list(of, items, filter: ...)`"
        }
        ("list", "empty") => {
            "`list` in a view's content takes no `empty:`; a window that lists resources is `std.list(of, items, empty: ...)`"
        }
        _ => return None,
    })
}

/// Whether `e` names any of `names`: a default that reads the view's parameters is the render's to
/// compute, and no frame around it can.
fn names_any(e: &ast::Expr, names: &BTreeSet<String>) -> bool {
    let mut found = BTreeSet::new();
    super::boundary::names_in(e, &mut found);
    found.iter().any(|name| names.contains(name))
}
