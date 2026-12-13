//! Agents' programs (agents.md, "One language, one tool"): a session that compiles each program
//! against every loaded app, runs it as a run the agent wrote, and keeps its top-level `let`s for
//! the next.
//!
//! A program is code by its agent: its module's frames carry the agent's actor identity
//! (`ModuleHash::written_by`), so what it applies is decided as the agent's code, as a block's
//! is. Its output is what it `print`s. Values print as source: a resource as its reference
//! literal (`@notes.Note:root-1/notes:n2`), so output pastes back into the next program.

use std::fmt::Write as _;
use std::rc::Rc;

use tilolang::{Binding, CompiledProgram, PackageMeta};

use crate::core::{Core, HResult, trap};
use crate::ids::Actor;
use crate::meta::{FieldKind, Ty};
use crate::query::{Query, find, resolve};
use crate::run::RunOutcome;
use crate::runtime::Runtime;
use crate::value::{RefValue, ResourceRef, Value};

pub use crate::reads::{ProgramInputs, ReadRequest};

/// How many resources `find` answers at most.
pub const FIND_LIMIT: usize = 50;

/// Items of a list a print shows before it says how many more there are.
const PRINT_ITEMS: usize = 50;

/// Characters of one text a read shows before it says it was cut.
const READ_TEXT_CHARS: usize = 4_000;

/// What answers a program's read of an app while it runs ([`Runtime::set_reader`]).
pub type ReadThrough = dyn Fn(&crate::reads::ReadRequest) -> Result<serde_json::Value, String>;

/// What finds resources by text for `find`: the words, how many at most, the best first.
pub type TextSearch = dyn Fn(&str, usize) -> Vec<ResourceRef>;

/// What one program run collects: its lines of output and the values its `let`s bound; what
/// it was given to read with, and what it asked to read that it was not given.
#[derive(Debug, Default)]
pub struct ProgramIo {
    pub output: Vec<String>,
    /// The same lines as a person reads them: what a program printed, with each field a person
    /// reads (`fields:` rows) shown their way — a day or a moment in their formats, an option
    /// that is `none` left out, a resource by its title — and no reference literals. The
    /// model keeps [`Self::output`] for its next program; a reply the person reads takes these.
    pub person_output: Vec<String>,
    pub kept: Vec<(String, Value)>,
    pub inputs: ProgramInputs,
    pub missing: Vec<ReadRequest>,
}

/// How a program ended.
#[derive(Debug)]
pub enum ProgramOutcome {
    /// It ran to its end.
    Done,
    /// It did not compile: one line per diagnostic, `line:col: code message`.
    Rejected(Vec<String>),
    /// It stopped: a trap, or an action that failed.
    Failed(String),
    /// It read apps its host does not hold, and needs these answers first: it changed nothing,
    /// and runs again with them ([`crate::reads`]).
    NeedsReads(Vec<ReadRequest>),
}

/// What a program run answers.
#[derive(Debug)]
pub struct ProgramReply {
    pub output: Vec<String>,
    /// [`ProgramIo::person_output`]: the same lines as a person reads them.
    pub person_output: Vec<String>,
    pub outcome: ProgramOutcome,
}

/// A REPL session: the names earlier programs bound, with their values.
#[derive(Clone, Debug, Default)]
pub struct Session {
    bound: Vec<(Binding, Value)>,
}

impl Session {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The names bound so far, with their types.
    #[must_use]
    pub fn bindings(&self) -> Vec<Binding> {
        self.bound.iter().map(|(b, _)| b.clone()).collect()
    }

    /// The value bound to `name`.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<&Value> {
        self.bound
            .iter()
            .find(|(b, _)| b.name == name)
            .map(|(_, v)| v)
    }

    /// Compile `source` against every app `runtime` holds and run it as `agent`.
    pub fn run(&mut self, runtime: &Runtime, agent: &Actor, source: &str) -> ProgramReply {
        self.run_with(runtime, agent, source, ProgramInputs::default())
    }

    /// [`Session::run`] for a program that may also read the apps `inputs` names, with the
    /// answers the platform brought for them.
    pub fn run_with(
        &mut self,
        runtime: &Runtime,
        agent: &Actor,
        source: &str,
        inputs: ProgramInputs,
    ) -> ProgramReply {
        let visible = runtime.visible_packages();
        let bindings = self.bindings();
        let compiled =
            tilolang::compile_program_reading(source, &visible, &bindings, &inputs.sources);
        let program = match compiled {
            Ok(program) => program,
            Err(diagnostics) => {
                return ProgramReply {
                    output: Vec::new(),
                    person_output: Vec::new(),
                    outcome: ProgramOutcome::Rejected(
                        diagnostics
                            .iter()
                            .map(|d| format!("{}:{}: {} {}", d.line, d.col, d.code, d.message))
                            .collect(),
                    ),
                };
            }
        };
        let (io, outcome) =
            runtime.run_program_with(agent, &program, |param| self.value(param).cloned(), inputs);
        if matches!(outcome, ProgramOutcome::NeedsReads(_)) {
            return ProgramReply {
                output: io.output,
                person_output: io.person_output,
                outcome,
            };
        }
        for (name, value) in io.kept {
            let Some(declared) = program.lets.iter().find(|b| b.name == name) else {
                continue;
            };
            let value = unboxed(value, &declared.ty, &program.meta.app);
            self.bound.retain(|(b, _)| b.name != name);
            self.bound.push((declared.clone(), value));
        }
        ProgramReply {
            output: io.output,
            person_output: io.person_output,
            outcome,
        }
    }
}

/// A kept scalar arrives boxed (`.some(v)`), as a handle carries it; the binding holds `v`.
fn unboxed(value: Value, ty: &str, app: &str) -> Value {
    let scalar = Ty::parse_meta(ty, app).is_some_and(|t| t.is_scalar());
    match value {
        Value::Opt(Some(inner)) if scalar => *inner,
        other => other,
    }
}

impl Runtime {
    /// The newest package of each app, apart from the host and agents' blocks and programs:
    /// what a program sees.
    #[must_use]
    pub fn visible_packages(&self) -> Vec<PackageMeta> {
        let pkgs = self.core.registry.borrow().packages();
        let mut visible: Vec<PackageMeta> = Vec::new();
        for p in pkgs.iter().rev() {
            let app = &p.meta.app;
            if app == tilolang::HOST_APP
                || app.starts_with("agent.block.")
                || app.starts_with(tilolang::PROGRAM_APP_PREFIX)
            {
                continue;
            }
            if !visible.iter().any(|m| m.app == *app) {
                visible.push(p.meta.clone());
            }
        }
        visible.reverse();
        visible
    }

    /// Run a compiled program as `agent`, its parameters given by `bound` by name. Returns what
    /// it printed and kept, and how it ended.
    pub fn run_program(
        &self,
        agent: &Actor,
        program: &CompiledProgram,
        bound: impl Fn(&str) -> Option<Value>,
    ) -> (ProgramIo, ProgramOutcome) {
        self.run_program_with(agent, program, bound, ProgramInputs::default())
    }

    /// [`Runtime::run_program`] with what the program reads of apps its host does not hold.
    pub fn run_program_with(
        &self,
        agent: &Actor,
        program: &CompiledProgram,
        bound: impl Fn(&str) -> Option<Value>,
        inputs: ProgramInputs,
    ) -> (ProgramIo, ProgramOutcome) {
        let started = (|| {
            self.core.load_block(&program.wasm, &program.meta)?;
            let params = program
                .meta
                .actions
                .first()
                .map(|a| a.params.clone())
                .unwrap_or_default();
            let mut args = Vec::with_capacity(params.len());
            for p in &params {
                args.push(bound(&p.name).ok_or_else(|| {
                    crate::RuntimeError::BadArgs(format!("`{}` is not bound", p.name))
                })?);
            }
            Ok::<_, crate::RuntimeError>(args)
        })();
        let args = match started {
            Ok(args) => args,
            Err(e) => return (ProgramIo::default(), ProgramOutcome::Failed(e.to_string())),
        };
        let outer = self.core.program.replace(Some(ProgramIo {
            inputs,
            ..ProgramIo::default()
        }));
        let ran = self
            .core
            .start_run(agent, &program.action, args, Vec::new());
        let io = self.core.program.replace(outer).unwrap_or_default();
        if !io.missing.is_empty() {
            let missing = io.missing.clone();
            return (io, ProgramOutcome::NeedsReads(missing));
        }
        let outcome = match ran {
            Ok(RunOutcome::Done(_)) => ProgramOutcome::Done,
            // A program's host answers every call it sends on before the program goes on.
            Ok(RunOutcome::Waits { .. }) => {
                ProgramOutcome::Failed("a program's call was left unanswered".to_owned())
            }
            Ok(RunOutcome::WaitsJob { job, .. }) => ProgramOutcome::Failed(format!(
                "a program waits on no job: `{job}` was left running"
            )),
            Err(e) => ProgramOutcome::Failed(e.to_string()),
        };
        (io, outcome)
    }

    /// The fields of the type `ty` as a store reads them, or `None` for a type no loaded package
    /// declares.
    #[must_use]
    pub fn field_specs(&self, ty: &str) -> Option<Vec<crate::store::FieldSpec>> {
        let registry = self.core.registry.borrow();
        registry.type_info(ty).map(|(_, info)| info.specs())
    }

    /// Send what programs change to `invoker` instead of running it here: the runtime of a
    /// task's host, which holds no records and runs no app's code ([`crate::delegate`]).
    pub fn set_invoker(&self, invoker: impl crate::delegate::Invoker + 'static) {
        *self.core.invoker.borrow_mut() = Some(Box::new(invoker));
        self.core.delegates_own.set(true);
    }

    /// `actor` invokes on behalf of `principal`: an automation running for a member, which
    /// `invoker.principal()` reads as that member ([`tilo_actions::Acting::principal`]). The
    /// runtime still decides and records each of its changes as `actor`'s, and `invoker` is it.
    pub fn acts_for(&self, actor: &crate::ids::Actor, principal: &crate::ids::Actor) {
        if actor != principal {
            self.core
                .principals
                .borrow_mut()
                .insert(actor.clone(), principal.clone());
        }
    }

    /// Send what this runtime changes of other apps' resources to `invoker`, and run its own
    /// packages' actions here: the runtime of an app over its own record that reads other apps'
    /// from theirs (Today over Tasks' record).
    pub fn set_foreign_invoker(&self, invoker: impl crate::delegate::Invoker + 'static) {
        *self.core.invoker.borrow_mut() = Some(Box::new(invoker));
        self.core.delegates_own.set(false);
    }

    /// Wrap the current foreign invoker (if any) with a decorator invoker.
    pub fn wrap_foreign_invoker(
        &self,
        wrap: impl FnOnce(
            Option<Box<dyn crate::delegate::Invoker>>,
        ) -> Box<dyn crate::delegate::Invoker>,
    ) {
        let prev = self.core.invoker.borrow_mut().take();
        *self.core.invoker.borrow_mut() = Some(wrap(prev));
        self.core.delegates_own.set(false);
    }

    /// Hand the runtime the verbs the host's resources publish that no loaded package declares
    /// ([`crate::published`]): an app the host serves publishes its resources' verbs without a
    /// package loading here (Chat's `send` on a channel), and a view names one on the resource
    /// it shows as it names a declared action. The runtime sends such an invocation to the app
    /// that publishes it, the same path another app's declared action takes to that app's action API.
    pub fn set_published_actions(&self, published: crate::published::Published) {
        *self.core.published.borrow_mut() = published;
    }

    /// Hand the runtime the actions the host publishes as unable to run now, each with its
    /// reason ([`crate::unavailable`]): a view's control bound to one is drawn disabled, saying
    /// why, and is enabled again on the next frame after the host says it can run.
    pub fn set_unavailable_actions(&self, unavailable: crate::unavailable::Unavailable) {
        // A host hands the same statement in every turn it publishes what its resources offer:
        // a view has nothing to run again for a statement it already drew.
        if *self.core.unavailable.borrow() == unavailable {
            return;
        }
        *self.core.unavailable.borrow_mut() = unavailable;
        // The slot moves, so every view that drew a control bound to an action runs again and
        // draws what the action says of itself now.
        let key = crate::platform::unavailable_key();
        let moves = {
            let states = self.core.view_states.borrow();
            states.generation(&key)
        };
        self.core.view_states.borrow_mut().set(
            key,
            Value::Int(i64::try_from(moves.wrapping_add(1)).unwrap_or(i64::MAX)),
        );
    }

    /// Ask `reader` what programs read of each app (`grep`, `find`, `read`, `describe`) while
    /// they run, instead of answering it here: the runtime of a task's host, which holds no
    /// records.
    pub fn set_reader(
        &self,
        reader: impl Fn(&crate::reads::ReadRequest) -> Result<serde_json::Value, String> + 'static,
    ) {
        *self.core.reader.borrow_mut() = Some(Box::new(reader));
    }

    /// Ask `reading` for the reading of a resource of an app this runtime does not run, when the
    /// code meets one this holds no reading of, and take what it answers at once; the runtime of
    /// a task's host, whose programs read the session's own resources (the device's, the
    /// session's, Settings') within the program they run. `None` for a resource its session
    /// publishes nothing of; a host that answers nothing with `Err` fails the read with why.
    ///
    /// A host that hands readings in as the session publishes them ([`Self::set_reading`], the
    /// shell's) sets none: its reads wait for the reading to arrive, as a view's does.
    pub fn set_readings_asked_for(
        &self,
        reading: impl Fn(&ResourceRef) -> Result<Option<serde_json::Value>, String> + 'static,
    ) {
        self.core.foreign.borrow_mut().set_ask(reading);
    }

    /// Forget the readings a program asked for, so the next one asks again: what a session
    /// publishes moved between them.
    pub fn forget_asked_readings(&self) {
        self.core.foreign.borrow_mut().forget_asked();
    }

    /// Find resources by text for programs' `find`: the host's search, which answers words
    /// with the resources that hold them, the best first.
    pub fn set_text_search(&self, search: impl Fn(&str, usize) -> Vec<ResourceRef> + 'static) {
        *self.core.text_search.borrow_mut() = Some(Box::new(search));
    }

    /// `value` as a program prints it.
    #[must_use]
    pub fn show(&self, value: &Value) -> String {
        self.core.show(value)
    }
}

impl Core {
    pub(crate) fn program_import(
        &self,
        imp: crate::abi::Imp,
        a: &crate::core::Args<'_>,
    ) -> HResult<Option<crate::engine::Wasm>> {
        use crate::abi::Imp;
        match imp {
            Imp::Print => {
                let types: Vec<String> =
                    serde_json::from_str(&self.text(a.h(1)?)?).unwrap_or_default();
                let value = self.val(a.h(0)?)?;
                let (said, said_for_a_person) = match value {
                    Value::Tuple(items) => {
                        let line = |for_a_person: bool| {
                            items
                                .iter()
                                .enumerate()
                                .map(|(i, v)| {
                                    let ty = types.get(i).map_or("", String::as_str);
                                    if for_a_person {
                                        self.show_typed_for_a_person(v, ty)
                                    } else {
                                        self.show_typed(v, ty)
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(" ")
                        };
                        (line(false), line(true))
                    }
                    other => (self.show(&other), self.show_for_a_person(&other)),
                };
                // A program runs again from its start when a call it made is answered; what it
                // printed on the way to that call was said the first time.
                let replaying = self
                    .frames
                    .borrow()
                    .run()
                    .is_some_and(super::handles::RunState::replaying);
                if replaying {
                    return Ok(None);
                }
                if let Some(io) = self.program.borrow_mut().as_mut() {
                    io.output.push(said);
                    io.person_output.push(said_for_a_person);
                }
                Ok(None)
            }
            Imp::Keep => {
                let name = self.text(a.h(0)?)?;
                let value = self.val(a.h(1)?)?;
                if let Some(io) = self.program.borrow_mut().as_mut() {
                    io.kept.retain(|(kept, _)| *kept != name);
                    io.kept.push((name, value));
                }
                Ok(None)
            }
            Imp::Find => {
                let (query, ty) = (self.text(a.h(0)?)?, self.text(a.h(1)?)?);
                let found = self.journaled_read(|| self.find_import(&query, &ty))?;
                self.ret_h(found)
            }
            Imp::Grep
            | Imp::Describe
            | Imp::DescribeRef
            | Imp::ReadWith
            | Imp::PrintRows
            | Imp::CountBy
            | Imp::GroupBy
            | Imp::Take
            | Imp::Single
            | Imp::Me
            | Imp::ForeignRef
            | Imp::MatchGroup => self.agent_query_import(imp, a),
            Imp::ReadText => {
                let Value::Ref(r) = self.val(a.h(0)?)? else {
                    return trap("read takes a resource");
                };
                let text = self.journaled_read(|| Ok(Value::Text(self.read_text(&r.target))))?;
                self.ret_h(text)
            }
            Imp::OfType => {
                let ty = self.text(a.h(1)?)?;
                let Value::List(items) = self.val_whole(a.h(0)?)? else {
                    return trap("of takes a list");
                };
                let kept = items
                    .into_iter()
                    .filter(|v| matches!(v, Value::Ref(r) if r.target.ty == ty))
                    .collect();
                self.ret_h(Value::List(kept))
            }
            Imp::Abort => {
                let msg = self.text(a.h(0)?)?;
                trap(format!("abort: {msg}"))
            }
            _ => trap("not a program import"),
        }
    }

    /// `find(query)`: the resources the palette's query finds, of the type `ty` (an id) when
    /// it is not empty. Words are searched as text by the host's search; filters and the order
    /// are the type's, as a typed query's are.
    fn find_import(&self, text: &str, ty: &str) -> HResult<Value> {
        let query: Query = find(text).map_err(|why| format!("find `{text}`: {why}"))?;
        if query.scope.is_some() {
            return trap(format!(
                "find `{text}`: `in:` is not supported by find yet; filter the results: `hits.filter(n -> ...)`"
            ));
        }
        let ty = (!ty.is_empty()).then(|| ty.to_owned());
        let author = self.module_of_frame()?;
        let as_value = |target: ResourceRef| {
            Value::Ref(RefValue {
                target: Rc::new(target),
                author: Some(author.clone()),
            })
        };
        let words = query.text.join(" ");
        let filtered = !query.terms.is_empty() || query.sort.is_some();
        let Some(ty) = ty else {
            if filtered {
                return trap(format!(
                    "find `{text}`: filters belong to a type; name it first: `find(\"Note {text}\")`"
                ));
            }
            if words.is_empty() {
                return trap(
                    "find needs words to search for, or a type first: `find(\"Note is:pinned\")`",
                );
            }
            return self.find_everywhere(&words);
        };
        let (pkg, info) =
            self.registry.borrow().type_info(&ty).ok_or_else(|| {
                format!("find: type `{ty}` is not declared by any loaded package")
            })?;
        let Some(declared) = pkg.meta.types.iter().find(|t| t.id == ty) else {
            return trap(format!("find: type `{ty}` is not declared"));
        };
        let filters = Query {
            text: Vec::new(),
            ty: None,
            ..query
        };
        let viewer = self.looking().ok();
        let resolved = resolve(
            &filters,
            declared,
            &pkg.meta.enums,
            &self.program_clock()?,
            viewer.as_ref(),
        )?;
        let Some(pred) = crate::colls::field_reads(&resolved.pred, &info) else {
            return trap(format!(
                "find: {} cannot be read as its filters ask",
                declared.name
            ));
        };
        if words.is_empty() {
            return self.query_all(&ty, &pred, resolved.order.as_ref());
        }
        let found: Vec<Value> = self
            .search_text(&words)?
            .into_iter()
            .filter(|r| r.ty == ty)
            .map(as_value)
            .collect();
        if filtered {
            self.query_list(found, &pred, resolved.order.as_ref())
        } else {
            Ok(Value::List(found))
        }
    }

    fn search_text(&self, words: &str) -> HResult<Vec<ResourceRef>> {
        let search = self.text_search.borrow();
        let Some(search) = search.as_ref() else {
            return trap(
                "this host searches no text; find by a type and its filters: `find(\"Note is:pinned\")`",
            );
        };
        Ok(search(words, FIND_LIMIT))
    }

    fn program_clock(&self) -> HResult<crate::query::Clock> {
        let now = self
            .clock
            .borrow()
            .as_ref()
            .map_or_else(|| crate::store::EPOCH.to_owned(), |clock| clock());
        Ok(crate::query::Clock::at(&now)?)
    }

    /// `value` as a program prints it: text as it is, a resource as its reference literal and
    /// its title, a list one item per line.
    pub(crate) fn show(&self, value: &Value) -> String {
        match value {
            // Rows (`count_by`, `group`): one per line, each value as it shows alone.
            Value::List(items)
                if items.iter().all(|v| matches!(v, Value::Tuple(_))) && !items.is_empty() =>
            {
                let mut lines: Vec<String> = items
                    .iter()
                    .take(PRINT_ITEMS)
                    .map(|row| match row {
                        Value::Tuple(cells) => cells
                            .iter()
                            .map(|c| match c {
                                Value::Ref(_) => self.show(c),
                                other => self.show_inline(other),
                            })
                            .collect::<Vec<_>>()
                            .join("  "),
                        other => self.show_inline(other),
                    })
                    .collect();
                if items.len() > PRINT_ITEMS {
                    lines.push(format!(
                        "… {} more",
                        items.len().saturating_sub(PRINT_ITEMS)
                    ));
                }
                lines.join("\n")
            }
            Value::List(items) => {
                let mut lines: Vec<String> = items
                    .iter()
                    .take(PRINT_ITEMS)
                    .map(|v| self.show(v))
                    .collect();
                if items.len() > PRINT_ITEMS {
                    lines.push(format!(
                        "… {} more",
                        items.len().saturating_sub(PRINT_ITEMS)
                    ));
                }
                if lines.is_empty() {
                    "(none)".to_owned()
                } else {
                    lines.join("\n")
                }
            }
            Value::Coll(c) => match self.coll_items(c) {
                Ok(items) => self.show(&Value::List(items)),
                Err(error) => format!("error: {error}"),
            },
            Value::Ref(r) => {
                let title = self.program_title(&r.target);
                let literal = self.ref_literal(&r.target);
                match title {
                    Some(title) => format!("{literal} {title:?}"),
                    None => literal,
                }
            }
            other => self.show_inline(other),
        }
    }

    /// A value on one line: a resource as its literal alone, a list as its items' literals.
    pub(crate) fn show_inline(&self, value: &Value) -> String {
        match value {
            Value::Unit | Value::Opt(None) => "none".to_owned(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Text(t) => t.clone(),
            Value::Opt(Some(v)) => self.show_inline(v),
            Value::Ref(r) => self.ref_literal(&r.target),
            Value::List(items) => {
                let shown: Vec<String> = items
                    .iter()
                    .take(PRINT_ITEMS)
                    .map(|v| match v {
                        Value::Text(t) => format!("{t:?}"),
                        other => self.show_inline(other),
                    })
                    .collect();
                let more = if items.len() > PRINT_ITEMS {
                    format!(", … {} more", items.len().saturating_sub(PRINT_ITEMS))
                } else {
                    String::new()
                };
                format!("[{}{more}]", shown.join(", "))
            }
            Value::Coll(c) => match self.coll_items(c) {
                Ok(items) => self.show_inline(&Value::List(items)),
                Err(error) => format!("error: {error}"),
            },
            Value::Tuple(items) => {
                let shown: Vec<String> = items.iter().map(|v| self.show_inline(v)).collect();
                format!("({})", shown.join(", "))
            }
            Value::Enum(e) => {
                let meta = self.registry.borrow().enum_meta(&e.ty);
                let name = meta
                    .as_ref()
                    .and_then(|m| m.variants.iter().find(|v| v.id == e.variant))
                    .map_or_else(|| e.variant.clone(), |v| v.name.clone());
                format!(".{name}")
            }
            Value::Actor(p) => self
                .names
                .borrow()
                .as_ref()
                .and_then(|host| host.name(p))
                .unwrap_or_else(|| p.id().to_owned()),
            Value::Error(reason) => format!("error: {reason}"),
            Value::Action(a) => format!("action {}", a.action),
            // Rich text as the one running the program reads it, a line per paragraph.
            Value::Rich(r) => {
                let text = self.read_rich(r, false);
                let more = text.chars().count().saturating_sub(READ_TEXT_CHARS);
                if more == 0 {
                    text
                } else {
                    let shown: String = text.chars().take(READ_TEXT_CHARS).collect();
                    format!(
                        "{shown}… {more} more characters; `read(r)` reads the resource a page at \
                         a time"
                    )
                }
            }
            other => other.kind_name().to_owned(),
        }
    }

    /// `@notes.Note:root-1/notes:n2`: how a program writes the resource.
    pub(crate) fn ref_literal(&self, target: &ResourceRef) -> String {
        if crate::reads::is_foreign(target) {
            return self.foreign.borrow().get(target).map_or_else(
                || format!("@{}:{}", target.ty.replace('#', "."), target.id_string()),
                |shown| shown.literal.clone(),
            );
        }
        let found = self.registry.borrow().type_info(&target.ty);
        match found {
            Some((pkg, info)) => {
                let app = &pkg.meta.app;
                let alias = app.rsplit('.').next().unwrap_or(app);
                format!("@{alias}.{}:{}", info.name, target.id_string())
            }
            None => format!("@{}:{}", target.ty, target.id_string()),
        }
    }

    /// The text a resource is called by, as a program, an answer or a citation names it: what
    /// its type's title field holds, else what the type says it is called while that is empty
    /// ([`Self::title_of`]).
    pub(crate) fn program_title(&self, target: &ResourceRef) -> Option<String> {
        if crate::reads::is_foreign(target) {
            return self.foreign.borrow().get(target)?.title.clone();
        }
        let (pkg, info) = self.registry.borrow().type_info(&target.ty)?;
        let declared = pkg.meta.types.iter().find(|ty| ty.id == info.id)?;
        let title = self.title_of(target, &pkg.meta, declared).ok()?;
        Some(title.chars().take(120).collect())
    }

    /// A resource as `read` gives it: its literal and title, then each field on a line.
    pub(crate) fn read_text(&self, target: &ResourceRef) -> String {
        let mut out = self.show(&Value::Ref(RefValue {
            target: Rc::new(target.clone()),
            author: None,
        }));
        let Some((_, info)) = self.registry.borrow().type_info(&target.ty) else {
            return out;
        };
        for f in &info.fields {
            let shown = match self.read_value(target, f, None) {
                Ok(Value::Text(t)) => {
                    let chars = t.chars().count();
                    if chars > READ_TEXT_CHARS {
                        let cut: String = t.chars().take(READ_TEXT_CHARS).collect();
                        format!("{cut}… ({chars} characters)")
                    } else {
                        t
                    }
                }
                Ok(Value::List(items)) if f.kind == FieldKind::Collection => {
                    let mut listed = format!("{} items", items.len());
                    for item in items.iter().take(PRINT_ITEMS) {
                        listed.push_str("\n    ");
                        listed.push_str(&self.show(item));
                    }
                    listed
                }
                Ok(value) => self.show_inline(&value),
                Err(error) => format!("error: {error}"),
            };
            let _ = write!(out, "\n  {}: {shown}", f.name);
        }
        out
    }
}
